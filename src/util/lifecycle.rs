/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{broadcast, watch};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type ShutdownCallback = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send + 'static>;

static SHUTDOWN_DURATION: LazyLock<Mutex<Option<Duration>>> = LazyLock::new(|| Mutex::new(None));
static CALLBACKS: LazyLock<Mutex<Vec<ShutdownCallback>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static STARTED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_TX: LazyLock<broadcast::Sender<()>> = LazyLock::new(|| broadcast::channel(1).0);
static SHUTDOWN_WATCH: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);
static WAIT_WATCH: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

pub fn subscribe() -> broadcast::Receiver<()> {
    SHUTDOWN_TX.subscribe()
}

pub(crate) fn subscribe_watch() -> watch::Receiver<bool> {
    SHUTDOWN_WATCH.subscribe()
}

pub async fn wait() {
    let mut rx = WAIT_WATCH.subscribe();
    if *rx.borrow() {
        return;
    }
    let _ = rx.wait_for(|done| *done).await;
}

pub fn before_graceful_shutdown<F, Fut>(callbacks: Vec<F>)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut guard = CALLBACKS.lock().unwrap_or_else(|p| p.into_inner());
    for cb in callbacks {
        guard.push(Box::new(move || Box::pin(cb()) as BoxFuture<'static, ()>));
    }
}

pub fn graceful_shutdown(wait_duration: Option<Duration>) {
    let mut guard = SHUTDOWN_DURATION.lock().unwrap_or_else(|p| p.into_inner());
    *guard = wait_duration;
}

pub fn start() {
    crate::util::ext::sleep();
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("lifecycle::start() called outside a Tokio runtime");
        return;
    };
    if STARTED.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    handle.spawn(async move {
        let mut sig_int = match signal(SignalKind::interrupt()) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("failed to install SIGINT handler: {}", e);
                return;
            }
        };
        let mut sig_term = match signal(SignalKind::terminate()) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("failed to install SIGTERM handler: {}", e);
                return;
            }
        };

        tokio::select! {
            _ = sig_int.recv() => {},
            _ = sig_term.recv() => {},
        };

        let start_time = tokio::time::Instant::now();
        let _ = SHUTDOWN_WATCH.send(true);
        let _ = SHUTDOWN_TX.send(());

        let wait_duration = {
            let guard = SHUTDOWN_DURATION.lock().unwrap_or_else(|p| p.into_inner());
            (*guard).unwrap_or(Duration::from_secs(10))
        };

        let cbs = {
            let mut guard = CALLBACKS.lock().unwrap_or_else(|p| p.into_inner());
            std::mem::take(&mut *guard)
        };

        if !cbs.is_empty() {
            let mut handles = Vec::with_capacity(cbs.len());
            for cb in cbs {
                handles.push(tokio::spawn(async move {
                    cb().await;
                }));
            }

            if tokio::time::timeout(wait_duration, futures_util::future::join_all(handles)).await.is_err() {
                tracing::warn!("Graceful shutdown callbacks timed out after {:?}", wait_duration);
            }
        }

        let elapsed = start_time.elapsed();
        if elapsed < wait_duration {
            let remaining = wait_duration - elapsed;
            tokio::time::sleep(remaining).await;
        }

        let _ = WAIT_WATCH.send(true);
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::process::exit(0);
    });
}
