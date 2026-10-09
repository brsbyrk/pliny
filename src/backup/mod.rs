//! Zero-knowledge backup — encrypt the local DB and sync it to the Pliny
//! sync server (closed-source, hosted). The server stores only ciphertext.
//!
//! Security model: the client never sends its raw password. It derives two
//! independent keys from it — an encryption key (local salt) and an auth key
//! (domain-separated). Only the auth key is sent (to log in); the server can
//! never derive the encryption key from it.

pub mod crypto;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// The account's sync-server credentials (stored locally, plaintext password never persisted).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    /// Base URL of the sync server, e.g. `https://sync.example.com`.
    pub server_url: String,
    /// Email of the account on that server — the login identifier.
    pub email: String,
    /// Argon2 salt for encryption-key derivation (not secret, stored locally only).
    pub salt: Vec<u8>,
}

/// Load the sync config from `data_dir/sync.json`, if it exists.
pub fn load_config(data_dir: &std::path::Path) -> Result<Option<SyncConfig>> {
    let path = data_dir.join("sync.json");
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path).context("failed to read sync config")?;
    let cfg: SyncConfig = serde_json::from_str(&raw).context("invalid sync config")?;
    Ok(Some(cfg))
}

/// Save the sync config to `data_dir/sync.json`.
pub fn save_config(data_dir: &std::path::Path, cfg: &SyncConfig) -> Result<()> {
    std::fs::create_dir_all(data_dir).context("failed to create data dir")?;
    let path = data_dir.join("sync.json");
    let raw = serde_json::to_string_pretty(cfg).context("failed to serialize sync config")?;
    std::fs::write(&path, raw).context("failed to write sync config")?;
    Ok(())
}

/// Create an account on the sync server. Returns the session token.
pub async fn signup(sync: &SyncConfig, password: &str) -> Result<String> {
    let auth_key = crypto::hex(&crypto::derive_auth_key(password)?);
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/auth/signup", sync.server_url))
        .json(&serde_json::json!({ "email": sync.email, "password": auth_key }))
        .send()
        .await
        .context("failed to reach sync server")?;

    if !resp.status().is_success() {
        bail!("signup failed: {}", resp.status());
    }
    let json: serde_json::Value = resp.json().await.context("invalid signup response")?;
    json["token"]
        .as_str()
        .map(|s| s.to_string())
        .context("no token in signup response")
}

/// Log in to the sync server. Returns a session token.
pub async fn login(sync: &SyncConfig, password: &str) -> Result<String> {
    let auth_key = crypto::hex(&crypto::derive_auth_key(password)?);
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/auth/login", sync.server_url))
        .json(&serde_json::json!({ "email": sync.email, "password": auth_key }))
        .send()
        .await
        .context("failed to reach sync server")?;

    if !resp.status().is_success() {
        bail!(
            "login failed: {} (wrong password or no account)",
            resp.status()
        );
    }
    let json: serde_json::Value = resp.json().await.context("invalid login response")?;
    json["token"]
        .as_str()
        .map(|s| s.to_string())
        .context("no token in login response")
}

/// Create a backup: derive key, encrypt the DB file, upload it.
pub async fn backup(sync: &SyncConfig, password: &str, db_path: &std::path::Path) -> Result<()> {
    let token = login(sync, password).await?;

    let plaintext = std::fs::read(db_path).context("failed to read database")?;
    let key = crypto::derive_key(password, &sync.salt)?;
    let ciphertext = crypto::encrypt(&key, &plaintext)?;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/api/backup", sync.server_url))
        .bearer_auth(&token)
        .body(ciphertext)
        .send()
        .await
        .context("failed to reach sync server")?;

    if !resp.status().is_success() {
        bail!("backup upload failed: {}", resp.status());
    }
    Ok(())
}

/// Restore the latest backup: download, decrypt, write to db_path.
pub async fn restore(sync: &SyncConfig, password: &str, db_path: &std::path::Path) -> Result<()> {
    let token = login(sync, password).await?;

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("{}/api/backup/latest", sync.server_url))
        .bearer_auth(&token)
        .send()
        .await
        .context("failed to reach sync server")?;

    if !resp.status().is_success() {
        bail!("backup download failed: {}", resp.status());
    }

    let ciphertext = resp.bytes().await.context("failed to read response")?;
    let key = crypto::derive_key(password, &sync.salt)?;
    let plaintext = crypto::decrypt(&key, &ciphertext)?;

    std::fs::write(db_path, plaintext).context("failed to write restored database")?;
    Ok(())
}
