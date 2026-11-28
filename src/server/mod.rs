//! Axum HTTP server — API routes + embedded React dashboard.

use anyhow::Result;
use axum::{
    Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Json, Response},
    routing::{delete, get, post},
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
    /// Shared handle to the SQLite store behind every request.
    pub store: Arc<Store>,
    /// Loaded embedding model; `None` when search falls back to keywords.
    pub embedder: Option<Arc<crate::search::Embedder>>,
    /// Directory holding the database and the sync config.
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
        .route("/api/ingest/add-url", post(ingest))
        .route("/api/notes", post(create_note))
        .route("/api/stats", get(stats))
        .route("/api/collections", get(list_collections).post(create_collection))
        .route("/api/collection/:id/add", post(add_to_collection))
        .route("/api/collection/:id/remove", post(remove_from_collection))
        .route("/api/collection/:id", delete(delete_collection))
        .route("/api/entry/:id/collections", get(entry_collections))
        .route("/api/random", get(random))
        .route("/api/on-this-day", get(on_this_day))
        // Sync (zero-knowledge backup)
        .route("/api/sync/status", get(sync_status))
        .route("/api/sync/account", post(sync_account))
        .route("/api/sync/backup", post(sync_backup))
        .route("/api/sync/restore", post(sync_restore))
        .route("/mcp", post(mcp_http).get(mcp_no_stream))
        // Serve embedded frontend (SPA fallback)
        .route("/", get(serve_index))
        .fallback(serve_frontend)
        .with_state(state)
}

/// Turn a store failure into a 500 **without discarding the reason**.
///
/// Every handler used to do `.map_err(internal_error)`,
/// so the API answered 500 and the cause vanished — the server logged only its
/// startup lines. The same failure was reported in full over MCP and destroyed
/// over HTTP, which made the dashboard the one surface you could not debug.
fn internal_error(e: impl std::fmt::Display) -> StatusCode {
    tracing::error!("store error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// Start the server.
pub async fn serve(config: &Config) -> Result<()> {
    let db_path = crate::config::db_path(&config.data_dir);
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
                tracing::warn!(
                    "Model download failed ({e}); falling back to keyword search. Run `pliny setup` to retry."
                );
                None
            }
        }
    };

    // Refuse to rank by vectors from another model.
    let embedder = embedder.filter(|e| match store.vectors_match(e.model_name()) {
        Ok(true) => true,
        Ok(false) => {
            tracing::warn!(
                "stored embeddings were produced by a different model than {:?} — semantic \
                 search is DISABLED until `pliny reindex` rebuilds them",
                e.model_name()
            );
            false
        }
        Err(err) => {
            tracing::warn!("could not check which model made the stored embeddings: {err}");
            false
        }
    });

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
    if addr.ip().is_loopback() {
        tracing::info!("Pliny → http://{addr}");
    } else {
        // Say it plainly: this API has no authentication at all.
        tracing::warn!(
            "Pliny → http://{addr} — LISTENING ON A NON-LOOPBACK ADDRESS, AND THE API HAS NO \
             AUTHENTICATION. Anyone who can reach this port can read, write and delete the \
             knowledge base. Set PLINY_HOST=127.0.0.1 to restrict it, or put it behind a \
             reverse proxy that authenticates."
        );
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ── Route handlers ─────────────────────────────────────────────

/// Liveness probe: returns `status: ok` with the crate version.
async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")}))
}

#[derive(Deserialize)]
/// Filters and paging for the entry listing and search endpoint.
struct SearchQuery {
    /// Free-text query; when empty, the most recent entries are listed instead.
    q: Option<String>,
    #[serde(default = "default_limit")]
    /// Maximum entries per page; defaults to `default_limit`.
    limit: usize,
    #[serde(default)]
    /// 1-based page number, echoed back in the response.
    page: usize,
    #[serde(default)]
    /// Inclusive lower bound on `created_at`, as an ISO-8601 date string.
    from: Option<String>,
    #[serde(default)]
    /// Inclusive upper bound on `created_at`, as an ISO-8601 date string.
    to: Option<String>,
    #[serde(default)]
    /// When true, return only starred entries.
    starred: Option<bool>,
    #[serde(default)]
    /// When set, list only the entries in this collection.
    collection: Option<String>,
}

/// Page size used when the client omits `limit` (24 entries).
fn default_limit() -> usize {
    24
}

/// List or search entries. An empty `q` lists the most recent entries
/// (narrowed by `from`/`to` and `starred`); a non-empty `q` runs hybrid
/// keyword+vector search when the embedder is loaded, else FTS5.
/// Returns 500 when the underlying store query fails.
async fn search(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let query = params.q.unwrap_or_default();
    let page = params.page.max(1);

    if query.is_empty() {
        // Use date filter if provided, else recent
        let results = if let Some(cid) = params.collection.as_deref() {
            state
                .store
                .get_collection_entries(cid, params.limit)
                .map_err(internal_error)?
        } else if params.from.is_some() || params.to.is_some() {
            state
                .store
                .list_by_date(params.from.as_deref(), params.to.as_deref(), params.limit)
                .map_err(internal_error)?
        } else {
            state
                .store
                .list_recent(params.limit)
                .map_err(internal_error)?
        };
        // Each view carries its OWN size. Reporting the library total under a
        // collection or Starred list is how "6 entries" appeared above one row.
        let mut starred = state.store.list_starred().map_err(internal_error)?;
        starred.truncate(params.limit);
        let (entries, total) = if let Some(cid) = params.collection.as_deref() {
            (results, state.store.count_in_collection(cid).unwrap_or(0))
        } else if params.starred.unwrap_or(false) {
            (starred, state.store.count_starred().unwrap_or(0))
        } else {
            (results, state.store.count().unwrap_or(0) as i64)
        };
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
    .map_err(internal_error)?;

    // How many hits the query's own terms matched. The remainder are nearest
    // neighbours from the vector leg, which has no relevance floor — so a
    // client can tell "these matched" from "these are merely close", and say so
    // rather than implying relevance it cannot establish.
    let keyword_matches = results.iter().filter(|r| r.keyword_match).count();

    Ok(Json(serde_json::json!({
        "entries": results,
        "total": results.len(),
        "keyword_matches": keyword_matches,
        "page": page,
    })))
}

#[derive(Deserialize)]
/// Request body for `POST /api/ingest/add-url`.
struct IngestRequest {
    /// URL to fetch, extract and store.
    url: String,
}

/// Error body for a failed ingest — a bare status code tells a client nothing.
fn ingest_error(status: StatusCode, message: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(serde_json::json!({ "status": "error", "error": message })),
    )
}

/// Fetch and store the entry behind `body.url`.
///
/// Answers `ingested`, `duplicate` for an already-stored URL, or
/// `no_content` when the page holds nothing extractable; 502 when the
/// fetch fails, 500 when the entry cannot be stored.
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

/// Return the total number of stored entries.
async fn stats(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, StatusCode> {
    let count = state.store.count().map_err(internal_error)?;
    Ok(Json(serde_json::json!({"total_entries": count})))
}

#[derive(Deserialize)]
/// Request body for `POST /api/notes`.
struct NoteRequest {
    /// Note body; the title is derived from its first line when omitted.
    content: String,
    #[serde(default)]
    /// Optional note title; when `None`, falls back to the first content line.
    title: Option<String>,
}

/// Create a text note from `body.content`, deriving an id from the title.
/// Returns `created` with the new entry id; 500 when storage fails.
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
    };

    crate::store::store_entry(&state.store, state.embedder.as_deref(), &entry)
        .map_err(internal_error)?;

    Ok(Json(
        serde_json::json!({"status": "created", "entry_id": id}),
    ))
}

/// Return one entry by id as JSON, or 404 when it does not exist.
/// 500 when the lookup itself fails.
async fn get_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state.store.get_entry(&id).map_err(internal_error)?;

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
        }))),
        // A missing entry is 404, not 200 with an error body. Measured: this
        // answered `200 {"error":"not_found"}`, so a client checking the status
        // code saw success — it fooled a check of my own that had just deleted an
        // entry. The dashboard already survives a non-ok response (it keeps the
        // stub it rendered), so the status can tell the truth.
        None => Err(StatusCode::NOT_FOUND),
    }
}

#[derive(Deserialize)]
/// Request body for patching an entry's title and content.
struct UpdateBody {
    #[serde(default)]
    /// Replacement title; `None` keeps the current value.
    title: Option<String>,
    #[serde(default)]
    /// Replacement content; `None` keeps the current value.
    content: Option<String>,
}

/// Delete the entry with the given id; reports whether a row was removed.
async fn delete_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let deleted = state.store.delete(&id).map_err(internal_error)?;
    Ok(Json(serde_json::json!({"deleted": deleted})))
}

/// Apply a partial title/content update to the entry with the given id.
/// 404 when the entry is missing, 500 when the update fails.
async fn update_entry(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<UpdateBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    // Fetch current entry, apply partial update
    let current = state
        .store
        .get_entry(&id)
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let title = body.title.unwrap_or(current.title);
    let content = body.content.unwrap_or(current.content);

    let updated = state
        .store
        .update(&id, &title, &content)
        .map_err(internal_error)?;
    Ok(Json(serde_json::json!({"updated": updated})))
}

/// Flip the starred flag on the entry with the given id; reports the new value.
async fn toggle_star(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let starred = state.store.toggle_star(&id).map_err(internal_error)?;
    Ok(Json(serde_json::json!({"starred": starred})))
}

/// Return one randomly chosen entry as a summary, or 404 when the base is empty.
async fn random(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state.store.random_entry().map_err(internal_error)?;
    match entry {
        Some(e) => Ok(Json(serde_json::json!({
            "id": e.id.to_string(), "title": e.title, "source_url": e.source_url,
            "source_type": e.source_type.as_str(), "created_at": e.created_at.to_rfc3339(),
        }))),
        None => Err(StatusCode::NOT_FOUND),
    }
}

/// Return entries created on today's month and day in earlier years.
async fn on_this_day(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entries = state.store.on_this_day().map_err(internal_error)?;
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

/// Return up to five entries most similar to the entry with the given id.
/// Uses vector similarity when the embedder is loaded, else title-keyword
/// FTS5; an empty list when the entry is missing or nothing clears the
/// similarity floor.
async fn related_entries(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry = state.store.get_entry(&id).map_err(internal_error)?;

    let Some(entry) = entry else {
        return Ok(Json(serde_json::json!({"related": []})));
    };

    // Use the embedder already loaded into AppState. Loading a fresh one here
    // would re-read the 86MB model on every request.
    if let Some(embedder) = &state.embedder {
        let text = crate::search::Embedder::embed_entry(&entry.title, &entry.content);
        let embedding = embedder.embed(&text).map_err(internal_error)?;
        let related = state
            .store
            .search_vec(&embedding, 6)
            .map_err(internal_error)?;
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
        .map_err(internal_error)?;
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
/// Request body shared by the collection endpoints.
struct CollectionBody {
    /// Collection name; required when creating a collection.
    name: Option<String>,
    /// Entry id; required when adding an entry to a collection.
    entry_id: Option<String>,
}

/// List every collection with its id, name and entry count.
async fn list_collections(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    // Not `list_collections`: the rail shows Starred as well, and every surface
    // must enumerate the same set.
    let cols = state.store.list_all_collections().map_err(internal_error)?;
    let items: Vec<_> = cols
        .into_iter()
        .map(|(id, name, count)| serde_json::json!({"id": id, "name": name, "count": count}))
        .collect();
    Ok(Json(serde_json::json!({"collections": items})))
}

/// Create a named collection. 400 when `name` is missing, 500 on failure.
async fn create_collection(
    State(state): State<Arc<AppState>>,
    Json(body): Json<CollectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name = body.name.ok_or(StatusCode::BAD_REQUEST)?;
    let id = state
        .store
        .create_collection(&name)
        .map_err(internal_error)?;
    Ok(Json(serde_json::json!({"id": id, "name": name})))
}

/// Add the entry `entry_id` to the collection in the path. 400 when the
/// body omits `entry_id`, 500 when the store call fails.
async fn add_to_collection(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<CollectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry_id = body.entry_id.ok_or(StatusCode::BAD_REQUEST)?;
    let added = state
        .store
        .add_to_collection(&id, &entry_id)
        .map_err(internal_error)?;
    Ok(Json(serde_json::json!({"added": added})))
}

/// Delete a collection. Reports whether a row was removed.
async fn delete_collection(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let deleted = state.store.delete_collection(&id).map_err(internal_error)?;
    Ok(Json(serde_json::json!({"deleted": deleted})))
}

/// Remove an entry from a collection. 400 when the body omits `entry_id`.
async fn remove_from_collection(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<CollectionBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let entry_id = body.entry_id.ok_or(StatusCode::BAD_REQUEST)?;
    let removed = state
        .store
        .remove_from_collection(&id, &entry_id)
        .map_err(internal_error)?;
    Ok(Json(serde_json::json!({"removed": removed})))
}

/// The collections an entry belongs to, as ids.
async fn entry_collections(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let cols = state
        .store
        .collections_for_entry(&id)
        .map_err(internal_error)?;
    Ok(Json(serde_json::json!({"collections": cols})))
}

/// Serve the dashboard's `index.html`.
async fn serve_index() -> impl IntoResponse {
    serve_asset("index.html")
}

/// SPA fallback: serve the asset at the request path, defaulting to index.html.
async fn serve_frontend(req: axum::http::Request<axum::body::Body>) -> Response {
    // An unmatched /api/ path is a WRONG ENDPOINT, not a client-side route.
    // Without this the SPA fallback answered every typo and every deleted
    // endpoint with 200 text/html, so a caller could not tell a bad request
    // from a good one — deleting /api/connections silently left it "working".
    if req.uri().path().starts_with("/api/") {
        return (StatusCode::NOT_FOUND, "no such API endpoint").into_response();
    }
    serve_asset(req.uri().path())
}

/// Serve an embedded asset by path, setting the content type from its
/// extension. An unknown path falls back to index.html for client-side
/// routing; if that is missing too, answers 404.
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
/// Request body for `POST /api/sync/account`.
struct SyncAccountBody {
    /// Account email; lower-cased before registration.
    email: String,
    /// Backup server base URL; a trailing slash is stripped.
    server_url: String,
    /// Account password; must be at least 8 characters.
    password: String,
}

#[derive(Deserialize)]
/// Request body carrying the password for backup and restore.
struct SyncPasswordBody {
    /// Password that unlocks the sync account's encryption key.
    password: String,
}

/// `GET /mcp` — the optional server-initiated SSE stream, which this server does
/// not offer.
///
/// Without this route the SPA fallback answers `GET /mcp` with HTML, so a client
/// probing for the stream gets a 200 full of markup instead of a straight answer.
/// 405 with `Allow: POST` is what the MCP Streamable HTTP transport says to send
/// when the server does not provide a stream.
async fn mcp_no_stream() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST")],
        Json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {
                "code": -32601,
                "message": "this server has no server-initiated stream; POST to /mcp",
            },
        })),
    )
        .into_response()
}

/// MCP over HTTP: one JSON-RPC message in, one reply out.
///
/// The knowledge base was reachable by an agent only by running `pliny mcp` as a
/// local subprocess — which in practice means logging on to the machine and
/// starting a process there. That made the "network" surface an ssh session. This
/// serves the SAME dispatcher the stdio server uses, under the same binding rules
/// as the rest of the API: loopback unless `PLINY_HOST` says otherwise, no auth.
///
/// It can WRITE (`note`, `ingest`, the collection tools), so it inherits the API's
/// posture exactly — do not put it on a network you would not give shell access to.
async fn mcp_http(State(state): State<Arc<AppState>>, body: axum::body::Bytes) -> Response {
    let msg: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") },
                })),
            )
                .into_response();
        }
    };

    let mcp = crate::mcp::McpServer::new(Arc::clone(&state.store), state.embedder.clone());
    match mcp.handle_message(&msg).await {
        Some(reply) => Json(reply).into_response(),
        // A notification gets no body, per JSON-RPC.
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Report whether a sync account is configured.
async fn sync_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    match crate::backup::load_config(&state.data_dir) {
        Ok(Some(_)) => Json(serde_json::json!({ "configured": true, "state": "ready" })),
        Ok(None) => Json(serde_json::json!({ "configured": false, "state": "unconfigured" })),
        // A config that EXISTS but will not parse used to be reported as
        // "not configured", which is the one answer that loses data: the
        // dashboard then offers to create an account, and creating one mints a
        // new salt, making every backup the user already has undecryptable.
        // Name the state, and name the file, so the panel can say what to move.
        Err(e) => {
            tracing::error!("the sync config exists but cannot be read: {e}");
            Json(serde_json::json!({
                "configured": false,
                "state": "corrupt",
                "detail": e.to_string(),
                "path": state.data_dir.join("sync.json").display().to_string(),
            }))
        }
    }
}

/// Configure + register the sync account.
async fn sync_account(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncAccountBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if body.password.len() < 8 {
        return Err(StatusCode::BAD_REQUEST);
    }
    // An unreadable config still holds the salt the user's existing backups were
    // encrypted with. Overwriting it mints a new salt and makes those backups
    // permanently unreadable, so refuse instead of helpfully destroying them.
    // `load_config` returns Ok(None) when the file is simply absent, which is
    // the only case that may proceed.
    if let Err(e) = crate::backup::load_config(&state.data_dir) {
        tracing::error!("refusing to overwrite an unreadable sync config: {e}");
        return Err(StatusCode::CONFLICT);
    }
    let cfg = crate::backup::SyncConfig {
        server_url: body.server_url.trim_end_matches('/').to_string(),
        email: body.email.trim().to_lowercase(),
        salt: crate::backup::crypto::generate_salt().to_vec(),
    };
    crate::backup::signup(&cfg, &body.password)
        .await
        .map_err(|e| {
            tracing::error!("upstream failed: {e}");
            StatusCode::BAD_GATEWAY
        })?;
    crate::backup::save_config(&state.data_dir, &cfg).map_err(internal_error)?;
    Ok(Json(serde_json::json!({ "configured": true })))
}

/// Create a backup: consistent snapshot → encrypt → upload.
async fn sync_backup(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncPasswordBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let sync = crate::backup::load_config(&state.data_dir)
        .map_err(internal_error)?
        .ok_or(StatusCode::PRECONDITION_FAILED)?;

    // No staging step: `backup` asks SQLite for a consistent snapshot itself, so
    // it is safe while the server holds the database. Staging one here was the
    // only reason this path differed from the CLI's, and it made a second copy
    // of the whole database on every upload.
    crate::backup::backup(
        &sync,
        &body.password,
        &crate::config::db_path(&state.data_dir),
    )
    .await
    .map_err(internal_error)?;
    Ok(Json(serde_json::json!({ "backed_up": true })))
}

/// Restore the latest backup: download → decrypt → write to the DB path.
async fn sync_restore(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncPasswordBody>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let sync = crate::backup::load_config(&state.data_dir)
        .map_err(internal_error)?
        .ok_or(StatusCode::PRECONDITION_FAILED)?;

    let db_path = crate::config::db_path(&state.data_dir);
    crate::backup::restore(&sync, &body.password, &db_path)
        .await
        .map_err(internal_error)?;
    // The restore REPLACED the file. This process still holds a connection to the
    // database that was just overwritten, and would go on answering from its own
    // page cache — and its next checkpoint could write that stale snapshot back
    // over the restored file. Reopen before answering `restored`.
    state.store.reload(&db_path).map_err(internal_error)?;
    Ok(Json(serde_json::json!({ "restored": true })))
}
