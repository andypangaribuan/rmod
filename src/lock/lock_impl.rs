/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::DistLock;

impl Drop for DistLock {
    fn drop(&mut self) {
        if self.pg_tx.is_some() || self.redis_val.is_some() {
            let handle = tokio::runtime::Handle::try_current().ok().or_else(|| self.runtime_handle.clone());
            if let Some(handle) = handle {
                let tx = self.pg_tx.take();
                let redis_val = self.redis_val.take();
                let pg_lock_keys = std::mem::take(&mut self.pg_lock_keys);
                let keys = std::mem::take(&mut self.keys);
                let log_ctx = self.log_ctx.take().or_else(crate::clog::get_current_ctx);

                handle.spawn(async move {
                    let fut = async move {
                        if let Some(t) = tx {
                            super::pg_lock::dist_unlock(t, &keys, pg_lock_keys).await;
                        }

                        if let Some(v) = redis_val {
                            super::redis_lock::dist_unlock(&keys, &v).await;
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
    }
}

impl DistLock {
    pub async fn unlock(mut self) {
        self.perform_unlock().await;
    }

    pub(super) async fn perform_unlock(&mut self) {
        let log_ctx = self.log_ctx.take().or_else(crate::clog::get_current_ctx);
        let tx = self.pg_tx.take();
        let redis_val = self.redis_val.take();
        let pg_lock_keys = std::mem::take(&mut self.pg_lock_keys);
        let keys = std::mem::take(&mut self.keys);

        if tx.is_none() && redis_val.is_none() {
            return;
        }

        // Spawn onto runtime so even if the caller's unlock().await future is cancelled,
        // the unlock operation still runs to completion.
        let handle = tokio::runtime::Handle::try_current().ok().or_else(|| self.runtime_handle.clone());
        let fut = async move {
            let inner = async move {
                if let Some(t) = tx {
                    super::pg_lock::dist_unlock(t, &keys, pg_lock_keys).await;
                }

                if let Some(val) = redis_val {
                    super::redis_lock::dist_unlock(&keys, &val).await;
                }
            };

            if let Some(ctx) = log_ctx {
                crate::clog::LOG_CTX.scope(std::cell::RefCell::new(ctx), inner).await;
            } else {
                inner.await;
            }
        };

        if let Some(handle) = handle {
            let _ = handle.spawn(fut).await;
        } else {
            fut.await;
        }
    }
}
