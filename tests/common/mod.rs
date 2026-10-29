#![allow(
    dead_code,
    reason = "a shared test harness: each test crate includes this module whole and uses \
              only the parts it needs, so the unused half is expected rather than untidy"
)]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "harness setup panics by design: a listener that cannot bind is a broken test, \
              not a code path to handle"
)]
//! Shared test harness: a temporary data directory, entries, sidecar paths, and a
//! minimal sync server.
//!
//! The sync server is written by hand because `httpmock` cannot hand back the body
//! a client UPLOADED, and "restore what was actually uploaded" is the whole point
//! of the backup round trip. `tests/backup.rs` and `tests/api.rs` both need it, so
//! it lives here — one implementation, which is the rule this project keeps
//! relearning.

use pliny::core::{Entry, EntryId, SourceType};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A fresh directory under the system temp dir, keyed by process id and tag.
pub fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pliny-t-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A web entry with a predictable id, url, title and body.
pub fn entry(id: &str) -> Entry {
    Entry::captured(
        EntryId(id.into()),
        format!("https://example.com/{id}"),
        format!("Title {id}"),
        format!("Body {id}"),
        SourceType::Web,
        Vec::new(),
    )
}

/// The path SQLite uses for a sidecar: `pliny.db` -> `pliny.db-wal`.
///
/// SQLite APPENDS to the full database name. Building `pliny.db.wal` would name a
/// file it never touches.
pub fn sidecar(db: &Path, ext: &str) -> PathBuf {
    let mut p = db.as_os_str().to_os_string();
    p.push("-");
    p.push(ext);
    PathBuf::from(p)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Read one HTTP request: the request line, the headers, then exactly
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

/// A minimal sync server: it answers the account and backup endpoints and
/// remembers what was uploaded, so a restore returns the real ciphertext.
pub struct Sync {
    /// Base URL to point a `SyncConfig` at, e.g. `http://127.0.0.1:54321`.
    pub base_url: String,
    uploaded: Arc<Mutex<Option<Vec<u8>>>>,
    reject_login: Arc<AtomicBool>,
    reject_signup: Arc<AtomicBool>,
}

impl Sync {
    /// Bind an ephemeral port and serve in a background thread.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let uploaded: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
        let reject_login = Arc::new(AtomicBool::new(false));
        let reject_signup = Arc::new(AtomicBool::new(false));

        let up = Arc::clone(&uploaded);
        let rej_login = Arc::clone(&reject_login);
        let rej_signup = Arc::clone(&reject_signup);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = match stream {
                    Ok(s) => s,
                    Err(_) => break,
                };
                let (method, path, body) = read_request(&mut stream);
                let (status, payload): (u16, Vec<u8>) = match (method.as_str(), path.as_str()) {
                    ("POST", "/auth/signup") => {
                        if rej_signup.load(Ordering::SeqCst) {
                            (500, br#"{"error":"signup refused"}"#.to_vec())
                        } else {
                            (200, br#"{"token":"test-session-token"}"#.to_vec())
                        }
                    }
                    ("POST", "/auth/login") => {
                        if rej_login.load(Ordering::SeqCst) {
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
                let reason = match status {
                    200 => "OK",
                    500 => "Internal Server Error",
                    _ => "Unauthorized",
                };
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
            reject_signup,
        }
    }

    /// The ciphertext the client uploaded, empty when it never uploaded.
    pub fn uploaded(&self) -> Vec<u8> {
        self.uploaded.lock().unwrap().clone().unwrap_or_default()
    }

    /// Make every later `/auth/login` answer 401.
    pub fn reject_logins(&self) {
        self.reject_login.store(true, Ordering::SeqCst);
    }

    /// Make every later `/auth/signup` answer 500.
    pub fn reject_signups(&self) {
        self.reject_signup.store(true, Ordering::SeqCst);
    }
}
