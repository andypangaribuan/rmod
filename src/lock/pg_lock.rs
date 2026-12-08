/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use sha2::{Digest, Sha256};
use sqlx::Postgres;
use std::sync::OnceLock;

static POOL: OnceLock<sqlx::PgPool> = OnceLock::new();
static LOCK_TIMEOUT: OnceLock<i16> = OnceLock::new();
static LOCK_SCHEMA: OnceLock<String> = OnceLock::new();

pub(super) fn hash_lock_key(schema: &str, key: &str) -> (i32, i32) {
    let mut hasher = Sha256::new();
    hasher.update(schema.as_bytes());
    hasher.update(b":");
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    let k1 = i32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    let k2 = i32::from_be_bytes([digest[4], digest[5], digest[6], digest[7]]);
    (k1, k2)
}

pub(crate) async fn initialize_dist_lock(config: &crate::config::DbConfig) -> Result<(), String> {
    if super::LOCK_TYPE.get().is_some() || POOL.get().is_some() {
        return Err("Distribution lock already initialized".to_string());
    }

    let connect_options = crate::config::app_config::build_pg_connect_options(config).map_err(|e| e.to_string())?;
    let schema = config.schema.as_deref().unwrap_or("public").to_string();

    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(config.max_connections)
        .min_connections(config.min_connections)
        .acquire_timeout(std::time::Duration::from_secs(config.acquire_timeout.unwrap_or(30).max(0) as u64))
        .idle_timeout(std::time::Duration::from_secs(config.idle_timeout.unwrap_or(10).max(0) as u64))
        .connect_with(connect_options)
        .await
        .map_err(|e| e.to_string())?;

    if super::LOCK_TYPE.set(super::DistLockType::Pg).is_err() {
        pool.close().await;
        return Err("Distribution lock already initialized".to_string());
    }
    if POOL.set(pool).is_err() {
        return Err("Pg Lock Pool already initialized".to_string());
    }
    LOCK_TIMEOUT.set(config.lock_timeout.unwrap_or(30).max(0)).ok();
    LOCK_SCHEMA.set(schema).ok();
    Ok(())
}

pub(super) async fn dist_lock(
    key: &str,
    opt_wait_ms: Option<i64>,
) -> Result<(sqlx::Transaction<'static, Postgres>, Vec<(i32, i32)>), String> {
    dist_lock_many(vec![key], opt_wait_ms).await
}

fn log_pg_lock_err(action_name: &str, keys: &[&str], opt_wait_ms: Option<i64>, start_lock_time: std::time::Instant, err_msg: &str) {
    if crate::clog::get_config().is_none() {
        return;
    }
    let duration_ms = i32::try_from(start_lock_time.elapsed().as_millis()).unwrap_or(i32::MAX);
    let bt = std::backtrace::Backtrace::force_capture();
    let bt_str = format!("{}", bt);
    let mut payload_map = serde_json::json!({
        "keys": keys,
        "action": "LOCK",
        "wait_ms": opt_wait_ms,
        "error": err_msg,
    });
    let clean_st = crate::clog::clean_stacktrace(&bt_str);
    if !clean_st.trim().is_empty() {
        payload_map["stacktrace"] = serde_json::Value::String(clean_st);
    }
    crate::clog::log_dist_lock_pg_lock(action_name, duration_ms, 500, payload_map.to_string());
}

pub(super) async fn dist_lock_many(
    keys: Vec<&str>,
    opt_wait_ms: Option<i64>,
) -> Result<(sqlx::Transaction<'static, Postgres>, Vec<(i32, i32)>), String> {
    if keys.is_empty() {
        return Err("Pg lock keys cannot be empty".to_string());
    }

    let pool = POOL.get().ok_or_else(|| "Pg lock pool not initialized".to_string())?;
    let default_timeout_ms = (*LOCK_TIMEOUT.get().unwrap_or(&30)).max(0) as i64 * 1000;
    let timeout_ms = opt_wait_ms.unwrap_or(default_timeout_ms).max(0) as u64;

    let schema = LOCK_SCHEMA.get().map(String::as_str).unwrap_or("public");
    let mut lock_keys = Vec::with_capacity(keys.len());
    for key in &keys {
        lock_keys.push(hash_lock_key(schema, key));
    }

    lock_keys.sort_unstable();
    lock_keys.dedup();

    let action_name = keys.join(",");
    let start_lock_time = std::time::Instant::now();
    let deadline = start_lock_time + std::time::Duration::from_millis(timeout_ms);

    let mut current_backoff_ms = 50u64;
    let max_backoff_ms = 500u64;

    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        // Begin a real sqlx::Transaction per attempt so BEGIN failure can never run in autocommit mode,
        // connections are released during backoff sleep, and Drop automatically rolls back on cancellation.
        let begin_res = if timeout_ms == 0 {
            pool.begin().await.map_err(|e| e.to_string())
        } else {
            match tokio::time::timeout(remaining.max(std::time::Duration::from_millis(1)), pool.begin()).await {
                Ok(res) => res.map_err(|e| e.to_string()),
                Err(_) => {
                    let err_msg = format!("Failed to acquire pg multi-lock for keys '{:?}' within {} ms", keys, timeout_ms);
                    log_pg_lock_err(&action_name, &keys, opt_wait_ms, start_lock_time, &err_msg);
                    return Err(err_msg);
                }
            }
        };

        let mut tx = match begin_res {
            Ok(tx) => tx,
            Err(err_msg) => {
                log_pg_lock_err(&action_name, &keys, opt_wait_ms, start_lock_time, &err_msg);
                return Err(err_msg);
            }
        };

        let mut all_success = true;
        for &(k1, k2) in &lock_keys {
            // Using xact_lock inside an explicit sqlx::Transaction guarantees automatic release on ROLLBACK/Drop
            let result: Result<bool, sqlx::Error> =
                sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1, $2)").bind(k1).bind(k2).fetch_one(&mut *tx).await;

            match result {
                Ok(true) => {}
                Ok(false) => {
                    all_success = false;
                    break;
                }
                Err(e) => {
                    let _ = tx.rollback().await;
                    let err_msg = e.to_string();
                    log_pg_lock_err(&action_name, &keys, opt_wait_ms, start_lock_time, &err_msg);
                    return Err(err_msg);
                }
            }
        }

        if all_success {
            // Success! The active transaction holds all requested locks safely.
            if crate::clog::get_config().is_some() {
                let duration_ms = i32::try_from(start_lock_time.elapsed().as_millis()).unwrap_or(i32::MAX);
                let payload_json = serde_json::json!({
                    "keys": keys,
                    "action": "LOCK",
                    "wait_ms": opt_wait_ms,
                })
                .to_string();
                crate::clog::log_dist_lock_pg_lock(&action_name, duration_ms, 200, payload_json);
            }
            return Ok((tx, lock_keys));
        }

        // Release partial locks and return the connection to the pool before sleeping.
        let _ = tx.rollback().await;

        if std::time::Instant::now() >= deadline {
            let err_msg = format!("Failed to acquire pg multi-lock for keys '{:?}' within {} ms", keys, timeout_ms);
            log_pg_lock_err(&action_name, &keys, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }

        let sleep_ms = rand::random_range((current_backoff_ms / 2)..=current_backoff_ms);
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        tokio::time::sleep(std::time::Duration::from_millis(sleep_ms).min(remaining)).await;

        current_backoff_ms = (current_backoff_ms * 2).min(max_backoff_ms);
    }
}

pub(super) async fn dist_unlock(tx: sqlx::Transaction<'static, Postgres>, keys: &[String], _lock_keys: Vec<(i32, i32)>) {
    let start_time = std::time::Instant::now();
    let action_name = keys.join(",");
    // Rolling back the sqlx::Transaction releases all xact_locks and unpins PgBouncer cleanly.
    let res = tx.rollback().await;
    let duration_ms = i32::try_from(start_time.elapsed().as_millis()).unwrap_or(i32::MAX);

    if crate::clog::get_config().is_none() {
        if let Err(e) = res {
            tracing::error!("Failed to unlock pg lock for key '{}': {}", action_name, e);
        }
        return;
    }

    match res {
        Ok(_) => {
            let payload_json = serde_json::json!({
                "keys": keys,
                "action": "UNLOCK",
            })
            .to_string();
            crate::clog::log_dist_lock_pg_unlock(&action_name, duration_ms, 200, payload_json);
        }
        Err(e) => {
            let err_msg = e.to_string();
            tracing::error!("Failed to unlock pg lock for key '{}': {}", action_name, err_msg);
            let bt = std::backtrace::Backtrace::force_capture();
            let bt_str = format!("{}", bt);
            let mut payload_map = serde_json::json!({
                "keys": keys,
                "action": "UNLOCK",
                "error": err_msg,
            });
            let clean_st = crate::clog::clean_stacktrace(&bt_str);
            if !clean_st.trim().is_empty() {
                payload_map["stacktrace"] = serde_json::Value::String(clean_st);
            }
            crate::clog::log_dist_lock_pg_unlock(&action_name, duration_ms, 500, payload_map.to_string());
        }
    }
}
