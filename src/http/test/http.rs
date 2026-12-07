/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::future::FuturePool;
use crate::future::future_burst;
use crate::http;
use axum::{Json, Router, http::HeaderMap, routing::{get, post}};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::Mutex;

// Async-aware mutex to serialize tests that modify or rely on the global HTTP client timeout cache.
static TEST_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

async fn spawn_mock_server() -> String {
    let app = Router::new()
        .route(
            "/get",
            get(|headers: HeaderMap| async move {
                let mut hdr_map = serde_json::Map::new();
                for (k, v) in headers.iter() {
                    if let Ok(s) = v.to_str() {
                        hdr_map.insert(k.as_str().to_string(), serde_json::Value::String(s.to_string()));
                    }
                }
                Json(serde_json::json!({ "headers": hdr_map }))
            }),
        )
        .route(
            "/post",
            post(|Json(payload): Json<serde_json::Value>| async move { Json(serde_json::json!({ "json": payload })) }),
        )
        .route("/ip", get(|| async { Json(serde_json::json!({ "origin": "127.0.0.1" })) }))
        .route("/user-agent", get(|| async { Json(serde_json::json!({ "user-agent": "rmod-test" })) }))
        .route("/headers", get(|| async { Json(serde_json::json!({ "headers": {} })) }))
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                Json(serde_json::json!({ "slow": true }))
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{}", addr)
}

#[tokio::test]
async fn test_http_get() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let url = format!("{}/get", base);

    let mut headers = HashMap::new();
    headers.insert("X-Test-Header".to_string(), "test-value".to_string());

    let res = http::get(&url, Some(headers), None).await.unwrap();
    assert!(res.status().is_success());

    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(body["headers"]["x-test-header"], "test-value");
}

#[tokio::test]
async fn test_http_post() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let url = format!("{}/post", base);

    let body = serde_json::json!({
        "name": "Andy",
        "role": "Developer"
    });

    let res = http::post(&url, None, None, Some(body)).await.unwrap();
    assert!(res.status().is_success());

    let res_body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(res_body["json"]["name"], "Andy");
}

#[tokio::test]
async fn test_http_parallel_requests() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let mut pool = FuturePool::new();
    let urls = vec![format!("{}/get", base), format!("{}/ip", base), format!("{}/user-agent", base)];

    for url in urls {
        let key = url.clone();
        pool.add(key, async move { http::get(&url, None, None).await });
    }

    let results = pool.join_all().await;
    assert_eq!(results.len(), 3);

    for (url, res) in results {
        let response = res.expect("Request failed");
        assert!(response.status().is_success(), "Failed for URL: {}", url);
    }
}

#[tokio::test]
async fn test_http_future_burst() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let urls = vec![format!("{}/get", base), format!("{}/ip", base), format!("{}/user-agent", base), format!("{}/headers", base)];

    let results = future_burst(urls, 2, |idx, url| async move {
        println!("idx: {}, calling: {}", idx, url);
        let res = http::get(&url, None, None).await;
        println!("idx: {}, done   : {}", idx, url);
        res
    })
    .await;

    assert_eq!(results.len(), 4);

    for (idx, res) in results {
        let response = res.expect("Request failed");
        assert!(response.status().is_success(), "Failed at index: {}", idx);
    }
}

#[tokio::test]
async fn test_http_smart_functions() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let url = format!("{}/get", base);
    let res = http::get(&url, None, None).await.unwrap();
    assert!(res.status().is_success());

    let url_post = format!("{}/post", base);
    let body = serde_json::json!({ "smart": true });
    let res_post = http::post(&url_post, None, None, Some(body)).await.unwrap();
    assert!(res_post.status().is_success());
}

#[tokio::test]
async fn test_http_custom_timeout() {
    let _guard = TEST_MUTEX.lock().await;
    http::clear_cache();

    let base = spawn_mock_server().await;
    let url = format!("{}/slow", base);
    // Register a client for this domain with a very short timeout
    http::client(&url, Duration::from_millis(20));

    // This should now fail with a timeout error
    let res = http::get(&url, None, None).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().is_timeout());
}
