/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use sqlx::{Pool, Postgres};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};

static DB_WITH_DELETED_AT: AtomicBool = AtomicBool::new(false);
static DB_STORE: OnceLock<RwLock<DbContainer>> = OnceLock::new();

struct DbPools {
    write: Pool<Postgres>,
    read: Option<Pool<Postgres>>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DbConnInfo {
    pub key: Option<String>,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub schema: Option<String>,
    pub username: String,
}

struct DbContainer {
    keys: Vec<String>,
    map: HashMap<String, &'static DbPools>,
    updated_at: HashMap<String, i64>,
    state: HashMap<String, String>,
    conn_str: HashMap<String, String>,
    conn_info: HashMap<String, DbConnInfo>,
}

pub fn update_db_with_deleted_at(val: bool) {
    DB_WITH_DELETED_AT.store(val, Ordering::Relaxed);
}

pub(crate) fn get_db_with_deleted_at() -> bool {
    DB_WITH_DELETED_AT.load(Ordering::Relaxed)
}

fn get_db_store() -> &'static RwLock<DbContainer> {
    DB_STORE.get_or_init(|| {
        RwLock::new(DbContainer {
            keys: Vec::new(),
            map: HashMap::new(),
            updated_at: HashMap::new(),
            state: HashMap::new(),
            conn_str: HashMap::new(),
            conn_info: HashMap::new(),
        })
    })
}

/// Sets the database pools for a specific key.
pub(crate) fn set_db(
    key: &str,
    write_pool: Pool<Postgres>,
    read_pool: Option<Pool<Postgres>>,
    updated_at: i64,
    state: &str,
    conn_str: &str,
    write_config: &crate::config::DbConfig,
) {
    let pools = Box::leak(Box::new(DbPools { write: write_pool, read: read_pool }));
    let conn_info = DbConnInfo {
        key: Some(key.to_string()),
        host: write_config.host.clone(),
        port: write_config.port,
        database: write_config.database.clone(),
        schema: write_config.schema.clone(),
        username: write_config.username.clone(),
    };

    let old_pools = {
        let mut store = get_db_store().write().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !store.keys.contains(&key.to_string()) {
            store.keys.push(key.to_string());
        }
        let old = store.map.insert(key.to_string(), pools);
        store.updated_at.insert(key.to_string(), updated_at);
        store.state.insert(key.to_string(), state.to_string());
        store.conn_str.insert(key.to_string(), conn_str.to_string());
        store.conn_info.insert(key.to_string(), conn_info);
        old
    };

    if let Some(old) = old_pools
        && let Ok(handle) = tokio::runtime::Handle::try_current()
    {
        let old_write = old.write.clone();
        let old_read = old.read.clone();
        handle.spawn(async move {
            old_write.close().await;
            if let Some(r) = old_read {
                r.close().await;
            }
        });
    }
}

pub fn get_db_conn_info(key: Option<&str>) -> Option<DbConnInfo> {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let target_key = match key {
        Some(k) => k,
        None => store.keys.first().map(|s| s.as_str())?,
    };
    let mut info = store.conn_info.get(target_key)?.clone();
    info.key = key.map(|k| k.to_string()).or_else(|| store.keys.first().cloned());
    Some(info)
}

pub(crate) fn try_get_pools_pair(key: Option<&str>) -> Result<(&'static Pool<Postgres>, Option<&'static Pool<Postgres>>), sqlx::Error> {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let pools = match key {
        Some(k) => store
            .map
            .get(k)
            .copied()
            .ok_or_else(|| sqlx::Error::Configuration(format!("DB pool with key '{}' is not initialized", k).into()))?,
        None => {
            let first_key = store.keys.first().ok_or_else(|| sqlx::Error::Configuration("No DB pools initialized".into()))?;
            store
                .map
                .get(first_key)
                .copied()
                .ok_or_else(|| sqlx::Error::Configuration(format!("DB pool with key '{}' is not initialized", first_key).into()))?
        }
    };
    Ok((&pools.write, pools.read.as_ref()))
}

fn get_pools(key: &str) -> &'static DbPools {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.map.get(key).copied().unwrap_or_else(|| panic!("DB Pool with key '{}' is not initialized", key))
}

/// Gets the write database pool for the first initialized key without panicking.
pub fn try_db() -> Result<&'static Pool<Postgres>, sqlx::Error> {
    Ok(try_get_pools_pair(None)?.0)
}

/// Gets the read database pool (or write fallback) for the first initialized key without panicking.
pub fn try_db_read() -> Result<&'static Pool<Postgres>, sqlx::Error> {
    let (write, read) = try_get_pools_pair(None)?;
    Ok(read.unwrap_or(write))
}

/// Gets the write database pool for a specific key without falling back to another database.
pub fn try_db_on(key: &str) -> Result<&'static Pool<Postgres>, sqlx::Error> {
    Ok(try_get_pools_pair(Some(key))?.0)
}

/// Gets the read database pool (or same-key write fallback) for a specific key without falling back to another database.
pub fn try_db_read_on(key: &str) -> Result<&'static Pool<Postgres>, sqlx::Error> {
    let (write, read) = try_get_pools_pair(Some(key))?;
    Ok(read.unwrap_or(write))
}

pub fn is_db_exists(key: &str) -> bool {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.map.contains_key(key)
}

pub fn get_db_updated_at(key: &str) -> i64 {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    *store.updated_at.get(key).unwrap_or(&0)
}

pub fn get_db_state(key: &str) -> String {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.state.get(key).unwrap_or(&"".to_string()).clone()
}

pub fn get_db_conn_str(key: &str) -> String {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.conn_str.get(key).unwrap_or(&"".to_string()).clone()
}

pub fn update_db_payload(key: &str, updated_at: i64, state: &str, conn_str: &str) {
    let mut store = get_db_store().write().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.updated_at.insert(key.to_string(), updated_at);
    store.state.insert(key.to_string(), state.to_string());
    store.conn_str.insert(key.to_string(), conn_str.to_string());
}

fn get_first_pools() -> &'static DbPools {
    let store = get_db_store().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = store.keys.first().expect("No DB Pools initialized");
    store.map.get(key).copied().unwrap()
}

/// Gets the write database pool for the first initialized key.
pub fn db() -> &'static Pool<Postgres> {
    &get_first_pools().write
}

/// Gets the read database pool for the first initialized key.
pub fn db_read() -> &'static Pool<Postgres> {
    let pools = get_first_pools();
    pools.read.as_ref().unwrap_or(&pools.write)
}

/// Gets the write database pool for a specific key.
pub fn db_on(key: &str) -> &'static Pool<Postgres> {
    &get_pools(key).write
}

/// Gets the read database pool for a specific key. Falls back to write pool if read pool is not initialized.
pub fn db_read_on(key: &str) -> &'static Pool<Postgres> {
    let pools = get_pools(key);
    pools.read.as_ref().unwrap_or(&pools.write)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_try_db_on_missing_key_returns_err() {
        let missing = "__nonexistent_tenant_key_for_test__";
        assert!(try_db_on(missing).is_err());
        assert!(try_db_read_on(missing).is_err());
        assert!(try_get_pools_pair(Some(missing)).is_err());
    }
}
