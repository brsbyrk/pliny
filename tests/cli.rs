#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! The CLI had no automated tests at all — the suite covered the API, backup,
//! ingest and the extractors, so the 18 verbs an agent is told to use were
//! verified by hand and by nothing else.
//!
//! These drive the real binary against a throwaway database, so the surface is
//! covered by the build. That matters most for the two properties the hand
//! checks were protecting: a bad id must fail loudly, and deleting a collection
//! must not take its entries with it.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Run {
    ok: bool,
    out: String,
    err: String,
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pliny-cli-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(dir: &Path, args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_pliny"))
        .env("PLINY_DATA_DIR", dir)
        .args(args)
        .output()
        .expect("failed to spawn pliny");
    Run {
        ok: out.status.success(),
        out: String::from_utf8_lossy(&out.stdout).into_owned(),
        err: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Write a note and return the id of the entry it created.
fn write_note(dir: &Path, title: &str, body: &str) -> String {
    let r = run(dir, &["note", body, "--title", title]);
    assert!(r.ok, "note failed: {}{}", r.out, r.err);
    assert!(r.out.contains("Saved note"), "unexpected output: {}", r.out);
    let conn = rusqlite::Connection::open(dir.join("pliny.db")).unwrap();
    conn.query_row("SELECT id FROM entries ORDER BY created_at DESC", [], |r| {
        r.get(0)
    })
    .expect("the note should be in the database")
}

/// The number a collection reports in `collections list`.
fn listed_count(dir: &Path, name: &str) -> usize {
    let r = run(dir, &["collections", "list"]);
    assert!(r.ok, "collections list failed: {}", r.err);
    r.out
        .lines()
        .find(|l| l.starts_with(name))
        .unwrap_or_else(|| panic!("collection {name:?} is not listed:\n{}", r.out))
        .split_whitespace()
        .last()
        .unwrap()
        .parse()
        .expect("the last column of a listed collection is its size")
}

#[test]
fn a_note_lands_in_the_library_and_is_searchable() {
    let dir = tmp_dir("note");
    let id = write_note(&dir, "Kafka rebalancing", "the cooperative protocol note");
    assert!(!id.is_empty());

    let found = run(&dir, &["search", "cooperative"]);
    assert!(found.ok, "search failed: {}", found.err);
    assert!(found.out.contains("1 result(s)"), "got: {}", found.out);
}

#[test]
fn collections_round_trip_and_report_their_own_size() {
    let dir = tmp_dir("collections");
    let id = write_note(&dir, "A note about raft", "consensus bodies");

    let created = run(&dir, &["collections", "new", "Reading list"]);
    assert!(
        created.ok && created.out.contains("Created collection"),
        "{}",
        created.out
    );
    assert_eq!(listed_count(&dir, "Reading list"), 0);

    let added = run(&dir, &["collections", "add", "Reading list", &id]);
    assert!(added.ok && added.out.contains("1 added"), "{}", added.out);
    assert_eq!(listed_count(&dir, "Reading list"), 1);

    // Adding twice is a no-op, not a duplicate membership.
    let again = run(&dir, &["collections", "add", "Reading list", &id]);
    assert!(again.out.contains("already in"), "{}", again.out);
    assert_eq!(listed_count(&dir, "Reading list"), 1);

    let removed = run(&dir, &["collections", "remove", "Reading list", &id]);
    assert!(removed.ok, "{}", removed.err);
    assert_eq!(listed_count(&dir, "Reading list"), 0);
}

#[test]
fn deleting_a_collection_does_not_delete_its_entries() {
    let dir = tmp_dir("delete");
    let id = write_note(&dir, "Delete me carefully", "the entry must survive");
    run(&dir, &["collections", "new", "Temporary"]);
    run(&dir, &["collections", "add", "Temporary", &id]);

    let deleted = run(&dir, &["collections", "delete", "Temporary"]);
    assert!(deleted.ok, "{}", deleted.err);

    // The entry is still in the library and still searchable.
    let found = run(&dir, &["search", "survive"]);
    assert!(found.out.contains("1 result(s)"), "{}", found.out);
    let stats = run(&dir, &["stats"]);
    assert!(stats.out.contains("Total entries:  1"), "{}", stats.out);
}

#[test]
fn starring_is_a_toggle_and_starred_is_a_builtin_collection() {
    let dir = tmp_dir("star");
    let id = write_note(&dir, "Favourite this", "star behaviour");

    let on = run(&dir, &["star", &id]);
    assert!(on.ok && on.out.contains("Starred"), "{}", on.out);
    assert_eq!(listed_count(&dir, "Starred"), 1);

    // Starring again changes nothing, and says so.
    let twice = run(&dir, &["star", &id]);
    assert!(twice.out.contains("(already)"), "{}", twice.out);
    assert_eq!(listed_count(&dir, "Starred"), 1);

    let off = run(&dir, &["star", &id, "--off"]);
    assert!(off.ok && off.out.contains("Unstarred"), "{}", off.out);
    assert_eq!(listed_count(&dir, "Starred"), 0);
}

/// A typo must fail loudly. An earlier hand-check found a bad id exiting zero,
/// which would let a script keep going on a silent no-op.
#[test]
fn an_unknown_id_exits_non_zero() {
    let dir = tmp_dir("badid");
    write_note(&dir, "Present", "body");

    let star = run(&dir, &["star", "no-such-id"]);
    assert!(!star.ok, "starring a missing id must not report success");
    assert!(star.err.contains("No such entry"), "{}", star.err);

    let add = run(&dir, &["collections", "new", "Real"]);
    assert!(add.ok);

    // The id is named on stderr AND the exit code is non-zero. This test used to
    // assert the message only, which is how `collections add Real no-such-id`
    // printed "FOREIGN KEY constraint failed" and exited 0 for months.
    let unknown = run(&dir, &["collections", "add", "Real", "no-such-id"]);
    assert!(unknown.err.contains("no-such-id"), "{}", unknown.err);
    assert!(
        !unknown.ok,
        "a failed membership write must not exit 0: a script would read that as success"
    );

    let removed = run(&dir, &["collections", "remove", "Real", "no-such-id"]);
    assert!(
        !removed.ok,
        "removing an id that cannot be resolved must not exit 0"
    );
}

/// The random and on-this-day verbs both print something usable on an empty
/// database instead of failing.
#[test]
fn empty_library_verbs_are_well_behaved() {
    let dir = tmp_dir("empty");
    let random = run(&dir, &["random"]);
    assert!(random.ok, "{}", random.err);
    assert!(random.out.contains("empty"), "{}", random.out);

    let otd = run(&dir, &["on-this-day"]);
    assert!(otd.ok, "{}", otd.err);
}
