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
use tokio::time::{Duration, sleep};

#[tokio::test]
async fn test_cache() {
    let group = "test_group";
    let ttl = "1s";
    let max_capacity = 10;

    // Initialize cache group natively supporting String types
    add_group_ttl::<String>(group, ttl, max_capacity);

    let key = "test_key";
    let val = "test_value".to_string();

    // Store key value pairs
    put_ttl::<String>(group, key, val.clone()).await;

    // Successfully retrieve the cached parameter
    let retrieved = get_ttl::<String>(group, key).await;
    assert_eq!(retrieved, Some(val), "The cached string match correctly");

    // Undefined key triggers None internally
    let missing_key = get_ttl::<String>(group, "not_present").await;
    assert_eq!(missing_key, None, "Should not return undefined keys");

    // Expire cache correctly
    sleep(Duration::from_millis(1200)).await;
    let expired = get_ttl::<String>(group, key).await;
    assert_eq!(expired, None, "The key should expire safely after the configured TTL terminates");
}

#[tokio::test]
async fn test_cache_unlimited_capacity() {
    let group = "test_group_unlimited";
    let ttl = "10m"; // long duration

    // Initialize group with no capacity constraints (-1) on a numeric u64 cache
    add_group_ttl::<u64>(group, ttl, -1);

    put_ttl::<u64>(group, "number", 42).await;

    let output = get_ttl::<u64>(group, "number").await;
    assert_eq!(output, Some(42), "Retrieved number from numeric cache group succeeds");
}

#[tokio::test]
async fn test_cache_ttl_reset() {
    let group = "test_group_ttl";
    let ttl = "1s";

    add_group_ttl::<String>(group, ttl, 10);

    let key = "the_key";

    // T = 0ms: Put value A
    put_ttl::<String>(group, key, "value_A".to_string()).await;

    // T = 800ms
    sleep(Duration::from_millis(800)).await;

    // Check it's still there
    let val = get_ttl::<String>(group, key).await;
    assert_eq!(val, Some("value_A".to_string()));

    // Put value B over the same key, which should reset the 1s TTL timer
    put_ttl::<String>(group, key, "value_B".to_string()).await;

    // T = 1300ms (500ms since Put B, 1300ms since Put A)
    // If the timer didn't reset, it would be dead (1300ms > 1s TTL)
    sleep(Duration::from_millis(500)).await;
    let val_b = get_ttl::<String>(group, key).await;
    assert_eq!(val_b, Some("value_B".to_string()));

    // T = 2000ms (1200ms since Put B)
    // Should now definitively be dead
    sleep(Duration::from_millis(700)).await;
    let val_c = get_ttl::<String>(group, key).await;
    assert_eq!(val_c, None);
}

#[tokio::test]
async fn test_cache_exp() {
    let group = "test_custom_exp";
    add_group_exp::<String>(group, 10);

    // Put key1 with 1s TTL
    put_exp::<String>(group, "key1", "val1".to_string(), "1s").await;
    // Put key2 with 3s TTL
    put_exp::<String>(group, "key2", "val2".to_string(), "3s").await;

    // Wait for 1.2s
    sleep(Duration::from_millis(1200)).await;

    // key1 should be expired
    let val1 = get_exp::<String>(group, "key1").await;
    assert_eq!(val1, None, "key1 should be expired");

    // key2 should STILL be alive since it had 3s TTL
    let val2 = get_exp::<String>(group, "key2").await;
    assert_eq!(val2, Some("val2".to_string()), "key2 should still be alive");

    // Wait for another 2s (Total 3.2s)
    sleep(Duration::from_millis(2000)).await;

    // key2 should now be expired
    let val2_expired = get_exp::<String>(group, "key2").await;
    assert_eq!(val2_expired, None, "key2 should be expired now");
}

#[tokio::test]
async fn test_cache_ttl_and_exp_registry_isolation_and_invalidation() {
    let shared_name = "shared_registry_test_group";
    add_group_ttl::<String>(shared_name, "10m", 100);
    add_group_exp::<String>(shared_name, 100);

    put_ttl::<String>(shared_name, "k1", "from_ttl".to_string()).await;
    put_exp::<String>(shared_name, "k1", "from_exp".to_string(), "10m").await;

    assert_eq!(get_ttl::<String>(shared_name, "k1").await, Some("from_ttl".to_string()));
    assert_eq!(get_exp::<String>(shared_name, "k1").await, Some("from_exp".to_string()));

    // Invalidate individual key
    invalidate_ttl::<String>(shared_name, "k1").await;
    assert_eq!(get_ttl::<String>(shared_name, "k1").await, None);
    assert_eq!(get_exp::<String>(shared_name, "k1").await, Some("from_exp".to_string()));

    // Invalidate all in EXP
    put_exp::<String>(shared_name, "k2", "v2".to_string(), "10m").await;
    invalidate_all_exp::<String>(shared_name);
    assert_eq!(get_exp::<String>(shared_name, "k1").await, None);
    assert_eq!(get_exp::<String>(shared_name, "k2").await, None);

    // Single-flight get_or_try_insert_ttl and get_or_try_insert_exp
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c1 = calls.clone();
    let v1 = get_or_try_insert_ttl::<String, String, _>(shared_name, "sf", async move {
        c1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("computed".to_string())
    })
    .await
    .unwrap();
    let c2 = calls.clone();
    let v2 = get_or_try_insert_ttl::<String, String, _>(shared_name, "sf", async move {
        c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("should_not_run".to_string())
    })
    .await
    .unwrap();
    assert_eq!(v1, "computed");
    assert_eq!(v2, "computed");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let ve =
        get_or_try_insert_exp::<String, String, _>(shared_name, "sf_exp", "10m", async { Ok("exp_computed".to_string()) }).await.unwrap();
    assert_eq!(ve, "exp_computed");

    // Remove groups
    assert!(remove_group_ttl(shared_name));
    assert!(!remove_group_ttl(shared_name));
    assert!(remove_group_exp(shared_name));
    assert!(!remove_group_exp(shared_name));
}
