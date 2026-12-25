/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use std::sync::Once;

static INSTALL: Once = Once::new();

/// Some TLS connections use the crypto provider of the whole process, and panic if there is none.
/// This installs one. A provider that the service has already installed stays.
pub(crate) fn ensure_crypto_provider() {
    INSTALL.call_once(|| {
        let _ = crate::rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}
