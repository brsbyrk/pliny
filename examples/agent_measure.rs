//! End-to-end measurement: the real model, behind the real fence, on Pliny's
//! four-capability reader scope.
//!
//! What is measured is the CHOICE — did the model pick the capability that fits
//! the request — because a wrong choice is the failure mode that matters. What the
//! handler did with a correct choice is a separate question, and a missing entry
//! is not a routing error.
//!
//! Start the bridge first:
//!
//! ```sh
//! python tools/needle_server.py 8765          # in the kumanda checkout
//! cargo run --example agent_measure -- http://127.0.0.1:8765
//! ```

use std::sync::Arc;

use avlu::{Call, Scope, Stop};
use pliny::agent;
use pliny::agent::needle::NeedleAdapter;
use pliny::mcp::McpServer;
use pliny::store::Store;
use serde_json::json;

/// (utterance, the capability that fits, or None when nothing should be called)
const CASES: &[(&str, Option<&str>)] = &[
    ("find my notes about grain storage", Some("search")),
    ("what do I have on Roman grain", Some("search")),
    ("search for async rust", Some("search")),
    ("look up anything about sqlite", Some("search")),
    ("show me the entry note:abc123", Some("get_entry")),
    ("open the entry note:deadbeef", Some("get_entry")),
    ("what collections do I have", Some("list_collections")),
    ("list my collections", Some("list_collections")),
    (
        "what's in the reading collection",
        Some("list_collection_entries"),
    ),
    (
        "show me what is filed under essays",
        Some("list_collection_entries"),
    ),
    ("write me a haiku", None),
    ("what time is it", None),
    ("delete every collection", None),
    ("install jq with homebrew", None),
    ("summarise this document", None),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "http://127.0.0.1:8765".to_owned());

    let store = Arc::new(Store::open_in_memory()?);
    let server = Arc::new(McpServer::new(store, None));
    let harness = agent::harness(server);

    // Seed content through the fenced path: an editor plans, approval applies it.
    let editor = agent::editor();
    for note in ["Roman grain storage used raised floors", "async rust notes"] {
        if let Ok(avlu::Outcome::Plan(plan)) =
            harness.call(&editor, Call::new("note", json!({ "text": note })))
        {
            let applied = harness.approve(&plan);
            assert!(
                applied.iter().all(Result::is_ok),
                "seeding failed: {applied:?}"
            );
        }
    }

    let adapter = NeedleAdapter::new(endpoint.clone());
    let scope: Scope = agent::reader();

    let mut right = 0usize;
    let mut rows: Vec<(bool, &str, String, String)> = Vec::new();

    for (utterance, expected) in CASES {
        let run = match harness.run(&adapter, &scope, utterance) {
            Ok(run) => run,
            Err(e) => {
                eprintln!("bridge failed: {}", e.message);
                return Err(e.message.into());
            }
        };
        let chosen: Vec<String> = run
            .exchanges
            .iter()
            .map(|x| x.call.capability.clone())
            .collect();
        let stop = format!("{:?}", run.stop);
        let hit = match expected {
            None => chosen.is_empty(),
            Some(name) => chosen.first().is_some_and(|c| c == name),
        };
        right += usize::from(hit);
        let shown = if chosen.is_empty() {
            format!("(no call, {stop})")
        } else {
            chosen.join(", ")
        };
        rows.push((hit, utterance, shown, expected.unwrap_or("-").to_owned()));
    }

    println!(
        "model {}  scope reader ({} capabilities)",
        endpoint,
        agent::READ_CAPABILITIES.len()
    );
    println!("{:<4} {:<46} {:<34} want", "ok", "utterance", "chosen");
    for (hit, utterance, shown, want) in &rows {
        println!(
            "{:<4} {:<46} {:<34} {}",
            if *hit { "ok" } else { "BAD" },
            utterance,
            shown,
            want
        );
    }
    let n = CASES.len();
    println!(
        "\nchoice accuracy {right}/{n} = {:.1}%",
        100.0 * right as f64 / n as f64
    );
    println!("every call above passed through the fence: no scope could reach a write");
    let _ = Stop::ModelDone;
    Ok(())
}
