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
use crate::time;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

#[test]
fn test_jwt_encode_decode() {
    let sub = "1234567890".to_string();
    let iss = "rmod".to_string();
    let duration = time::to_delta("1d");
    let secret = "secret";

    let token = encode(sub.clone(), iss.clone(), secret, duration).unwrap();
    let decoded = decode(&token, secret).unwrap();

    println!("token: {}", token);
    println!("decoded: {:#?}", decoded);
    assert_eq!(sub, decoded.sub);
    assert_eq!(iss, decoded.iss);
    assert!(decoded.exp > decoded.iat);
}

#[test]
fn test_jwt_invalid_secret() {
    let sub = "1234567890".to_string();
    let iss = "rmod".to_string();
    let duration = time::to_delta("1d");
    let secret = "secret";
    let wrong_secret = "wrong_secret";

    let token = encode(sub, iss, secret, duration).unwrap();
    let result = decode(&token, wrong_secret);

    assert!(result.is_err());
    assert_eq!(result.err().unwrap(), "invalid signature");
}

#[test]
fn test_jwt_expired() {
    let sub = "1234567890".to_string();
    let iss = "rmod".to_string();
    let duration = time::to_delta("-10s");
    let secret = "secret";

    let token = encode(sub, iss, secret, duration).unwrap();
    let result = decode(&token, secret);

    assert!(result.is_err());
    assert_eq!(result.err().unwrap(), "token expired");
}

#[test]
fn test_jwt_zero_duration_is_expired() {
    let token = encode("u1".to_string(), "rmod".to_string(), "secret", time::to_delta("0s")).unwrap();
    let result = decode(&token, "secret");
    assert_eq!(result.err().as_deref(), Some("token expired"));
}

#[test]
fn test_jwt_rejects_empty_secret() {
    assert!(encode("u1".to_string(), "rmod".to_string(), "", time::to_delta("1h")).is_err());
    assert!(encode("u1".to_string(), "rmod".to_string(), "   ", time::to_delta("1h")).is_err());
    assert!(decode("a.b.c", "").is_err());
    assert!(decode("a.b.c", "   ").is_err());
}

#[test]
fn test_jwt_header_validation_rejects_alg_none_and_crit() {
    let secret = "super-secret-signing-key";
    let payload_b64 = URL_SAFE_NO_PAD.encode(format!(
        r#"{{"sub":"u1","iss":"rmod","iat":{},"exp":{}}}"#,
        Utc::now().timestamp(),
        Utc::now().timestamp() + 3600
    ));

    // alg: none signed with HS256 should still be rejected because header alg != HS256
    let header_none = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let signing_input = format!("{}.{}", header_none, payload_b64);
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(signing_input.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let forged = format!("{}.{}", signing_input, sig);
    assert!(decode(&forged, secret).is_err());

    // crit header must be rejected
    let header_crit = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT","crit":["exp"]}"#);
    let signing_input2 = format!("{}.{}", header_crit, payload_b64);
    let mut mac2 = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac2.update(signing_input2.as_bytes());
    let sig2 = URL_SAFE_NO_PAD.encode(mac2.finalize().into_bytes());
    let with_crit = format!("{}.{}", signing_input2, sig2);
    assert!(decode(&with_crit, secret).is_err());
}

#[test]
fn test_jwt_decode_with_issuer() {
    let secret = "issuer-test-secret";
    let token = encode("user-1".to_string(), "partner-console".to_string(), secret, time::to_delta("1h")).unwrap();
    assert!(decode_with_issuer(&token, secret, "partner-console").is_ok());
    assert!(decode_with_issuer(&token, secret, "partner-dashboard").is_err());
}

#[test]
fn test_jwt_from_v1_0_43_stays_valid() {
    // Written by rmod v1.0.43 (hmac 0.12, sha2 0.10), expires in the year 2126
    let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1c2VyLTEiLCJpc3MiOiJwYXJ0bmVyLWNvbnNvbGUiLCJpYXQiOjE3OTgxNjU3MzcsImV4cCI6NDk1MTc2NTczN30.6mQ4qjMypq2N2cAB08kDhKgD4S0Zn7MYz3eLJ40Z6Iw";
    let claims = decode_with_issuer(token, "stored-token-secret", "partner-console").unwrap();
    assert_eq!((claims.sub.as_str(), claims.iat, claims.exp), ("user-1", 1798165737, 4951765737));
}
