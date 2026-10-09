//! Axum HTTP server — API routes + embedded React dashboard.

use anyhow::Result;
use axum::{
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use rust_embed::RustEmbed;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::config::Config;
use crate::store::Store;

/// Embedded React frontend (ui/dist/).
#[derive(RustEmbed)]
#[folder = "ui/dist/"]
struct Assets;

/// Shared application state.
pub struct AppState {
    pub store: Arc<Store>,
    pub embedder: Option<Arc<crate::search::Embedder>>,
    pub data_dir: std::path::PathBuf,
}

/// Build the Axum router.
pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        // API
        .route("/api/health", get(health))
        .route("/api/entries", get(search))
        .route("/api/entry/:id", get(get_entry).delete(delete_entry).patch(update_entry))
        .route("/api/entry/:id/star", post(toggle_star))
        .route("/api/entry/:id/related", get(related_entries))
        .route("/api/entry/:id/connections", get(list_connections))
        .route("/api/connections", post(create_connection))
        .route("/api/ingest/add-url", post(ingest))
        .route("/api/notes", post(create_note))
        .route("/api/stats", get(stats))
        .route("/api/collections", get(list_collections).post(create_collection))
        .route("/api/collection/:id/add", post(add_to_collection))
        .route("/api/random", get(random))
        .route("/api/on-this-day", get(on_this_day))
        // Sync (zero-knowledge backup)
        .route("/api/sync/status", get(sync_status))
        .route("/api/sync/account", post(sync_account))
        .route("/api/sync/backup", post(sync_backup))
        .route("/api/sync/restore", post(sync_restore))
        // Serve embedded frontend (SPA fallback)
        .route("/", get(serve_index))
        .fallback(serve_frontend)
        .with_state(state)
}

/// Start the server.
pub async fn serve(config: &Config) -> Result<()> {
    let db_path = config.data_dir.join("pliny.db");
    let store = Arc::new(Store::open(&db_path)?);
    let count = store.count().unwrap_or(0);
    tracing::info!("Database: {} entries", count);

    // Try loading embedding model; auto-download if missing (first run).
    // Wrapped in Arc so the Telegram bot shares the ONE loaded model rather
    // than loading its own copy.
    let embedder = if crate::search::Embedder::is_available(&config.model_dir) {
        crate::search::Embedder::load(&config.model_dir)
            .ok()
            .map(Arc::new)
    } else {
        tracing::info!("Embedding model not found — downloading (~86 MB, one-time)...");
        match crate::setup::ensure_model(config).await {
            Ok(_) => crate::search::Embedder::load(&config.model_dir)
                .ok()
                .map(Arc::new),
            Err(e) => {
                tracing::warn!("Model download failed ({e}); falling back to keyword search. Run `pliny setup` to retry.");
                None
            }
        }
    };

    if embedder.is_some() {
        tracing::info!("Embeddings enabled (384-dim)");
    }

    let state = Arc::new(AppState {
        store: store.clone(),
        embedder,
        data_dir: config.data_dir.clone(),
    });

    // Start Telegram bot if token is set — it shares the loaded embedder.
    crate::message_source::start_bots(state.store.clone(), state.embedder.clone());

    let app = router(state);

    let addr: SocketAddr = format!("{}:{}", config.bind_host, config.port).parse()?;
    tracing::info!("Pliny → http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ── Route handlers ─────────────────────────────────────────────

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")}))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    starred: Option<bool>,
}

fn default_limit() -> usize {
    24
}

async fn search(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let query = params.q.unwrap_or_default();
    let page = params.page.max(1);

    if query.is_empty() {
        // Use date filter if provided, else recent
        let results = if params.from.is_some() || params.to.is_some() {
            state
                .store
                .list_by_date(params.from.as_deref(), params.to.as_deref(), params.limit)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        } else {
            state
                .store
                .list_recent(params.limit)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        };
        let total = state.store.count().unwrap_or(0);
        let entries: Vec<_> = results
            .into_iter()
            .filter(|e| !params.starred.unwrap_or(false) || e.starred)
            .collect();
        return Ok(Json(serde_json::json!({
            "entries": entries,
            "total": total,
            "page": page,
        })));
    }

    // Hybrid: fuse FTS5 with vector similarity when the embedding model is
    // loaded, so the dashboard searches by meaning, not only by keyword.
    let results = match &state.embedder {
        Some(embedder) => match embedder.embed(&query) {
            Ok(embedding) => state.store.search_hybrid(&query, &embedding, params.limit),
            Err(_) => state.store.search_fts(&query, params.limit),
        },
        None => state.store.search_fts(&query, params.limit),
    }
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(serde_json::json!({
        "entries": results,
        "total": results.len(),
        "page": page,
    })))
}

#[derive(Deserialize)]
struct IngestRequest {
    url: String,
}

/// Error body for a failed ingest — a bare status code tells a client nothing.
fn ingest_error(status: StatusCode, message: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(serde_json::json!({ "status": "error", "error": message })),
    )
}

async fn ingest(
    State(state): State<Arc<AppState>>,
    Json(body): Json<IngestRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let client = reqwest::Client::new();
    let entry = crate::extractors::extract(&client, &body.url)
        .await
        .map_err(|_| {
            ingest_error(
                StatusCode::BAD_GATEWAY,
                "could not fetch or extract that URL",
            )
        })?;

    match entry {
        Some(entry) => {
            let id = entry.id.to_string();
            let inserted =
                crate::store::store_entry(&state.store, state.embedder.as_deref(), &entry)
                    .map_err(|_| {
                        ingest_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "could not store the entry",
                        )
                    })?;

            Ok(Json(serde_json::json!({
                "status": if inserted { "ingested" } else { "duplicate" },
                "entry_id": id,
            })))
        }
        None => Ok(Json(serde_json::json!({
            "status": "no_content",
        }))),
    }
}

async fn stats(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, StatusCode> {
    let count = state
        .store
        .count()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"total_entries": count})))
}

#[derive(Deserialize)]
struct NoteRequest {
    content: String,
    #[serde(default)]
    title: Option<String>,
}

async fn create_note(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NoteRequest>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let title = body.title.unwrap_or_else(|| {
        body.content
            .lines()
            .next()
            .unwrap_or("Untitled")
            .chars()
            .take(80)
            .collect()
    });

    let slug = title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");

    let id = format!("note-{}-{}", slug, chrono::Utc::now().timestamp() % 100000);

    let entry = crate::core::Entry {
        id: crate::core::EntryId(id.clone()),
        source_url: String::new(),
        title,
        content: body.content,
        source_type: crate::core::SourceType::Note,
        tags: Vec::new(),
        created_at: chrono::Utc::now(),
        author: crate::core::Author::Human,
        derived_from: Vec::new(),
        confidence: 1.0,
    };

    crate::store::store_entry(&state.store, state.embedder.as_deref(), &entry)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(
        serde_json::json!({"status": "created", "entry_id": id}),
    ))
}

async fn get_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state
        .store
        .get_entry(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    match entry {
        Some(e) => Ok(Json(serde_json::json!({
            "id": e.id.to_string(),
            "title": e.title,
            "source_url": e.source_url,
            "source_type": e.source_type.as_str(),
            "content": e.content,
            "tags": e.tags,
            "created_at": e.created_at.to_rfc3339(),
            "author": e.author.as_str(),
            "derived_from": e.derived_from,
            "confidence": e.confidence,
        }))),
        None => Ok(Json(serde_json::json!({"error": "not_found"}))),
    }
}

#[derive(Deserialize)]
struct UpdateBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

async fn delete_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let deleted = state
        .store
        .delete(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"deleted": deleted})))
}

async fn update_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<UpdateBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    // Fetch current entry, apply partial update
    let current = state
        .store
        .get_entry(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let title = body.title.unwrap_or(current.title);
    let content = body.content.unwrap_or(current.content);

    let updated = state
        .store
        .update(&id, &title, &content)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"updated": updated})))
}

async fn toggle_star(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let starred = state
        .store
        .toggle_star(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"starred": starred})))
}

async fn list_connections(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conns = state
        .store
        .list_connections(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let items: Vec<_> = conns
        .into_iter()
        .map(|c| {
            serde_json::json!({
                "from": c.from.to_string(),
                "to": c.to.to_string(),
                "kind": c.kind.as_str(),
                "author": c.author.as_str(),
                "note": c.note,
                "confidence": c.confidence,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({"connections": items})))
}

#[derive(Deserialize)]
struct ConnectionBody {
    from: String,
    to: String,
    kind: String,
    #[serde(default)]
    note: String,
}

async fn create_connection(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ConnectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let kind = crate::core::ConnectionKind::from_wire(&body.kind).ok_or(StatusCode::BAD_REQUEST)?;
    let conn = crate::core::Connection {
        from: crate::core::EntryId(body.from),
        to: crate::core::EntryId(body.to),
        kind,
        author: crate::core::Author::Human,
        note: body.note,
        confidence: 1.0,
        created_at: chrono::Utc::now(),
    };
    state
        .store
        .add_connection(&conn)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"created": true})))
}

async fn random(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state
        .store
        .random_entry()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    match entry {
        Some(e) => Ok(Json(serde_json::json!({
            "id": e.id.to_string(), "title": e.title, "source_url": e.source_url,
            "source_type": e.source_type.as_str(), "created_at": e.created_at.to_rfc3339(),
        }))),
        None => Err(StatusCode::NOT_FOUND),
    }
}

async fn on_this_day(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entries = state
        .store
        .on_this_day()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "entries": entries })))
}

/// Minimum cosine similarity for an entry to count as "related".
///
/// Without a floor the top-5 are returned regardless of how unrelated they are,
/// so as soon as the base has a few entries the sidebar shows near-zero matches
/// as "Related". Measured on real data: the one genuinely related pair scored
/// 0.436 while every other pair was <= 0.205 — this sits in that gap. Below the
/// floor the sidebar shows its empty state instead of listing noise.
const RELATED_MIN_SCORE: f32 = 0.30;

async fn related_entries(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state
        .store
        .get_entry(&id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let Some(entry) = entry else {
        return Ok(Json(serde_json::json!({"related": []})));
    };

    // Use the embedder already loaded into AppState. Loading a fresh one here
    // would re-read the 86MB model on every request.
    if let Some(embedder) = &state.embedder {
        let text = crate::search::Embedder::embed_entry(&entry.title, &entry.content);
        let embedding = embedder
            .embed(&text)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let related = state
            .store
            .search_vec(&embedding, 6)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let ids: Vec<String> = related
            .into_iter()
            .filter(|(rid, score)| rid != &id && *score >= RELATED_MIN_SCORE)
            .take(5)
            .map(|(rid, _)| rid)
            .collect();
        return Ok(Json(serde_json::json!({"related": ids})));
    }

    // Fallback: FTS5 search on title keywords
    let keywords: String = entry
        .title
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" OR ");
    if keywords.is_empty() {
        return Ok(Json(serde_json::json!({"related": []})));
    }
    let results = state
        .store
        .search_fts(&keywords, 6)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let ids: Vec<String> = results
        .into_iter()
        .filter(|r| r.id != id)
        .take(5)
        .map(|r| r.id)
        .collect();
    Ok(Json(serde_json::json!({"related": ids})))
}

// ── Static file serving ────────────────────────────────────────

#[derive(Deserialize)]
struct CollectionBody {
    name: Option<String>,
    entry_id: Option<String>,
}

async fn list_collections(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let cols = state
        .store
        .list_collections()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let items: Vec<_> = cols
        .into_iter()
        .map(|(id, name, count)| serde_json::json!({"id": id, "name": name, "count": count}))
        .collect();
    Ok(Json(serde_json::json!({"collections": items})))
}

async fn create_collection(
    State(state): State<Arc<AppState>>,
    Json(body): Json<CollectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name = body.name.ok_or(StatusCode::BAD_REQUEST)?;
    let id = state
        .store
        .create_collection(&name)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"id": id, "name": name})))
}

async fn add_to_collection(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<CollectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry_id = body.entry_id.ok_or(StatusCode::BAD_REQUEST)?;
    let added = state
        .store
        .add_to_collection(&id, &entry_id)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({"added": added})))
}

async fn serve_index() -> impl IntoResponse {
    serve_asset("index.html")
}

async fn serve_frontend(req: axum::http::Request<axum::body::Body>) -> impl IntoResponse {
    serve_asset(req.uri().path())
}

fn serve_asset(path: &str) -> Response {
    let path = path.trim_start_matches('/');

    match Assets::get(path) {
        Some(file) => {
            let content_type = match path.rsplit('.').next() {
                Some("html") => "text/html",
                Some("css") => "text/css",
                Some("js") => "application/javascript",
                Some("json") => "application/json",
                Some("png") => "image/png",
                Some("svg") => "image/svg+xml",
                Some("woff2") => "font/woff2",
                _ => "application/octet-stream",
            };
            let mut response = Response::new(axum::body::Body::from(file.data));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static(content_type),
            );
            response
        }
        None => {
            // SPA fallback: serve index.html for client-side routing
            if let Some(file) = Assets::get("index.html") {
                let mut response = Response::new(axum::body::Body::from(file.data));
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static("text/html"),
                );
                response
            } else {
                let mut resp = Response::new(axum::body::Body::from("Not Found"));
                *resp.status_mut() = StatusCode::NOT_FOUND;
                resp
            }
        }
    }
}

// ── Sync (zero-knowledge backup) handlers ────────────────────────

#[derive(Deserialize)]
struct SyncAccountBody {
    email: String,
    server_url: String,
    password: String,
}

#[derive(Deserialize)]
struct SyncPasswordBody {
    password: String,
}

/// Report whether a sync account is configured.
async fn sync_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let configured = crate::backup::load_config(&state.data_dir)
        .map(|c| c.is_some())
        .unwrap_or(false);
    Json(serde_json::json!({ "configured": configured }))
}

/// Configure + register the sync account.
async fn sync_account(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncAccountBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if body.password.len() < 8 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let cfg = crate::backup::SyncConfig {
        server_url: body.server_url.trim_end_matches('/').to_string(),
        email: body.email.trim().to_lowercase(),
        salt: crate::backup::crypto::generate_salt().to_vec(),
    };
    crate::backup::signup(&cfg, &body.password)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    crate::backup::save_config(&state.data_dir, &cfg)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "configured": true })))
}

/// Create a backup: consistent snapshot → encrypt → upload.
async fn sync_backup(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncPasswordBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let sync = crate::backup::load_config(&state.data_dir)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::PRECONDITION_FAILED)?;

    // Consistent snapshot (safe while the DB is open).
    let snapshot = state.data_dir.join("backup-snapshot.tmp");
    state
        .store
        .backup_snapshot(&snapshot)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let result = crate::backup::backup(&sync, &body.password, &snapshot).await;
    std::fs::remove_file(&snapshot).ok();

    result.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "backed_up": true })))
}

/// Restore the latest backup: download → decrypt → write to the DB path.
async fn sync_restore(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncPasswordBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let sync = crate::backup::load_config(&state.data_dir)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::PRECONDITION_FAILED)?;

    let db_path = state.data_dir.join("pliny.db");
    crate::backup::restore(&sync, &body.password, &db_path)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "restored": true })))
}
