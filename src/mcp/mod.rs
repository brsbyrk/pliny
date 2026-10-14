//! MCP (Model Context Protocol) server — stdio transport.
//!
//! Exposes Pliny's knowledge base to any MCP-capable AI agent
//! (Claude Code, Cursor, etc.). Reads JSON-RPC messages from stdin,
//! writes responses to stdout, one message per line.

use anyhow::Result;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::Arc;

use crate::search::Embedder;
use crate::store::Store;

/// MCP protocol revision this server advertises.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// Entry point — open the store, load the embedder, run the stdio loop.
pub fn run(config: &crate::config::Config) -> Result<()> {
    let db_path = config.data_dir.join("pliny.db");
    let store = Arc::new(Store::open(&db_path)?);

    let embedder = crate::config::model_dir().and_then(|d| {
        if Embedder::is_available(&d) {
            Embedder::load(&d).ok()
        } else {
            None
        }
    });

    let server = McpServer::new(store, embedder);
    server.run()
}

/// The MCP server — holds the store and optional embedder.
pub struct McpServer {
    /// The knowledge base every tool reads and writes.
    store: Arc<Store>,
    /// Embedding model for semantic search; None falls back to keyword-only search.
    embedder: Option<Embedder>,
}

impl McpServer {
    /// Build a server over the given store and optional embedder.
    pub fn new(store: Arc<Store>, embedder: Option<Embedder>) -> Self {
        Self { store, embedder }
    }

    /// Run the server loop until stdin closes.
    pub fn run(&self) -> Result<()> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut out = stdout.lock();

        for line in stdin.lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(&line) {
                Ok(m) => m,
                Err(_) => continue,
            };

            // Notifications have no id — no response.
            let id = msg.get("id").cloned();
            let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");

            if id.is_none() {
                // Notification — e.g. notifications/initialized
                continue;
            }

            let response = self.handle(method, msg.get("params").cloned().unwrap_or(json!({})));
            let mut payload = json!({
                "jsonrpc": "2.0",
                "id": id,
            });
            match response {
                Ok(result) => {
                    payload["result"] = result;
                }
                Err(e) => {
                    payload["error"] = json!({
                        "code": -32000,
                        "message": e,
                    });
                }
            }
            writeln!(out, "{}", payload)?;
            out.flush()?;
        }
        Ok(())
    }

    /// Dispatch one JSON-RPC request by method name. Err carries the JSON-RPC error message for an unknown method or a failing tool.
    fn handle(&self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "initialize" => Ok(self.initialize()),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => self.tools_call(params),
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
                    "name": "love",
                    "description": "Toggle the loved (favourite) flag on an entry — separate from the starred flag.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "description": "Entry ID" }
                        },
                        "required": ["id"]
                    }
                },
                {
                    "name": "connect",
                    "description": "Create a typed connection between two entries (supports/contradicts/references/derived_from).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "from": { "type": "string", "description": "Source entry ID" },
                            "to": { "type": "string", "description": "Target entry ID" },
                            "kind": { "type": "string", "enum": ["supports", "contradicts", "references", "derived_from"], "description": "Relationship type" },
                            "note": { "type": "string", "description": "Optional explanation" }
                        },
                        "required": ["from", "to", "kind"]
                    }
                },
                {
                    "name": "list_connections",
                    "description": "List all typed connections to or from an entry.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "description": "Entry ID" }
                        },
                        "required": ["id"]
                    }
                },
                {
                    "name": "synthesize",
                    "description": "Write an AI-synthesized insight entry derived from other entries.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string", "description": "Insight title" },
                            "content": { "type": "string", "description": "Synthesized text" },
                            "agent": { "type": "string", "description": "Agent name for provenance" },
                            "derived_from": { "type": "array", "items": { "type": "string" }, "description": "Source entry IDs" },
                            "confidence": { "type": "number", "description": "0.0-1.0 confidence (default 0.7)" }
                        },
                        "required": ["title", "content", "derived_from"]
                    }
                }
            ]
        })
    }

    /// Run the tool named in `params` and wrap its text as an MCP content block. Err when the name is unknown or the tool fails.
    fn tools_call(&self, params: Value) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or("missing tool name")?;
        let args = params.get("arguments").cloned().unwrap_or(json!({}));

        let text = match name {
            "search" => self.tool_search(&args),
            "ingest" => self.tool_ingest(&args),
            "note" => self.tool_note(&args),
            "get_entry" => self.tool_get_entry(&args),
            "love" => self.tool_love(&args),
            "connect" => self.tool_connect(&args),
            "list_connections" => self.tool_list_connections(&args),
            "synthesize" => self.tool_synthesize(&args),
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
    fn tool_search(&self, args: &Value) -> Result<String, String> {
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
        for (i, r) in results.iter().enumerate() {
            out.push_str(&format!(
                "{}. {}{} [{}]\n   {}\n   id: {}\n",
                i + 1,
                if r.loved { "♥ " } else { "" },
                r.title,
                r.source_type,
                r.snippet,
                r.id
            ));
        }
        Ok(out)
    }

    /// Fetch and extract one URL and store it. Reports whether it was newly stored or already present.
    fn tool_ingest(&self, args: &Value) -> Result<String, String> {
        let url = args
            .get("url")
            .and_then(|u| u.as_str())
            .ok_or("url required")?;
        let client = reqwest::Client::builder()
            .user_agent("Pliny/0.1")
            .build()
            .map_err(|e| e.to_string())?;

        let entry = tokio::runtime::Handle::current()
            .block_on(crate::extractors::extract(&client, url))
            .map_err(|e| e.to_string())?;

        match entry {
            Some(entry) => {
                let id = entry.id.to_string();
                let title = entry.title.clone();
                let inserted =
                    crate::store::store_entry(&self.store, self.embedder.as_ref(), &entry)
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
    fn tool_note(&self, args: &Value) -> Result<String, String> {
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
        let entry = crate::core::Entry::captured(
            id.clone(),
            String::new(),
            title,
            text.to_string(),
            crate::core::SourceType::Note,
            Vec::new(),
        );
        crate::store::store_entry(&self.store, self.embedder.as_ref(), &entry)
            .map_err(|e| e.to_string())?;
        Ok(format!("Note saved [id: {}]", id.0))
    }

    /// Return one entry's title, author, confidence and content, plus its sources. A missing id is reported in the text, not as an error.
    fn tool_get_entry(&self, args: &Value) -> Result<String, String> {
        let id = args
            .get("id")
            .and_then(|i| i.as_str())
            .ok_or("id required")?;
        match self.store.get_entry(id).map_err(|e| e.to_string())? {
            Some(entry) => {
                let loved = self.store.is_loved(id).unwrap_or(false);
                let mut out = format!(
                    "Title: {}\nAuthor: {}\nConfidence: {}\nLoved: {}\n\n{}\n",
                    entry.title,
                    entry.author.as_str(),
                    entry.confidence,
                    if loved { "yes" } else { "no" },
                    entry.content
                );
                if !entry.derived_from.is_empty() {
                    out.push_str(&format!(
                        "\nDerived from: {}\n",
                        entry.derived_from.join(", ")
                    ));
                }
                Ok(out)
            }
            None => Ok(format!("Entry not found: {id}")),
        }
    }

    /// Toggle an entry's loved flag. Reports the new state, or that the id is unknown.
    fn tool_love(&self, args: &Value) -> Result<String, String> {
        let id = args
            .get("id")
            .and_then(|i| i.as_str())
            .ok_or("id required")?;
        match self.store.get_entry(id).map_err(|e| e.to_string())? {
            Some(entry) => {
                let loved = self.store.toggle_love(id).map_err(|e| e.to_string())?;
                Ok(format!(
                    "{}: {} [id: {id}]",
                    if loved { "Loved" } else { "Unloved" },
                    entry.title
                ))
            }
            None => Ok(format!("Entry not found: {id}")),
        }
    }

    /// Store a typed connection between two entries. Err on an unknown kind string.
    fn tool_connect(&self, args: &Value) -> Result<String, String> {
        let from = args
            .get("from")
            .and_then(|f| f.as_str())
            .ok_or("from required")?;
        let to = args
            .get("to")
            .and_then(|t| t.as_str())
            .ok_or("to required")?;
        let kind_str = args
            .get("kind")
            .and_then(|k| k.as_str())
            .ok_or("kind required")?;
        let note = args
            .get("note")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();

        let kind = crate::core::ConnectionKind::from_wire(kind_str)
            .ok_or(format!("Invalid kind: {kind_str}"))?;

        let conn = crate::core::Connection {
            from: crate::core::EntryId(from.to_string()),
            to: crate::core::EntryId(to.to_string()),
            kind,
            author: crate::core::Author::Agent("mcp".to_string()),
            note,
            confidence: 1.0,
            created_at: chrono::Utc::now(),
        };
        self.store
            .add_connection(&conn)
            .map_err(|e| e.to_string())?;
        Ok(format!("Connected {from} --{}--> {to}", kind_str))
    }

    /// Render an entry's stored connections and its derived_from provenance.
    fn tool_list_connections(&self, args: &Value) -> Result<String, String> {
        let id = args
            .get("id")
            .and_then(|i| i.as_str())
            .ok_or("id required")?;
        let conns = self.store.list_connections(id).map_err(|e| e.to_string())?;

        // Provenance recorded at write time lives in the entry's `derived_from`,
        // not in the connections table. Reading only the table answered
        // "No connections." for every synthesized insight — so the one thing this
        // product exists to show was invisible to the tool built to show it.
        //
        // Derived here rather than written into the table by `synthesize`: one
        // stored source, one view built from it, so the two cannot drift apart.
        let derived: Vec<String> = self
            .store
            .get_entry(id)
            .map_err(|e| e.to_string())?
            .map(|e| e.derived_from)
            .unwrap_or_default();

        if conns.is_empty() && derived.is_empty() {
            return Ok("No connections.".to_string());
        }
        let mut out = String::new();
        for c in conns {
            out.push_str(&format!(
                "{} --{}--> {} ({})\n",
                c.from,
                c.kind.as_str(),
                c.to,
                c.note
            ));
        }
        for source in derived {
            out.push_str(&format!("{id} --derived_from--> {source}\n"));
        }
        Ok(out)
    }

    /// Store an insight citing at least one existing entry. Err when `derived_from` is empty or names an id that does not exist.
    fn tool_synthesize(&self, args: &Value) -> Result<String, String> {
        let title = args
            .get("title")
            .and_then(|t| t.as_str())
            .ok_or("title required")?;
        let content = args
            .get("content")
            .and_then(|c| c.as_str())
            .ok_or("content required")?;
        let agent = args.get("agent").and_then(|a| a.as_str()).unwrap_or("mcp");
        let derived_from = args
            .get("derived_from")
            .and_then(|d| d.as_array())
            .ok_or("derived_from array required")?
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        let confidence = args
            .get("confidence")
            .and_then(|c| c.as_f64())
            .unwrap_or(0.7) as f32;

        // Every cited source must exist, or the call fails.
        //
        // Measured before this guard: `derived_from` listing two ids that were
        // never ingested was accepted and stored with confidence 0.9 — a receipt
        // for a source that does not exist. `connect` refuses that (the foreign
        // key catches it), and the tool that exists to produce receipts must not
        // be the lax one. An insight's whole value is that its provenance is
        // checkable; a citation that resolves to nothing makes it unverifiable
        // while still looking trustworthy.
        let derived_from: Vec<String> = derived_from;
        if derived_from.is_empty() {
            return Err("derived_from must name at least one source".to_string());
        }
        for source in &derived_from {
            match self.store.exists(source) {
                Ok(true) => {}
                Ok(false) => return Err(format!("derived_from id not found: {source}")),
                Err(e) => return Err(format!("could not verify {source}: {e}")),
            }
        }

        // Same reason as `note`: a per-second id collapses several insights
        // written in one turn into one entry.
        let id = crate::core::EntryId::authored("synth", title, content);
        let entry = crate::core::Entry::synthesized(
            id.clone(),
            title.to_string(),
            content.to_string(),
            agent,
            derived_from,
            confidence,
        );
        crate::store::store_entry(&self.store, self.embedder.as_ref(), &entry)
            .map_err(|e| e.to_string())?;
        Ok(format!("Synthesized [id: {}]", id.0))
    }
}
