//! Zero-knowledge backup encryption.
//!
//! The server never sees plaintext: a key is derived from the user's password
//! (Argon2id) and the database is encrypted with AES-256-GCM. Only the
//! ciphertext and a random salt are ever uploaded.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{bail, Result};
use argon2::Argon2;
use rand::RngCore;

/// Derive a 32-byte encryption key from a password + salt using Argon2id.
pub fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow::anyhow!("failed to derive key from password: {e}"))?;
    Ok(key)
}

/// Domain-separation salt for the *auth* credential (distinct from encryption).
const AUTH_DOMAIN: &[u8] = b"pliny-auth-v1";

/// Derive the login credential from the password — NOT the encryption key.
///
/// This is what the client sends to the sync server for authentication. It is
/// domain-separated from the encryption key, so a server that receives it can
/// never derive the encryption key (Argon2id is one-way and the salts differ).
pub fn derive_auth_key(password: &str) -> Result<[u8; 32]> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), AUTH_DOMAIN, &mut key)
        .map_err(|e| anyhow::anyhow!("auth key derivation failed: {e}"))?;
    Ok(key)
}

/// Hex-encode bytes (used to transmit the auth key as a string).
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Generate a random 16-byte salt. Not secret — stored server-side alongside the blob.
pub fn generate_salt() -> [u8; 16] {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    salt
}

/// Encrypt `plaintext` with AES-256-GCM. Returns `nonce (12B) || ciphertext || tag`.
pub fn encrypt(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("invalid key length"))?;

    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| anyhow::anyhow!("encryption failed"))?;

    // nonce || ciphertext(+tag)
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypt data produced by [`encrypt`].
pub fn decrypt(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 12 + 16 {
        bail!("ciphertext too short");
    }
    let (nonce_bytes, ciphertext) = data.split_at(12);
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("invalid key length"))?;
    let nonce = Nonce::from_slice(nonce_bytes);

    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| anyhow::anyhow!("decryption failed — wrong password or corrupted data"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn roundtrip_encrypt_decrypt() {
        let salt = generate_salt();
        let key = derive_key("correct horse battery staple", &salt).unwrap();
        let plaintext = b"hello, this is my private knowledge".to_vec();

        let ciphertext = encrypt(&key, &plaintext).unwrap();
        assert_ne!(ciphertext, plaintext);

        let decrypted = decrypt(&key, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn wrong_password_fails() {
        let salt = generate_salt();
        let key = derive_key("right password", &salt).unwrap();
        let wrong_key = derive_key("wrong password", &salt).unwrap();

        let ciphertext = encrypt(&key, b"secret data").unwrap();
        assert!(decrypt(&wrong_key, &ciphertext).is_err());
    }

    #[test]
    fn different_salt_produces_different_key() {
        let k1 = derive_key("password", &generate_salt()).unwrap();
        let k2 = derive_key("password", &generate_salt()).unwrap();
        assert_ne!(k1, k2);
    }

    #[test]
    fn nonce_is_random_per_encryption() {
        let key = derive_key("pw", &generate_salt()).unwrap();
        let c1 = encrypt(&key, b"same data").unwrap();
        let c2 = encrypt(&key, b"same data").unwrap();
        // Same plaintext, different nonce → different ciphertext
        assert_ne!(c1, c2);
    }
}
