#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration tests for server API endpoints.

mod common;

use common::{Sync, entry, sidecar, tmp_dir};
use httpmock::prelude::*;
use pliny::core::{Entry, EntryId, SourceType};
use pliny::store::Store;
use tower::ServiceExt;

/// An app whose store already holds the given notes, so a query has something
/// to match.
fn app_with(notes: &[(&str, &str)]) -> axum::Router {
    let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
    for (id, body) in notes {
        store
            .insert(&Entry::captured(
                EntryId((*id).into()),
                String::new(),
                (*id).into(),
                (*body).into(),
                SourceType::Note,
                Vec::new(),
            ))
            .unwrap();
    }
    pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
        store,
        embedder: None,
        data_dir: std::env::temp_dir(),
    }))
}

const ARTICLE_HTML: &str = r#"<!DOCTYPE html>
<html><head><title>Test Article</title></head>
<body><article><p>This is a test article about Rust programming and async patterns.</p></article></body></html>"#;

async fn req_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<String>,
) -> (u16, serde_json::Value) {
    let mut builder = axum::http::Request::builder().method(method).uri(uri);
    let req = if let Some(b) = body {
        builder = builder.header("content-type", "application/json");
        builder.body(axum::body::Body::from(b)).unwrap()
    } else {
        builder.body(axum::body::Body::empty()).unwrap()
    };
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status().as_u16();
    let bytes = axum::body::to_bytes(r.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    (status, json)
}

fn make_app() -> axum::Router {
    let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
    let state = std::sync::Arc::new(pliny::server::AppState {
        store,
        embedder: None,
        data_dir: std::env::temp_dir(),
    });
    pliny::server::router(state)
}

#[tokio::test]
async fn health_check() {
    let (s, j) = req_json(&make_app(), "GET", "/api/health", None).await;
    assert_eq!(s, 200);
    assert_eq!(j["status"], "ok");
}

#[tokio::test]
async fn stats_returns_zero() {
    let (s, j) = req_json(&make_app(), "GET", "/api/stats", None).await;
    assert_eq!(s, 200);
    assert_eq!(j["total_entries"], 0);
}

#[tokio::test]
async fn entries_empty() {
    let (s, j) = req_json(&make_app(), "GET", "/api/entries", None).await;
    assert_eq!(s, 200);
    assert!(j["entries"].as_array().unwrap().is_empty());
}

/// The search payload must agree with itself, and must say how much of a hit
/// list the query's own words actually matched.
///
/// The vector leg has no relevance floor, so a query matching nothing still
/// returns its nearest neighbours — measured live, `zzzqqqxyz` came back with
/// every entry in a six-entry library. The count is what lets a surface admit
/// that instead of presenting neighbours as matches.
#[tokio::test]
async fn search_reports_how_many_hits_matched_the_words() {
    let app = app_with(&[("a", "pineapple and mango"), ("b", "unrelated text")]);

    let (s, j) = req_json(&app, "GET", "/api/entries?q=pineapple", None).await;
    assert_eq!(s, 200);
    let entries = j["entries"].as_array().expect("entries is an array");
    assert!(!entries.is_empty(), "a real word must match: {j:#?}");

    // The summary and the per-entry flags are two views of one fact.
    let flagged = entries
        .iter()
        .filter(|e| e["keyword_match"] == serde_json::json!(true))
        .count();
    assert!(
        flagged > 0,
        "the entry containing the word must be flagged: {j:#?}"
    );
    assert_eq!(
        j["keyword_matches"].as_u64().unwrap() as usize,
        flagged,
        "the count must equal the number of flagged hits: {j:#?}"
    );
    // There is no embedder here, so the keyword leg is the only leg: every
    // returned hit is a match and the unrelated entry is simply absent.
    assert_eq!(
        flagged,
        entries.len(),
        "with no vector leg, every hit is a keyword match: {j:#?}"
    );
    assert!(
        !entries.iter().any(|e| e["title"] == serde_json::json!("b")),
        "the unrelated entry must not be returned at all: {j:#?}"
    );

    // A query nothing contains: with no embedder there is no vector leg, so
    // this is an honest empty result rather than a page of neighbours.
    let (s, j) = req_json(&app, "GET", "/api/entries?q=zzzqqqxyz", None).await;
    assert_eq!(s, 200);
    assert_eq!(j["keyword_matches"], serde_json::json!(0));
    assert!(
        j["entries"].as_array().unwrap().is_empty(),
        "without an embedder, a query matching nothing returns nothing"
    );
}

#[tokio::test]
async fn ingest_web_url() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/a");
        then.status(200)
            .header("content-type", "text/html")
            .body(ARTICLE_HTML);
    });
    let app = make_app();
    let url = format!("{}/a", server.base_url().trim_end_matches('/'));
    let (s, j) = req_json(
        &app,
        "POST",
        "/api/ingest/add-url",
        Some(serde_json::json!({"url":url}).to_string()),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(j["status"], "ingested");
    m.assert();
}

#[tokio::test]
async fn ingest_duplicate() {
    let server = MockServer::start();
    let _m = server.mock(|when, then| {
        when.method(GET).path("/dup");
        then.status(200)
            .header("content-type", "text/html")
            .body(ARTICLE_HTML);
    });
    let app = make_app();
    let url = format!("{}/dup", server.base_url().trim_end_matches('/'));
    let body = serde_json::json!({"url":url}).to_string();
    let (_, j1) = req_json(&app, "POST", "/api/ingest/add-url", Some(body.clone())).await;
    assert_eq!(j1["status"], "ingested");
    let (_, j2) = req_json(&app, "POST", "/api/ingest/add-url", Some(body)).await;
    assert_eq!(j2["status"], "duplicate");
}

// ─────────────────────────────── sync endpoints ───────────────────────────────
//
// These four routes are the dashboard's only path to backup and restore, and
// none of them had a test. The store is FILE-backed here on purpose:
// `/api/sync/backup` snapshots the database at `config::db_path(&data_dir)`, so
// an in-memory store would produce a backup of nothing and every assertion
// below would still pass.

/// An app whose database is a real file inside a temp data directory.
fn app_on_disk(tag: &str) -> (axum::Router, std::path::PathBuf, std::sync::Arc<Store>) {
    let dir = tmp_dir(tag);
    let store = std::sync::Arc::new(Store::open(&pliny::config::db_path(&dir)).unwrap());
    let app = pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
        store: std::sync::Arc::clone(&store),
        embedder: None,
        data_dir: dir.clone(),
    }));
    (app, dir, store)
}

/// Point the app at a sync server, the way a completed `/api/sync/account` does.
fn configure(dir: &std::path::Path, base_url: &str) {
    let cfg = pliny::backup::SyncConfig {
        server_url: base_url.trim_end_matches('/').to_string(),
        email: "test@example.com".into(),
        salt: pliny::backup::crypto::generate_salt().to_vec(),
    };
    pliny::backup::save_config(dir, &cfg).unwrap();
}

// ─────────────────────────── MCP over HTTP ───────────────────────────
//
// The knowledge base was reachable by an agent only by running `pliny mcp` as a
// local subprocess — in practice an ssh session onto the machine. These drive the
// same JSON-RPC dispatcher over the network, including a write.

fn rpc(id: u64, method: &str, params: serde_json::Value) -> String {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

#[tokio::test]
async fn mcp_over_http_answers_initialize_and_lists_every_tool() {
    let app = make_app();
    let (status, body) = req_json(
        &app,
        "POST",
        "/mcp",
        Some(rpc(1, "initialize", serde_json::json!({}))),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["id"], 1);
    assert!(
        body["result"]["protocolVersion"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "an MCP client checks the protocol version before anything else: {body}"
    );
    assert!(body["result"]["capabilities"]["tools"].is_object());

    let (status, body) = req_json(
        &app,
        "POST",
        "/mcp",
        Some(rpc(2, "tools/list", serde_json::json!({}))),
    )
    .await;
    assert_eq!(status, 200);
    let tools = body["result"]["tools"]
        .as_array()
        .expect("tools must be a list");
    assert_eq!(
        tools.len(),
        11,
        "the HTTP transport must expose exactly what stdio does: {tools:?}"
    );
}

#[tokio::test]
async fn mcp_over_http_writes_an_entry_an_agent_can_then_find() {
    let app = make_app();

    let (status, body) = req_json(
        &app,
        "POST",
        "/mcp",
        Some(rpc(
            1,
            "tools/call",
            serde_json::json!({
                "name": "note",
                "arguments": {"text": "an agent wrote this over the network"}
            }),
        )),
    )
    .await;
    assert_eq!(status, 200, "a tool call over HTTP must succeed: {body}");
    assert!(body["result"].is_object(), "no error in the reply: {body}");

    let (status, body) = req_json(
        &app,
        "POST",
        "/mcp",
        Some(rpc(
            2,
            "tools/call",
            serde_json::json!({
                "name": "search",
                "arguments": {"query": "agent wrote network"}
            }),
        )),
    )
    .await;
    assert_eq!(status, 200);
    let text = body["result"].to_string();
    assert!(
        text.contains("agent wrote this over the network"),
        "the entry written over MCP must be findable over MCP: {text}"
    );
}

#[tokio::test]
async fn mcp_over_http_does_not_answer_a_notification() {
    let app = make_app();
    // No id: JSON-RPC says a notification gets no response body.
    let body =
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    let (status, value) = req_json(&app, "POST", "/mcp", Some(body)).await;
    assert_eq!(status, 202, "a notification is accepted, not answered");
    assert!(value.is_null(), "and carries no body: {value}");
}

#[tokio::test]
async fn mcp_over_http_rejects_a_malformed_message_with_400() {
    let app = make_app();
    let (status, body) = req_json(&app, "POST", "/mcp", Some("{not json".to_string())).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], -32700, "JSON-RPC parse error code");
}

/// The same dispatcher, on the transport the network uses: `ingest` MUST answer
/// from an axum handler. The old implementation blocked on the runtime that was
/// driving it, so the request never answered at all.
#[tokio::test]
async fn mcp_over_http_ingests_a_page_and_returns_it() {
    let app = make_app();
    let server = MockServer::start();
    let _page = server.mock(|when, then| {
        when.method(GET).path("/article");
        then.status(200)
            .header("content-type", "text/html")
            .body(ARTICLE_HTML);
    });

    let (status, body) = req_json(
        &app,
        "POST",
        "/mcp",
        Some(rpc(
            1,
            "tools/call",
            serde_json::json!({
                "name": "ingest",
                "arguments": { "url": server.url("/article") }
            }),
        )),
    )
    .await;
    assert_eq!(status, 200, "ingest over HTTP must answer: {body}");
    let reply = body["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        reply.starts_with("Ingested:"),
        "the page must be stored, not dropped: {reply}"
    );

    let (status, body) = req_json(&app, "GET", "/api/entries?q=async", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        body["keyword_matches"], 1,
        "the ingested page must be searchable: {body}"
    );
}

/// A missing entry is a 404, not a 200 with an error body inside it.
///
/// The status code is the interface: a client that checks `response.ok` -- which
/// is what every fetch-based client does -- saw success for an entry that did not
/// exist. It fooled a hand check of my own minutes after deleting one.
#[tokio::test]
async fn a_missing_entry_is_404_not_a_200() {
    let app = make_app();
    let (status, _) = req_json(&app, "GET", "/api/entry/never-existed", None).await;
    assert_eq!(
        status, 404,
        "a client checking the status code must not read a missing entry as success"
    );
}

#[tokio::test]
async fn sync_status_reports_whether_an_account_is_configured() {
    let (app, dir, _store) = app_on_disk("sync-status");

    let (status, body) = req_json(&app, "GET", "/api/sync/status", None).await;
    assert_eq!(status, 200, "status must answer before anything is set up");
    assert_eq!(body["configured"], false, "a fresh install has no account");
    assert_eq!(
        body["state"], "unconfigured",
        "a missing file is not corruption"
    );

    configure(&dir, "http://127.0.0.1:9");
    let (status, body) = req_json(&app, "GET", "/api/sync/status", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        body["configured"], true,
        "saving a config must change the answer"
    );
    assert_eq!(body["state"], "ready");
}

/// A corrupt `sync.json` is reported as CORRUPT, not as "not configured".
///
/// The distinction is the whole point: "not configured" invites the dashboard to
/// create an account, and creating one mints a NEW salt, which makes every
/// backup the user already has undecryptable with the password they still hold.
/// So the state is named, and the file is named, for the panel to show.
#[tokio::test]
async fn a_corrupt_sync_config_is_reported_as_corrupt_with_its_path() {
    let (app, dir, _store) = app_on_disk("sync-corrupt");
    std::fs::write(dir.join("sync.json"), "this is not json").unwrap();

    let (status, body) = req_json(&app, "GET", "/api/sync/status", None).await;
    assert_eq!(status, 200, "status must not 500 on a bad config file");
    assert_eq!(body["configured"], false, "nothing usable is configured");
    assert_eq!(
        body["state"], "corrupt",
        "a file that exists but will not parse must not look like a fresh install"
    );
    assert!(
        body["detail"].as_str().is_some_and(|d| !d.is_empty()),
        "the panel needs a reason to show: {body}"
    );
    assert!(
        body["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("sync.json")),
        "the panel needs the file to tell the user to move: {body}"
    );
}

/// Signing up must never overwrite a config it could not read.
///
/// That file still holds the salt the user's existing backups were encrypted
/// with. Replacing it mints a new salt, and every backup on the server becomes
/// undecryptable — permanently, and by the device that was supposed to protect
/// them.
#[tokio::test]
async fn sync_account_refuses_to_overwrite_an_unreadable_config() {
    let server = Sync::start();
    let (app, dir, _store) = app_on_disk("sync-account-corrupt");
    let original =
        "{ \"server_url\": \"http://example.invalid\", \"email\": \"a@b.co\", \"salt\": [1, 2";
    std::fs::write(dir.join("sync.json"), original).unwrap();

    let body = serde_json::json!({
        "server_url": server.base_url, "email": "new@example.com", "password": "long enough password",
    });
    let (status, _) = req_json(&app, "POST", "/api/sync/account", Some(body.to_string())).await;
    assert_eq!(
        status, 409,
        "a config that exists but will not parse must be a conflict, not a silent replacement"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("sync.json")).unwrap(),
        original,
        "the unreadable config must be left exactly as it was, so its salt survives"
    );
}

/// Read `sync.json` back as JSON, so the tests assert on what was SAVED rather
/// than on what the handler returned.
fn saved_config(dir: &std::path::Path) -> serde_json::Value {
    let raw = std::fs::read_to_string(dir.join("sync.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[tokio::test]
async fn sync_account_registers_and_saves_a_normalised_config() {
    let server = Sync::start();
    let (app, dir, _store) = app_on_disk("sync-account");
    let body = serde_json::json!({
        "server_url": format!("{}/", server.base_url),
        "email": "  Test@Example.COM ",
        "password": "long enough password",
    });

    let (status, j) = req_json(&app, "POST", "/api/sync/account", Some(body.to_string())).await;
    assert_eq!(status, 200);
    assert_eq!(j["configured"], true);

    let saved = saved_config(&dir);
    assert_eq!(
        saved["email"], "test@example.com",
        "the email must be trimmed and lowercased, or login uses a different account"
    );
    assert_eq!(
        saved["server_url"], server.base_url,
        "a trailing slash must be trimmed, or every path below it doubles"
    );
    assert!(
        !saved["salt"].as_array().unwrap().is_empty(),
        "a salt must be generated, or the key is unsalted"
    );
}

#[tokio::test]
async fn sync_account_accepts_eight_characters_and_rejects_seven() {
    let server = Sync::start();

    // The boundary: the handler tests `len() < 8`.
    let (app, dir, _store) = app_on_disk("sync-pw-7");
    let body = serde_json::json!({
        "server_url": server.base_url, "email": "a@b.co", "password": "1234567",
    });
    let (status, _) = req_json(&app, "POST", "/api/sync/account", Some(body.to_string())).await;
    assert_eq!(status, 400, "seven characters must be rejected");
    assert!(
        !dir.join("sync.json").exists(),
        "a rejected signup must not leave a config behind"
    );

    let (app, dir, _store) = app_on_disk("sync-pw-8");
    let body = serde_json::json!({
        "server_url": server.base_url, "email": "a@b.co", "password": "12345678",
    });
    let (status, _) = req_json(&app, "POST", "/api/sync/account", Some(body.to_string())).await;
    assert_eq!(status, 200, "eight characters must be accepted");
    assert!(
        dir.join("sync.json").exists(),
        "an accepted signup must save"
    );
}

#[tokio::test]
async fn sync_account_reports_an_upstream_failure_and_saves_nothing() {
    let server = Sync::start();
    server.reject_signups();
    let (app, dir, _store) = app_on_disk("sync-signup-refused");
    let body = serde_json::json!({
        "server_url": server.base_url, "email": "a@b.co", "password": "long enough password",
    });

    let (status, _) = req_json(&app, "POST", "/api/sync/account", Some(body.to_string())).await;
    assert_eq!(status, 502, "an upstream signup failure is a bad gateway");
    assert!(
        !dir.join("sync.json").exists(),
        "a failed signup must not leave a config that points at no account"
    );
}

#[tokio::test]
async fn sync_backup_and_restore_require_a_configured_account() {
    let (app, _dir, _store) = app_on_disk("sync-unconfigured");
    let body = serde_json::json!({ "password": "long enough password" }).to_string();

    let (status, _) = req_json(&app, "POST", "/api/sync/backup", Some(body.clone())).await;
    assert_eq!(
        status, 412,
        "no account is a precondition failure, not a 500"
    );
    let (status, _) = req_json(&app, "POST", "/api/sync/restore", Some(body)).await;
    assert_eq!(
        status, 412,
        "no account is a precondition failure, not a 500"
    );
}

#[tokio::test]
async fn sync_backup_uploads_ciphertext_not_the_database() {
    let server = Sync::start();
    let (app, dir, store) = app_on_disk("sync-backup");
    for i in 0..3 {
        store.insert(&entry(&format!("b{i}"))).unwrap();
    }
    // The store is still OPEN, which is the state `pliny serve` is always in.
    let db = pliny::config::db_path(&dir);
    assert!(
        sidecar(&db, "wal").exists(),
        "the writes should still be in the write-ahead log"
    );
    configure(&dir, &server.base_url);

    let body = serde_json::json!({ "password": "long enough password" }).to_string();
    let (status, j) = req_json(&app, "POST", "/api/sync/backup", Some(body)).await;
    assert_eq!(
        status, 200,
        "the endpoint must drive the backup to completion"
    );
    assert_eq!(j["backed_up"], true);

    let uploaded = server.uploaded();
    assert!(
        !uploaded.is_empty(),
        "the endpoint must upload the ciphertext it produced"
    );
    assert!(
        !uploaded.starts_with(b"SQLite format 3"),
        "the upload must be ciphertext: a raw database upload would send the user's \
         notes to the server in the clear"
    );
}

#[tokio::test]
async fn sync_restore_brings_back_every_row() {
    let server = Sync::start();
    let dir = tmp_dir("sync-round-trip");
    let db = pliny::config::db_path(&dir);
    let pw = serde_json::json!({ "password": "long enough password" }).to_string();
    let rows = 4;

    {
        // A server holding four rows, with the store OPEN while it backs up.
        let store = std::sync::Arc::new(Store::open(&db).unwrap());
        for i in 0..rows {
            store.insert(&entry(&format!("r{i}"))).unwrap();
        }
        let app = pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
            store,
            embedder: None,
            data_dir: dir.clone(),
        }));
        configure(&dir, &server.base_url);
        let (status, _) = req_json(&app, "POST", "/api/sync/backup", Some(pw.clone())).await;
        assert_eq!(status, 200);
    }

    // The machine is lost: the database and both sidecars are gone.
    let _ = std::fs::remove_file(&db);
    let _ = std::fs::remove_file(sidecar(&db, "wal"));
    let _ = std::fs::remove_file(sidecar(&db, "shm"));
    assert!(!db.exists(), "the local database should be gone");

    {
        // A fresh process restoring. Its store is deliberately in-memory and
        // irrelevant: `sync_restore` works from `data_dir` alone, and using the
        // file-backed store here would put a SQLite handle on the very file the
        // restore is writing.
        let app = pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
            store: std::sync::Arc::new(Store::open_in_memory().unwrap()),
            embedder: None,
            data_dir: dir.clone(),
        }));
        let (status, j) = req_json(&app, "POST", "/api/sync/restore", Some(pw)).await;
        assert_eq!(
            status, 200,
            "the endpoint must drive the restore to completion"
        );
        assert_eq!(j["restored"], true);
    }

    let recovered = Store::open(&db).unwrap();
    assert_eq!(
        recovered.count().unwrap(),
        rows,
        "every committed row must come back, including the ones that were only in \
         the write-ahead log when the backup ran"
    );
    // The stale-WAL guarantee is proven in `tests/backup.rs`, where the store can
    // be held OPEN across the restore — closing it here would checkpoint and
    // delete the WAL, making the assertion pass whatever the code did.
}

#[tokio::test]
async fn sync_restore_fails_on_a_wrong_password_and_leaves_the_database_alone() {
    let server = Sync::start();
    let dir = tmp_dir("sync-restore-wrong-pw");
    let db = pliny::config::db_path(&dir);
    let pw = serde_json::json!({ "password": "long enough password" }).to_string();

    {
        let store = std::sync::Arc::new(Store::open(&db).unwrap());
        store.insert(&entry("keep-me")).unwrap();
        let app = pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
            store,
            embedder: None,
            data_dir: dir.clone(),
        }));
        configure(&dir, &server.base_url);
        let (status, _) = req_json(&app, "POST", "/api/sync/backup", Some(pw)).await;
        assert_eq!(status, 200);
    }

    let before = std::fs::read(&db).unwrap();
    server.reject_logins();

    let app = pliny::server::router(std::sync::Arc::new(pliny::server::AppState {
        store: std::sync::Arc::new(Store::open_in_memory().unwrap()),
        embedder: None,
        data_dir: dir.clone(),
    }));
    let (status, _) = req_json(
        &app,
        "POST",
        "/api/sync/restore",
        Some(serde_json::json!({ "password": "wrong password" }).to_string()),
    )
    .await;
    assert!(
        status >= 500,
        "a refused login surfaces as a server error here, not a success: got {status}"
    );
    assert_eq!(
        std::fs::read(&db).unwrap(),
        before,
        "a failed restore must leave the local database byte-for-byte untouched"
    );
}

/// A restore must take effect WITHOUT a restart.
///
/// `sync_restore` replaces the database file, but the server holds a connection
/// opened before it. That connection keeps serving the old database from its own
/// page cache, so every route goes on answering with data the restore already
/// overwrote — and its next checkpoint can write that stale snapshot back over
/// the restored file. Found by driving the real dashboard: the panel said
/// "Restored", the file on disk had 3 rows, and `/api/stats` still said 4.
#[tokio::test]
async fn sync_restore_takes_effect_without_a_restart() {
    let server = Sync::start();
    let (app, dir, store) = app_on_disk("sync-restore-live");
    let pw = serde_json::json!({ "password": "long enough password" }).to_string();

    for i in 0..3 {
        store.insert(&entry(&format!("live{i}"))).unwrap();
    }
    configure(&dir, &server.base_url);
    let (status, _) = req_json(&app, "POST", "/api/sync/backup", Some(pw.clone())).await;
    assert_eq!(status, 200);
    assert_eq!(store.count().unwrap(), 3);

    // A row that arrives after the backup. Restoring must remove it.
    store.insert(&entry("after-the-backup")).unwrap();
    assert_eq!(store.count().unwrap(), 4, "the extra row is really there");

    let (status, _) = req_json(&app, "POST", "/api/sync/restore", Some(pw)).await;
    assert_eq!(status, 200, "the same app instance drives the restore");

    // The SAME store the app serves from, not a fresh one.
    assert_eq!(
        store.count().unwrap(),
        3,
        "the restored file must be what this process serves from now: a stale \
         connection answers with the data the restore overwrote"
    );

    // And the API the dashboard actually calls must agree.
    let (status, body) = req_json(&app, "GET", "/api/stats", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        body["total_entries"], 3,
        "the dashboard must see the restored count without a restart: {body}"
    );
}
