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
#[path = "test/tx.rs"]
mod tests;

use crate::store;
use sqlx::{Postgres, Transaction};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use tokio::sync::Mutex;

const TX_ACTIVE: u8 = 0;
const TX_COMMITTED: u8 = 1;
const TX_ROLLED_BACK: u8 = 2;
const TX_FAILED: u8 = 3;

pub struct Tx {
    pub(crate) id: String,
    pub(crate) key: Option<String>,
    pub(crate) inner: Arc<Mutex<Option<Transaction<'static, Postgres>>>>,
    pub(crate) state: Arc<AtomicU8>,
}

impl Tx {
    pub(crate) fn new(tx: Transaction<'static, Postgres>, key: Option<String>) -> Self {
        Self { id: crate::uid::new(), key, inner: Arc::new(Mutex::new(Some(tx))), state: Arc::new(AtomicU8::new(TX_ACTIVE)) }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub async fn commit(&self) -> Result<(), sqlx::Error> {
        let tx = {
            let mut lock = self.inner.lock().await;
            match self.state.load(Ordering::SeqCst) {
                TX_COMMITTED => return Ok(()),
                TX_ROLLED_BACK => return Err(sqlx::Error::Protocol("Transaction already rolled back".into())),
                TX_FAILED => return Err(sqlx::Error::Protocol("Transaction commit previously failed".into())),
                _ => match lock.take() {
                    Some(tx) => tx,
                    None => return Err(sqlx::Error::Protocol("Transaction already consumed".into())),
                },
            }
        };

        let start = std::time::Instant::now();
        let res = tx.commit().await;
        let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

        match res {
            Ok(_) => {
                self.state.store(TX_COMMITTED, Ordering::SeqCst);
                if crate::clog::get_config().is_some() {
                    crate::clog::log_tx_commit(&self.id, self.key.as_deref(), duration_ms, 200, None, None);
                }
                Ok(())
            }
            Err(e) => {
                self.state.store(TX_FAILED, Ordering::SeqCst);
                if crate::clog::get_config().is_some() {
                    let bt = std::backtrace::Backtrace::force_capture();
                    let bt_str = format!("{}", bt);
                    let stacktrace = if !bt_str.trim().is_empty() { Some(bt_str.as_str()) } else { None };
                    crate::clog::log_tx_commit(&self.id, self.key.as_deref(), duration_ms, 500, Some(&e.to_string()), stacktrace);
                }
                Err(e)
            }
        }
    }

    pub async fn rollback_async(&self) -> Result<(), sqlx::Error> {
        if self.state.compare_exchange(TX_ACTIVE, TX_ROLLED_BACK, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return Ok(());
        }

        let tx = {
            let mut lock = self.inner.lock().await;
            lock.take()
        };

        if let Some(tx) = tx {
            let start = std::time::Instant::now();
            let res = tx.rollback().await;
            let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

            match res {
                Ok(_) => {
                    if crate::clog::get_config().is_some() {
                        crate::clog::log_tx_rollback(&self.id, self.key.as_deref(), duration_ms, 200, None, None);
                    }
                    Ok(())
                }
                Err(e) => {
                    if crate::clog::get_config().is_some() {
                        let bt = std::backtrace::Backtrace::force_capture();
                        let bt_str = format!("{}", bt);
                        let stacktrace = if !bt_str.trim().is_empty() { Some(bt_str.as_str()) } else { None };
                        crate::clog::log_tx_rollback(&self.id, self.key.as_deref(), duration_ms, 500, Some(&e.to_string()), stacktrace);
                    }
                    Err(e)
                }
            }
        } else {
            Ok(())
        }
    }

    pub fn rollback(&self) {
        if self.state.compare_exchange(TX_ACTIVE, TX_ROLLED_BACK, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            // Outside a Tokio runtime: rely on sqlx::Transaction's Drop rollback when dropped
            return;
        };

        let inner = Arc::clone(&self.inner);
        let id = self.id.clone();
        let key = self.key.clone();
        let log_ctx = crate::clog::get_current_ctx();

        handle.spawn(async move {
            let fut = async move {
                let tx = {
                    let mut lock = inner.lock().await;
                    lock.take()
                };
                if let Some(tx) = tx {
                    let start = std::time::Instant::now();
                    let res = tx.rollback().await;
                    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

                    if crate::clog::get_config().is_some() {
                        match res {
                            Ok(_) => {
                                crate::clog::log_tx_rollback(&id, key.as_deref(), duration_ms, 200, None, None);
                            }
                            Err(e) => {
                                let bt = std::backtrace::Backtrace::force_capture();
                                let bt_str = format!("{}", bt);
                                let stacktrace = if !bt_str.trim().is_empty() { Some(bt_str.as_str()) } else { None };
                                crate::clog::log_tx_rollback(&id, key.as_deref(), duration_ms, 500, Some(&e.to_string()), stacktrace);
                            }
                        }
                    }
                }
            };

            if let Some(ctx) = log_ctx {
                crate::clog::LOG_CTX.scope(std::cell::RefCell::new(ctx), fut).await;
            } else {
                fut.await;
            }
        });
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        if self.state.load(Ordering::SeqCst) == TX_ACTIVE {
            self.rollback();
        }
    }
}

pub async fn tx() -> Result<Tx, sqlx::Error> {
    let start = std::time::Instant::now();
    let pool = store::try_db()?;
    let res = pool.begin().await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match res {
        Ok(tx) => {
            let tx_obj = Tx::new(tx, None);
            if crate::clog::get_config().is_some() {
                crate::clog::log_tx_begin(&tx_obj.id, None, duration_ms, 200, None, None);
            }
            Ok(tx_obj)
        }
        Err(e) => {
            if crate::clog::get_config().is_some() {
                let bt = std::backtrace::Backtrace::force_capture();
                let bt_str = format!("{}", bt);
                let stacktrace = if !bt_str.trim().is_empty() { Some(bt_str.as_str()) } else { None };
                crate::clog::log_tx_begin("", None, duration_ms, 500, Some(&e.to_string()), stacktrace);
            }
            Err(e)
        }
    }
}

pub async fn tx_on(key: &str) -> Result<Tx, sqlx::Error> {
    let start = std::time::Instant::now();
    let pool = store::try_db_on(key)?;
    let res = pool.begin().await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match res {
        Ok(tx) => {
            let tx_obj = Tx::new(tx, Some(key.to_string()));
            if crate::clog::get_config().is_some() {
                crate::clog::log_tx_begin(&tx_obj.id, Some(key), duration_ms, 200, None, None);
            }
            Ok(tx_obj)
        }
        Err(e) => {
            if crate::clog::get_config().is_some() {
                let bt = std::backtrace::Backtrace::force_capture();
                let bt_str = format!("{}", bt);
                let stacktrace = if !bt_str.trim().is_empty() { Some(bt_str.as_str()) } else { None };
                crate::clog::log_tx_begin("", Some(key), duration_ms, 500, Some(&e.to_string()), stacktrace);
            }
            Err(e)
        }
    }
}
