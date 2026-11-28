#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! The MCP server is how agents reach Pliny, and it had no automated test — the
//! 11 tools were verified by hand.
//!
//! These speak the real protocol over stdio to the real binary. Two properties
//! matter and both are asserted rather than assumed: the tool surface contains
//! no leftovers from the removed write-only graph, and a tool call actually
//! changes the database.
//!
//! The tools work by collection NAME and answer in prose, which is what these
//! tests check — the contract a client sees, not an imagined one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use httpmock::prelude::*;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pliny-mcp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Send every request, close stdin, and return the responses.
///
/// The transport is line-delimited JSON-RPC, so writing the whole script at once
/// is safe: the server answers in order.
fn mcp(dir: &Path, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pliny"))
        .env("PLINY_DATA_DIR", dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("failed to start the MCP server");

    {
        let stdin = child.stdin.as_mut().unwrap();
        for r in requests {
            writeln!(stdin, "{r}").unwrap();
        }
    } // dropping stdin closes it, which ends the server loop

    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON {l:?}: {e}")))
        .collect()
}

fn req(id: u64, method: &str, params: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// The handshake every client performs, plus whatever follows it.
fn session(tail: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut script = vec![
        req(
            1,
            "initialize",
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "pliny-test", "version": "0"}
            }),
        ),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    script.extend(tail);
    script
}

/// Look a response up by id, ignoring the handshake and notifications.
fn response(responses: &[serde_json::Value], id: u64) -> &serde_json::Value {
    responses
        .iter()
        .find(|r| r.get("id").and_then(|v| v.as_u64()) == Some(id))
        .unwrap_or_else(|| panic!("no response with id {id} in {responses:#?}"))
}

fn call(id: u64, name: &str, args: serde_json::Value) -> serde_json::Value {
    req(
        id,
        "tools/call",
        serde_json::json!({"name": name, "arguments": args}),
    )
}

/// The prose a tool returned. A tool-level failure arrives as `isError`.
fn text(response: &serde_json::Value) -> String {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response:#?}"
    );
    assert_ne!(
        response["result"]["isError"],
        serde_json::json!(true),
        "the tool reported a failure: {response:#?}"
    );
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text content in {response:#?}"))
        .to_string()
}

/// The id a `note` reports.
fn saved_id(body: &str) -> String {
    let start = body.find("[id: ").expect("a saved note reports its id") + 5;
    let end = body[start..].find(']').expect("the id is bracketed") + start;
    body[start..end].to_string()
}

fn tool_names(responses: &[serde_json::Value], id: u64) -> Vec<String> {
    response(responses, id)["result"]["tools"]
        .as_array()
        .expect("tools/list returns an array")
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_tool_surface_is_the_one_we_meant() {
    let dir = tmp_dir("surface");
    let responses = mcp(
        &dir,
        &session(vec![req(2, "tools/list", serde_json::json!({}))]),
    );
    let names = tool_names(&responses, 2);

    for expected in [
        "note",
        "ingest",
        "search",
        "get_entry",
        "list_collections",
        "list_collection_entries",
        "create_collection",
        "add_to_collection",
        "remove_from_collection",
        "delete_collection",
        "star",
    ] {
        assert!(
            names.contains(&expected.to_string()),
            "missing tool {expected}"
        );
    }

    // The typed-connection graph was removed as write-only. It must not come
    // back by accident.
    for gone in ["connect", "list_connections", "synthesize"] {
        assert!(
            !names.contains(&gone.to_string()),
            "{gone} was removed and must not be advertised"
        );
    }

    // Every tool carries a description and an input schema, or a client has
    // nothing to show the user and nothing to validate against.
    for tool in response(&responses, 2)["result"]["tools"]
        .as_array()
        .unwrap()
    {
        assert!(
            tool["description"].as_str().is_some_and(|d| !d.is_empty()),
            "tool {} has no description",
            tool["name"]
        );
        assert!(
            tool["inputSchema"].is_object(),
            "tool {} has no schema",
            tool["name"]
        );
    }
}

#[test]
fn a_note_written_over_mcp_is_readable_and_attributed() {
    let dir = tmp_dir("note");
    let responses = mcp(
        &dir,
        &session(vec![
            call(
                2,
                "note",
                serde_json::json!({"title": "MCP note", "text": "written by an agent"}),
            ),
            call(3, "search", serde_json::json!({"query": "agent"})),
        ]),
    );

    let id = saved_id(&text(response(&responses, 2)));

    let found = text(response(&responses, 3));
    assert!(
        found.contains("MCP note"),
        "the note should be findable over MCP: {found}"
    );

    // The author column is not a constant: MCP writes are marked as such, which
    // is the reason the column was kept instead of dropped.
    let conn = rusqlite::Connection::open(dir.join("pliny.db")).unwrap();
    let author: String = conn
        .query_row("SELECT author FROM entries WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        author, "agent:mcp",
        "the MCP surface must not be attributed to the human"
    );
}

/// A page served locally: the extractor runs for real, only the host is local,
/// so the test does not depend on the network.
const ARTICLE: &str = r#"<!DOCTYPE html>
<html>
<head><title>Receipts in practice</title></head>
<body>
    <article>
        <h1>Receipts in practice</h1>
        <p>An agent may write into a knowledge base, but the write is only
        trustworthy when the entry records who wrote it, where it came from and
        when. This paragraph gives readability a body to keep.</p>
        <p>A second paragraph adds enough text for the extractor to treat this
        page as an article rather than a stub, which is what the capture path
        must do for every link an agent saves.</p>
    </article>
</body>
</html>"#;

/// `ingest` is the capture tool, and it was the ONE tool no test called.
///
/// It also proves the extractor runs inside the async dispatcher: the previous
/// implementation blocked on the runtime that was driving it, so this call never
/// returned a reply — the stdio process panicked and died.
#[test]
fn an_ingest_over_mcp_stores_the_page_and_attributes_it_to_the_agent() {
    let dir = tmp_dir("ingest");
    let server = MockServer::start();
    let _page = server.mock(|when, then| {
        when.method(GET).path("/article");
        then.status(200)
            .header("content-type", "text/html")
            .body(ARTICLE);
    });

    let responses = mcp(
        &dir,
        &session(vec![
            call(
                2,
                "ingest",
                serde_json::json!({ "url": server.url("/article") }),
            ),
            call(3, "search", serde_json::json!({ "query": "receipts" })),
        ]),
    );

    let reply = text(response(&responses, 2));
    assert!(
        reply.starts_with("Ingested:"),
        "ingest must answer with the stored entry, not die: {reply}"
    );
    let id = saved_id(&reply);

    let found = text(response(&responses, 3));
    assert!(
        found.contains("Receipts in practice"),
        "the ingested page must be searchable: {found}"
    );

    let conn = rusqlite::Connection::open(dir.join("pliny.db")).unwrap();
    let author: String = conn
        .query_row("SELECT author FROM entries WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(author, "agent:mcp", "an MCP ingest is an agent write");
}

#[test]
fn collections_are_managed_over_mcp_and_starred_is_visible() {
    let dir = tmp_dir("collections");
    let responses = mcp(
        &dir,
        &session(vec![
            call(
                2,
                "note",
                serde_json::json!({"title": "Filed by an agent", "text": "body"}),
            ),
            call(
                3,
                "create_collection",
                serde_json::json!({"name": "Agent pick"}),
            ),
            call(4, "list_collections", serde_json::json!({})),
        ]),
    );
    let id = saved_id(&text(response(&responses, 2)));
    assert!(
        text(response(&responses, 3)).contains("Created collection"),
        "{}",
        text(response(&responses, 3))
    );

    // Starred is presented as a collection the user cannot delete, so it must
    // appear in the enumeration. It used to exist only in the dashboard rail,
    // which meant an agent saw two collections where the UI showed three.
    let listed = text(response(&responses, 4));
    assert!(listed.contains("Agent pick"), "got: {listed}");
    assert!(
        listed.contains("Starred"),
        "the built-in Starred collection must be enumerable over MCP: {listed}"
    );

    let responses = mcp(
        &dir,
        &session(vec![
            call(
                5,
                "add_to_collection",
                serde_json::json!({"collection": "Agent pick", "entries": [id]}),
            ),
            call(
                6,
                "list_collection_entries",
                serde_json::json!({"collection": "Agent pick"}),
            ),
            call(
                7,
                "remove_from_collection",
                serde_json::json!({"collection": "Agent pick", "entries": [id]}),
            ),
            call(
                8,
                "delete_collection",
                serde_json::json!({"collection": "Agent pick"}),
            ),
        ]),
    );

    assert!(
        text(response(&responses, 5)).contains("Added 1"),
        "{}",
        text(response(&responses, 5))
    );
    let inside = text(response(&responses, 6));
    assert!(
        inside.contains(&id),
        "the note should be in the collection: {inside}"
    );

    // Deleting the collection must not delete the entry.
    let deleted = text(response(&responses, 8));
    assert!(deleted.contains("Deleted collection"), "{deleted}");
    let conn = rusqlite::Connection::open(dir.join("pliny.db")).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 1, "deleting a collection must keep its entries");
}

/// Starring over MCP is a toggle, and unstarring reports the new state.
#[test]
fn starring_over_mcp_toggles() {
    let dir = tmp_dir("star");
    let responses = mcp(
        &dir,
        &session(vec![call(
            2,
            "note",
            serde_json::json!({"title": "Favourite", "text": "body"}),
        )]),
    );
    let id = saved_id(&text(response(&responses, 2)));

    let responses = mcp(
        &dir,
        &session(vec![
            call(3, "star", serde_json::json!({"entries": [id]})),
            call(
                4,
                "star",
                serde_json::json!({"entries": [id], "starred": false}),
            ),
        ]),
    );
    assert!(
        text(response(&responses, 3)).contains("Starred"),
        "{}",
        text(response(&responses, 3))
    );
    assert!(
        text(response(&responses, 4)).contains("Unstarred"),
        "{}",
        text(response(&responses, 4))
    );
}

/// A missing entry is reported, and the loop survives it.
#[test]
fn a_bad_argument_is_reported_not_fatal() {
    let dir = tmp_dir("badarg");
    let responses = mcp(
        &dir,
        &session(vec![
            call(2, "get_entry", serde_json::json!({"id": "does-not-exist"})),
            // `req`, not `call`: this is the protocol method, not a tool named
            // "tools/list".
            req(3, "tools/list", serde_json::json!({})),
        ]),
    );
    assert!(
        text(response(&responses, 2)).contains("not found"),
        "{}",
        text(response(&responses, 2))
    );
    assert!(
        tool_names(&responses, 3).contains(&"search".to_string()),
        "the server must still answer after a bad argument"
    );
}

/// An unknown tool name is a protocol-level error, not a crash.
#[test]
fn an_unknown_tool_is_an_error() {
    let dir = tmp_dir("unknowntool");
    let responses = mcp(
        &dir,
        &session(vec![
            call(2, "connect", serde_json::json!({})),
            req(3, "tools/list", serde_json::json!({})),
        ]),
    );
    let bad = response(&responses, 2);
    assert!(
        bad.get("error").is_some(),
        "calling a removed tool must be an error: {bad:#?}"
    );
    assert!(
        tool_names(&responses, 3).contains(&"search".to_string()),
        "the server must stay alive"
    );
}
