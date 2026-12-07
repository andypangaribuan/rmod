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
use futures_util::future::BoxFuture;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{MissedTickBehavior, interval};

struct Job {
    name: String,
    duration: Duration,
    handler: fn() -> BoxFuture<'static, ()>,
    is_every: bool,
    zero_start: bool,
}

static JOBS: OnceLock<Mutex<Vec<Job>>> = OnceLock::new();

fn get_jobs() -> &'static Mutex<Vec<Job>> {
    JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn add(name: &str, duration: &str, handler: fn() -> BoxFuture<'static, ()>, is_every: bool, zero_start: bool) {
    let mut jobs = get_jobs().lock().unwrap_or_else(|p| p.into_inner());
    let duration = crate::time::to_duration(duration);
    jobs.push(Job { name: name.to_string(), duration, handler, is_every, zero_start });
}

async fn run_job_handler(name: String, handler: fn() -> BoxFuture<'static, ()>) {
    let trace_id = crate::uid::new();
    let endpoint_uid = crate::uid::new();

    let clog_config = clog::get_config();
    let service_name = clog_config.map(|c| c.service_name.clone()).unwrap_or_default();
    let env_name = clog_config.map(|c| c.environment.clone()).unwrap_or_default();
    let is_excluded = clog_config.map(|c| c.exclusion_routes.iter().any(|r| !r.is_empty() && name.contains(r))).unwrap_or(false);

    let log_ctx = clog::Context {
        trace_id: trace_id.clone(),
        parent_uid: None,
        user_uid: None,
        partner_uid: None,
        endpoint_uid: endpoint_uid.clone(),
        service_name: service_name.clone(),
        env_name: env_name.clone(),
    };

    if !is_excluded && clog_config.is_some() {
        let (pod_ip, node_name) = clog::pod_info();
        let info_map = serde_json::json!({
            "pod_ip": pod_ip,
            "node_name": node_name,
        });

        let start_payload = serde_json::json!({
            "job_name": name,
        })
        .to_string();

        let start_now_us = crate::time::now_us();

        clog::push_log(clog::LogEntry {
            uid: endpoint_uid.clone(),
            timestamp_unix_us: start_now_us,
            env_name: env_name.clone(),
            service_name: service_name.clone(),
            trace_id: trace_id.clone(),
            parent_uid: String::new(),
            log_type: "JOB_EXECUTION_START".to_string(),
            user_uid: String::new(),
            partner_uid: String::new(),
            action_name: name.clone(),
            duration_ms: 0,
            status_code: 200,
            payload_json: start_payload,
            pod_name: clog::pod_name(),
            info_json: info_map.to_string(),
        });
    }

    let start_time = std::time::Instant::now();
    // Invoke `(handler)()` inside `tokio::spawn` so synchronous panics inside the handler constructor
    // are isolated and never kill the scheduler task.
    let join_res = tokio::spawn(async move { clog::LOG_CTX.scope(std::cell::RefCell::new(log_ctx), (handler)()).await }).await;
    let duration_ms = i32::try_from(start_time.elapsed().as_millis()).unwrap_or(i32::MAX);

    let (status_code, error_msg, stacktrace) = match join_res {
        Ok(()) => (200, None, None),
        Err(e) => {
            let st = if !is_excluded && clog_config.is_some() {
                let bt = std::backtrace::Backtrace::force_capture();
                let bt_str = format!("{}", bt);
                let clean_st = clog::clean_stacktrace(&bt_str);
                if !clean_st.trim().is_empty() { Some(clean_st) } else { None }
            } else {
                None
            };
            if e.is_panic() {
                let panic_payload = e.into_panic();
                let msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    format!("Job panicked: {}", s)
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    format!("Job panicked: {}", s)
                } else {
                    "Job panicked".to_string()
                };
                tracing::error!("Background job '{}' {}", name, msg);
                (500, Some(msg), st)
            } else {
                (500, Some(e.to_string()), st)
            }
        }
    };

    if !is_excluded && clog_config.is_some() {
        let mut payload_map = serde_json::json!({
            "job_name": name,
            "error": error_msg,
        });

        if let Some(st) = stacktrace {
            payload_map["stacktrace"] = serde_json::Value::String(st);
        }

        let (pod_ip, node_name) = clog::pod_info();
        let info_map = serde_json::json!({
            "pod_ip": pod_ip,
            "node_name": node_name,
        });

        let payload_json = payload_map.to_string();
        let now_us = crate::time::now_us();

        clog::push_log(clog::LogEntry {
            uid: crate::uid::new(),
            timestamp_unix_us: now_us,
            env_name,
            service_name,
            trace_id,
            parent_uid: endpoint_uid,
            log_type: "JOB_EXECUTION_FINISH".to_string(),
            user_uid: String::new(),
            partner_uid: String::new(),
            action_name: name,
            duration_ms,
            status_code,
            payload_json,
            pod_name: clog::pod_name(),
            info_json: info_map.to_string(),
        });
    }
}

pub fn start() {
    crate::util::lifecycle::start();
    let jobs = {
        let mut jobs_lock = get_jobs().lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *jobs_lock)
    };

    for job in jobs {
        if job.duration.is_zero() {
            tracing::error!("Skipping background job '{}' because duration is zero or invalid", job.name);
            continue;
        }

        tokio::spawn(async move {
            let mut shutdown_rx = crate::util::lifecycle::subscribe_watch();
            if *shutdown_rx.borrow() {
                return;
            }

            if job.zero_start {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let now_ns = now.as_nanos();
                let minute_ns = 60_000_000_000u128;
                let next_ns = ((now_ns / minute_ns) + 1) * minute_ns;
                let delay_ns = (next_ns - now_ns) as u64;

                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => return,
                    _ = tokio::time::sleep(Duration::from_nanos(delay_ns)) => {}
                }
            }

            if job.is_every {
                let mut interval = interval(job.duration);
                interval.set_missed_tick_behavior(MissedTickBehavior::Skip);

                loop {
                    tokio::select! {
                        biased;
                        _ = shutdown_rx.changed() => break,
                        _ = interval.tick() => {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                            run_job_handler(job.name.clone(), job.handler).await;
                        }
                    }
                }
            } else {
                loop {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    run_job_handler(job.name.clone(), job.handler).await;

                    tokio::select! {
                        biased;
                        _ = shutdown_rx.changed() => break,
                        _ = tokio::time::sleep(job.duration) => {}
                    }
                }
            }
        });
    }
}
