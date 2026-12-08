/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::*;

#[test]
fn test_now() {
    let t1 = Utc::now();
    let t2 = now();
    assert!(t2 >= t1);
}

#[tokio::test]
async fn test_sleep() {
    let start = std::time::Instant::now();
    let duration = Duration::from_millis(100);
    sleep(duration).await;
    let elapsed = start.elapsed();
    assert!(elapsed >= duration);
}

#[tokio::test]
async fn test_sleep_str() {
    let start = std::time::Instant::now();
    sleep("100ms").await;
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(100));
}

#[test]
fn test_to_duration() {
    assert_eq!(to_duration("10s"), Duration::from_secs(10));
    assert_eq!(to_duration("10 second"), Duration::from_secs(10));
    assert_eq!(to_duration("10 seconds"), Duration::from_secs(10));
    assert_eq!(to_duration("10second"), Duration::from_secs(10));
    assert_eq!(to_duration("10seconds"), Duration::from_secs(10));

    assert_eq!(to_duration("100ms"), Duration::from_millis(100));
    assert_eq!(to_duration("100 milliseconds"), Duration::from_millis(100));
    assert_eq!(to_duration("100millisecond"), Duration::from_millis(100));
    assert_eq!(to_duration("100milliseconds"), Duration::from_millis(100));

    assert_eq!(to_duration("5m"), Duration::from_secs(5 * 60));
    assert_eq!(to_duration("5 minute"), Duration::from_secs(5 * 60));
    assert_eq!(to_duration("5minutes"), Duration::from_secs(5 * 60));
    assert_eq!(to_duration("5minute"), Duration::from_secs(5 * 60));

    assert_eq!(to_duration("2h"), Duration::from_secs(2 * 3600));
    assert_eq!(to_duration("2 hours"), Duration::from_secs(2 * 3600));
    assert_eq!(to_duration("2hour"), Duration::from_secs(2 * 3600));
    assert_eq!(to_duration("2hours"), Duration::from_secs(2 * 3600));

    assert_eq!(to_duration("1d"), Duration::from_secs(86400));
    assert_eq!(to_duration("1 days"), Duration::from_secs(86400));
    assert_eq!(to_duration("1day"), Duration::from_secs(86400));
    assert_eq!(to_duration("1days"), Duration::from_secs(86400));

    assert_eq!(to_duration("123"), Duration::from_secs(123)); // default to seconds
    assert_eq!(to_duration(""), Duration::from_secs(0));
    assert_eq!(to_duration("invalid"), Duration::from_secs(0));
    assert_eq!(to_duration("10x"), Duration::from_secs(0)); // suffix 'x' not handled -> "10x" parse u64 fails -> 0
}

#[test]
fn test_try_to_delta_and_try_format() {
    // Case-insensitive suffixes
    assert_eq!(try_to_delta("5M").unwrap(), TimeDelta::minutes(5));
    assert_eq!(try_to_delta("2HOURS").unwrap(), TimeDelta::hours(2));
    assert_eq!(try_to_delta("-10S").unwrap(), TimeDelta::seconds(-10));
    assert_eq!(try_to_delta("+15ms").unwrap(), TimeDelta::milliseconds(15));

    // Reject double signs & overflow without panicking
    assert!(try_to_delta("--10s").is_err());
    assert!(try_to_delta("+-10s").is_err());
    assert!(try_to_delta("").is_err());
    assert!(try_to_delta("9999999999999999999999d").is_err());
    assert_eq!(to_delta("--10s"), TimeDelta::zero());

    // try_to_duration rejects negative values
    assert!(try_to_duration("-5s").is_err());
    assert_eq!(try_to_duration("5M").unwrap(), Duration::from_secs(300));

    // try_format returns Err on invalid strftime specifier instead of panicking
    let dt = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    assert_eq!(try_format(dt, "%Y-%m-%d").unwrap(), "2026-01-02");
    assert!(try_format(dt, "%Q").is_err());
}
