//! Zero-knowledge backup — encrypt the local DB and sync it to the Pliny
//! sync server (closed-source, hosted). The server stores only ciphertext.
//!
//! Security model: the client never sends its raw password. It derives two
//! independent keys from it — an encryption key (local salt) and an auth key
//! (domain-separated). Only the auth key is sent (to log in); the server can
//! never derive the encryption key from it.

pub mod crypto;

/// The path SQLite uses for a sidecar of `db_path`: `pliny.db` → `pliny.db-wal`.
///
/// SQLite APPENDS to the full database name. `Path::with_extension("wal")`
/// would instead REPLACE the extension and produce `pliny.wal` — a file SQLite
/// never touches, so the real write-ahead log would survive untouched. That is
/// exactly the mistake this helper exists to prevent.
fn sqlite_sidecar(db_path: &Path, suffix: &str) -> PathBuf {
    let mut p = db_path.as_os_str().to_os_string();
    p.push(suffix);
    PathBuf::from(p)
}

/// A complete, consistent copy of the database as bytes.
///
/// The database runs in WAL mode, so the `.db` file alone is NOT the database:
/// commits since the last checkpoint live in `pliny.db-wal`. Reading the file
/// directly produced a backup that silently omitted everything written recently
/// — measured, `cp pliny.db` lost 3 of 3 starred entries to a 589 KB WAL.
///
/// `VACUUM INTO` makes SQLite itself write a complete, defragmented copy inside
/// a read transaction, so the snapshot is consistent even while another process
/// writes. The temporary copy is removed afterwards.
fn snapshot(db_path: &std::path::Path) -> Result<Vec<u8>> {
    let tmp = sqlite_sidecar(db_path, ".snapshot");
    let _ = std::fs::remove_file(&tmp); // VACUUM INTO refuses an existing target

    let conn = rusqlite::Connection::open(db_path).context("failed to open database")?;
    conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])
        .context("failed to snapshot database")?;
    drop(conn);

    let bytes = std::fs::read(&tmp).context("failed to read snapshot")?;
    let _ = std::fs::remove_file(&tmp);
    Ok(bytes)
}

/// Replace the database with `plaintext`, atomically and without a stale WAL.
///
/// Writing over the `.db` file left the OLD `-wal` and `-shm` sitting beside it,
/// and SQLite replays a WAL it finds next to a database — so a restore could be
/// partially undone by the previous incarnation's write-ahead log. The new file
/// is staged first, the stale sidecars are removed, then a rename swaps it in.
fn install_database(db_path: &std::path::Path, plaintext: &[u8]) -> Result<()> {
    let staged = sqlite_sidecar(db_path, ".restore");
    std::fs::write(&staged, plaintext).context("failed to stage restored database")?;

    for suffix in ["-wal", "-shm", ".snapshot"] {
        let _ = std::fs::remove_file(sqlite_sidecar(db_path, suffix));
    }
    std::fs::rename(&staged, db_path).context("failed to install restored database")?;
    Ok(())
}

use std::path::{Path, PathBuf};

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

    let plaintext = snapshot(db_path)?;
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

    install_database(db_path, &plaintext)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Entry, EntryId, SourceType};
    use crate::store::Store;

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pliny-bk-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(id: &str) -> Entry {
        Entry::captured(
            EntryId(id.into()),
            format!("https://example.com/{id}"),
            format!("Title {id}"),
            format!("Body {id}"),
            SourceType::Web,
            Vec::new(),
        )
    }

    /// The regression guard for the WAL bug. The store stays OPEN while the
    /// snapshot is taken, which is the real case — `pliny backup` runs while
    /// `pliny serve` holds the database. Closing it first checkpoints the WAL
    /// and hides the defect, which is exactly why the round-trip test in
    /// `tests/backup.rs` never caught it.
    #[test]
    fn a_snapshot_taken_while_the_store_is_open_has_every_row() {
        let dir = tmp_dir("wal");
        let db = dir.join("pliny.db");
        let store = Store::open(&db).unwrap();
        for id in ["1", "2", "3", "4", "5"] {
            store.insert(&entry(id)).unwrap();
        }

        // If these writes were already checkpointed the test would prove
        // nothing, so assert the WAL really holds them.
        let wal = sqlite_sidecar(&db, "-wal");
        assert!(
            wal.exists() && std::fs::metadata(&wal).unwrap().len() > 0,
            "no WAL to exercise — the test is not testing the WAL path"
        );

        let snap = snapshot(&db).unwrap();
        let out = dir.join("restored.db");
        std::fs::write(&out, &snap).unwrap();
        assert_eq!(
            Store::open(&out).unwrap().count().unwrap(),
            5,
            "the snapshot must contain every committed row, not only the checkpointed ones"
        );
    }

    /// A restore used to leave the previous incarnation's `-wal` beside the new
    /// file, and SQLite replays a WAL it finds — so the restore could be partly
    /// undone by the database it replaced.
    ///
    /// The store is deliberately still OPEN here. Closing it checkpoints and
    /// REMOVES the write-ahead log, so a test that drops the store first has no
    /// stale file to find and would pass with the removal deleted from the
    /// code. That is what makes this test able to fail.
    #[test]
    fn installing_a_database_leaves_no_stale_wal() {
        let dir = tmp_dir("restore");
        let db = dir.join("pliny.db");

        let snap = {
            let store = Store::open(&db).unwrap();
            store.insert(&entry("1")).unwrap();
            snapshot(&db).unwrap()
        };

        let store = Store::open(&db).unwrap();
        store.insert(&entry("2")).unwrap();
        assert!(
            sqlite_sidecar(&db, "-wal").exists(),
            "no write-ahead log to leave stale — the test would prove nothing"
        );

        install_database(&db, &snap).unwrap();
        assert!(
            !sqlite_sidecar(&db, "-wal").exists(),
            "a stale WAL would be replayed onto the restored database"
        );
        assert!(
            !sqlite_sidecar(&db, "-shm").exists(),
            "a stale shared-memory file must go with it"
        );
    }
}
