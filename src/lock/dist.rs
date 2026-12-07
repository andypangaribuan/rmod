/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

#[cfg(test)]
#[path = "test/dist.rs"]
mod tests;

use super::{DistLock, LockOptions};
use std::sync::OnceLock;

pub(super) enum DistLockType {
    Pg,
    Redis,
}

pub(super) static LOCK_TYPE: OnceLock<DistLockType> = OnceLock::new();

pub fn opt() -> LockOptions {
    LockOptions { ttl_ms: None, wait_ms: None }
}

impl LockOptions {
    pub fn ttl<T: crate::time::ToDuration>(mut self, duration: T) -> Self {
        self.ttl_ms = Some(i64::try_from(duration.to_duration().as_millis()).unwrap_or(i64::MAX));
        self
    }

    pub fn wait<T: crate::time::ToDuration>(mut self, duration: T) -> Self {
        self.wait_ms = Some(i64::try_from(duration.to_duration().as_millis()).unwrap_or(i64::MAX));
        self
    }
}

pub async fn dist(key: &str, opt: Option<LockOptions>) -> Result<DistLock, String> {
    let t = LOCK_TYPE.get().ok_or("Distribution lock not initialized")?;
    let (ttl_ms, wait_ms) = match opt {
        Some(o) => (o.ttl_ms, o.wait_ms),
        None => (None, None),
    };
    let log_ctx = crate::clog::get_current_ctx();
    let runtime_handle = tokio::runtime::Handle::try_current().ok();

    match t {
        DistLockType::Pg => {
            let (tx, lock_keys) = super::pg_lock::dist_lock(key, wait_ms).await?;
            Ok(DistLock {
                keys: vec![key.to_string()],
                pg_tx: Some(tx),
                pg_lock_keys: lock_keys,
                redis_val: None,
                log_ctx,
                runtime_handle,
            })
        }
        DistLockType::Redis => {
            let val = super::redis_lock::dist_lock(key, ttl_ms, wait_ms).await?;
            Ok(DistLock {
                keys: vec![key.to_string()],
                pg_tx: None,
                pg_lock_keys: vec![],
                redis_val: Some(val),
                log_ctx,
                runtime_handle,
            })
        }
    }
}

pub async fn dist_many(keys: Vec<&str>, opt: Option<LockOptions>) -> Result<DistLock, String> {
    if keys.is_empty() {
        return Err("Distribution lock keys cannot be empty".to_string());
    }
    let t = LOCK_TYPE.get().ok_or("Distribution lock not initialized")?;
    let (ttl_ms, wait_ms) = match opt {
        Some(o) => (o.ttl_ms, o.wait_ms),
        None => (None, None),
    };
    let log_ctx = crate::clog::get_current_ctx();
    let runtime_handle = tokio::runtime::Handle::try_current().ok();
    let owned_keys: Vec<String> = keys.iter().map(|k| (*k).to_string()).collect();

    match t {
        DistLockType::Pg => {
            let (tx, lock_keys) = super::pg_lock::dist_lock_many(keys, wait_ms).await?;
            Ok(DistLock { keys: owned_keys, pg_tx: Some(tx), pg_lock_keys: lock_keys, redis_val: None, log_ctx, runtime_handle })
        }
        DistLockType::Redis => {
            let val = super::redis_lock::dist_lock_many(keys, ttl_ms, wait_ms).await?;
            Ok(DistLock { keys: owned_keys, pg_tx: None, pg_lock_keys: vec![], redis_val: Some(val), log_ctx, runtime_handle })
        }
    }
}
