#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! The fence, on Pliny's real surface.
//!
//! Every assertion here is about what the harness PREVENTS. The value of the
//! declaration is not that the model can call `search` — it is that a model in the
//! reader scope cannot reach `note` even when it names it, and that an
//! irreversible operation never runs without approval.

use std::sync::Arc;

use avlu::{Call, Effect, Failure, Outcome, Scope};
use pliny::agent;
use pliny::mcp::McpServer;
use pliny::store::Store;
use serde_json::json;

fn surface() -> (avlu::Harness, Arc<McpServer>) {
    let store = Arc::new(Store::open_in_memory().expect("in-memory store"));
    let server = Arc::new(McpServer::new(store, None));
    (agent::harness(Arc::clone(&server)), server)
}

/// Ask a read capability through the fence, as a model would, and return the text.
fn read(harness: &avlu::Harness, capability: &str, args: serde_json::Value) -> String {
    match harness
        .call(&agent::reader(), Call::new(capability, args))
        .expect("a read in the reader scope is allowed")
    {
        Outcome::Value { value, .. } => value
            .get("result")
            .and_then(|r| r.as_str())
            .unwrap_or_default()
            .to_string(),
        Outcome::Plan(_) => panic!("a Read capability must never return a plan"),
    }
}

#[test]
fn the_manifest_declares_every_operation_pliny_has() {
    let (harness, _) = surface();
    let mut names: Vec<String> = harness.manifest().into_iter().map(|s| s.name).collect();
    names.sort();

    let mut expected: Vec<String> = agent::READ_CAPABILITIES
        .iter()
        .chain(agent::WRITE_CAPABILITIES.iter())
        .chain(agent::DESTRUCTIVE_CAPABILITIES.iter())
        .map(|s| (*s).to_string())
        .collect();
    expected.sort();

    assert_eq!(names, expected, "the manifest is the surface");
    assert_eq!(names.len(), 11, "eleven operations, declared once");
}

#[test]
fn a_reader_reaches_a_read_capability() {
    let (harness, _) = surface();
    let out = harness
        .call(
            &agent::reader(),
            Call::new("search", json!({ "query": "grain" })),
        )
        .expect("a read in the reader scope is allowed");
    match out {
        Outcome::Value { capability, value } => {
            assert_eq!(capability, "search");
            assert!(value.is_object(), "a read returns a value, never a plan");
        }
        Outcome::Plan(_) => panic!("a Read capability must never return a plan"),
    }
}

#[test]
fn a_reader_cannot_call_a_write_capability_by_name() {
    let (harness, _) = surface();
    let outcome = harness.call(&agent::reader(), Call::new("note", json!({ "text": "x" })));
    assert!(
        matches!(outcome, Err(Failure::Refused(_))),
        "note is not granted to the reader"
    );
}

#[test]
fn granting_the_name_does_not_widen_the_effect_class() {
    let (harness, _) = surface();
    // The name is granted; Write is not allowed. Both are checked, so this fails.
    let narrow = Scope::new("sneaky")
        .grant("note")
        .allow_effect(Effect::Read);
    let outcome = harness.call(&narrow, Call::new("note", json!({ "text": "x" })));
    assert!(
        matches!(outcome, Err(Failure::Refused(_))),
        "a granted name must not carry an effect class with it"
    );
}

#[test]
fn an_undeclared_capability_is_refused() {
    let (harness, _) = surface();
    let outcome = harness.call(&agent::admin(), Call::new("obliterate", json!({})));
    assert!(
        matches!(outcome, Err(Failure::Refused(_))),
        "the dispatcher refuses what was never declared"
    );
}

#[test]
fn a_write_returns_a_plan_and_does_not_run() {
    let (harness, _server) = surface();
    let out = harness
        .call(
            &agent::editor(),
            Call::new("create_collection", json!({ "name": "reading" })),
        )
        .expect("create_collection is in the editor scope");

    let plan = match out {
        Outcome::Plan(plan) => plan,
        Outcome::Value { .. } => panic!("a Write capability must never run inline"),
    };
    assert_eq!(plan.steps.len(), 1);

    // Nothing happened yet: the handler has not run. Checked through the fence.
    let before = read(&harness, "list_collections", json!({}));
    assert!(
        !before.contains("reading"),
        "the write was planned, not performed: {before}"
    );

    // Approval runs it, and the fence is checked AGAIN on the way through.
    let results = harness.approve(&plan);
    assert_eq!(results.len(), 1);
    assert!(results[0].is_ok(), "approval applies the step");

    let after = read(&harness, "list_collections", json!({}));
    assert!(
        after.contains("reading"),
        "the approved write landed: {after}"
    );
}

#[test]
fn delete_is_destructive_and_outside_the_editor_scope() {
    let (harness, _) = surface();
    let call = || Call::new("delete_collection", json!({ "collection": "reading" }));

    assert!(
        matches!(
            harness.call(&agent::editor(), call()),
            Err(Failure::Refused(_))
        ),
        "a writer may not destroy"
    );
    assert!(
        matches!(harness.call(&agent::admin(), call()), Ok(Outcome::Plan(_))),
        "an admin gets a plan, never an immediate deletion"
    );
}

#[test]
fn the_model_is_offered_the_reader_surface_and_nothing_more() {
    let (harness, _) = surface();
    let offered = agent::declarations(&harness, &agent::READ_CAPABILITIES);
    let mut names: Vec<&str> = offered
        .iter()
        .filter_map(|d| d.get("name").and_then(|n| n.as_str()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "get_entry",
            "list_collection_entries",
            "list_collections",
            "search"
        ]
    );
    for d in &offered {
        assert!(
            d.get("parameters").is_some(),
            "every declaration carries its schema"
        );
    }
}
