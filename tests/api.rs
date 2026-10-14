#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration tests for server API endpoints.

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
