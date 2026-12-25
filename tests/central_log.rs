/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

//! Checks what the central log service receives for real requests. This is a separate test program, because central
//! logging cannot be switched off again and would change the other tests.

use rmod::clog::{self, CLogResponse, LogBatch, LogEntry, LogService, LogServiceServer};
use rmod::fuse::{Fuse, FuseHandler, fuse_handler};
use rmod::future::{FuturePool, future_burst};
use rmod::tonic::{Request, Response, Status, transport::server::TcpIncoming};
use rmod::{axum, bytes::Bytes, http, json, tokio};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

static BROKEN_UPSTREAM_URL: OnceLock<String> = OnceLock::new();

#[derive(Clone, Default)]
struct TestLogService {
    entries: Arc<Mutex<Vec<LogEntry>>>,
    database_is_down: Arc<AtomicBool>,
}

#[rmod::async_trait]
impl LogService for TestLogService {
    async fn push_batch(&self, request: Request<LogBatch>) -> Result<Response<CLogResponse>, Status> {
        let entries = request.into_inner().entries;
        if !entries.is_empty() && self.database_is_down.load(Ordering::Relaxed) {
            return Err(Status::internal("Database bulk insert failed"));
        }
        self.entries.lock().unwrap().extend(entries);
        Ok(Response::new(CLogResponse::default()))
    }
}

impl TestLogService {
    async fn entries(&self, trace_id: &str) -> Vec<LogEntry> {
        clog::flush().await;
        self.entries.lock().unwrap().iter().filter(|e| e.trace_id == trace_id).cloned().collect()
    }
}

fn find<'a>(entries: &'a [LogEntry], log_type: &str) -> (&'a LogEntry, json::Value) {
    let entry = entries.iter().find(|e| e.log_type == log_type).unwrap_or_else(|| panic!("no {log_type}"));
    (entry, json::from_str(&entry.payload_json).unwrap())
}

#[fuse_handler]
async fn finish(ctx: &mut FuseRContext) -> FuseResult {
    Ok((ctx.res_status.unwrap(), ctx.res_body.clone().unwrap()))
}

#[fuse_handler]
async fn parallel(ctx: &mut FuseRContext) -> FuseResult {
    ctx.set_user_uid("user-1");
    future_burst(vec!["a", "b"], 2, |_, name| async move { clog::info("future_burst", name) }).await;

    let mut pool = FuturePool::new();
    pool.add(1, async { clog::info("FuturePool", "c") });
    pool.join_all().await;

    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        rmod::defer_async! {
            clog::info("defer_async", "d");
            let _ = tx.send(());
        };
    }
    rx.await.unwrap();
    ctx.ok(http::StatusCode::OK, "done")
}

#[fuse_handler]
async fn broken_upstream(ctx: &mut FuseRContext) -> FuseResult {
    let response = http::get(BROKEN_UPSTREAM_URL.get().unwrap(), None, None).await.unwrap();
    let status = response.status();
    let result = match response.text().await {
        Ok(text) => format!("{status}, text: {text:?}"),
        Err(e) => format!("{status}, error: {e}"),
    };
    ctx.ok(http::StatusCode::OK, result)
}

#[fuse_handler]
async fn broken_response(ctx: &mut FuseRContext) -> FuseResult {
    let parts = [Ok(Bytes::from("only a ")), Ok(Bytes::from("part")), Err(std::io::Error::other("file is gone"))];
    ctx.response = Some(axum::response::Response::new(axum::body::Body::from_stream(futures_util::stream::iter(parts))));
    ctx.ok(http::StatusCode::OK, ())
}

async fn start() -> (String, TestLogService) {
    let logs = TestLogService::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let central_log_url = format!("http://{}", listener.local_addr().unwrap());
    let service = LogServiceServer::new(logs.clone());
    tokio::spawn(rmod::tonic::transport::Server::builder().add_service(service).serve_with_incoming(TcpIncoming::from(listener)));

    // Promises 1000 bytes, but closes the connection after a few
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    BROKEN_UPSTREAM_URL.set(format!("http://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0; 4096]).await;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\nonly a part").await;
        }
    });

    clog::init(clog::Config {
        service_name: "test-service".to_string(),
        central_log_url: Some(central_log_url),
        exclusion_routes: vec![],
        environment: "test".to_string(),
    });

    let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let rest_addr = addr.clone();
    tokio::spawn(async move {
        let setup = |fuse: &mut Fuse| {
            let endpoints = rmod::fuse_endpoints! {
                "GET: /parallel" => parallel,
                "GET: /broken-upstream" => broken_upstream,
                "GET: /broken-response" => broken_response,
            };
            fuse.endpoints(finish as FuseHandler, vec![], endpoints);
        };
        rmod::fuse::rest(&rest_addr, setup, Some(|| started_tx.send(()).unwrap())).await;
    });
    started_rx.await.unwrap();
    (format!("http://{addr}"), logs)
}

#[tokio::test]
async fn test_logs_of_real_requests() {
    let (url, logs) = start().await;
    let get = async |path: &str, headers: &[(&str, &str)]| {
        let headers: HashMap<String, String> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        http::get(&format!("{url}{path}"), Some(headers), None).await?.text().await
    };

    // Work that a request starts in other tasks belongs to the same trace
    let headers = [("x-trace-id", "trace-1"), ("x-forwarded-for", "faked, 198.51.100.7, 10.0.0.1")];
    assert_eq!(get("/parallel", &headers).await.unwrap(), "done");
    let entries = logs.entries("trace-1").await;
    let (incoming, payload) = find(&entries, "API_INCOMING");
    let in_tasks: Vec<_> = entries.iter().filter(|e| e.log_type == "INFO").collect();
    assert_eq!(in_tasks.len(), 4);
    for entry in in_tasks {
        assert_eq!((&entry.parent_uid, entry.service_name.as_str()), (&incoming.uid, "test-service"));
        assert_eq!(entry.user_uid, "user-1");
    }

    // Not simply the header, because every caller can write into it
    assert_eq!(payload["client_ip"], "198.51.100.7");
    assert_eq!(payload["headers"]["x-forwarded-for"], "faked, 198.51.100.7, 10.0.0.1");

    // A response that broke off must not look like a complete one: for the code that called it...
    let text = get("/broken-upstream", &[("x-trace-id", "trace-2")]).await.unwrap();
    assert_eq!(text, format!("200 OK, error: error decoding response body for url ({}/)", BROKEN_UPSTREAM_URL.get().unwrap()));
    let entries = logs.entries("trace-2").await;
    let (finish, payload) = find(&entries, "HTTP_CALL_FINISH");
    assert_eq!((finish.status_code, &payload["response_body"]), (500, &json::json!("only a part")));
    assert!(payload["error"].as_str().unwrap().starts_with("HTTP 200 with an incomplete body: "));

    // ...and for the client of this service
    assert!(get("/broken-response", &[("x-trace-id", "trace-3")]).await.is_err());
    let entries = logs.entries("trace-3").await;
    let (finish, payload) = find(&entries, "API_RESPONSE");
    assert_eq!((finish.status_code, &payload["response_body"]), (500, &json::json!("only a part")));
    assert!(payload["error"].as_str().unwrap().ends_with("file is gone"));

    // Entries wait while the log database is down, and the log shows that there was a problem
    logs.database_is_down.store(true, Ordering::Relaxed);
    clog::info("while the database is down", 1);
    for _ in 0..5 {
        clog::flush().await;
    }
    logs.database_is_down.store(false, Ordering::Relaxed);
    let entries = logs.entries("").await;
    assert_eq!(find(&entries, "INFO").0.action_name, "while the database is down");
    let (warning, payload) = find(&entries, "WARN");
    assert_eq!((warning.action_name.as_str(), &payload["dropped_entries"]), ("clog: sending log entries failed", &json::json!(0)));
    assert!(payload["failed_attempts"].as_u64().unwrap() >= 5);
}
