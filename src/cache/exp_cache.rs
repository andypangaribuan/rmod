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
use moka::{Expiry, future::Cache};
use std::{
    any::Any,
    collections::HashMap,
    future::Future,
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, Instant},
};

static EXP_GROUPS: OnceLock<RwLock<HashMap<String, Box<dyn Any + Send + Sync>>>> = OnceLock::new();

fn get_exp_groups() -> &'static RwLock<HashMap<String, Box<dyn Any + Send + Sync>>> {
    EXP_GROUPS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_exp_cache<T: Clone + Send + Sync + 'static>(group_name: &str) -> Option<Cache<String, (T, Duration)>> {
    let groups = get_exp_groups().read().unwrap_or_else(|poisoned| poisoned.into_inner());
    match groups.get(group_name) {
        Some(c) => match c.downcast_ref::<Cache<String, (T, Duration)>>() {
            Some(typed) => Some(typed.clone()),
            None => {
                tracing::warn!("EXP cache group '{}' exists but value type does not match '{}'", group_name, std::any::type_name::<T>());
                None
            }
        },
        None => {
            tracing::warn!("EXP cache group '{}' is not registered", group_name);
            None
        }
    }
}

pub struct CustomExpiry;

impl<K, T> Expiry<K, (T, Duration)> for CustomExpiry {
    fn expire_after_create(&self, _key: &K, value: &(T, Duration), _current_time: Instant) -> Option<Duration> {
        Some(value.1)
    }

    fn expire_after_read(
        &self,
        _key: &K,
        _value: &(T, Duration),
        _current_time: Instant,
        duration_until_expiry: Option<Duration>,
        _last_modified_at: Instant,
    ) -> Option<Duration> {
        duration_until_expiry
    }

    fn expire_after_update(
        &self,
        _key: &K,
        value: &(T, Duration),
        _current_time: Instant,
        _duration_until_expiry: Option<Duration>,
    ) -> Option<Duration> {
        Some(value.1)
    }
}

pub fn add_group_exp<T: Clone + Send + Sync + 'static>(group_name: &str, maximum_capacity: i64) {
    let mut builder = Cache::builder().expire_after(CustomExpiry);

    if maximum_capacity > 0 {
        builder = builder.max_capacity(maximum_capacity as u64);
    }

    let cache: Cache<String, (T, Duration)> = builder.build();
    let mut groups = get_exp_groups().write().unwrap_or_else(|poisoned| poisoned.into_inner());
    groups.insert(group_name.to_string(), Box::new(cache));
}

pub async fn put_exp<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str, value: T, ttl: &str) {
    let duration = time::to_duration(ttl);
    if let Some(c) = get_exp_cache::<T>(group_name) {
        c.insert(key.to_string(), (value, duration)).await;
    }
}

pub async fn get_exp<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str) -> Option<T> {
    if let Some(c) = get_exp_cache::<T>(group_name) { c.get(key).await.map(|v| v.0) } else { None }
}

pub async fn invalidate_exp<T: Clone + Send + Sync + 'static>(group_name: &str, key: &str) {
    if let Some(c) = get_exp_cache::<T>(group_name) {
        c.invalidate(key).await;
    }
}

pub fn invalidate_all_exp<T: Clone + Send + Sync + 'static>(group_name: &str) {
    if let Some(c) = get_exp_cache::<T>(group_name) {
        c.invalidate_all();
    }
}

pub fn remove_group_exp(group_name: &str) -> bool {
    let mut groups = get_exp_groups().write().unwrap_or_else(|poisoned| poisoned.into_inner());
    groups.remove(group_name).is_some()
}

pub async fn get_or_try_insert_exp<T, E, F>(group_name: &str, key: &str, ttl: &str, init: F) -> Result<T, Arc<E>>
where
    T: Clone + Send + Sync + 'static,
    E: Send + Sync + 'static,
    F: Future<Output = Result<T, E>>,
{
    let duration = time::to_duration(ttl);
    if let Some(c) = get_exp_cache::<T>(group_name) {
        c.try_get_with(key.to_string(), async move { init.await.map(|v| (v, duration)) }).await.map(|(v, _)| v)
    } else {
        init.await.map_err(Arc::new)
    }
}
