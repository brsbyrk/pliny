//! Pliny's own operations, declared as an avlu capability surface.
//!
//! The fence is the product: Pliny declares every operation it has, and the
//! harness may reach exactly these and nothing else. Declaring `delete_collection`
//! even though no model should ever call it is deliberate — an operation Pliny has
//! and an agent cannot reach is fine; one an agent reaches undeclared is not.
//!
//! The handlers delegate to `McpServer`'s existing tool methods rather than
//! reimplementing them, so the fenced path and the MCP path cannot drift apart.
//!
//! Three scopes, and the narrowest is the default:
//!
//! * `reader` — the four observing capabilities, `Read` only.
//! * `editor` — the writing six plus the reads, `Read` + `Write`.
//! * `admin`  — everything, including the destructive one.
//!
//! A write or destructive call never runs inline: `Harness::call` returns
//! `Outcome::Plan`, and the host approves it. That is the safety story after
//! fine-tuning, where a model's own confidence is not trustworthy.

pub mod needle;

use std::sync::Arc;

use avlu::{Builder, CapabilitySpec, Effect, HandlerError, Harness, Scope};
use serde_json::{Value, json};

use crate::mcp::McpServer;

/// Capabilities that only observe. This is the surface a model is given.
pub const READ_CAPABILITIES: [&str; 4] = [
    "search",
    "get_entry",
    "list_collections",
    "list_collection_entries",
];

/// Capabilities that change state but can be undone by another call.
pub const WRITE_CAPABILITIES: [&str; 6] = [
    "ingest",
    "note",
    "create_collection",
    "add_to_collection",
    "remove_from_collection",
    "star",
];

/// Capabilities that cannot be undone.
pub const DESTRUCTIVE_CAPABILITIES: [&str; 1] = ["delete_collection"];

/// Wrap a handler's text result as the JSON the surface returns, turning a
/// handler failure into the error the harness reports.
fn value_of(result: Result<String, String>) -> Result<Value, HandlerError> {
    result
        .map(|s| json!({ "result": s }))
        .map_err(HandlerError::new)
}

/// Declare Pliny's surface and return the harness. A malformed schema fails here,
/// at startup, rather than on the first call that happens to use it.
///
/// # Panics
/// Panics if a declared schema does not compile — a declaration defect is not a
/// runtime condition.
#[must_use]
pub fn harness(server: Arc<McpServer>) -> Harness {
    let s = &server;

    let search = Arc::clone(s);
    let get_entry = Arc::clone(s);
    let list_collections = Arc::clone(s);
    let list_collection_entries = Arc::clone(s);
    let ingest = Arc::clone(s);
    let note = Arc::clone(s);
    let create_collection = Arc::clone(s);
    let add_to_collection = Arc::clone(s);
    let remove_from_collection = Arc::clone(s);
    let delete_collection = Arc::clone(s);
    let star = Arc::clone(s);

    Builder::new()
        .capability(
            CapabilitySpec::new(
                "search",
                "Search the knowledge base by meaning and keywords.",
                Effect::Read,
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "What to search for" },
                    "limit": { "type": "integer", "description": "Max results (default 10)" }
                },
                "required": ["query"]
            })),
            move |args| value_of(search.tool_search(args)),
        )
        .capability(
            CapabilitySpec::new(
                "get_entry",
                "Fetch the full content of a specific entry by ID.",
                Effect::Read,
            )
            .with_schema(json!({
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            })),
            move |args| value_of(get_entry.tool_get_entry(args)),
        )
        .capability(
            CapabilitySpec::new(
                "list_collections",
                "List the collections entries can be filed into.",
                Effect::Read,
            )
            .with_schema(json!({ "type": "object", "properties": {} })),
            move |args| value_of(list_collections.tool_list_collections(args)),
        )
        .capability(
            CapabilitySpec::new(
                "list_collection_entries",
                "List the entries in one collection.",
                Effect::Read,
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "collection": { "type": "string", "description": "Collection name" },
                    "limit": { "type": "integer", "description": "Max results (default 50)" }
                },
                "required": ["collection"]
            })),
            move |args| value_of(list_collection_entries.tool_list_collection_entries(args)),
        )
        .capability(
            CapabilitySpec::new(
                "ingest",
                "Capture a URL into the knowledge base.",
                Effect::Write,
            )
            .with_schema(json!({
                "type": "object",
                "properties": { "url": { "type": "string", "description": "URL to capture" } },
                "required": ["url"]
            })),
            // `ingest` fetches over the network and is async; avlu handlers are
            // synchronous. This runs only under `spawn_blocking`, where a
            // Handle::block_on is legal. Called straight from an async context it
            // returns an error instead of panicking on the nested runtime.
            move |args| {
                let owned = args.clone();
                let server = Arc::clone(&ingest);
                match tokio::runtime::Handle::try_current() {
                    Ok(handle) => {
                        handle.block_on(async move { value_of(server.tool_ingest(&owned).await) })
                    }
                    Err(_) => Err(HandlerError::new("ingest requires a tokio runtime")),
                }
            },
        )
        .capability(
            CapabilitySpec::new(
                "note",
                "Write a plain-text note into the knowledge base.",
                Effect::Write,
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Note content" },
                    "title": { "type": "string", "description": "Optional title" }
                },
                "required": ["text"]
            })),
            move |args| value_of(note.tool_note(args)),
        )
        .capability(
            CapabilitySpec::new("create_collection", "Create a collection.", Effect::Write)
                .with_schema(json!({
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                })),
            move |args| value_of(create_collection.tool_create_collection(args)),
        )
        .capability(
            CapabilitySpec::new(
                "add_to_collection",
                "File entries into a collection.",
                Effect::Write,
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "collection": { "type": "string" },
                    "entries": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["collection", "entries"]
            })),
            move |args| value_of(add_to_collection.tool_add_to_collection(args)),
        )
        .capability(
            CapabilitySpec::new(
                "remove_from_collection",
                "Take entries out of a collection.",
                Effect::Write,
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "collection": { "type": "string" },
                    "entries": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["collection", "entries"]
            })),
            move |args| value_of(remove_from_collection.tool_remove_from_collection(args)),
        )
        .capability(
            CapabilitySpec::new("star", "Star or unstar entries.", Effect::Write).with_schema(
                json!({
                    "type": "object",
                    "properties": {
                        "entries": { "type": "array", "items": { "type": "string" } },
                        "starred": { "type": "boolean" }
                    },
                    "required": ["entries", "starred"]
                }),
            ),
            move |args| value_of(star.tool_star(args)),
        )
        .capability(
            CapabilitySpec::new(
                "delete_collection",
                "Delete a collection irreversibly.",
                Effect::Destructive,
            )
            .with_schema(json!({
                "type": "object",
                "properties": { "collection": { "type": "string" } },
                "required": ["collection"]
            })),
            move |args| value_of(delete_collection.tool_delete_collection(args)),
        )
        .build()
        .expect("every declared schema compiles")
}

/// The four observing capabilities. What a model is given by default.
#[must_use]
pub fn reader() -> Scope {
    READ_CAPABILITIES
        .iter()
        .fold(Scope::new("reader"), |s, name| s.grant(*name))
        .allow_effect(Effect::Read)
}

/// Reads and writes, for a human-approved session.
#[must_use]
pub fn editor() -> Scope {
    READ_CAPABILITIES
        .iter()
        .chain(WRITE_CAPABILITIES.iter())
        .fold(Scope::new("editor"), |s, name| s.grant(*name))
        .allow_effect(Effect::Read)
        .allow_effect(Effect::Write)
}

/// Everything, including the irreversible operation.
#[must_use]
pub fn admin() -> Scope {
    READ_CAPABILITIES
        .iter()
        .chain(WRITE_CAPABILITIES.iter())
        .chain(DESTRUCTIVE_CAPABILITIES.iter())
        .fold(Scope::new("admin"), |s, name| s.grant(*name))
        .allow_effect(Effect::Read)
        .allow_effect(Effect::Write)
        .allow_effect(Effect::Destructive)
}

/// The declarations a model is offered: name, description and schema, in the
/// shape a tool-calling prompt expects.
///
/// Taken FROM the built harness and filtered by name, so the model is never
/// offered something the harness does not hold, and never offered more than the
/// granted set.
#[must_use]
pub fn declarations(harness: &Harness, granted: &[&str]) -> Vec<Value> {
    harness
        .manifest()
        .into_iter()
        .filter(|spec| granted.contains(&spec.name.as_str()))
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "parameters": spec.schema,
            })
        })
        .collect()
}
