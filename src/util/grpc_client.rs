/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::tonic::transport::{Channel, Endpoint};
use std::sync::Once;
use std::time::Duration;

static INIT_CRYPTO_PROVIDER: Once = Once::new();

fn ensure_rustls_provider() {
    INIT_CRYPTO_PROVIDER.call_once(|| {
        let _ = crate::rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

pub async fn connect(url: &str) -> Result<Channel, crate::tonic::transport::Error> {
    let mut endpoint = Endpoint::from_shared(url.to_string())?;
    if endpoint.uri().scheme_str() == Some("https") {
        ensure_rustls_provider();
        endpoint = endpoint.tls_config(crate::tonic::transport::ClientTlsConfig::new().with_native_roots())?;
    }
    endpoint.connect().await
}

pub async fn connect_with_timeout(url: &str, timeout: Duration) -> Result<Channel, crate::tonic::transport::Error> {
    let mut endpoint = Endpoint::from_shared(url.to_string())?.connect_timeout(timeout).timeout(timeout);
    if endpoint.uri().scheme_str() == Some("https") {
        ensure_rustls_provider();
        endpoint = endpoint.tls_config(crate::tonic::transport::ClientTlsConfig::new().with_native_roots())?;
    }
    endpoint.connect().await
}
