#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration test for zero-knowledge backup/restore against a mock sync server.

use httpmock::prelude::*;
use pliny::backup::crypto;
use pliny::backup::SyncConfig;

#[tokio::test]
async fn backup_restore_roundtrip_via_server() {
    let server = MockServer::start();
    let token = "test-session-token";

    // Login endpoint returns a session token.
    let login_mock = server.mock(|when, then| {
        when.method(POST).path("/auth/login");
        then.status(200)
            .json_body(serde_json::json!({ "token": token }));
    });

    // Backup endpoint returns 200.
    let backup_mock = server.mock(|when, then| {
        when.method(POST).path("/api/backup");
        then.status(200);
    });

    let sync = SyncConfig {
        server_url: server.base_url(),
        email: "test@example.com".into(),
        salt: crypto::generate_salt().to_vec(),
    };
    let password = "correct horse battery staple";

    // Original DB content.
    let tmp = std::env::temp_dir().join(format!("pliny-backup-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("pliny.db");
    let original = b"SQLite-format-binary-blob-representing-my-knowledge".to_vec();
    std::fs::write(&db_path, &original).unwrap();

    // Backup (login → encrypt → upload) — must succeed.
    pliny::backup::backup(&sync, password, &db_path)
        .await
        .unwrap();
    login_mock.assert();
    backup_mock.assert();

    // Now mock the restore endpoint: return the ciphertext the client would
    // have uploaded (re-encrypt with the same key/salt to be deterministic).
    let key = crypto::derive_key(password, &sync.salt).unwrap();
    let ciphertext = crypto::encrypt(&key, &original).unwrap();
    let _restore_mock = server.mock(|when, then| {
        when.method(GET).path("/api/backup/latest");
        then.status(200).body(ciphertext.clone());
    });

    // Corrupt the local DB to simulate a new/empty machine.
    std::fs::write(&db_path, b"gone").unwrap();

    // Restore (login → download → decrypt).
    pliny::backup::restore(&sync, password, &db_path)
        .await
        .unwrap();
    let restored = std::fs::read(&db_path).unwrap();
    assert_eq!(restored, original, "restored DB must match original");

    // Wrong password must fail on restore (login returns 401).
    let _login_401 = server.mock(|when, then| {
        when.method(POST).path("/auth/login");
        then.status(401);
    });
    std::fs::write(&db_path, b"gone again").unwrap();
    let result = pliny::backup::restore(&sync, "wrong password", &db_path).await;
    assert!(result.is_err(), "wrong password must fail on login");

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
