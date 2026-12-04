//! MCP (Model Context Protocol) server — stdio and HTTP transports.
//!
//! Exposes Pliny's knowledge base to any MCP-capable AI agent
//! (Claude Code, Cursor, etc.). Over stdio it reads JSON-RPC messages from
//! stdin and writes responses to stdout, one message per line; over HTTP the
//! server answers `POST /mcp` with one JSON-RPC reply per request.
//!
//! Both transports call the SAME async dispatcher. It is async because a tool
//! fetches a URL: blocking on the runtime that is driving the call panics
//! (`Cannot start a runtime from within a runtime`) and takes the caller's
//! server with it.

use anyhow::Result;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::search::Embedder;
use crate::store::Store;

/// MCP protocol revision this server advertises.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// Entry point — open the store, load the embedder, run the stdio loop.
pub async fn run(config: &crate::config::Config) -> Result<()> {
    let db_path = crate::config::db_path(&config.data_dir);
    let store = Arc::new(Store::open(&db_path)?);

    // Same single decision point as the server and the CLI: never rank by
    // vectors a different model produced.
    let embedder = crate::search::load_for(&store).map(Arc::new);

    let server = McpServer::new(store, embedder);
    server.run().await
}

/// The MCP server — holds the store and optional embedder.
pub struct McpServer {
    /// The knowledge base every tool reads and writes.
    store: Arc<Store>,
    /// Embedding model for semantic search; None falls back to keyword-only search.
    ///
    /// `Arc` rather than owned: the HTTP transport builds a server per request from
    /// the same `AppState` the dashboard uses, and the model cannot be cloned.
    embedder: Option<Arc<Embedder>>,
}

impl McpServer {
    /// Build a server over the given store and optional embedder.
    pub fn new(store: Arc<Store>, embedder: Option<Arc<Embedder>>) -> Self {
        Self { store, embedder }
    }

    /// Run the server loop until stdin closes.
    pub async fn run(&self) -> Result<()> {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        let mut out = tokio::io::stdout();

        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(&line) {
                Ok(m) => m,
                Err(_) => continue,
            };

            // Notifications get no reply; `handle_message` returns None for them.
            let Some(payload) = self.handle_message(&msg).await else {
                continue;
            };
            out.write_all(format!("{payload}\n").as_bytes()).await?;
            out.flush().await?;
        }
        Ok(())
    }

    /// Handle one JSON-RPC message and return the reply, or `None` when the
    /// message was a notification (which MUST NOT be answered).
    ///
    /// Both transports call this: the stdio loop and `POST /mcp`. One dispatcher
    /// is the point — a second copy would drift, and the tools are the product.
    pub async fn handle_message(&self, msg: &Value) -> Option<Value> {
        // A notification has no id. `notifications/initialized` is the common one.
        let id = msg.get("id")?.clone();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));

        let mut payload = json!({ "jsonrpc": "2.0", "id": id });
        match self.handle(method, params).await {
            Ok(result) => payload["result"] = result,
            Err(e) => {
                payload["error"] = json!({ "code": -32000, "message": e });
            }
        }
        Some(payload)
    }

    /// Dispatch one JSON-RPC request by method name. Err carries the JSON-RPC error message for an unknown method or a failing tool.
    async fn handle(&self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "initialize" => Ok(self.initialize()),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => self.tools_call(params).await,
            _ => Err(format!("Unknown method: {method}")),
        }
    }

    /// Reply to the `initialize` handshake: protocol version, capabilities and server name.
    fn initialize(&self) -> Value {
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {
                "tools": { "listChanged": false }
            },
            "serverInfo": {
                "name": "pliny",
                "version": env!("CARGO_PKG_VERSION"),
            }
        })
    }

    /// The `tools/list` reply: every tool's name, description and JSON input schema.
    fn tools_list(&self) -> Value {
        json!({
            "tools": [
                {
                    "name": "search",
                    "description": "Search the knowledge base by meaning and keywords. Returns ranked entries with snippets.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string", "description": "What to search for" },
                            "limit": { "type": "integer", "description": "Max results (default 10)" }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "ingest",
                    "description": "Capture a URL into the knowledge base. Auto-detects source (web, X, YouTube, GitHub, Reddit).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "url": { "type": "string", "description": "URL to capture" }
                        },
                        "required": ["url"]
                    }
                },
                {
                    "name": "note",
                    "description": "Write a plain-text note into the knowledge base.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string", "description": "Note content" },
                            "title": { "type": "string", "description": "Optional title" }
                        },
                        "required": ["text"]
                    }
                },
                {
                    "name": "get_entry",
                    "description": "Fetch the full content of a specific entry by ID.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "description": "Entry ID" }
                        },
                        "required": ["id"]
                    }
                },
                {
                    "name": "list_collections",
                    "description": "List the collections entries can be filed into, with their sizes.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "list_collection_entries",
                    "description": "List the entries in one collection, newest first.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "collection": { "type": "string", "description": "Collection name" },
                            "limit": { "type": "integer", "description": "Max results (default 50)" }
                        },
                        "required": ["collection"]
                    }
                },
                {
                    "name": "create_collection",
                    "description": "Create a collection. An existing name is reported, not an error.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Collection name" }
                        },
                        "required": ["name"]
                    }
                },
                {
                    "name": "add_to_collection",
                    "description": "File entries into a collection by name.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "collection": { "type": "string", "description": "Collection name" },
                            "entries": { "type": "array", "items": { "type": "string" }, "description": "Entry IDs" }
                        },
                        "required": ["collection", "entries"]
                    }
                },
                {
                    "name": "remove_from_collection",
                    "description": "Remove entries from a collection by name.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "collection": { "type": "string", "description": "Collection name" },
                            "entries": { "type": "array", "items": { "type": "string" }, "description": "Entry IDs" }
                        },
                        "required": ["collection", "entries"]
                    }
                },
                {
                    "name": "delete_collection",
                    "description": "Delete a collection. The entries themselves stay in the library.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "collection": { "type": "string", "description": "Collection name" }
                        },
                        "required": ["collection"]
                    }
                },
                {
                    "name": "star",
                    "description": "Star entries as favourites, or unstar them with starred=false. Idempotent.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "entries": { "type": "array", "items": { "type": "string" }, "description": "Entry IDs" },
                            "starred": { "type": "boolean", "description": "true to star (default), false to unstar" }
                        },
                        "required": ["entries"]
                    }
                }
            ]
        })
    }

    /// Run the tool named in `params` and wrap its text as an MCP content block. Err when the name is unknown or the tool fails.
    async fn tools_call(&self, params: Value) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or("missing tool name")?;
        let args = params.get("arguments").cloned().unwrap_or(json!({}));

        let text = match name {
            "search" => self.tool_search(&args),
            "ingest" => self.tool_ingest(&args).await,
            "note" => self.tool_note(&args),
            "get_entry" => self.tool_get_entry(&args),
            "list_collections" => self.tool_list_collections(&args),
            "list_collection_entries" => self.tool_list_collection_entries(&args),
            "create_collection" => self.tool_create_collection(&args),
            "add_to_collection" => self.tool_add_to_collection(&args),
            "remove_from_collection" => self.tool_remove_from_collection(&args),
            "delete_collection" => self.tool_delete_collection(&args),
            "star" => self.tool_star(&args),
            _ => return Err(format!("Unknown tool: {name}")),
        }?;

        Ok(json!({
            "content": [
                { "type": "text", "text": text }
            ]
        }))
    }

    // ── Tool implementations ──────────────────────────────────────

    /// Search the base: hybrid semantic+keyword when an embedder is loaded, keyword-only otherwise. Returns a numbered title/snippet/id list, or "No results found."
    pub(crate) fn tool_search(&self, args: &Value) -> Result<String, String> {
        let query = args
            .get("query")
            .and_then(|q| q.as_str())
            .ok_or("query required")?;
        let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(10) as usize;

        let results = if let Some(embedder) = &self.embedder {
            let embedding = embedder.embed(query).map_err(|e| e.to_string())?;
            self.store
                .search_hybrid(query, &embedding, limit)
                .map_err(|e| e.to_string())?
        } else {
            self.store
                .search_fts(query, limit)
                .map_err(|e| e.to_string())?
        };

        if results.is_empty() {
            return Ok("No results found.".to_string());
        }

        let mut out = String::new();

        // Hybrid search always returns its nearest neighbours: the vector leg
        // has no relevance floor, so a query matching nothing still yields a
        // full page. Say so rather than letting an agent read those as matches.
        let keyword_hits = results.iter().filter(|r| r.keyword_match).count();
        if keyword_hits == 0 {
            out.push_str("No entry contains those words — these are the closest by meaning.\n");
        }

        for (i, r) in results.iter().enumerate() {
            out.push_str(&format!(
                "{}. {} [{}]{} \n   {}\n   id: {}\n",
                i + 1,
                r.title,
                r.source_type,
                if r.keyword_match { "" } else { " · nearest" },
                r.snippet,
                r.id
            ));
        }
        Ok(out)
    }

    /// Fetch and extract one URL and store it. Reports whether it was newly stored or already present.
    pub(crate) async fn tool_ingest(&self, args: &Value) -> Result<String, String> {
        let url = args
            .get("url")
            .and_then(|u| u.as_str())
            .ok_or("url required")?;
        let client = reqwest::Client::builder()
            .user_agent("Pliny/0.1")
            .build()
            .map_err(|e| e.to_string())?;

        let entry = crate::extractors::extract(&client, url)
            .await
            .map_err(|e| e.to_string())?;

        match entry {
            Some(mut entry) => {
                entry.author = crate::core::Author::Agent("mcp".to_string());
                let id = entry.id.to_string();
                let title = entry.title.clone();
                let inserted =
                    crate::store::store_entry(&self.store, self.embedder.as_deref(), &entry)
                        .map_err(|e| e.to_string())?;
                if inserted {
                    Ok(format!("Ingested: {title} [id: {id}]"))
                } else {
                    Ok(format!("Already saved: {title} [id: {id}]"))
                }
            }
            None => Ok(format!("Could not extract: {url}")),
        }
    }

    /// Store plain text as a note, titling it from the first 60 characters when none is given.
    pub(crate) fn tool_note(&self, args: &Value) -> Result<String, String> {
        let text = args
            .get("text")
            .and_then(|t| t.as_str())
            .ok_or("text required")?;
        let title = args
            .get("title")
            .and_then(|t| t.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| text.chars().take(60).collect());

        // Unique per write, not per second. See EntryId::authored.
        let id = crate::core::EntryId::authored("note", &title, text);
        let mut entry = crate::core::Entry::captured(
            id.clone(),
            String::new(),
            title,
            text.to_string(),
            crate::core::SourceType::Note,
            Vec::new(),
        );
        // Written through MCP, so an agent put it here. Without this every
        // entry claims "Human capture" and the author field carries no
        // information at all.
        entry.author = crate::core::Author::Agent("mcp".to_string());
        crate::store::store_entry(&self.store, self.embedder.as_deref(), &entry)
            .map_err(|e| e.to_string())?;
        Ok(format!("Note saved [id: {}]", id.0))
    }

    /// Return one entry's title, author and content. A missing id is reported
    /// in the text, not as an error.
    pub(crate) fn tool_get_entry(&self, args: &Value) -> Result<String, String> {
        let id = args
            .get("id")
            .and_then(|i| i.as_str())
            .ok_or("id required")?;
        match self.store.get_entry(id).map_err(|e| e.to_string())? {
            Some(entry) => Ok(format!(
                "Title: {}\nAuthor: {}\n\n{}\n",
                entry.title,
                entry.author.as_str(),
                entry.content
            )),
            None => Ok(format!("Entry not found: {id}")),
        }
    }

    /// List the collections an entry can be filed into, with their sizes.
    pub(crate) fn tool_list_collections(&self, _args: &Value) -> Result<String, String> {
        // `list_all_collections`, so this agrees with the dashboard and the
        // CLI. Starred is always present, so there is no empty case.
        let cols = self
            .store
            .list_all_collections()
            .map_err(|e| e.to_string())?;
        let mut out = String::new();
        for (_, name, count) in cols {
            out.push_str(&format!("{name} ({count} entries)\n"));
        }
        Ok(out)
    }

    /// List the entries in one collection, newest first.
    pub(crate) fn tool_list_collection_entries(&self, args: &Value) -> Result<String, String> {
        let name = args
            .get("collection")
            .and_then(|c| c.as_str())
            .ok_or("collection required")?;
        let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(50) as usize;
        let col = self
            .store
            .collection_id_by_name(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no collection named {name:?}"))?;
        let rows = self
            .store
            .get_collection_entries(&col, limit)
            .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(format!("{name} is empty."));
        }
        let mut out = String::new();
        for (i, r) in rows.iter().enumerate() {
            out.push_str(&format!(
                "{}. {} [{}]\n   id: {}\n",
                i + 1,
                r.title,
                r.source_type,
                r.id
            ));
        }
        Ok(out)
    }

    /// Create a collection. Idempotent: an existing name is reported, not an error.
    pub(crate) fn tool_create_collection(&self, args: &Value) -> Result<String, String> {
        let name = args
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or("name required")?;
        let existed = self
            .store
            .collection_id_by_name(name)
            .map_err(|e| e.to_string())?
            .is_some();
        let id = self
            .store
            .create_collection(name)
            .map_err(|e| e.to_string())?;
        Ok(if existed {
            format!("Collection already exists: {name} [{id}]")
        } else {
            format!("Created collection: {name} [{id}]")
        })
    }

    /// File entries into a collection. An unknown entry id is reported, not dropped.
    pub(crate) fn tool_add_to_collection(&self, args: &Value) -> Result<String, String> {
        let name = args
            .get("collection")
            .and_then(|c| c.as_str())
            .ok_or("collection required")?;
        let ids = arg_string_array(args, "entries")?;
        let col = self
            .store
            .collection_id_by_name(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no collection named {name:?}"))?;
        let (mut added, mut present) = (0, 0);
        let mut failed: Vec<String> = Vec::new();
        for id in &ids {
            match self.store.add_to_collection(&col, id) {
                Ok(true) => added += 1,
                Ok(false) => present += 1,
                Err(e) => failed.push(format!("{id} ({e})")),
            }
        }
        let mut out = format!("Added {added} to {name}; {present} were already there.");
        if !failed.is_empty() {
            out.push_str(&format!("\nRefused: {}", failed.join(", ")));
        }
        Ok(out)
    }

    /// Remove entries from a collection.
    pub(crate) fn tool_remove_from_collection(&self, args: &Value) -> Result<String, String> {
        let name = args
            .get("collection")
            .and_then(|c| c.as_str())
            .ok_or("collection required")?;
        let ids = arg_string_array(args, "entries")?;
        let col = self
            .store
            .collection_id_by_name(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no collection named {name:?}"))?;
        let mut removed = 0;
        for id in &ids {
            if self
                .store
                .remove_from_collection(&col, id)
                .map_err(|e| e.to_string())?
            {
                removed += 1;
            }
        }
        Ok(format!("Removed {removed} from {name}."))
    }

    /// Delete a collection. The entries themselves stay in the library.
    pub(crate) fn tool_delete_collection(&self, args: &Value) -> Result<String, String> {
        let name = args
            .get("collection")
            .and_then(|c| c.as_str())
            .ok_or("collection required")?;
        let col = self
            .store
            .collection_id_by_name(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no collection named {name:?}"))?;
        let size = self.store.count_in_collection(&col).unwrap_or(0);
        if self
            .store
            .delete_collection(&col)
            .map_err(|e| e.to_string())?
        {
            Ok(format!(
                "Deleted collection: {name}. Its {size} entries stay in the library."
            ))
        } else {
            Ok(format!("Collection already gone: {name}"))
        }
    }

    /// Star entries, or unstar them. Idempotent, so re-running is safe.
    pub(crate) fn tool_star(&self, args: &Value) -> Result<String, String> {
        let ids = arg_string_array(args, "entries")?;
        let wanted = args
            .get("starred")
            .and_then(|s| s.as_bool())
            .unwrap_or(true);
        let mut done = 0;
        let mut unknown: Vec<String> = Vec::new();
        for id in &ids {
            if self
                .store
                .get_entry(id)
                .map_err(|e| e.to_string())?
                .is_none()
            {
                unknown.push(id.clone());
                continue;
            }
            self.store
                .set_starred(id, wanted)
                .map_err(|e| e.to_string())?;
            done += 1;
        }
        let verb = if wanted { "Starred" } else { "Unstarred" };
        let mut out = format!("{verb} {done}.");
        if !unknown.is_empty() {
            out.push_str(&format!("\nNot found: {}", unknown.join(", ")));
        }
        Ok(out)
    }
}

/// Read a required array of strings from tool arguments.
fn arg_string_array(args: &Value, key: &str) -> Result<Vec<String>, String> {
    args.get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{key} array required"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(|s| s.to_string())
                .ok_or_else(|| format!("{key} must contain only strings"))
        })
        .collect()
}
