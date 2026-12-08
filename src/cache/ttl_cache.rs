/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::time;
use moka::future::Cache;
use std::{
    any::Any,
    collections::HashMap,
    future::Future,
    sync::{Arc, OnceLock, RwLock},
};

static TTL_GROUPS: OnceLock<RwLock<HashMap<String, Box<dyn Any + Send + Sync>>>> = OnceLock::new();

fn get_ttl_groups() -> &'static RwLock<HashMap<String, Box<dyn Any + Send + Sync>>> {
    TTL_GROUPS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_ttl_cache<T: Clone + Send + Sync + 'static>(group_name: &str) -> Option<Cache<String, T>> {
    let groups = get_ttl_groups().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    match groups.get(group_name) {
        Some(c) => match c.downcast_ref::<Cache<String, T>>() {
            Some(typed) => Some(typed.clone()),
            None => {
                tracing::warn!("TTL cache group '{}' exists but value type does not match '{}'", group_name, std::any::type_name::<T>());
                None
            }
        },
        None => {
            tracing::warn!("TTL cache group '{}' is not registered", group_name);
            None
        }
    }
}

pub fn add_group_ttl<T: Clone + Send + Sync + 'static>(group_name: &str, ttl: &str, maximum_capacity: i64) {
    let mut builder = Cache::builder().time_to_live(time::to_duration(ttl));

    if maximum_capacity > 0 {
        builder = builder.max_capacity(maximum_capacity as u64);
    }

    let cache: Cache<String, T> = builder.build();
    let mut groups = get_ttl_groups().write().unwrap_or_else(|poisoned| poisoned.into_inner());
    groups.insert(group_name.to_string(), Box::new(cache));
}

pub async fn put_ttl<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str, value: T) {
    if let Some(c) = get_ttl_cache::<T>(group_name) {
        c.insert(key.to_string(), value).await;
    }
}

pub async fn get_ttl<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str) -> Option<T> {
    if let Some(c) = get_ttl_cache::<T>(group_name) { c.get(key).await } else { None }
}

pub async fn invalidate_ttl<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str) {
    if let Some(c) = get_ttl_cache::<T>(group_name) {
        c.invalidate(key).await;
    }
}

pub fn invalidate_all_ttl<T: Clone + Send + Sync + 'static>(group_name: &str) {
    if let Some(c) = get_ttl_cache::<T>(group_name) {
        c.invalidate_all();
    }
}

pub fn remove_group_ttl(group_name: &str) -> bool {
    let mut groups = get_ttl_groups().write().unwrap_or_else(|poisoned| poisoned.into_inner());
    groups.remove(group_name).is_some()
}

pub async fn get_or_try_insert_ttl<T, E, F>(group_name: &str, key: &str, init: F) -> Result<T, Arc<E>>
where
    T: Clone + Send + Sync + 'static,
    E: Send + Sync + 'static,
    F: Future<Output = Result<T, E>>,
{
    if let Some(c) = get_ttl_cache::<T>(group_name) { c.try_get_with(key.to_string(), init).await } else { init.await.map_err(Arc::new) }
}
