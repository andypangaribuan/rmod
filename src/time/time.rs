/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

pub use chrono::Duration as ChronoDuration;
use chrono::SecondsFormat;
pub use chrono::{self, DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use std::time::Instant;
pub use tokio::time::Duration;

pub fn to_rfc3339(dt: DateTime<Utc>) -> String {
    if let Some(tz) = crate::store::get_timezone().and_then(|tz_str| tz_str.parse::<Tz>().ok()) {
        return dt.with_timezone(&tz).to_rfc3339_opts(SecondsFormat::Secs, false);
    }

    dt.to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn to_rfc3339_full(dt: DateTime<Utc>) -> String {
    if let Some(tz) = crate::store::get_timezone().and_then(|tz_str| tz_str.parse::<Tz>().ok()) {
        return dt.with_timezone(&tz).to_rfc3339();
    }

    dt.to_rfc3339()
}

pub fn format(dt: DateTime<Utc>, format: &str) -> String {
    if let Some(tz) = crate::store::get_timezone().and_then(|tz_str| tz_str.parse::<Tz>().ok()) {
        return dt.with_timezone(&tz).format(format).to_string();
    }

    dt.format(format).to_string()
}

/// Fallible version of `format` that returns `Err` instead of panicking on invalid strftime specifiers.
pub fn try_format(dt: DateTime<Utc>, format: &str) -> Result<String, std::fmt::Error> {
    use std::fmt::Write;
    let mut out = String::new();
    if let Some(tz) = crate::store::get_timezone().and_then(|tz_str| tz_str.parse::<Tz>().ok()) {
        write!(&mut out, "{}", dt.with_timezone(&tz).format(format))?;
    } else {
        write!(&mut out, "{}", dt.format(format))?;
    }
    Ok(out)
}

pub fn from_rfc3339(rfc3339: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(rfc3339).map(|dt| dt.with_timezone(&Utc))
}

pub fn now() -> DateTime<Utc> {
    Utc::now()
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn now_us() -> i64 {
    Utc::now().timestamp_micros()
}

pub fn now_tz() -> DateTime<Tz> {
    let tz = crate::store::get_timezone().and_then(|tz_str| tz_str.parse::<Tz>().ok()).unwrap_or(Tz::UTC);
    Utc::now().with_timezone(&tz)
}

pub fn instant_now() -> Instant {
    Instant::now()
}

pub fn is_timezone_utc() -> bool {
    let tz = crate::store::get_timezone().unwrap_or_default();
    tz.is_empty() || tz.eq_ignore_ascii_case("utc")
}

pub fn get_duration<T: TimeZone>(time: DateTime<T>) -> Duration {
    (now() - time.with_timezone(&Utc)).to_std().unwrap_or(Duration::from_secs(0))
}

pub trait ToDuration {
    fn to_duration(&self) -> Duration;
}

impl ToDuration for Duration {
    fn to_duration(&self) -> Duration {
        *self
    }
}

impl ToDuration for &str {
    fn to_duration(&self) -> Duration {
        to_duration(self)
    }
}

impl ToDuration for String {
    fn to_duration(&self) -> Duration {
        to_duration(self)
    }
}

pub async fn sleep<T: ToDuration>(duration: T) {
    tokio::time::sleep(duration.to_duration()).await;
}

/// An invalid text gives zero, with a warning in the pod log. Use `try_to_duration` to handle it in the code.
pub fn to_duration(duration: &str) -> Duration {
    let delta = to_delta(duration);
    let ms = delta.num_milliseconds();
    if ms < 0 { Duration::from_secs(0) } else { Duration::from_millis(ms as u64) }
}

/// Fallible version of `to_duration`. Returns `Err` on invalid format, overflow, or negative values.
pub fn try_to_duration(duration: &str) -> Result<Duration, String> {
    let delta = try_to_delta(duration)?;
    delta.to_std().map_err(|_| format!("Duration cannot be negative: '{}'", duration))
}

/// An invalid text gives zero, with a warning in the pod log. Use `try_to_delta` to handle it in the code.
pub fn to_delta(duration: &str) -> TimeDelta {
    try_to_delta(duration).unwrap_or_else(|e| {
        eprintln!("[time][WARN] {:?}, using zero", e);
        TimeDelta::zero()
    })
}

/// Fallible version of `to_delta`. Supports case-insensitive units, rejects double signs (e.g. `"--10s"`),
/// and safely handles integer/negation overflow without panicking.
pub fn try_to_delta(duration: &str) -> Result<TimeDelta, String> {
    let trimmed = duration.trim();
    if trimmed.is_empty() {
        return Err("Duration string cannot be empty".to_string());
    }

    let (body, is_neg) = if let Some(stripped) = trimmed.strip_prefix('-') {
        (stripped.trim_start(), true)
    } else if let Some(stripped) = trimmed.strip_prefix('+') {
        (stripped.trim_start(), false)
    } else {
        (trimmed, false)
    };

    if body.is_empty() || body.starts_with('-') || body.starts_with('+') {
        return Err(format!("Invalid duration sign in '{}'", duration));
    }

    let lower = body.to_ascii_lowercase();
    let mut val_str = body;
    let mut unit = "s";

    // Longest to shortest to avoid partial matches on trailing 's'
    let suffixes = [
        ("ms", "milliseconds"),
        ("ms", "millisecond"),
        ("s", "seconds"),
        ("s", "second"),
        ("m", "minutes"),
        ("m", "minute"),
        ("h", "hours"),
        ("h", "hour"),
        ("d", "days"),
        ("d", "day"),
        ("ms", "ms"),
        ("s", "s"),
        ("m", "m"),
        ("h", "h"),
        ("d", "d"),
    ];

    for (u, suf) in suffixes {
        if lower.ends_with(suf) {
            val_str = body[..body.len() - suf.len()].trim_end();
            unit = u;
            break;
        }
    }

    let val = val_str.parse::<i64>().map_err(|e| format!("Invalid duration number in '{}': {}", duration, e))?;

    let delta = match unit {
        "ms" => TimeDelta::try_milliseconds(val),
        "s" => TimeDelta::try_seconds(val),
        "m" => TimeDelta::try_minutes(val),
        "h" => TimeDelta::try_hours(val),
        "d" => TimeDelta::try_days(val),
        _ => TimeDelta::try_seconds(val),
    }
    .ok_or_else(|| format!("Duration overflow in '{}'", duration))?;

    if is_neg {
        TimeDelta::zero().checked_sub(&delta).ok_or_else(|| format!("Duration negation overflow in '{}'", duration))
    } else {
        Ok(delta)
    }
}
