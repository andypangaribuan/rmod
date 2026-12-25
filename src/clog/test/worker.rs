/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::*;
use crate::clog::{CLogResponse, LogService, LogServiceServer};
use std::sync::Mutex;
use tokio::runtime::Runtime;

/// Remembers every batch that has entries, also if it refuses it. An entry with the action "hang" never gets an answer.
#[derive(Clone, Default)]
struct TestService {
    batches: Arc<Mutex<Vec<Vec<LogEntryRequest>>>>,
    refuse_next: Arc<AtomicUsize>,
}

#[crate::async_trait]
impl LogService for TestService {
    async fn push_batch(&self, request: tonic::Request<LogBatchRequest>) -> Result<tonic::Response<CLogResponse>, tonic::Status> {
        let entries = request.into_inner().entries;
        if !entries.is_empty() {
            let hang = entries.iter().any(|e| e.action_name == "hang");
            self.batches.lock().unwrap().push(entries);
            if hang {
                std::future::pending::<()>().await;
            }
            if self.refuse_next.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok() {
                return Err(tonic::Status::internal("Database bulk insert failed"));
            }
        }
        Ok(tonic::Response::new(CLogResponse::default()))
    }
}

/// What nginx answers if it does not reach the log service.
async fn bad_gateway() -> impl axum::response::IntoResponse {
    (axum::http::StatusCode::BAD_GATEWAY, axum::response::Html("<html><h1>502 Bad Gateway</h1></html>"))
}

/// Runs in its own runtime, so `stop` ends it like a crash: all connections break immediately.
struct TestServer {
    runtime: Option<Runtime>,
    port: u16,
    service: TestService,
}

impl TestServer {
    fn start(port: u16, max_message_bytes: usize) -> Self {
        let service = TestService::default();
        let routes = tonic::service::Routes::new(LogServiceServer::new(service.clone()).max_decoding_message_size(max_message_bytes));
        Self::serve(port, service, routes)
    }

    fn start_proxy_without_service(port: u16) -> Self {
        Self::serve(port, TestService::default(), axum::Router::new().fallback(bad_gateway).into())
    }

    fn serve(port: u16, service: TestService, routes: tonic::service::Routes) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();

        let _guard = runtime.enter();
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(([127, 0, 0, 1], port).into()).unwrap();
        let listener = socket.listen(64).unwrap();
        let port = listener.local_addr().unwrap().port();
        let incoming = tonic::transport::server::TcpIncoming::from(listener);
        runtime.spawn(tonic::transport::Server::builder().add_routes(routes).serve_with_incoming(incoming));

        Self { runtime: Some(runtime), port, service }
    }

    fn batches(&self) -> Vec<Vec<LogEntryRequest>> {
        self.service.batches.lock().unwrap().clone()
    }

    fn actions(&self) -> Vec<String> {
        self.batches().into_iter().flatten().map(|e| e.action_name).collect()
    }

    async fn wait_for_batches(&self, count: usize) {
        for _ in 0..500 {
            if self.service.batches.lock().unwrap().len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {count} batches, got {}", self.batches().len());
    }

    fn stop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Waits until the port is free again. In its own thread, because a runtime must not wait inside another one.
            std::thread::spawn(move || runtime.shutdown_timeout(Duration::from_secs(5))).join().unwrap();
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

const SERVER_LIMIT: usize = 4 * 1024 * 1024;

fn start_worker(port: u16) -> LogSender {
    let (sender, mut worker) = channel(format!("http://127.0.0.1:{port}"), "test".to_string());
    worker.first_pause = Duration::from_millis(10);
    tokio::spawn(worker.run());
    sender
}

fn entry(action_name: &str, payload_json: String) -> LogEntryRequest {
    LogEntryRequest { uid: crate::uid::new(), action_name: action_name.to_string(), payload_json, ..Default::default() }
}

fn payload(bytes: usize) -> String {
    serde_json::json!({ "endpoint": "GET: /", "response_body": { "text": "x".repeat(bytes) } }).to_string()
}

#[tokio::test]
async fn test_batches_stay_below_the_limits() {
    let server = TestServer::start(0, SERVER_LIMIT);
    let sender = start_worker(server.port);

    let mut actions = vec![];
    for i in 0..1_300 {
        actions.push(format!("small-{i}"));
        sender.push(entry(&actions[i], "{}".to_string()));
    }
    for i in 0..60 {
        actions.push(format!("medium-{i}"));
        sender.push(entry(&actions[1_300 + i], payload(90_000)));
    }
    sender.flush().await;

    assert_eq!(server.actions(), actions);
    for entries in server.batches() {
        assert!(entries.len() <= MAX_BATCH_ENTRIES);
        assert!(LogBatchRequest { entries }.encoded_len() < 1024 * 1024);
    }
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), 0);
    assert_eq!(sender.waiting.bytes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn test_large_entry_does_not_take_others_with_it() {
    let server = TestServer::start(0, SERVER_LIMIT);
    let sender = start_worker(server.port);

    sender.push(entry("before", "{}".to_string()));
    sender.push(entry("3 MB", payload(3_000_000)));
    sender.push(entry("9 MB", payload(9_000_000)));
    sender.push(entry("no object", serde_json::json!("y".repeat(5_000_000)).to_string()));
    sender.push(entry("after", "{}".to_string()));
    // Entries over the limit are cut before they take up memory
    assert!(sender.waiting.bytes.load(Ordering::Relaxed) < 3_500_000);
    sender.flush().await;

    assert_eq!(server.actions(), ["before", "3 MB", "9 MB", "no object", "after"]);
    let entries: Vec<_> = server.batches().into_iter().flatten().collect();

    // Below the limit of the server it is sent in full
    assert_eq!(entries[1].payload_json, payload(3_000_000));

    // Above it, only the long text is cut
    let cut: serde_json::Value = serde_json::from_str(&entries[2].payload_json).unwrap();
    assert_eq!(cut["endpoint"], "GET: /");
    let text = cut["response_body"].as_str().unwrap();
    assert!(text.starts_with("{\"text\":\"xxx") && text.ends_with("... [TRUNCATED]") && text.len() < 101_000);

    let raw: serde_json::Value = serde_json::from_str(&entries[3].payload_json).unwrap();
    assert!(raw["raw"].as_str().unwrap().starts_with("\"yyy"));
}

#[tokio::test]
async fn test_log_database_can_store_every_entry() {
    let server = TestServer::start(0, SERVER_LIMIT);
    let sender = start_worker(server.port);

    let normal = LogEntryRequest { trace_id: crate::uid::new(), ..entry("normal", payload(10)) };
    sender.push(normal.clone());
    sender.push(LogEntryRequest {
        trace_id: "123e4567-e89b-12d3-a456-426614174000".to_string(),
        parent_uid: "🔥".repeat(21),
        user_uid: "u".repeat(20),
        partner_uid: "p".repeat(5_000),
        ..entry("a\0b", serde_json::json!({ "request_body": "a\0b", "\0": r"\0 and \u0000" }).to_string())
    });
    sender.push(entry("no JSON", "a\0b".to_string()));
    sender.flush().await;

    let entries: Vec<_> = server.batches().into_iter().flatten().collect();
    assert_eq!(entries[0], normal);

    let strange = &entries[1];
    assert_eq!(strange.trace_id, "123e4567-e89b-12d3-a");
    assert_eq!(strange.parent_uid, "🔥".repeat(20));
    assert_eq!(strange.user_uid, "u".repeat(20));
    assert_eq!(strange.partner_uid, "p".repeat(20));
    assert_eq!(strange.action_name, "a\u{fffd}b");
    let payload: serde_json::Value = serde_json::from_str(&strange.payload_json).unwrap();
    assert_eq!(payload, serde_json::json!({ "request_body": "a\u{fffd}b", "\u{fffd}": r"\0 and \ufffd" }));

    assert_eq!(entries[2].payload_json, "a\u{fffd}b");
}

#[tokio::test]
async fn test_too_large_for_a_proxy() {
    // Accepts only 1 MB, like nginx
    let server = TestServer::start(0, 1024 * 1024);
    let sender = start_worker(server.port);

    sender.push(entry("3 MB", payload(3_000_000)));
    sender.push(entry("after", "{}".to_string()));
    sender.flush().await;

    // It is sent again with less text, without a pause
    assert_eq!(server.actions(), ["3 MB", "after"]);
    assert!(server.batches()[0][0].encoded_len() < 150_000);
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), 0);
    assert_eq!(sender.waiting.bytes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn test_refused_batch_is_sent_three_times() {
    let server = TestServer::start(0, SERVER_LIMIT);
    let sender = start_worker(server.port);

    // For example the log database restarts
    server.service.refuse_next.store(2, Ordering::Relaxed);
    sender.push(entry("one", "{}".to_string()));
    server.wait_for_batches(3).await;
    assert_eq!(server.actions(), ["one"; 3]);
    sender.flush().await;
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), 0);

    // It does not block the entries behind it forever
    server.service.refuse_next.store(3, Ordering::Relaxed);
    sender.push(entry("two", "{}".to_string()));
    sender.flush().await;
    sender.push(entry("three", "{}".to_string()));
    server.wait_for_batches(7).await;
    assert_eq!(server.actions()[3..], ["two", "two", "two", "three"]);
    sender.flush().await;
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), 0);
    assert_eq!(sender.waiting.bytes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn test_entries_wait_while_the_service_is_down() {
    let mut server = TestServer::start(0, SERVER_LIMIT);
    let port = server.port;
    let sender = start_worker(port);
    sender.push(entry("first", "{}".to_string()));
    sender.flush().await;
    server.stop();

    // `flush` must not wait until the service is back
    sender.push(entry("second", "{}".to_string()));
    tokio::time::timeout(Duration::from_secs(5), sender.flush()).await.expect("flush should return");
    sender.push(entry("third", "{}".to_string()));

    // Neither the refused connections nor the answers of a proxy use up the attempts
    let mut proxy = TestServer::start_proxy_without_service(port);
    for _ in 0..5 {
        sender.flush().await;
    }
    proxy.stop();

    let server = TestServer::start(port, SERVER_LIMIT);
    server.wait_for_batches(2).await;
    assert_eq!(server.actions(), ["second", "third"]);
}

#[tokio::test]
async fn test_batch_without_answer_is_repeated_unchanged() {
    let mut server = TestServer::start(0, SERVER_LIMIT);
    let port = server.port;
    let sender = Arc::new(start_worker(port));

    sender.push(entry("one", "{}".to_string()));
    sender.push(entry("hang", "{}".to_string()));
    let flush = tokio::spawn({
        let sender = sender.clone();
        async move { sender.flush().await }
    });
    server.wait_for_batches(1).await;
    let first = server.batches().remove(0);
    sender.push(entry("new", "{}".to_string()));

    // The service crashes before it answers. It gets exactly the same batch again, and the new entry separately.
    for _ in 0..2 {
        server.stop();
        server = TestServer::start(port, SERVER_LIMIT);
        server.wait_for_batches(1).await;
        assert_eq!(server.batches(), std::slice::from_ref(&first));
    }
    server.stop();
    server = TestServer::start(port, SERVER_LIMIT);
    server.wait_for_batches(1).await;
    assert_eq!(server.actions(), ["new"]);
    flush.await.unwrap();
}

#[tokio::test]
async fn test_memory_is_limited_while_the_service_is_down() {
    let mut server = TestServer::start(0, SERVER_LIMIT);
    let port = server.port;
    server.stop();
    let sender = start_worker(port);

    for i in 0..MAX_WAITING_ENTRIES + 500 {
        sender.push(entry(&i.to_string(), "{}".to_string()));
    }
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), MAX_WAITING_ENTRIES);
    assert_eq!(sender.waiting.dropped.load(Ordering::Relaxed), 500);

    let server = TestServer::start(port, SERVER_LIMIT);
    server.wait_for_batches(MAX_WAITING_ENTRIES / MAX_BATCH_ENTRIES).await;
    sender.flush().await;
    assert_eq!(server.actions().len(), MAX_WAITING_ENTRIES);

    // The limit in bytes: 17 entries of 3.9 MB fit
    let sender = start_worker(9);
    let large = entry("large", payload(3_900_000));
    for _ in 0..20 {
        sender.push(large.clone());
    }
    assert_eq!(sender.waiting.entries.load(Ordering::Relaxed), 17);
}
