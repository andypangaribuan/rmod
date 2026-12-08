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
#[path = "test/crypto.rs"]
mod tests;

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{
        PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};

const KEY_LEN: usize = 32; // AES-256
const IV_LEN: usize = 12; // GCM standard nonce size
const TAG_LEN: usize = 16; // GCM authentication tag size

const ARGON2_MIN_M_COST: u32 = 8 * 1024; // 8 MiB
const ARGON2_MAX_M_COST: u32 = 256 * 1024; // 256 MiB
const ARGON2_MIN_T_COST: u32 = 1;
const ARGON2_MAX_T_COST: u32 = 20;
const ARGON2_MIN_P_COST: u32 = 1;
const ARGON2_MAX_P_COST: u32 = 16;

/// Recommended AES-256-GCM encryption: generates a fresh random 96-bit nonce per message via `OsRng`
/// and prepends it to the ciphertext.
/// Key is expected to be a base64-encoded 32-byte key.
/// Output is a base64-encoded string containing `[nonce (12B) | ciphertext | tag (16B)]`.
pub fn encrypt_aead(data: &[u8], key_b64: &str) -> Result<String, String> {
    let key_bytes = STANDARD.decode(key_b64).map_err(|e| format!("invalid key base64: {}", e))?;
    let out = encrypt_aead_bytes(data, &key_bytes)?;
    Ok(STANDARD.encode(out))
}

/// Recommended AES-256-GCM encryption (raw bytes): generates a fresh random 96-bit nonce via `OsRng`.
/// Output is `[nonce (12B) | ciphertext | tag (16B)]`.
pub fn encrypt_aead_bytes(data: &[u8], key_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if key_bytes.len() != KEY_LEN {
        return Err(format!("invalid key length: expected {} bytes, got {}", KEY_LEN, key_bytes.len()));
    }

    let mut nonce_bytes = [0u8; IV_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);

    let cipher = Aes256Gcm::new_from_slice(key_bytes).map_err(|e| format!("cipher initialization failed: {:?}", e))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher.encrypt(nonce, Payload { msg: data, aad: &[] }).map_err(|e| format!("encryption failed: {:?}", e))?;

    let mut output = Vec::with_capacity(IV_LEN + ciphertext.len());
    output.extend_from_slice(&nonce_bytes);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

/// Decrypts output produced by [`encrypt_aead`].
pub fn decrypt_aead(encoded_data: &str, key_b64: &str) -> Result<Vec<u8>, String> {
    let key_bytes = STANDARD.decode(key_b64).map_err(|e| format!("invalid key base64: {}", e))?;
    let encrypted_data = STANDARD.decode(encoded_data).map_err(|e| format!("invalid data base64: {}", e))?;
    decrypt_aead_bytes(&encrypted_data, &key_bytes)
}

/// Decrypts raw bytes produced by [`encrypt_aead_bytes`] (`[nonce (12B) | ciphertext | tag (16B)]`).
pub fn decrypt_aead_bytes(encrypted_data: &[u8], key_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if key_bytes.len() != KEY_LEN {
        return Err(format!("invalid key length: expected {} bytes, got {}", KEY_LEN, key_bytes.len()));
    }
    if encrypted_data.len() < IV_LEN + TAG_LEN {
        return Err("invalid encrypted data length".to_string());
    }

    let (nonce_bytes, ciphertext) = encrypted_data.split_at(IV_LEN);
    let cipher = Aes256Gcm::new_from_slice(key_bytes).map_err(|e| format!("cipher initialization failed: {:?}", e))?;
    let nonce = Nonce::from_slice(nonce_bytes);

    cipher.decrypt(nonce, Payload { msg: ciphertext, aad: &[] }).map_err(|e| format!("decryption failed: {:?}", e))
}

/// Encrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be base64 encoded strings.
/// Output is a base64 encoded string containing [ciphertext | tag].
pub fn encrypt(data: &[u8], key_b64: &str, iv_b64: &str) -> Result<String, String> {
    let key_bytes = STANDARD.decode(key_b64).map_err(|e| format!("invalid key base64: {}", e))?;
    let iv_bytes = STANDARD.decode(iv_b64).map_err(|e| format!("invalid iv base64: {}", e))?;
    encrypt_bytes(data, &key_bytes, &iv_bytes)
}

/// Encrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw strings.
/// Output is a base64 encoded string containing [ciphertext | tag].
pub fn encrypt_raw(data: &[u8], key: &str, iv: &str) -> Result<String, String> {
    encrypt_bytes(data, key.as_bytes(), iv.as_bytes())
}

/// Encrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw bytes.
/// Output is a base64 encoded string containing [ciphertext | tag].
pub fn encrypt_bytes(data: &[u8], key_bytes: &[u8], iv_bytes: &[u8]) -> Result<String, String> {
    let ciphertext = encrypt_as_bytes(data, key_bytes, iv_bytes)?;
    Ok(STANDARD.encode(ciphertext))
}

/// Encrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw bytes.
/// Output is a raw vector of bytes containing [ciphertext | tag].
pub fn encrypt_as_bytes(data: &[u8], key_bytes: &[u8], iv_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if key_bytes.len() != KEY_LEN {
        return Err(format!("invalid key length: expected {} bytes, got {}", KEY_LEN, key_bytes.len()));
    }

    if iv_bytes.len() != IV_LEN {
        return Err(format!("invalid iv length: expected {} bytes, got {}", IV_LEN, iv_bytes.len()));
    }

    let cipher = Aes256Gcm::new_from_slice(key_bytes).map_err(|e| format!("cipher initialization failed: {:?}", e))?;
    let nonce = Nonce::from_slice(iv_bytes);

    let ciphertext = cipher.encrypt(nonce, Payload { msg: data, aad: &[] }).map_err(|e| format!("encryption failed: {:?}", e))?;

    Ok(ciphertext)
}

/// Decrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be base64 encoded strings.
/// Input is a base64 encoded string containing [ciphertext | tag].
pub fn decrypt(encoded_data: &str, key_b64: &str, iv_b64: &str) -> Result<Vec<u8>, String> {
    let key_bytes = STANDARD.decode(key_b64).map_err(|e| format!("invalid key base64: {}", e))?;
    let iv_bytes = STANDARD.decode(iv_b64).map_err(|e| format!("invalid iv base64: {}", e))?;
    decrypt_bytes(encoded_data, &key_bytes, &iv_bytes)
}

/// Decrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw strings.
/// Input is a base64 encoded string containing [ciphertext | tag].
pub fn decrypt_raw(encoded_data: &str, key: &str, iv: &str) -> Result<Vec<u8>, String> {
    decrypt_bytes(encoded_data, key.as_bytes(), iv.as_bytes())
}

/// Decrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw bytes.
/// Input is a base64 encoded string containing [ciphertext | tag].
pub fn decrypt_bytes(encoded_data: &str, key_bytes: &[u8], iv_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let encrypted_data = STANDARD.decode(encoded_data).map_err(|e| format!("invalid data base64: {}", e))?;
    decrypt_from_bytes(&encrypted_data, key_bytes, iv_bytes)
}

/// Decrypts data using AES-256-GCM.
/// Key and IV (nonce) are expected to be raw bytes.
/// Input is a raw slice of bytes containing [ciphertext | tag].
pub fn decrypt_from_bytes(encrypted_data: &[u8], key_bytes: &[u8], iv_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if key_bytes.len() != KEY_LEN {
        return Err(format!("invalid key length: expected {} bytes, got {}", KEY_LEN, key_bytes.len()));
    }

    if iv_bytes.len() != IV_LEN {
        return Err(format!("invalid iv length: expected {} bytes, got {}", IV_LEN, iv_bytes.len()));
    }

    let cipher = Aes256Gcm::new_from_slice(key_bytes).map_err(|e| format!("cipher initialization failed: {:?}", e))?;
    let nonce = Nonce::from_slice(iv_bytes);

    let decrypted_data =
        cipher.decrypt(nonce, Payload { msg: encrypted_data, aad: &[] }).map_err(|e| format!("decryption failed: {:?}", e))?;

    Ok(decrypted_data)
}

pub fn argon2id_hash(password: &str, salt: Option<&[u8]>) -> Result<String, String> {
    let params = Params::new(30 * 1024, 6, 3, Some(32)).map_err(|e| e.to_string())?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let salt_string = match salt {
        Some(s) => SaltString::encode_b64(s).map_err(|e| e.to_string())?,
        None => SaltString::generate(&mut OsRng),
    };

    let password_hash = argon2.hash_password(password.as_bytes(), &salt_string).map_err(|e| e.to_string())?;

    Ok(password_hash.to_string())
}

pub fn argon2id_match(password: &str, encoded_hash: &str) -> Result<bool, String> {
    let hash = PasswordHash::new(encoded_hash).map_err(|e| e.to_string())?;

    if hash.algorithm != Algorithm::Argon2id.ident() {
        return Err(format!("unsupported password hash algorithm: {}", hash.algorithm));
    }
    if hash.version != Some(Version::V0x13.into()) {
        return Err("unsupported argon2id version: expected v=19".to_string());
    }

    let params = Params::try_from(&hash).map_err(|e| format!("invalid argon2id params: {}", e))?;
    if !(ARGON2_MIN_M_COST..=ARGON2_MAX_M_COST).contains(&params.m_cost())
        || !(ARGON2_MIN_T_COST..=ARGON2_MAX_T_COST).contains(&params.t_cost())
        || !(ARGON2_MIN_P_COST..=ARGON2_MAX_P_COST).contains(&params.p_cost())
    {
        return Err("argon2id parameters out of allowed security bounds".to_string());
    }

    match Argon2::default().verify_password(password.as_bytes(), &hash) {
        Ok(_) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    STANDARD.encode(data)
}
