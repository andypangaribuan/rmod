/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

#[cfg(test)]
#[path = "test/jwt.rs"]
mod tests;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{TimeDelta, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::sync::OnceLock;

type HmacSha256 = Hmac<Sha256>;
static ENCODED_HEADER: OnceLock<String> = OnceLock::new();

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub iss: String,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Debug, Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    typ: Option<String>,
    #[serde(default)]
    crit: Option<serde_json::Value>,
}

fn validate_secret(secret: &str) -> Result<(), String> {
    if secret.trim().is_empty() {
        return Err("invalid secret: secret cannot be empty".to_string());
    }
    Ok(())
}

pub fn encode(sub: String, iss: String, secret: &str, duration: TimeDelta) -> Result<String, String> {
    validate_secret(secret)?;

    let timenow = Utc::now();
    let exp_dt = timenow.checked_add_signed(duration).ok_or_else(|| "token expiration timestamp overflow".to_string())?;
    let iat = timenow.timestamp();
    let exp = exp_dt.timestamp();

    let claims = Claims { sub, iss, iat, exp };

    let encoded_header = ENCODED_HEADER.get_or_init(|| {
        let header = serde_json::json!({"alg": "HS256", "typ": "JWT"});
        let header_json = serde_json::to_string(&header).unwrap();
        URL_SAFE_NO_PAD.encode(header_json.as_bytes())
    });

    let payload_json = serde_json::to_string(&claims).map_err(|e| format!("failed to serialize claims: {}", e))?;
    let encoded_payload = URL_SAFE_NO_PAD.encode(payload_json.as_bytes());

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC can take key of any size");
    mac.update(encoded_header.as_bytes());
    mac.update(b".");
    mac.update(encoded_payload.as_bytes());
    let result = mac.finalize();
    let signature = URL_SAFE_NO_PAD.encode(result.into_bytes());

    Ok(format!("{}.{}.{}", encoded_header, encoded_payload, signature))
}

pub fn decode(token: &str, secret: &str) -> Result<Claims, String> {
    validate_secret(secret)?;

    let mut parts = token.split('.');
    let header_part = parts.next().ok_or("invalid token format")?;
    let payload_part = parts.next().ok_or("invalid token format")?;
    let signature_part = parts.next().ok_or("invalid token format")?;
    if parts.next().is_some() {
        return Err("invalid token format".to_string());
    }

    // Strictly validate JWT header (RFC 7515 / RFC 7519)
    let header_bytes = URL_SAFE_NO_PAD.decode(header_part).map_err(|e| format!("invalid header encoding: {}", e))?;
    let header: JwtHeader = serde_json::from_slice(&header_bytes).map_err(|e| format!("failed to parse header: {}", e))?;
    if header.alg != "HS256" {
        return Err(format!("unsupported jwt algorithm: {}", header.alg));
    }
    if let Some(ref typ) = header.typ
        && !typ.eq_ignore_ascii_case("JWT")
    {
        return Err(format!("unsupported jwt typ: {}", typ));
    }
    if header.crit.is_some() {
        return Err("unsupported jwt crit header".to_string());
    }

    let last_dot = token.rfind('.').ok_or("invalid token format".to_string())?;
    let data = &token[..last_dot];
    let signature = URL_SAFE_NO_PAD.decode(signature_part).map_err(|e| format!("invalid signature encoding: {}", e))?;

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC can take key of any size");
    mac.update(data.as_bytes());

    if mac.verify_slice(&signature).is_err() {
        return Err("invalid signature".to_string());
    }

    let payload_bytes = URL_SAFE_NO_PAD.decode(payload_part).map_err(|e| format!("invalid payload encoding: {}", e))?;
    let payload: Claims = serde_json::from_slice(&payload_bytes).map_err(|e| format!("failed to parse payload: {}", e))?;

    if payload.exp <= Utc::now().timestamp() {
        return Err("token expired".to_string());
    }

    Ok(payload)
}

pub fn decode_with_issuer(token: &str, secret: &str, expected_iss: &str) -> Result<Claims, String> {
    let claims = decode(token, secret)?;
    if claims.iss != expected_iss {
        return Err("invalid token issuer".to_string());
    }
    Ok(claims)
}

pub fn unsafe_decode(token: &str) -> Option<Claims> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload_part = parts.next()?;
    let _signature = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let payload_bytes = URL_SAFE_NO_PAD.decode(payload_part).ok()?;
    let payload: Claims = serde_json::from_slice(&payload_bytes).ok()?;

    Some(payload)
}
