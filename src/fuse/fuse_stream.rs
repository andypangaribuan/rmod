/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::clog;
use crate::fuse::{Fuse, cached_hostname, r_context_client_ip::extract_client_ip_from_parts};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, StatusCode, request::Parts},
    response::Response,
};
use bytes::Bytes;
use http_body::{Body as HttpBody, Frame, SizeHint};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Instant,
};

/// Pre-handler logging decision evaluated BEFORE emitting `API_INCOMING`.
/// Returning `should_log = false` skips both `API_INCOMING` and `API_RESPONSE` so no orphan rows occur.
#[derive(Clone, Debug)]
pub struct StreamLogDecision {
    pub should_log: bool,
    pub service_name: Option<String>,
    pub extra_info: Option<serde_json::Map<String, serde_json::Value>>,
    pub max_capture_bytes: usize,
    pub redact_cookies: Vec<String>,
}

impl Default for StreamLogDecision {
    fn default() -> Self {
        Self { should_log: true, service_name: None, extra_info: None, max_capture_bytes: 65_536, redact_cookies: Vec::new() }
    }
}

/// Configuration for [`Fuse::fallback_stream`].
#[derive(Clone)]
pub struct StreamConfig {
    pub log_decision: Arc<dyn Fn(&Parts) -> StreamLogDecision + Send + Sync>,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self { log_decision: Arc::new(|_| StreamLogDecision::default()) }
    }
}

/// Request metadata passed to streaming fallback handlers.
#[derive(Clone, Debug)]
pub struct StreamContext {
    pub trace_id: String,
    pub parent_uid: Option<String>,
    pub endpoint_uid: String,
    pub client_ip: String,
    pub service_name: String,
    pub start_time: Instant,
    shared_user_uid: Arc<Mutex<Option<String>>>,
}

impl StreamContext {
    /// Creates a standalone `StreamContext` (useful for unit and integration testing of streaming handlers).
    pub fn new_detached(trace_id: impl Into<String>, client_ip: impl Into<String>, service_name: impl Into<String>) -> Self {
        Self {
            trace_id: trace_id.into(),
            parent_uid: None,
            endpoint_uid: crate::uid::new(),
            client_ip: client_ip.into(),
            service_name: service_name.into(),
            start_time: Instant::now(),
            shared_user_uid: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_user_uid(&self, user_uid: impl Into<String>) {
        let uid = user_uid.into();
        if let Ok(mut guard) = self.shared_user_uid.lock() {
            *guard = Some(uid.clone());
        }
        clog::set_user_uid(uid);
    }

    pub fn set_service_name(&self, service_name: impl Into<String>) {
        clog::set_service_name(service_name);
    }
}

/// Returns true when the given `Content-Type` represents text, JSON, form, or XML suitable for capped body capture.
pub fn is_text_content_type(content_type: &str) -> bool {
    let mime = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if mime.is_empty() {
        return true;
    }
    if mime == "text/event-stream" {
        return false;
    }
    mime.starts_with("text/")
        || mime == "application/json"
        || mime == "application/xml"
        || mime == "application/x-www-form-urlencoded"
        || mime == "application/javascript"
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}

/// Redacts specific cookie names from a raw `Cookie` header while leaving all other cookies intact.
pub fn redact_cookie_header(raw: &str, names: &[String]) -> String {
    if names.is_empty() {
        return raw.to_string();
    }
    raw.split(';')
        .map(|part| {
            let trimmed = part.trim();
            if let Some((k, _)) = trimmed.split_once('=') {
                let key = k.trim();
                if names.iter().any(|target| key.eq_ignore_ascii_case(target.trim())) {
                    return format!("{}=[REDACTED]", key);
                }
            }
            trimmed.to_string()
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn parse_header_value_to_json(raw: String) -> serde_json::Value {
    let trimmed = raw.trim();
    if ((trimmed.starts_with('{') && trimmed.ends_with('}')) || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed)
    {
        return v;
    }
    serde_json::Value::String(raw)
}

fn headers_to_json(headers: &HeaderMap, redact_cookies: &[String]) -> serde_json::Value {
    let mut headers_map = serde_json::Map::new();
    let mut multi_keys = std::collections::HashSet::new();
    for (name, val) in headers.iter() {
        let key = name.as_str().to_string();
        let raw_val = String::from_utf8_lossy(val.as_bytes()).into_owned();
        let value = if key.eq_ignore_ascii_case("cookie") {
            let rendered = if !redact_cookies.is_empty() { redact_cookie_header(&raw_val, redact_cookies) } else { raw_val };
            serde_json::Value::String(rendered)
        } else {
            parse_header_value_to_json(raw_val)
        };
        match headers_map.get_mut(&key) {
            Some(existing) => {
                if multi_keys.contains(&key) {
                    if let serde_json::Value::Array(arr) = existing {
                        arr.push(value);
                    }
                } else {
                    let prev = existing.take();
                    *existing = serde_json::Value::Array(vec![prev, value]);
                    multi_keys.insert(key);
                }
            }
            None => {
                headers_map.insert(key, value);
            }
        }
    }
    serde_json::Value::Object(headers_map)
}

fn build_body_json(buf: &[u8], total_bytes: usize, capture_text: bool, content_type: &str, is_sse: bool) -> serde_json::Value {
    if is_sse {
        return serde_json::json!({
            "_stream": "sse",
            "content_type": content_type,
            "bytes": total_bytes,
        });
    }
    if !capture_text {
        return serde_json::json!({
            "_omitted": "binary",
            "content_type": content_type,
            "bytes": total_bytes,
        });
    }
    if total_bytes == 0 {
        return serde_json::Value::Null;
    }
    let text = String::from_utf8_lossy(buf);
    if total_bytes > buf.len() {
        let preview = clog::truncate_utf8(&text, buf.len());
        serde_json::json!({
            "_truncated": true,
            "total_bytes": total_bytes,
            "preview": preview,
        })
    } else {
        clog::parse_body_to_json_val(&text)
    }
}

struct TapFinalizeMeta {
    emitted: bool,
    is_request: bool,
    uid: String,
    parent_uid: String,
    timestamp_unix_us: i64,
    start_time: Instant,
    env_name: String,
    service_name: String,
    trace_id: String,
    shared_user_uid: Arc<Mutex<Option<String>>>,
    partner_uid: String,
    action_name: String,
    status_code: i32,
    content_type: String,
    is_sse: bool,
    capture_text: bool,
    max_capture_bytes: usize,
    payload_base: serde_json::Map<String, serde_json::Value>,
    info_json: String,
    captured: Vec<u8>,
    total_bytes: usize,
}

impl TapFinalizeMeta {
    fn emit_once(&mut self) {
        if self.emitted {
            return;
        }
        self.emitted = true;

        let body_val = build_body_json(&self.captured, self.total_bytes, self.capture_text, &self.content_type, self.is_sse);
        let mut payload = self.payload_base.clone();
        if self.is_request {
            payload.insert("request_body".to_string(), body_val);
            payload.insert("request_bytes".to_string(), serde_json::json!(self.total_bytes));
        } else {
            payload.insert("response_body".to_string(), body_val);
            payload.insert("response_bytes".to_string(), serde_json::json!(self.total_bytes));
        }

        let user_uid = self.shared_user_uid.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
        let (ts_us, duration_ms, log_type) = if self.is_request {
            (self.timestamp_unix_us, 0, "API_INCOMING")
        } else {
            let dur = i32::try_from(self.start_time.elapsed().as_millis()).unwrap_or(i32::MAX);
            (crate::time::now_us(), dur, "API_RESPONSE")
        };

        clog::push_log(clog::LogEntry {
            uid: self.uid.clone(),
            timestamp_unix_us: ts_us,
            env_name: self.env_name.clone(),
            service_name: self.service_name.clone(),
            trace_id: self.trace_id.clone(),
            parent_uid: self.parent_uid.clone(),
            user_uid,
            partner_uid: self.partner_uid.clone(),
            log_type: log_type.to_string(),
            action_name: self.action_name.clone(),
            duration_ms,
            status_code: self.status_code,
            payload_json: serde_json::Value::Object(payload).to_string(),
            pod_name: clog::pod_name(),
            info_json: self.info_json.clone(),
        });
    }
}

/// Non-blocking streaming body tap that forwards frames with zero buffering delay
/// while capturing capped text/JSON previews for `rmod::clog` (`API_INCOMING` / `API_RESPONSE`).
pub struct ClogTapBody {
    inner: Body,
    meta: TapFinalizeMeta,
}

impl HttpBody for ClogTapBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.meta.total_bytes = this.meta.total_bytes.saturating_add(data.len());
                    if this.meta.capture_text && this.meta.max_capture_bytes > 0 && this.meta.captured.len() < this.meta.max_capture_bytes {
                        let remaining = this.meta.max_capture_bytes - this.meta.captured.len();
                        let take = remaining.min(data.len());
                        this.meta.captured.extend_from_slice(&data[..take]);
                    }
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.meta.emit_once();
                Poll::Ready(Some(Err(e)))
            }
            Poll::Ready(None) => {
                this.meta.emit_once();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for ClogTapBody {
    fn drop(&mut self) {
        self.meta.emit_once();
    }
}

impl Fuse {
    /// Registers a strictly opt-in streaming fallback handler that accepts ALL HTTP methods
    /// (`GET`, `POST`, `PUT`, `DELETE`, `PATCH`, `HEAD`, `OPTIONS`, custom) with zero request/response
    /// body buffering (SSE & WebSocket `101` safe) and paired `API_INCOMING`/`API_RESPONSE` `clog` telemetry.
    ///
    /// Existing [`Fuse::endpoints`] routes continue to match first and remain 100% unchanged.
    pub fn fallback_stream<F, Fut>(&mut self, cfg: StreamConfig, handler: F)
    where
        F: Fn(StreamContext, Request<Body>) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let fallback_fn = move |req: Request<Body>| {
            let cfg = cfg.clone();
            let handler = handler.clone();
            async move {
                let (parts, body) = req.into_parts();
                let start_time = Instant::now();
                let start_now_us = crate::time::now_us();

                let trace_id =
                    parts.headers.get("x-trace-id").and_then(|v| v.to_str().ok()).map(|s| s.to_string()).unwrap_or_else(crate::uid::new);
                let parent_uid = parts.headers.get("x-parent-uid").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
                // Do NOT trust untrusted external X-User-Uid / X-Partner-Uid headers; handlers populate them after auth.
                let endpoint_uid = crate::uid::new();
                let client_ip = extract_client_ip_from_parts(&parts.headers, &parts.extensions);

                let clog_config = clog::get_config();
                let default_service = clog_config.map(|c| c.service_name.clone()).unwrap_or_default();
                let env_name = clog_config.map(|c| c.environment.clone()).unwrap_or_default();

                let decision = (cfg.log_decision)(&parts);
                let service_name = decision.service_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or(default_service);

                let path_str = parts.uri.path().to_string();
                let method_str = parts.method.as_str().to_string();
                let action_name = format!("{}: {}", method_str, path_str);

                let is_excluded_by_cfg = clog_config
                    .map(|c| c.exclusion_routes.iter().any(|r| !r.is_empty() && (path_str.starts_with(r) || action_name.contains(r))))
                    .unwrap_or(false);
                let should_log = decision.should_log && !is_excluded_by_cfg && clog_config.is_some();

                let shared_user_uid = Arc::new(Mutex::new(None));

                let (pod_ip, node_name) = clog::pod_info();
                let mut info_obj = serde_json::Map::new();
                info_obj.insert("pod_ip".to_string(), serde_json::json!(pod_ip));
                info_obj.insert("node_name".to_string(), serde_json::json!(node_name));
                if let Some(extra) = decision.extra_info {
                    for (k, v) in extra {
                        info_obj.insert(k, v);
                    }
                }
                let info_json = serde_json::Value::Object(info_obj).to_string();

                let mut deferred_incoming: Option<TapFinalizeMeta> = None;
                let req_body = if should_log {
                    let query_params = parts.uri.query().unwrap_or_default().to_string();
                    let user_agent = parts.headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                    let req_ct = parts.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                    let capture_text = is_text_content_type(&req_ct);

                    let mut payload_base = serde_json::Map::new();
                    payload_base.insert("endpoint".to_string(), serde_json::json!(action_name));
                    payload_base.insert("path".to_string(), serde_json::json!(path_str));
                    payload_base.insert("method".to_string(), serde_json::json!(method_str));
                    payload_base.insert("query_params".to_string(), serde_json::json!(query_params));
                    payload_base.insert("client_ip".to_string(), serde_json::json!(client_ip));
                    payload_base.insert("user_agent".to_string(), serde_json::json!(user_agent));
                    payload_base.insert("hostname".to_string(), serde_json::json!(cached_hostname()));
                    payload_base.insert("headers".to_string(), headers_to_json(&parts.headers, &decision.redact_cookies));

                    let meta = TapFinalizeMeta {
                        emitted: false,
                        is_request: true,
                        uid: endpoint_uid.clone(),
                        parent_uid: parent_uid.clone().unwrap_or_default(),
                        timestamp_unix_us: start_now_us,
                        start_time,
                        env_name: env_name.clone(),
                        service_name: service_name.clone(),
                        trace_id: trace_id.clone(),
                        shared_user_uid: shared_user_uid.clone(),
                        partner_uid: String::new(),
                        action_name: action_name.clone(),
                        status_code: 0,
                        content_type: req_ct,
                        is_sse: false,
                        capture_text,
                        max_capture_bytes: decision.max_capture_bytes,
                        payload_base,
                        info_json: info_json.clone(),
                        captured: Vec::new(),
                        total_bytes: 0,
                    };

                    if body.is_end_stream() {
                        // Defer empty-body API_INCOMING emit until after handler authenticates user_uid
                        deferred_incoming = Some(meta);
                        body
                    } else {
                        Body::new(ClogTapBody { inner: body, meta })
                    }
                } else {
                    body
                };

                let log_ctx = clog::Context {
                    trace_id: trace_id.clone(),
                    parent_uid: parent_uid.clone(),
                    user_uid: None,
                    partner_uid: None,
                    endpoint_uid: endpoint_uid.clone(),
                    service_name: service_name.clone(),
                    env_name: env_name.clone(),
                };

                let stream_ctx = StreamContext {
                    trace_id: trace_id.clone(),
                    parent_uid,
                    endpoint_uid: endpoint_uid.clone(),
                    client_ip,
                    service_name: service_name.clone(),
                    start_time,
                    shared_user_uid: shared_user_uid.clone(),
                };

                let req = Request::from_parts(parts, req_body);

                clog::LOG_CTX
                    .scope(std::cell::RefCell::new(log_ctx), async move {
                        let response = handler(stream_ctx, req).await;

                        if !should_log {
                            return response;
                        }

                        // Sync any user_uid or service_name updated inside LOG_CTX by the handler
                        let active_ctx = clog::get_current_ctx();
                        let final_service_name =
                            active_ctx.as_ref().map(|c| c.service_name.clone()).filter(|s| !s.is_empty()).unwrap_or(service_name);
                        if let Some(u) = active_ctx.as_ref().and_then(|c| c.user_uid.clone())
                            && let Ok(mut g) = shared_user_uid.lock()
                        {
                            *g = Some(u);
                        }
                        let final_partner_uid = active_ctx.as_ref().and_then(|c| c.partner_uid.clone()).unwrap_or_default();
                        if let Some(mut incoming_meta) = deferred_incoming {
                            incoming_meta.service_name = final_service_name.clone();
                            incoming_meta.partner_uid = final_partner_uid.clone();
                            incoming_meta.emit_once();
                        }

                        let (res_parts, res_body) = response.into_parts();
                        let status_code = res_parts.status.as_u16() as i32;
                        let res_ct = res_parts.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                        let is_sse = res_ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("text/event-stream");
                        let capture_text = !is_sse && is_text_content_type(&res_ct);

                        let mut payload_base = serde_json::Map::new();
                        payload_base.insert("endpoint".to_string(), serde_json::json!(action_name));
                        payload_base.insert("path".to_string(), serde_json::json!(path_str));
                        if res_parts.status == StatusCode::SWITCHING_PROTOCOLS {
                            payload_base.insert("websocket".to_string(), serde_json::json!(true));
                        }

                        let mut meta = TapFinalizeMeta {
                            emitted: false,
                            is_request: false,
                            uid: crate::uid::new(),
                            parent_uid: endpoint_uid,
                            timestamp_unix_us: start_now_us,
                            start_time,
                            env_name,
                            service_name: final_service_name,
                            trace_id,
                            shared_user_uid,
                            partner_uid: final_partner_uid,
                            action_name,
                            status_code,
                            content_type: res_ct,
                            is_sse,
                            capture_text,
                            max_capture_bytes: decision.max_capture_bytes,
                            payload_base,
                            info_json,
                            captured: Vec::new(),
                            total_bytes: 0,
                        };

                        let wrapped_body = if res_body.is_end_stream() || res_parts.status == StatusCode::SWITCHING_PROTOCOLS {
                            meta.emit_once();
                            res_body
                        } else {
                            Body::new(ClogTapBody { inner: res_body, meta })
                        };

                        Response::from_parts(res_parts, wrapped_body)
                    })
                    .await
            }
        };

        let router = std::mem::take(&mut self.router);
        self.router = router.fallback(fallback_fn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[test]
    fn test_redact_cookie_header() {
        let raw = "session=abc123; __Host-bastiq_token=secret.jwt.here; theme=dark; bastiq_oauth=xyz";
        let redacted = redact_cookie_header(raw, &["__Host-bastiq_token".to_string(), "bastiq_oauth".to_string()]);
        assert_eq!(redacted, "session=abc123; __Host-bastiq_token=[REDACTED]; theme=dark; bastiq_oauth=[REDACTED]");
    }

    #[test]
    fn test_headers_to_json_parses_json_values_and_keeps_strings() {
        use axum::http::{HeaderName, HeaderValue};

        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::from_static("cf-visitor"), HeaderValue::from_static(r#"{"scheme":"https"}"#));
        headers.insert(HeaderName::from_static("x-json-arr"), HeaderValue::from_static(r#"["a", 2, {"nested": true}]"#));
        headers.insert(HeaderName::from_static("x-invalid-json"), HeaderValue::from_static(r#"{scheme: https}"#));
        headers.insert(HeaderName::from_static("x-forwarded-port"), HeaderValue::from_static("443"));
        headers.insert(HeaderName::from_static("upgrade-insecure-requests"), HeaderValue::from_static("1"));
        headers.insert(HeaderName::from_static("sec-ch-ua-platform"), HeaderValue::from_static(r#""macOS""#));
        headers.insert(HeaderName::from_static("x-empty"), HeaderValue::from_static(""));
        headers.insert(HeaderName::from_static("cookie"), HeaderValue::from_static("__Host-bastiq_token=secret; theme=dark"));
        headers.append(HeaderName::from_static("x-dup-arr"), HeaderValue::from_static("[1, 2]"));
        headers.append(HeaderName::from_static("x-dup-arr"), HeaderValue::from_static("[3, 4]"));
        headers.append(HeaderName::from_static("x-dup-arr"), HeaderValue::from_static("plain"));
        headers.append(HeaderName::from_static("x-dup-str"), HeaderValue::from_static("first"));
        headers.append(HeaderName::from_static("x-dup-str"), HeaderValue::from_static("second"));

        let parsed = headers_to_json(&headers, &["__Host-bastiq_token".to_string()]);

        assert_eq!(parsed["cf-visitor"], serde_json::json!({ "scheme": "https" }));
        assert_eq!(parsed["x-json-arr"], serde_json::json!(["a", 2, { "nested": true }]));
        assert_eq!(parsed["x-invalid-json"], serde_json::json!("{scheme: https}"));
        assert_eq!(parsed["x-forwarded-port"], serde_json::json!("443"));
        assert_eq!(parsed["upgrade-insecure-requests"], serde_json::json!("1"));
        assert_eq!(parsed["sec-ch-ua-platform"], serde_json::json!(r#""macOS""#));
        assert_eq!(parsed["x-empty"], serde_json::json!(""));
        assert_eq!(parsed["cookie"], serde_json::json!("__Host-bastiq_token=[REDACTED]; theme=dark"));
        assert_eq!(parsed["x-dup-arr"], serde_json::json!([[1, 2], [3, 4], "plain"]));
        assert_eq!(parsed["x-dup-str"], serde_json::json!(["first", "second"]));
    }

    #[test]
    fn test_is_text_content_type() {
        assert!(is_text_content_type("application/json; charset=utf-8"));
        assert!(is_text_content_type("text/html"));
        assert!(is_text_content_type("application/vnd.api+json"));
        assert!(!is_text_content_type("text/event-stream"));
        assert!(!is_text_content_type("image/png"));
        assert!(!is_text_content_type("application/octet-stream"));
    }

    #[test]
    fn test_build_body_json_truncation_binary_and_sse() {
        let bin = build_body_json(b"\x89PNG", 1024, false, "image/png", false);
        assert_eq!(bin["_omitted"], "binary");
        assert_eq!(bin["bytes"], 1024);

        let sse = build_body_json(b"", 512, false, "text/event-stream", true);
        assert_eq!(sse["_stream"], "sse");
        assert_eq!(sse["bytes"], 512);

        let trunc = build_body_json(b"hello", 100, true, "text/plain", false);
        assert_eq!(trunc["_truncated"], true);
        assert_eq!(trunc["total_bytes"], 100);
        assert_eq!(trunc["preview"], "hello");

        let full = build_body_json(br#"{"ok":true}"#, 11, true, "application/json", false);
        assert_eq!(full["ok"], true);
    }

    #[tokio::test]
    async fn test_fallback_stream_handles_all_methods_and_streaming_body() {
        let mut fuse = Fuse::new();
        let cfg = StreamConfig {
            log_decision: Arc::new(|parts| {
                let host = parts.headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("unknown");
                StreamLogDecision {
                    should_log: !parts.uri.path().ends_with(".png"),
                    service_name: Some(format!("bastiq-proxy.{}", host)),
                    ..Default::default()
                }
            }),
        };

        fuse.fallback_stream(cfg, |ctx, req| async move {
            let method = req.method().as_str().to_string();
            let svc = ctx.service_name.clone();
            if method == "OPTIONS" {
                return Response::builder().status(StatusCode::NO_CONTENT).header("x-seen-svc", svc).body(Body::empty()).unwrap();
            }
            // Stream response via async channel (simulating SSE chunks)
            let stream = futures_util::stream::iter(vec![
                Ok::<Bytes, std::io::Error>(Bytes::from("data: chunk1\n\n")),
                Ok::<Bytes, std::io::Error>(Bytes::from("data: chunk2\n\n")),
            ]);
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .header("x-seen-svc", svc)
                .header("x-seen-method", method)
                .body(Body::from_stream(stream))
                .unwrap()
        });

        // 1. OPTIONS preflight works (not possible in Fuse::endpoints)
        let req_opt = Request::builder().method(Method::OPTIONS).uri("/api/items").header("host", "dash").body(Body::empty()).unwrap();
        let res_opt = fuse.router.clone().oneshot(req_opt).await.unwrap();
        assert_eq!(res_opt.status(), StatusCode::NO_CONTENT);
        assert_eq!(res_opt.headers().get("x-seen-svc").unwrap(), "bastiq-proxy.dash");

        // 2. SSE streaming body passes through intact with per-domain service_name
        let req_sse = Request::builder().method(Method::GET).uri("/events").header("host", "report").body(Body::empty()).unwrap();
        let res_sse = fuse.router.clone().oneshot(req_sse).await.unwrap();
        assert_eq!(res_sse.status(), StatusCode::OK);
        assert_eq!(res_sse.headers().get("x-seen-svc").unwrap(), "bastiq-proxy.report");
        let collected = res_sse.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&collected[..], b"data: chunk1\n\ndata: chunk2\n\n");
    }
}
