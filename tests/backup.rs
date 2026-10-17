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
//! The sync server is written by hand because httpmock 0.8 cannot hand back the
//! body a client uploaded, and a fixed body chosen by the test is exactly the
//! kind of assumption that hid the bug.

use pliny::backup::SyncConfig;
use pliny::backup::crypto;
use pliny::core::{Entry, EntryId, SourceType};
use pliny::store::Store;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pliny-backup-{}-{tag}", std::process::id()));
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

/// Sidecar files for a database path: `pliny.db` → `pliny.db-wal`.
///
/// SQLite APPENDS to the full database name. Building `pliny.db.wal` here would
/// name a file SQLite never touches, so the assertion would pass while the real
/// write-ahead log sat there unnoticed.
fn sidecar(db: &Path, ext: &str) -> PathBuf {
    let mut p = db.as_os_str().to_os_string();
    p.push("-");
    p.push(ext);
    PathBuf::from(p)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Read one request: the request line, the headers, then exactly
/// `Content-Length` bytes of body.
fn read_request(stream: &mut TcpStream) -> (String, String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut chunk).unwrap();
        if n == 0 {
            return (String::new(), String::new(), Vec::new());
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let request_line = head.lines().next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();

    let content_length: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0);

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).unwrap();
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    (method, path, body)
}

/// A minimal sync server: it answers the backup endpoints and remembers what
/// was uploaded, so the restore returns the real ciphertext.
struct Sync {
    base_url: String,
    uploaded: Arc<Mutex<Option<Vec<u8>>>>,
    reject_login: Arc<AtomicBool>,
}

impl Sync {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let uploaded: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
        let reject_login = Arc::new(AtomicBool::new(false));

        let up = Arc::clone(&uploaded);
        let rej = Arc::clone(&reject_login);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = match stream {
                    Ok(s) => s,
                    Err(_) => break,
                };
                let (method, path, body) = read_request(&mut stream);
                let (status, payload): (u16, Vec<u8>) = match (method.as_str(), path.as_str()) {
                    ("POST", "/auth/login") => {
                        if rej.load(Ordering::SeqCst) {
                            (401, br#"{"error":"unauthorized"}"#.to_vec())
                        } else {
                            (200, br#"{"token":"test-session-token"}"#.to_vec())
                        }
                    }
                    ("POST", "/api/backup") => {
                        *up.lock().unwrap() = Some(body);
                        (200, b"{}".to_vec())
                    }
                    ("GET", "/api/backup/latest") => {
                        let stored = up.lock().unwrap().clone().unwrap_or_default();
                        (200, stored)
                    }
                    _ => (404, b"{}".to_vec()),
                };
                let reason = if status == 200 { "OK" } else { "Unauthorized" };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/octet-stream\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
            }
        });

        Sync {
            base_url,
            uploaded,
            reject_login,
        }
    }

    fn uploaded(&self) -> Vec<u8> {
        self.uploaded.lock().unwrap().clone().unwrap_or_default()
    }
}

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
    sync_server.reject_login.store(true, Ordering::SeqCst);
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
