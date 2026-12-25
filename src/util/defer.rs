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
#[path = "test/defer.rs"]
mod tests;

pub struct Defer<F: FnOnce()> {
    f: Option<F>,
}

impl<F: FnOnce()> Defer<F> {
    pub fn new(f: F) -> Self {
        Self { f: Some(f) }
    }
}

impl<F: FnOnce()> Drop for Defer<F> {
    fn drop(&mut self) {
        if let Some(f) = self.f.take() {
            if std::thread::panicking() {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
                    tracing::error!("Deferred cleanup closure panicked while already unwinding");
                }
            } else {
                f();
            }
        }
    }
}

#[macro_export]
macro_rules! defer {
    ($($body:tt)*) => {
        let _defer = $crate::util::Defer::new(|| {
            $($body)*
        });
    };
}

#[macro_export]
macro_rules! defer_async {
    ($($body:tt)*) => {
        let _defer = $crate::util::Defer::new(|| {
            if let Ok(handle) = $crate::tokio::runtime::Handle::try_current() {
                handle.spawn($crate::clog::with_current_ctx(async move {
                    $($body)*
                }));
            }
        });
    };
}
