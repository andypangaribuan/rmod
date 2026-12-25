/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::{
    config::{self, DbConfig},
    lock::{dist, dist_many, opt},
};
use std::{net::TcpStream, sync::OnceLock, time::Instant};
use tokio::sync::Mutex;

static TEST_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();

async fn get_test_guard() -> tokio::sync::MutexGuard<'static, ()> {
    let mutex = TEST_MUTEX.get_or_init(|| Mutex::new(()));
    mutex.lock().await
}

async fn initialize_pg() -> Result<(), String> {
    let config = DbConfig {
        host: "127.0.0.1".to_string(),
        port: 15432,
        database: "dist-lock-db".to_string(), // from res/compose/.env
        schema: Some("public".to_string()),
        username: "rmod".to_string(),
        password: "E5BEWREN1N7w12G9U73JKPf8rQst4WQPMHKLqdNdG1gGabPQi9".to_string(),
        max_connections: 5,
        min_connections: 1,
        acquire_timeout: Some(30),
        idle_timeout: Some(10),
        lock_timeout: Some(30),
        ssl_mode: None,
        ssl_root_cert: None,
    };

    config::pg_lock(&config).await
}

#[tokio::test]
async fn test_dist_lock_pg_combined() {
    let _guard = get_test_guard().await;

    if TcpStream::connect("127.0.0.1:15432").is_err() {
        println!("Postgres container is not running on port 15432. Skipping test_dist_lock_pg_combined.");
        return;
    }

    if let Err(e) = initialize_pg().await {
        println!("Init info: {}", e);
    }

    let key = "test_pg_dist_lock_key";

    // 1. Test lock acquisition and extend
    let lock1 = dist(key, None).await.expect("Failed to acquire first lock");
    assert!(lock1.extend("30s").await.expect("PG lock extend should succeed while held"));

    // 2. Test lock collision (should fail or block and timeout)
    let start = Instant::now();
    let lock2_result = dist(key, Some(opt().wait(std::time::Duration::from_millis(500)))).await;
    assert!(lock2_result.is_err(), "Second lock should fail to acquire since it's held by lock1");
    // timeout might be slightly faster on local machine, use 400ms buffer
    assert!(start.elapsed().as_millis() >= 400, "Should have waited for timeout");

    // 3. Test unlocking
    lock1.unlock().await;

    // 4. Test re-acquisition after unlock
    let lock3 = dist(key, Some(opt().wait(std::time::Duration::from_millis(100)))).await.expect("Failed to acquire lock after unlock");
    lock3.unlock().await;

    // --- MANY KEYS TEST ---
    let keys = vec!["test_pg_dist_lock_multi_key_1", "test_pg_dist_lock_multi_key_2"];

    // 1. Test lock many acquisition
    let lock_many_1 = dist_many(keys.clone(), None).await.expect("Failed to acquire first multi-lock");

    // 2. Test lock collision on one of the keys
    let start2 = Instant::now();
    let lock_many_2_result = dist(keys[0], Some(opt().wait(std::time::Duration::from_millis(500)))).await;
    assert!(lock_many_2_result.is_err(), "Second lock should fail to acquire since it's held by lock_many_1");
    assert!(start2.elapsed().as_millis() >= 400, "Should have waited for timeout");

    // 3. Test unlocking
    lock_many_1.unlock().await;

    // 4. Test re-acquisition after unlock
    let lock_many_3 =
        dist_many(keys, Some(opt().wait(std::time::Duration::from_millis(100)))).await.expect("Failed to acquire multi-lock after unlock");
    lock_many_3.unlock().await;
}

#[test]
fn test_pg_lock_sha256_deterministic_and_schema_isolated() {
    use super::super::pg_lock::hash_lock_key;

    let a1 = hash_lock_key("public", "order:123");
    let a2 = hash_lock_key("public", "order:123");
    let b = hash_lock_key("tenant_b", "order:123");
    let c = hash_lock_key("public", "order:124");

    assert_eq!(a1, a2, "SHA-256 advisory lock keys must be deterministic");
    assert_eq!(a1, (670077240, -2072307595), "Services on different rmod versions share these locks, so the keys must not change");
    assert_ne!(a1, b, "Different PostgreSQL schemas must produce distinct advisory lock keys");
    assert_ne!(a1, c, "Different keys must produce distinct advisory lock keys");
}
