/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::config::RedisLockConfig;
use redis::IntoConnectionInfo;
use std::{
    sync::{LazyLock, OnceLock},
    time::Duration,
};
use tokio::sync::RwLock;

static REDIS_CLIENT: OnceLock<redis::Client> = OnceLock::new();
static REDIS_CONN: LazyLock<RwLock<Option<redis::aio::MultiplexedConnection>>> = LazyLock::new(|| RwLock::new(None));
static LOCK_TTL: OnceLock<i64> = OnceLock::new();

const UNLOCK_LUA: &str = r#"
if redis.call("get",KEYS[1]) == ARGV[1] then
    return redis.call("del",KEYS[1])
else
    return 0
end
"#;

const EXTEND_LUA: &str = r#"
if redis.call("get",KEYS[1]) == ARGV[1] then
    return redis.call("pexpire",KEYS[1],ARGV[2])
else
    return 0
end
"#;

async fn get_connection(client: &redis::Client) -> Result<redis::aio::MultiplexedConnection, redis::RedisError> {
    if let Some(conn) = REDIS_CONN.read().await.clone() {
        return Ok(conn);
    }
    let mut guard = REDIS_CONN.write().await;
    if let Some(conn) = guard.clone() {
        return Ok(conn);
    }
    let conn = client.get_multiplexed_async_connection().await?;
    *guard = Some(conn.clone());
    Ok(conn)
}

async fn invalidate_connection() {
    let mut guard = REDIS_CONN.write().await;
    *guard = None;
}

pub(crate) async fn initialize_dist_lock(config: &RedisLockConfig) -> Result<(), String> {
    if super::LOCK_TYPE.get().is_some() || REDIS_CLIENT.get().is_some() {
        return Err("Distribution lock already initialized".to_string());
    }

    let ttl = config.ttl.unwrap_or(30000);
    if ttl <= 0 {
        return Err("Redis lock TTL must be greater than 0".to_string());
    }
    if config.database < 0 {
        return Err("Redis database index cannot be negative".to_string());
    }

    let mut redis_settings = redis::RedisConnectionInfo::default().set_db(config.database);
    if let Some(user) = &config.username {
        redis_settings = redis_settings.set_username(user);
    }
    if let Some(pass) = &config.password {
        redis_settings = redis_settings.set_password(pass);
    }

    let addr = if config.use_tls.unwrap_or(false) {
        crate::util::tls::ensure_crypto_provider();
        redis::ConnectionAddr::TcpTls { host: config.host.clone(), port: config.port, insecure: false, tls_params: None }
    } else {
        redis::ConnectionAddr::Tcp(config.host.clone(), config.port)
    };

    let conn_info = addr.into_connection_info().map_err(|e| e.to_string())?.set_redis_settings(redis_settings);

    let client = redis::Client::open(conn_info).map_err(|e| e.to_string())?;
    if super::LOCK_TYPE.set(super::DistLockType::Redis).is_err() {
        return Err("Distribution lock already initialized".to_string());
    }
    if REDIS_CLIENT.set(client).is_err() {
        return Err("Redis Client already initialized".to_string());
    }
    LOCK_TTL.set(ttl).ok();
    Ok(())
}

fn log_redis_lock_err(
    action_name: &str,
    keys: &[&str],
    ttl: i64,
    opt_wait_ms: Option<i64>,
    start_lock_time: std::time::Instant,
    err_msg: &str,
) {
    if crate::clog::get_config().is_none() {
        return;
    }
    let duration_ms = i32::try_from(start_lock_time.elapsed().as_millis()).unwrap_or(i32::MAX);
    let bt = std::backtrace::Backtrace::force_capture();
    let bt_str = format!("{}", bt);
    let mut payload_map = serde_json::json!({
        "keys": keys,
        "action": "LOCK",
        "ttl": ttl,
        "wait_ms": opt_wait_ms,
        "error": err_msg,
    });
    let clean_st = crate::clog::clean_stacktrace(&bt_str);
    if !clean_st.trim().is_empty() {
        payload_map["stacktrace"] = serde_json::Value::String(clean_st);
    }
    crate::clog::log_dist_lock_redis_lock(action_name, duration_ms, 500, payload_map.to_string());
}

pub(super) async fn dist_lock(key: &str, opt_ttl: Option<i64>, opt_wait_ms: Option<i64>) -> Result<String, String> {
    let client = REDIS_CLIENT.get().ok_or_else(|| "Redis lock client not initialized".to_string())?;
    let ttl = opt_ttl.unwrap_or_else(|| *LOCK_TTL.get().unwrap_or(&30000));
    if ttl <= 0 {
        return Err("Redis lock TTL must be greater than 0".to_string());
    }
    let wait_ms = opt_wait_ms.unwrap_or(30000).max(0) as u64;

    let start_lock_time = std::time::Instant::now();
    let mut conn = match get_connection(client).await {
        Ok(c) => c,
        Err(e) => {
            let err_msg = e.to_string();
            log_redis_lock_err(key, &[key], ttl, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }
    };

    let val = crate::uid::new();

    let start = std::time::Instant::now();
    let mut current_backoff_ms = 10u64;
    let max_backoff_ms = 500u64;

    loop {
        let result: redis::RedisResult<bool> =
            redis::cmd("SET").arg(key).arg(&val).arg("NX").arg("PX").arg(ttl).query_async(&mut conn).await;

        match result {
            Ok(true) => {
                if crate::clog::get_config().is_some() {
                    let duration_ms = i32::try_from(start_lock_time.elapsed().as_millis()).unwrap_or(i32::MAX);
                    let payload_json = serde_json::json!({
                        "key": key,
                        "action": "LOCK",
                        "ttl": ttl,
                        "wait_ms": opt_wait_ms,
                    })
                    .to_string();
                    crate::clog::log_dist_lock_redis_lock(key, duration_ms, 200, payload_json);
                }
                return Ok(val);
            }
            Ok(false) => {}
            Err(e) => {
                invalidate_connection().await;
                let err_msg = e.to_string();
                log_redis_lock_err(key, &[key], ttl, opt_wait_ms, start_lock_time, &err_msg);
                return Err(err_msg);
            }
        }

        if start.elapsed().as_millis() >= wait_ms as u128 {
            let err_msg = format!("Failed to acquire redis lock for key '{}' within {} ms", key, wait_ms);
            log_redis_lock_err(key, &[key], ttl, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }

        let sleep_ms = rand::random_range((current_backoff_ms / 2)..=current_backoff_ms);
        tokio::time::sleep(Duration::from_millis(sleep_ms)).await;

        current_backoff_ms = (current_backoff_ms * 2).min(max_backoff_ms);
    }
}

pub(super) async fn dist_lock_many(keys: Vec<&str>, opt_ttl: Option<i64>, opt_wait_ms: Option<i64>) -> Result<String, String> {
    if keys.is_empty() {
        return Err("Redis lock keys cannot be empty".to_string());
    }

    let client = REDIS_CLIENT.get().ok_or_else(|| "Redis lock client not initialized".to_string())?;
    let ttl = opt_ttl.unwrap_or_else(|| *LOCK_TTL.get().unwrap_or(&30000));
    if ttl <= 0 {
        return Err("Redis lock TTL must be greater than 0".to_string());
    }
    let wait_ms = opt_wait_ms.unwrap_or(30000).max(0) as u64;

    let mut sorted_keys = keys.clone();
    sorted_keys.sort_unstable();
    sorted_keys.dedup();

    let action_name = keys.join(",");
    let start_lock_time = std::time::Instant::now();

    let mut conn = match get_connection(client).await {
        Ok(c) => c,
        Err(e) => {
            let err_msg = e.to_string();
            log_redis_lock_err(&action_name, &keys, ttl, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }
    };

    let start = std::time::Instant::now();
    let mut current_backoff_ms = 10u64;
    let max_backoff_ms = 500u64;
    let script = redis::Script::new(UNLOCK_LUA);

    loop {
        let val = crate::uid::new();
        let attempt_start = std::time::Instant::now();
        let mut acquired_keys = Vec::with_capacity(sorted_keys.len());
        let mut all_success = true;
        let mut backend_err: Option<String> = None;

        for k in &sorted_keys {
            let result: redis::RedisResult<bool> =
                redis::cmd("SET").arg(*k).arg(&val).arg("NX").arg("PX").arg(ttl).query_async(&mut conn).await;

            match result {
                Ok(true) => acquired_keys.push(*k),
                Ok(false) => {
                    all_success = false;
                    break;
                }
                Err(e) => {
                    all_success = false;
                    backend_err = Some(e.to_string());
                    break;
                }
            }
        }

        // Guard against TTL skew if acquiring all keys took nearly as long as the TTL itself
        if all_success && attempt_start.elapsed().as_millis() < ttl as u128 {
            if crate::clog::get_config().is_some() {
                let duration_ms = i32::try_from(start_lock_time.elapsed().as_millis()).unwrap_or(i32::MAX);
                let payload_json = serde_json::json!({
                    "keys": keys,
                    "action": "LOCK",
                    "ttl": ttl,
                    "wait_ms": opt_wait_ms,
                })
                .to_string();
                crate::clog::log_dist_lock_redis_lock(&action_name, duration_ms, 200, payload_json);
            }
            return Ok(val);
        }

        for k in acquired_keys {
            let _: redis::RedisResult<i32> = script.key(k).arg(&val).invoke_async(&mut conn).await;
        }

        if let Some(err_msg) = backend_err {
            invalidate_connection().await;
            log_redis_lock_err(&action_name, &keys, ttl, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }

        if start.elapsed().as_millis() >= wait_ms as u128 {
            let err_msg = format!("Failed to acquire redis multi-lock for keys '{:?}' within {} ms", keys, wait_ms);
            log_redis_lock_err(&action_name, &keys, ttl, opt_wait_ms, start_lock_time, &err_msg);
            return Err(err_msg);
        }

        let sleep_ms = rand::random_range((current_backoff_ms / 2)..=current_backoff_ms);
        tokio::time::sleep(Duration::from_millis(sleep_ms)).await;

        current_backoff_ms = (current_backoff_ms * 2).min(max_backoff_ms);
    }
}

pub(super) async fn dist_extend(keys: &[String], val: &str, ttl_ms: i64) -> Result<bool, String> {
    if ttl_ms <= 0 {
        return Err("Redis lock TTL must be greater than 0".to_string());
    }
    if keys.is_empty() {
        return Ok(false);
    }
    let client = REDIS_CLIENT.get().ok_or_else(|| "Redis lock client not initialized".to_string())?;
    let mut conn = match get_connection(client).await {
        Ok(c) => c,
        Err(e) => {
            invalidate_connection().await;
            return Err(e.to_string());
        }
    };

    let script = redis::Script::new(EXTEND_LUA);
    let mut all_extended = true;
    for k in keys {
        let res: redis::RedisResult<i32> = script.key(k).arg(val).arg(ttl_ms).invoke_async(&mut conn).await;
        match res {
            Ok(1) => {}
            Ok(_) => {
                all_extended = false;
                tracing::warn!("Redis lock key '{}' could not be extended (expired or owned by another holder)", k);
            }
            Err(e) => {
                invalidate_connection().await;
                return Err(e.to_string());
            }
        }
    }

    Ok(all_extended)
}

pub(super) async fn dist_unlock(keys: &[String], val: &str) {
    let start_time = std::time::Instant::now();
    let Some(client) = REDIS_CLIENT.get() else {
        return;
    };
    let action_name = keys.join(",");
    let script = redis::Script::new(UNLOCK_LUA);

    match get_connection(client).await {
        Ok(mut conn) => {
            let mut all_ok = true;
            let mut any_expired = false;
            for k in keys {
                let res: redis::RedisResult<i32> = script.key(k).arg(val).invoke_async(&mut conn).await;
                match res {
                    Ok(1) => {}
                    Ok(_) => {
                        any_expired = true;
                        tracing::warn!("Redis lock key '{}' was already expired or owned by another holder during unlock", k);
                    }
                    Err(e) => {
                        all_ok = false;
                        tracing::error!("Failed to unlock redis lock for key '{}': {}", k, e);
                    }
                }
            }
            if !all_ok {
                invalidate_connection().await;
            }

            if crate::clog::get_config().is_none() {
                return;
            }

            let duration_ms = i32::try_from(start_time.elapsed().as_millis()).unwrap_or(i32::MAX);
            if all_ok {
                let payload_json = serde_json::json!({
                    "keys": keys,
                    "action": "UNLOCK",
                    "expired_or_missing": any_expired,
                })
                .to_string();
                crate::clog::log_dist_lock_redis_unlock(&action_name, duration_ms, 200, payload_json);
            } else {
                let bt = std::backtrace::Backtrace::force_capture();
                let bt_str = format!("{}", bt);
                let mut payload_map = serde_json::json!({
                    "keys": keys,
                    "action": "UNLOCK",
                    "error": "Failed to unlock one or more redis keys",
                });
                let clean_st = crate::clog::clean_stacktrace(&bt_str);
                if !clean_st.trim().is_empty() {
                    payload_map["stacktrace"] = serde_json::Value::String(clean_st);
                }
                crate::clog::log_dist_lock_redis_unlock(&action_name, duration_ms, 500, payload_map.to_string());
            }
        }
        Err(e) => {
            invalidate_connection().await;
            if crate::clog::get_config().is_none() {
                tracing::error!("Failed to connect to redis to unlock '{}': {}", action_name, e);
                return;
            }
            let duration_ms = i32::try_from(start_time.elapsed().as_millis()).unwrap_or(i32::MAX);
            let bt = std::backtrace::Backtrace::force_capture();
            let bt_str = format!("{}", bt);
            let mut payload_map = serde_json::json!({
                "keys": keys,
                "action": "UNLOCK",
                "error": e.to_string(),
            });
            let clean_st = crate::clog::clean_stacktrace(&bt_str);
            if !clean_st.trim().is_empty() {
                payload_map["stacktrace"] = serde_json::Value::String(clean_st);
            }
            crate::clog::log_dist_lock_redis_unlock(&action_name, duration_ms, 500, payload_map.to_string());
        }
    }
}
