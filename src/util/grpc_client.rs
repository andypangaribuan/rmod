/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::tonic::transport::{Channel, ClientTlsConfig, Endpoint, Error};
use std::time::Duration;

// The same limits as in `rmod::http`
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

// If a call waits and nothing arrives for the interval, the server must show within the timeout that it is alive.
// Otherwise the connection is closed, and the next call opens a new one. The interval should not be shorter: gRPC
// servers in other languages close a connection if the client asks too often.
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(20);
const KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects to a gRPC server. Connecting may take 10 seconds, and every call may wait 30 seconds for its answer.
/// Use [`connect_with_timeout`] for calls that need more time, and for streams that can be silent for minutes.
pub async fn connect(url: &str) -> Result<Channel, Error> {
    let endpoint = Endpoint::from_shared(url.to_string())?
        .timeout(CALL_TIMEOUT)
        .http2_keep_alive_interval(KEEP_ALIVE_INTERVAL)
        .keep_alive_timeout(KEEP_ALIVE_TIMEOUT);
    open(endpoint, CONNECT_TIMEOUT).await
}

/// Connects to a gRPC server. `timeout` is the limit for connecting, and also for every call.
pub async fn connect_with_timeout(url: &str, timeout: Duration) -> Result<Channel, Error> {
    open(Endpoint::from_shared(url.to_string())?.timeout(timeout), timeout).await
}

async fn open(endpoint: Endpoint, connect_timeout: Duration) -> Result<Channel, Error> {
    let mut endpoint = endpoint.connect_timeout(connect_timeout);
    if endpoint.uri().scheme_str() == Some("https") {
        super::tls::ensure_crypto_provider();
        // `connect_timeout` does not include the TLS handshake
        endpoint = endpoint.tls_config(ClientTlsConfig::new().with_native_roots().timeout(connect_timeout))?;
    }
    endpoint.connect().await
}
