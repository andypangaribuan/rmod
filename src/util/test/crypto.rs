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
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;

#[test]
fn test_it_works() {
    let key_b64 = STANDARD.encode("this-is-a-32-byte-secret-key-123");
    let iv_b64 = STANDARD.encode("12-byte-iv--");
    let data = b"hello world";

    let encrypted = encrypt(data, &key_b64, &iv_b64).unwrap();
    let decrypted = decrypt(&encrypted, &key_b64, &iv_b64).unwrap();

    let decrypted_str = String::from_utf8(decrypted).expect("Invalid UTF-8 sequence");

    println!("encrypted: {}", encrypted);
    println!("decrypted: {}", decrypted_str);

    let timenow = Utc::now();
    println!("Timestamp (secs)   : {}", timenow.timestamp());
    println!("Timestamp (millis) : {}", timenow.timestamp_millis());
    println!("Timestamp (nanos)  : {}", timenow.timestamp_nanos_opt().unwrap());

    println!("Timestamp (second) : {}", timenow.format("%Y-%m-%dT%H:%M:%S%.9f%:z"));
    println!("Timestamp (rfc3339): {}", timenow.to_rfc3339());
    println!("Timestamp (secs)   : {}", timenow.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    println!("Timestamp (millis) : {}", timenow.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    println!("Timestamp (micros) : {}", timenow.to_rfc3339_opts(chrono::SecondsFormat::Micros, true));
    println!("Timestamp (nanos)  : {}", timenow.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true));

    assert_eq!(data, decrypted_str.as_bytes());
}

#[test]
fn test_raw_it_works() {
    let key = "this-is-a-32-byte-secret-key-123";
    let iv = "12-byte-iv--";
    let data = b"hello world";

    let encrypted = encrypt_raw(data, key, iv).unwrap();
    let decrypted = decrypt_raw(&encrypted, key, iv).unwrap();

    let decrypted_str = String::from_utf8(decrypted).expect("Invalid UTF-8 sequence");

    println!("encrypted: {}", encrypted);
    println!("decrypted: {}", decrypted_str);

    assert_eq!(data, decrypted_str.as_bytes());
}

#[test]
fn test_encrypt_bytes_it_works() {
    let key = b"this-is-a-32-byte-secret-key-123";
    let iv = b"12-byte-iv--";
    let data = b"hello world";

    let encrypted = encrypt_bytes(data, key, iv).unwrap();
    let decrypted = decrypt_bytes(&encrypted, key, iv).unwrap();

    let decrypted_str = String::from_utf8(decrypted).expect("Invalid UTF-8 sequence");

    println!("encrypted: {}", encrypted);
    println!("decrypted: {}", decrypted_str);

    assert_eq!(data, decrypted_str.as_bytes());
}

#[test]
fn test_encrypt_as_bytes_it_works() {
    let key = b"this-is-a-32-byte-secret-key-123";
    let iv = b"12-byte-iv--";
    let data = b"hello world";

    let encrypted = encrypt_as_bytes(data, key, iv).unwrap();
    let decrypted = decrypt_from_bytes(&encrypted, key, iv).unwrap();

    let decrypted_str = String::from_utf8(decrypted).expect("Invalid UTF-8 sequence");

    println!("encrypted (bytes): {:?}", encrypted);
    println!("decrypted: {}", decrypted_str);

    assert_eq!(data, decrypted_str.as_bytes());
}

#[test]
fn test_argon2id() {
    let password = "my-secret-password";
    let hash = argon2id_hash(password, None).unwrap();
    println!("hash: {}", hash);

    assert!(argon2id_match(password, &hash).unwrap());
    assert!(!argon2id_match("wrong-password", &hash).unwrap());
}

#[test]
fn test_argon2id_with_salt() {
    let password = "my-secret-password";
    let salt = b"some-salt-123456";
    let hash = argon2id_hash(password, Some(salt)).unwrap();
    println!("hash with salt: {}", hash);

    assert!(argon2id_match(password, &hash).unwrap());
    assert!(hash.contains("$argon2id$v=19$m=30720,t=6,p=3$"));
}

#[test]
fn test_encrypt_iv_length() {
    let key = "12345678901234567890123456789012";
    let iv_12 = "123456789012";
    let iv_16 = "1234567890123456";

    let res_12 = encrypt_raw(b"test", key, iv_12);
    assert!(res_12.is_ok());

    // This is expected to fail or panic
    let res_16 = encrypt_raw(b"test", key, iv_16);
    assert!(res_16.is_err());
}

#[test]
fn test_encrypt_decrypt_aead_random_nonce_and_tamper_detection() {
    let key = b"this-is-a-32-byte-secret-key-123";
    let key_b64 = STANDARD.encode(key);
    let data = b"sensitive financial payload";

    let ct1 = encrypt_aead(data, &key_b64).unwrap();
    let ct2 = encrypt_aead(data, &key_b64).unwrap();
    assert_ne!(ct1, ct2, "AEAD must generate a fresh random nonce per encryption");

    assert_eq!(decrypt_aead(&ct1, &key_b64).unwrap(), data);
    assert_eq!(decrypt_aead(&ct2, &key_b64).unwrap(), data);

    // Tampered ciphertext must fail authentication
    let mut raw = STANDARD.decode(&ct1).unwrap();
    let last = raw.len() - 1;
    raw[last] ^= 0x01;
    let tampered = STANDARD.encode(&raw);
    assert!(decrypt_aead(&tampered, &key_b64).is_err());

    // Raw key bytes API
    let bct = encrypt_aead_bytes(data, key).unwrap();
    assert_eq!(decrypt_aead_bytes(&bct, key).unwrap(), data);
    assert!(decrypt_aead_bytes(b"short", key).is_err());
}

#[test]
fn test_argon2id_match_rejects_downgraded_or_extreme_params() {
    // Reject argon2i algorithm
    let fake_argon2i = "$argon2i$v=19$m=30720,t=6,p=3$c29tZS1zYWx0LTEyMzQ1Ng$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    assert!(argon2id_match("pw", fake_argon2i).is_err());

    // Reject older Argon2 version v=16
    let fake_v16 = "$argon2id$v=16$m=30720,t=6,p=3$c29tZS1zYWx0LTEyMzQ1Ng$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    assert!(argon2id_match("pw", fake_v16).is_err());

    // Reject excessive memory DoS hash (m=524288 = 512 MiB > 256 MiB cap)
    let dos_mem = "$argon2id$v=19$m=524288,t=6,p=3$c29tZS1zYWx0LTEyMzQ1Ng$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    assert!(argon2id_match("pw", dos_mem).is_err());

    // Reject too-weak memory (m=1024 < 8 MiB floor)
    let weak_mem = "$argon2id$v=19$m=1024,t=6,p=3$c29tZS1zYWx0LTEyMzQ1Ng$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    assert!(argon2id_match("pw", weak_mem).is_err());
}

/// Services keep these ciphertexts and password hashes in their databases, so data written by an older
/// version must stay readable. The values below were written by rmod v1.0.43 (aes-gcm 0.10, argon2 0.5).
#[test]
fn test_data_from_v1_0_43_stays_readable() {
    let key_b64 = STANDARD.encode("this-is-a-32-byte-secret-key-123");
    let iv_b64 = STANDARD.encode("12-byte-iv--");
    let data = b"stored by an older rmod version";

    let legacy = "bwfrnCapm9SH5/bJO/vNGEZLA3V3tB2UKZLB7JVBs0tjKXgrtrLMYVgXTmgmV00=";
    assert_eq!(decrypt(legacy, &key_b64, &iv_b64).unwrap(), data);
    assert_eq!(encrypt(data, &key_b64, &iv_b64).unwrap(), legacy);

    let aead = "PxZEIXoM10ZdHi+aPIjcglgs41gRHD4DmuA6RXg/FDtqy18HltDLCb63okdoeAgC2jjtwarzqb0S+JE=";
    assert_eq!(decrypt_aead(aead, &key_b64).unwrap(), data);

    let hash = "$argon2id$v=19$m=30720,t=6,p=3$c29tZS1zYWx0LTEyMzQ1Ng$WjWG+sfL2p1STK8yV+NgKMXU8qSHVk7Vvj0tBfVqri4";
    assert!(argon2id_match("my-secret-password", hash).unwrap());
    assert!(!argon2id_match("wrong-password", hash).unwrap());
    assert_eq!(argon2id_hash("my-secret-password", Some(b"some-salt-123456")).unwrap(), hash);
}
