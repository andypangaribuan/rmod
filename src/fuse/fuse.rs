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
pub use axum;
use axum::{
    body::Body,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{MethodFilter, Router, on},
};
pub use futures_util::future::BoxFuture;
use percent_encoding::percent_decode_str;
use std::any::Any;
use std::backtrace::Backtrace;
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};

static MAX_BODY_SIZE: OnceLock<usize> = OnceLock::new();
static HOSTNAME: OnceLock<String> = OnceLock::new();

fn max_body_size() -> usize {
    *MAX_BODY_SIZE
        .get_or_init(|| std::env::var("RMOD_MAX_BODY_SIZE").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(100 * 1024 * 1024))
}

pub(crate) fn cached_hostname() -> &'static str {
    HOSTNAME.get_or_init(|| hostname::get().map(|h| h.to_string_lossy().into_owned()).unwrap_or_else(|_| "unknown".to_string()))
}

pub type FuseResult = Result<(StatusCode, Arc<dyn Any + Send + Sync>), (StatusCode, Arc<dyn Any + Send + Sync>)>;
pub type FuseHandler = for<'a> fn(&'a mut FuseRContext) -> BoxFuture<'a, FuseResult>;

pub use rmod_macros::fuse_handler;

#[macro_export]
macro_rules! fuse_handlers {
    ([$($h:expr),* $(,)?]) => {
        vec![$($h as $crate::fuse::FuseHandler),*]
    };
    ($h:expr) => {
        vec![$h as $crate::fuse::FuseHandler]
    };
}

#[macro_export]
macro_rules! fuse_endpoints {
    ($($t:tt)*) => {
        {
            let mut map = ::std::collections::HashMap::<&'static str, Vec<$crate::fuse::FuseHandler>>::new();
            $crate::endpoints_inner!(map, $($t)*);
            map
        }
    };
}

#[macro_export]
macro_rules! endpoints_inner {
    ($map:ident $(,)?) => {};
    ($map:ident, $key:expr => [$($h:expr),* $(,)?], $($rest:tt)*) => {
        $map.insert($key, vec![$($h as $crate::fuse::FuseHandler),*]);
        $crate::endpoints_inner!($map, $($rest)*);
    };
    ($map:ident, $key:expr => $h:expr, $($rest:tt)*) => {
        $map.insert($key, vec![$h as $crate::fuse::FuseHandler]);
        $crate::endpoints_inner!($map, $($rest)*);
    };
    ($map:ident, $key:expr => [$($h:expr),* $(,)?]) => {
        $map.insert($key, vec![$($h as $crate::fuse::FuseHandler),*]);
    };
    ($map:ident, $key:expr => $h:expr) => {
        $map.insert($key, vec![$h as $crate::fuse::FuseHandler]);
    };
}

pub(crate) mod r_context_client_ip;
pub use r_context_client_ip::{is_trusted_proxy_ip, set_trusted_proxies};

/// Explicit HTML response wrapper so `Fuse` never auto-sniffs arbitrary `String` responses as HTML.
#[derive(Clone, Debug)]
pub struct FuseHtml(pub String);

impl From<String> for FuseHtml {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for FuseHtml {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FuseResSource {
    pub name: &'static str,
    pub handler_index: usize,
    pub endpoint_key: &'static str,
}

impl FuseResSource {
    pub(crate) fn new(name: &'static str) -> Self {
        Self { name, handler_index: 0, endpoint_key: "" }
    }
}

pub struct Fuse {
    pub(crate) router: Router,
}

pub struct FuseRContext {
    pub req: Request<Body>,
    pub data: Arc<Mutex<HashMap<String, Arc<dyn Any + Send + Sync>>>>,
    pub res_status: Option<StatusCode>,
    pub res_body: Option<Arc<dyn Any + Send + Sync>>,
    pub res_backtrace: Option<Arc<Backtrace>>,
    pub res_location: Option<&'static std::panic::Location<'static>>,
    pub res_source: FuseResSource,

    pub response: Option<Response>,
    pub body: Option<axum::body::Bytes>,
}

impl Default for Fuse {
    fn default() -> Self {
        Self::new()
    }
}

pub async fn rest<F, S>(addr: &str, f: F, on_start: Option<S>)
where
    F: FnOnce(&mut Fuse),
    S: FnOnce(),
{
    let mut fuse = Fuse::new();
    f(&mut fuse);
    fuse.run(addr, on_start).await;
}

impl Fuse {
    pub(crate) fn new() -> Self {
        Self { router: Router::new() }
    }

    pub fn endpoints(&mut self, defer: FuseHandler, precondition: Vec<FuseHandler>, mapping: HashMap<&'static str, Vec<FuseHandler>>) {
        for (key, handlers) in mapping {
            let parts: Vec<&str> = key.split(": ").collect();
            if parts.len() != 2 {
                continue;
            }

            let method_str = parts[0];
            let path = parts[1].to_string();

            let filter = match method_str {
                "GET" => MethodFilter::GET,
                "POS" | "POST" => MethodFilter::POST,
                "PUT" => MethodFilter::PUT,
                "DEL" | "DELETE" => MethodFilter::DELETE,
                "PAT" | "PATCH" => MethodFilter::PATCH,
                _ => MethodFilter::GET,
            };

            let endpoint_key = key;
            let handlers = Arc::new(handlers);

            let precondition = Arc::new(precondition.clone());

            let limit = max_body_size();

            let path_for_closure = path.clone();
            let handler_fn = move |req: Request<Body>| async move {
                let (parts, body) = req.into_parts();
                let bytes = match axum::body::to_bytes(body, limit).await {
                    Ok(b) => b,
                    Err(err) => {
                        let is_limit_err =
                            std::error::Error::source(&err).and_then(|s| s.downcast_ref::<http_body_util::LengthLimitError>()).is_some();
                        let status = if is_limit_err { StatusCode::PAYLOAD_TOO_LARGE } else { StatusCode::BAD_REQUEST };
                        return status.into_response();
                    }
                };

                let trace_id =
                    parts.headers.get("x-trace-id").and_then(|v| v.to_str().ok()).map(|s| s.to_string()).unwrap_or_else(crate::uid::new);

                let parent_uid = parts.headers.get("x-parent-uid").and_then(|v| v.to_str().ok()).map(|s| s.to_string());

                let endpoint_uid = crate::uid::new();

                let clog_config = clog::get_config();
                let service_name = clog_config.map(|c| c.service_name.clone()).unwrap_or_default();
                let env_name = clog_config.map(|c| c.environment.clone()).unwrap_or_default();
                let path_clone = path_for_closure.clone();
                let is_excluded = clog_config
                    .map(|c| c.exclusion_routes.iter().any(|r| !r.is_empty() && (path_clone.starts_with(r) || endpoint_key.contains(r))))
                    .unwrap_or(false);

                let query_params = parts.uri.query().unwrap_or_default().to_string();
                let user_agent = parts.headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                let client_ip = parts
                    .headers
                    .get("x-forwarded-for")
                    .or_else(|| parts.headers.get("x-real-ip"))
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();

                let user_uid = parts.headers.get("x-user-uid").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
                let partner_uid = parts.headers.get("x-partner-uid").and_then(|v| v.to_str().ok()).map(|s| s.to_string());

                let log_ctx = clog::Context {
                    trace_id: trace_id.clone(),
                    parent_uid: parent_uid.clone(),
                    user_uid,
                    partner_uid,
                    endpoint_uid: endpoint_uid.clone(),
                    service_name: service_name.clone(),
                    env_name: env_name.clone(),
                };

                if !is_excluded && clog_config.is_some() {
                    let req_body_str = String::from_utf8_lossy(&bytes);
                    let req_body_val = clog::parse_body_to_json_val(&req_body_str);
                    let hostname = cached_hostname();

                    let mut headers_map = serde_json::Map::new();
                    for (name, val) in parts.headers.iter() {
                        let key = name.as_str().to_string();
                        let value = serde_json::Value::String(String::from_utf8_lossy(val.as_bytes()).into_owned());
                        match headers_map.get_mut(&key) {
                            Some(serde_json::Value::Array(arr)) => arr.push(value),
                            Some(existing) => {
                                let prev = existing.take();
                                *existing = serde_json::Value::Array(vec![prev, value]);
                            }
                            None => {
                                headers_map.insert(key, value);
                            }
                        }
                    }

                    let payload_map = serde_json::json!({
                        "endpoint": endpoint_key,
                        "path": path_clone,
                        "method": method_str,
                        "query_params": query_params,
                        "client_ip": client_ip,
                        "user_agent": user_agent,
                        "hostname": hostname,
                        "headers": serde_json::Value::Object(headers_map),
                        "request_body": req_body_val,
                    });

                    let (pod_ip, node_name) = clog::pod_info();
                    let info_map = serde_json::json!({
                        "pod_ip": pod_ip,
                        "node_name": node_name,
                    });

                    let start_now_us = crate::time::now_us();
                    let current_user_uid =
                        log_ctx.user_uid.clone().or_else(|| clog::get_current_ctx().and_then(|c| c.user_uid)).unwrap_or_default();
                    let current_partner_uid =
                        log_ctx.partner_uid.clone().or_else(|| clog::get_current_ctx().and_then(|c| c.partner_uid)).unwrap_or_default();

                    clog::push_log(clog::LogEntry {
                        uid: endpoint_uid.clone(),
                        timestamp_unix_us: start_now_us,
                        env_name: env_name.clone(),
                        service_name: service_name.clone(),
                        trace_id: trace_id.clone(),
                        parent_uid: parent_uid.clone().unwrap_or_default(),
                        user_uid: current_user_uid,
                        partner_uid: current_partner_uid,
                        log_type: "API_INCOMING".to_string(),
                        action_name: endpoint_key.to_string(),
                        duration_ms: 0,
                        status_code: 0,
                        payload_json: payload_map.to_string(),
                        pod_name: clog::pod_name(),
                        info_json: info_map.to_string(),
                    });
                }

                let start_time = std::time::Instant::now();
                let mut ctx = FuseRContext::new(Request::from_parts(parts, Body::from(bytes.clone())));
                ctx.body = Some(bytes.clone());

                crate::clog::LOG_CTX
                    .scope(std::cell::RefCell::new(log_ctx), async move {
                        let response = ctx.res_handle(precondition, defer, handlers, endpoint_key).await;

                        if is_excluded || clog_config.is_none() {
                            return response;
                        }

                        let (mut res_parts, res_body) = response.into_parts();
                        let res_bytes = match axum::body::to_bytes(res_body, limit).await {
                            Ok(b) => b,
                            Err(err) => {
                                tracing::warn!("Failed to buffer response body for '{}': {}", endpoint_key, err);
                                res_parts.headers.remove(axum::http::header::CONTENT_LENGTH);
                                axum::body::Bytes::new()
                            }
                        };

                        let duration_ms = i32::try_from(start_time.elapsed().as_millis()).unwrap_or(i32::MAX);
                        let status_code = res_parts.status.as_u16() as i32;

                        let res_body_str = String::from_utf8_lossy(&res_bytes);
                        let res_body_val = crate::clog::parse_body_to_json_val(&res_body_str);

                        let mut payload_map = serde_json::json!({
                            "endpoint": endpoint_key,
                            "path": path_clone,
                            "response_body": res_body_val,
                        });

                        if status_code >= 400 {
                            if let Some(loc) = ctx.res_location {
                                payload_map["location"] = serde_json::Value::String(format!("{}:{}", loc.file(), loc.line()));
                            }

                            if let Some(ref bt) = ctx.res_backtrace {
                                let bt_str = format!("{}", bt);
                                let clean_st = clog::clean_stacktrace(&bt_str);
                                if !clean_st.trim().is_empty() {
                                    payload_map["stacktrace"] = serde_json::Value::String(clean_st);
                                }
                            }
                        }

                        let payload_json = payload_map.to_string();
                        let current_user_uid = crate::clog::get_current_ctx().and_then(|c| c.user_uid).unwrap_or_default();
                        let current_partner_uid = crate::clog::get_current_ctx().and_then(|c| c.partner_uid).unwrap_or_default();
                        let finish_now_us = crate::time::now_us();

                        let (pod_ip, node_name) = clog::pod_info();
                        let info_map = serde_json::json!({
                            "pod_ip": pod_ip,
                            "node_name": node_name,
                        });

                        crate::clog::push_log(crate::clog::LogEntry {
                            uid: crate::uid::new(),
                            timestamp_unix_us: finish_now_us,
                            env_name,
                            service_name,
                            trace_id,
                            parent_uid: endpoint_uid,
                            user_uid: current_user_uid,
                            partner_uid: current_partner_uid,
                            log_type: "API_RESPONSE".to_string(),
                            action_name: endpoint_key.to_string(),
                            duration_ms,
                            status_code,
                            payload_json,
                            pod_name: clog::pod_name(),
                            info_json: info_map.to_string(),
                        });

                        axum::response::Response::from_parts(res_parts, Body::from(res_bytes))
                    })
                    .await
            };

            let router = std::mem::take(&mut self.router);
            self.router = router.route(&path, on(filter, handler_fn));
        }
    }

    pub(crate) async fn run<F: FnOnce()>(self, addr: &str, on_start: Option<F>) {
        crate::util::lifecycle::start();
        let listener = match Self::bind_listener(addr) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!("Failed to bind REST server to address '{}': {}", addr, e);
                std::process::exit(1);
            }
        };
        if let Some(f) = on_start {
            f();
        }

        let mut shutdown_rx = crate::util::lifecycle::subscribe();
        if let Err(e) = axum::serve(listener, self.router.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.recv().await;
            })
            .await
        {
            tracing::error!("REST server failed: {}", e);
            std::process::exit(1);
        }

        crate::util::lifecycle::wait().await;
    }

    fn bind_listener(addr: &str) -> Result<tokio::net::TcpListener, Box<dyn std::error::Error + Send + Sync>> {
        let socket_addr: SocketAddr = addr
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("unable to resolve address '{}'", addr)))?;

        let domain = if socket_addr.is_ipv6() { socket2::Domain::IPV6 } else { socket2::Domain::IPV4 };
        let socket = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;

        socket.set_reuse_address(true)?;
        #[cfg(unix)]
        socket.set_reuse_port(true)?;
        socket.set_nonblocking(true)?;

        let keepalive =
            socket2::TcpKeepalive::new().with_time(std::time::Duration::from_secs(60)).with_interval(std::time::Duration::from_secs(10));
        let _ = socket.set_tcp_keepalive(&keepalive);

        socket.bind(&socket_addr.into())?;
        socket.listen(4096)?;

        let std_listener: std::net::TcpListener = socket.into();
        let listener = tokio::net::TcpListener::from_std(std_listener)?;
        Ok(listener)
    }
}

impl FuseRContext {
    pub(crate) fn new(req: Request<Body>) -> Self {
        Self {
            req,
            data: Arc::new(Mutex::new(HashMap::new())),
            res_status: None,
            res_body: None,
            res_backtrace: None,
            res_location: None,
            res_source: FuseResSource::new(""),

            response: None,
            body: None,
        }
    }

    #[inline(never)]
    pub async fn res_handle(
        &mut self,
        precondition: Arc<Vec<FuseHandler>>,
        defer: FuseHandler,
        handlers: Arc<Vec<FuseHandler>>,
        endpoint_key: &'static str,
    ) -> Response {
        let mut break_next = false;

        for (i, h) in precondition.iter().enumerate() {
            match h(self).await {
                Ok((status, body)) => {
                    if !status.is_success() {
                        break_next = true;
                        self.res_status = Some(status);
                        self.res_body = Some(body);
                        self.res_source = FuseResSource { name: "precondition", handler_index: i, endpoint_key };
                    }
                }
                Err((status, body)) => {
                    break_next = true;
                    self.res_status = Some(status);
                    self.res_body = Some(body.clone());
                    if self.res_backtrace.is_none() {
                        self.res_backtrace = Some(Arc::new(Backtrace::force_capture()));
                    }
                    self.res_source = FuseResSource { name: "precondition", handler_index: i, endpoint_key };
                }
            }

            if break_next {
                break;
            }
        }

        if !break_next {
            for (i, h) in handlers.iter().enumerate() {
                match h(self).await {
                    Ok((status, body)) => {
                        self.res_status = Some(status);
                        self.res_body = Some(body);
                        self.res_source = FuseResSource { name: "handler", handler_index: i, endpoint_key };

                        if !status.is_success() {
                            break;
                        }
                    }
                    Err((status, body)) => {
                        self.res_status = Some(status);
                        self.res_body = Some(body.clone());
                        if self.res_backtrace.is_none() {
                            self.res_backtrace = Some(Arc::new(Backtrace::force_capture()));
                        }
                        self.res_source = FuseResSource { name: "handler", handler_index: i, endpoint_key };

                        break;
                    }
                }
            }
        }

        match defer(self).await {
            Ok((status, body)) => {
                self.res_status = Some(status);
                self.res_body = Some(body);
                self.res_source = FuseResSource { name: "defer", handler_index: 0, endpoint_key };
            }
            Err((status, body)) => {
                self.res_status = Some(status);
                self.res_body = Some(body.clone());
                if self.res_backtrace.is_none() {
                    self.res_backtrace = Some(Arc::new(Backtrace::force_capture()));
                }
                self.res_source = FuseResSource { name: "defer", handler_index: 0, endpoint_key };
            }
        }

        if let (Some(status), Some(body)) = (self.res_status, &self.res_body)
            && self.response.is_none()
        {
            if let Some(html) = body.downcast_ref::<FuseHtml>() {
                self.response = Some((status, axum::response::Html(html.0.clone())).into_response());
            } else if let Some(text) = body.downcast_ref::<String>() {
                self.response = Some((status, text.clone()).into_response());
            } else if let Some(text) = body.downcast_ref::<&'static str>() {
                self.response = Some((status, (*text).to_string()).into_response());
            } else if let Some(json) = body.downcast_ref::<serde_json::Value>() {
                self.response = Some((status, axum::Json(json.clone())).into_response());
            } else if let Some(bytes) = body.downcast_ref::<Vec<u8>>() {
                self.response = Some((status, bytes.clone()).into_response());
            }
        }

        self.response.take().unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
    }

    pub fn body_text(&self) -> String {
        if let Some(body) = &self.res_body {
            if let Some(h) = body.downcast_ref::<FuseHtml>() {
                return h.0.clone();
            }
            if let Some(s) = body.downcast_ref::<String>() {
                return s.clone();
            }
            if let Some(s) = body.downcast_ref::<&'static str>() {
                return (*s).to_string();
            }
            if let Some(e) = body.downcast_ref::<sqlx::Error>() {
                return e.to_string();
            }
        }
        "".to_string()
    }

    pub fn is_db_decode_error(&self) -> bool {
        if let Some(body) = &self.res_body
            && let Some(e) = body.downcast_ref::<sqlx::Error>()
        {
            return matches!(e, sqlx::Error::ColumnDecode { .. });
        }
        false
    }

    pub fn backtrace_text(&self) -> String {
        if let Some(bt) = &self.res_backtrace {
            let bt_str = format!("{}", bt);
            return clog::clean_stacktrace(&bt_str);
        }
        "".to_string()
    }

    #[inline(never)]
    pub fn backtrace_json(&self) -> serde_json::Value {
        let mut frames = Vec::new();

        if let Some(loc) = self.res_location {
            let mut frame_map = serde_json::Map::new();
            frame_map.insert("fn".to_string(), serde_json::json!("(caller)"));
            frame_map.insert("at".to_string(), serde_json::json!(format!("{}:{}", loc.file(), loc.line())));
            frames.push(serde_json::Value::Object(frame_map));
        }

        if let Some(bt) = &self.res_backtrace {
            let bt_str = format!("{:#?}", bt);
            let mut bt_frames = Vec::new();

            // 1. Try to parse the "raw" list format: { fn: "...", file: "...", line: ... }
            if bt_str.contains("{ fn: \"") {
                for frame_block in bt_str.split("{ fn: \"") {
                    let frame_block = frame_block.trim();
                    if frame_block.is_empty() || frame_block.starts_with("Backtrace") {
                        continue;
                    }

                    let mut frame_map = serde_json::Map::new();
                    if let Some(fn_end) = frame_block.find('\"') {
                        frame_map.insert("fn".to_string(), serde_json::json!(&frame_block[..fn_end]));

                        if let Some(file_start) = frame_block.find("file: \"") {
                            let file_str = &frame_block[file_start + 7..];
                            if let Some(file_end) = file_str.find('\"') {
                                let file_path = &file_str[..file_end];

                                if let Some(line_start) = file_str.find("line: ") {
                                    let line_str = &file_str[line_start + 6..];
                                    let line_end = line_str.find(|c: char| !c.is_numeric()).unwrap_or(line_str.len());
                                    let line_num = &line_str[..line_end];
                                    frame_map.insert("at".to_string(), serde_json::json!(format!("{}:{}", file_path, line_num)));
                                } else {
                                    frame_map.insert("at".to_string(), serde_json::json!(file_path));
                                }
                            }
                        }
                    }

                    if !frame_map.is_empty() {
                        bt_frames.push(serde_json::Value::Object(frame_map));
                    }
                }
            }

            // 2. Fallback to the multi-line "at " format
            if bt_frames.is_empty() {
                let mut current_frame: Option<serde_json::Map<String, serde_json::Value>> = None;
                for line in bt_str.lines() {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }

                    if let Some(stripped) = line.strip_prefix("at ") {
                        if let Some(mut frame) = current_frame.take() {
                            frame.insert("at".to_string(), serde_json::json!(stripped.trim()));
                            bt_frames.push(serde_json::Value::Object(frame));
                        }
                    } else {
                        if let Some(frame) = current_frame.take() {
                            bt_frames.push(serde_json::Value::Object(frame));
                        }

                        let mut frame = serde_json::Map::new();
                        frame.insert("fn".to_string(), serde_json::json!(line));
                        current_frame = Some(frame);
                    }
                }
                if let Some(frame) = current_frame {
                    bt_frames.push(serde_json::Value::Object(frame));
                }
            }

            let mut first_rmod_idx = None;
            let mut last_relevant_idx = None;

            for (i, frame) in bt_frames.iter().enumerate() {
                if let Some(obj) = frame.as_object()
                    && let Some(f_name) = obj.get("fn").and_then(|v| v.as_str())
                    && f_name.contains("rmod::")
                {
                    if first_rmod_idx.is_none() {
                        first_rmod_idx = Some(i);
                    }
                    last_relevant_idx = Some(i);
                }
            }

            if let Some(start) = first_rmod_idx {
                let end = last_relevant_idx.unwrap_or(start);
                for frame in bt_frames.iter().take(end + 1).skip(start) {
                    frames.push(frame.clone());
                }
            }
        }

        serde_json::json!(frames)
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, serde_path_to_error::Error<serde_json::Error>> {
        let bytes = self.body.as_deref().unwrap_or(&[]);
        let mut de = serde_json::Deserializer::from_slice(bytes);
        serde_path_to_error::deserialize(&mut de)
    }

    pub fn json_parse<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        self.json::<T>().map_err(|e| {
            let msg_str = e.to_string();
            let msg = msg_str.split(" at line ").next().unwrap_or(&msg_str);
            let msg = msg.split(" at column ").next().unwrap_or(msg);
            msg.to_string()
        })
    }

    pub fn query(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if let Some(query) = self.req.uri().query()
            && !query.is_empty()
        {
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let mut kv = pair.splitn(2, '=');
                if let Some(k) = kv.next() {
                    let v = kv.next().unwrap_or("");
                    let k = k.replace('+', " ");
                    let v = v.replace('+', " ");
                    let k = percent_decode_str(&k).decode_utf8_lossy().to_string();
                    let v = percent_decode_str(&v).decode_utf8_lossy().to_string();
                    map.insert(k, v);
                }
            }
        }
        map
    }

    pub fn set<T: Send + Sync + 'static>(&self, key: &str, value: T) {
        let mut data = self.data.lock().unwrap_or_else(|p| p.into_inner());
        data.insert(key.to_string(), Arc::new(value));
    }

    pub fn get<T: Send + Sync + 'static>(&self, key: &str) -> Option<Arc<T>> {
        let data = self.data.lock().unwrap_or_else(|p| p.into_inner());
        data.get(key)?.clone().downcast::<T>().ok()
    }

    pub fn set_user_uid(&mut self, user_uid: impl Into<String>) {
        crate::clog::set_user_uid(user_uid);
    }

    pub fn set_partner_uid(&mut self, partner_uid: impl Into<String>) {
        crate::clog::set_partner_uid(partner_uid);
    }

    fn update_location_and_backtrace(&mut self, status: StatusCode, location: &'static std::panic::Location<'static>) {
        let is_new_err = status.is_client_error() || status.is_server_error();
        let was_prev_err = self.res_status.map(|s| s.is_client_error() || s.is_server_error()).unwrap_or(false);

        if self.res_location.is_none() || (is_new_err && !was_prev_err) {
            self.res_location = Some(location);
            if is_new_err {
                self.res_backtrace = Some(Arc::new(Backtrace::force_capture()));
            }
        }
        self.res_status = Some(status);
    }

    #[inline(never)]
    #[track_caller]
    pub fn html(&mut self, status: StatusCode, body: impl Into<String>) -> FuseResult {
        let loc = std::panic::Location::caller();
        self.update_location_and_backtrace(status, loc);
        Ok((status, Arc::new(FuseHtml(body.into()))))
    }

    #[inline(never)]
    #[track_caller]
    pub fn ok<T: Send + Sync + 'static>(&mut self, status: StatusCode, body: T) -> FuseResult {
        let loc = std::panic::Location::caller();
        self.update_location_and_backtrace(status, loc);
        Ok((status, Arc::new(body)))
    }

    #[inline(never)]
    #[track_caller]
    pub fn err<T: Send + Sync + 'static>(&mut self, status: StatusCode, body: T) -> FuseResult {
        let loc = std::panic::Location::caller();
        self.update_location_and_backtrace(status, loc);
        Err((status, Arc::new(body)))
    }

    #[inline(never)]
    #[track_caller]
    pub fn ok_val<T: Send + Sync + 'static>(&mut self, status: StatusCode, body: T) -> (StatusCode, Arc<dyn Any + Send + Sync>) {
        let loc = std::panic::Location::caller();
        self.update_location_and_backtrace(status, loc);
        (status, Arc::new(body))
    }

    #[inline(never)]
    #[track_caller]
    pub fn err_val<T: Send + Sync + 'static>(&mut self, status: StatusCode, body: T) -> (StatusCode, Arc<dyn Any + Send + Sync>) {
        let loc = std::panic::Location::caller();
        self.update_location_and_backtrace(status, loc);
        (status, Arc::new(body))
    }
}

#[cfg(test)]
mod fuse_html_tests {
    use super::*;

    fn dummy_defer(ctx: &mut FuseRContext) -> BoxFuture<'_, FuseResult> {
        Box::pin(async move {
            let status = ctx.res_status.unwrap_or(StatusCode::OK);
            let body = ctx.res_body.clone().unwrap_or_else(|| Arc::new(()));
            Ok((status, body))
        })
    }

    #[tokio::test]
    async fn test_plain_string_starting_with_lt_is_not_sniffed_as_html() {
        let req = Request::builder().uri("/test").body(Body::empty()).unwrap();
        let mut ctx = FuseRContext::new(req);
        let handlers: Vec<FuseHandler> =
            vec![|c: &mut FuseRContext| Box::pin(async move { c.ok(StatusCode::OK, "<script>alert(1)</script>".to_string()) })];
        let res = ctx.res_handle(Arc::new(vec![]), dummy_defer, Arc::new(handlers), "GET /test").await;
        let ct = res.headers().get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
        assert!(ct.starts_with("text/plain"), "expected text/plain, got '{}'", ct);
    }

    #[tokio::test]
    async fn test_fuse_html_returns_text_html() {
        let req = Request::builder().uri("/page").body(Body::empty()).unwrap();
        let mut ctx = FuseRContext::new(req);
        let handlers: Vec<FuseHandler> = vec![|c: &mut FuseRContext| Box::pin(async move { c.html(StatusCode::OK, "<h1>Hello</h1>") })];
        let res = ctx.res_handle(Arc::new(vec![]), dummy_defer, Arc::new(handlers), "GET /page").await;
        let ct = res.headers().get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
        assert!(ct.starts_with("text/html"), "expected text/html, got '{}'", ct);
    }
}
