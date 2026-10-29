#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration test for zero-knowledge backup/restore.
//!
//! The round trip runs against a REAL database with the store still open, and
//! restores what was ACTUALLY uploaded.
//!
//! Both matter. The previous version wrote a fake byte string to `pliny.db` and
//! asserted the same bytes came back, so it proved only that a file was copied
//! — it locked the defect in instead of catching it. A database in WAL mode
//! keeps recent commits in `pliny.db-wal`; that file was never read, so the
//! backup silently omitted everything written since the last checkpoint. A fake
//! file has no write-ahead log to lose.
//!
//! The harness — temp dir, entries, sidecar paths, and the hand-written sync
//! server (httpmock 0.8 cannot hand back an uploaded body) — lives in
//! `tests/common/mod.rs`, because `tests/api.rs` drives the same server through
//! the HTTP endpoints.

mod common;

use common::{Sync, entry, sidecar, tmp_dir};
use pliny::backup::{SyncConfig, crypto};
use pliny::store::Store;

#[tokio::test]
async fn backup_and_restore_round_trip_a_real_database() {
    let sync_server = Sync::start();
    let sync = SyncConfig {
        server_url: sync_server.base_url.clone(),
        email: "test@example.com".into(),
        salt: crypto::generate_salt().to_vec(),
    };
    let password = "correct horse battery staple";

    let tmp = tmp_dir("roundtrip");
    let db_path = tmp.join("pliny.db");

    let rows = 5;
    {
        // A real database, with the store still OPEN — the case `pliny backup`
        // actually runs in, while `pliny serve` holds the file.
        let store = Store::open(&db_path).unwrap();
        for i in 0..rows {
            store.insert(&entry(&i.to_string())).unwrap();
        }
        assert!(
            sidecar(&db_path, "wal").exists(),
            "the writes should still be in the write-ahead log"
        );

        pliny::backup::backup(&sync, password, &db_path)
            .await
            .unwrap();
    }

    let uploaded = sync_server.uploaded();
    assert!(
        !uploaded.is_empty(),
        "a backup must upload the ciphertext it produced"
    );

    // The machine is lost: the database and both sidecars are gone.
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(sidecar(&db_path, "wal"));
    let _ = std::fs::remove_file(sidecar(&db_path, "shm"));
    assert!(!db_path.exists(), "the local database should be gone");

    pliny::backup::restore(&sync, password, &db_path)
        .await
        .unwrap();

    // The recovered database must contain every row, and no stale write-ahead
    // log may sit beside it waiting to be replayed onto it.
    assert!(
        !sidecar(&db_path, "wal").exists(),
        "a stale WAL beside the restored file would be replayed onto it"
    );
    let recovered = Store::open(&db_path).unwrap();
    assert_eq!(
        recovered.count().unwrap(),
        rows,
        "the backup must carry every committed row, not only the checkpointed ones"
    );

    // The wrong password must fail at login, before anything is written.
    sync_server.reject_logins();
    let before = std::fs::read(&db_path).unwrap();
    let result = pliny::backup::restore(&sync, "wrong password", &db_path).await;
    assert!(result.is_err(), "wrong password must fail on login");
    assert_eq!(
        std::fs::read(&db_path).unwrap(),
        before,
        "a failed restore must leave the local database untouched"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn auth_key_never_equals_encryption_key() {
    let password = "some password";
    let salt = crypto::generate_salt();

    let enc_key = crypto::derive_key(password, &salt).unwrap();
    let auth_key = crypto::derive_auth_key(password).unwrap();

    // Domain separation guarantees the server (which sees auth_key) cannot
    // derive the encryption key.
    assert_ne!(
        enc_key, auth_key,
        "auth key must differ from encryption key"
    );
}
