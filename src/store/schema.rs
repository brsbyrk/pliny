//! SQLite schema and migrations.

use anyhow::Result;
use rusqlite::Connection;

/// Apply the full schema and any pending migrations.
pub fn apply(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;
    run_migrations(conn)?;
    Ok(())
}

/// The base schema: entries, the FTS5 index with its insert/delete/update
/// triggers, the embeddings table, indexes and collections. Every statement is
/// `IF NOT EXISTS`, so applying it to a live database is a no-op.
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS entries (
    id           TEXT PRIMARY KEY,
    source_url   TEXT NOT NULL,
    title        TEXT NOT NULL,
    content      TEXT NOT NULL,
    source_type  TEXT NOT NULL DEFAULT 'web',
    tags         TEXT NOT NULL DEFAULT '[]',
    starred      INTEGER NOT NULL DEFAULT 0,
    author       TEXT NOT NULL DEFAULT 'human',
    content_hash TEXT,
    created_at   TEXT DEFAULT (datetime('now')),
    modified_at  TEXT DEFAULT (datetime('now'))
);

-- Full-text search
CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
    title, content,
    content='entries', content_rowid='rowid'
);

CREATE TRIGGER IF NOT EXISTS entries_ai AFTER INSERT ON entries BEGIN
    INSERT INTO entries_fts(rowid, title, content)
    VALUES (new.rowid, new.title, new.content);
END;

CREATE TRIGGER IF NOT EXISTS entries_ad AFTER DELETE ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, title, content)
    VALUES ('delete', old.rowid, old.title, old.content);
END;

CREATE TRIGGER IF NOT EXISTS entries_au AFTER UPDATE ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, title, content)
    VALUES ('delete', old.rowid, old.title, old.content);
    INSERT INTO entries_fts(rowid, title, content)
    VALUES (new.rowid, new.title, new.content);
END;

-- Embeddings (384-dim from all-MiniLM-L6-v2), stored as raw f32 blobs.
-- Deliberately a plain table, NOT a vec0 virtual table: similarity is computed
-- in Rust, so no C extension is loaded and the crate needs no `unsafe`.
-- Keyed by the entry id (SQLite cannot reference an implicit rowid in a FK),
-- and cascaded so embeddings never outlive their entry.
CREATE TABLE IF NOT EXISTS embeddings (
    entry_id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    vec      BLOB NOT NULL
);

-- Key/value metadata about the database itself. Currently one key: which
-- embedding model produced the vectors in `embeddings`.
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_entries_created_at ON entries(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_entries_source_type ON entries(source_type);
CREATE INDEX IF NOT EXISTS idx_entries_starred ON entries(starred) WHERE starred = 1;

-- Collections
CREATE TABLE IF NOT EXISTS collections (
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    created_at TEXT DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS collection_entries (
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    entry_id      TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    PRIMARY KEY (collection_id, entry_id)
);

"#;

/// Bring an existing database up to date: add the provenance columns older
/// databases lack, and best-effort drop the obsolete `vec0` embeddings table.
fn run_migrations(conn: &Connection) -> Result<()> {
    // Add provenance columns to existing DBs that predate them.
    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(entries)")?
        .query_map([], |r| r.get(1))?
        .filter_map(|r| r.ok())
        .collect();

    if !cols.iter().any(|c| c == "author") {
        conn.execute(
            "ALTER TABLE entries ADD COLUMN author TEXT NOT NULL DEFAULT 'human'",
            [],
        )?;
    }
    // `content_hash` records the text AS CAPTURED. NULL on rows written before
    // it existed; a revalidation falls back to hashing the stored content then.
    // It is deliberately NOT updated by an edit: a divergence between this
    // column and the content is how an edited entry is recognised.
    if !cols.iter().any(|c| c == "content_hash") {
        conn.execute("ALTER TABLE entries ADD COLUMN content_hash TEXT", [])?;
    }
    // The typed-connection graph and the `derived_from` / `confidence` fields
    // are gone: nothing read them. The editable graph survives in git at the
    // commit before their removal. Drop the table, then the columns — SQLite
    // refuses to drop a column an index still references, and the table's own
    // indexes go with it.
    let _ = conn.execute("DROP TABLE IF EXISTS connections", []);
    // `archived` and `auto_tags` were never read by anything either — the same
    // defect as `loved`, `derived_from` and `confidence`. Removed as one class.
    for dead in ["derived_from", "confidence", "archived", "auto_tags"] {
        if cols.iter().any(|c| c == dead) {
            conn.execute(&format!("ALTER TABLE entries DROP COLUMN {dead}"), [])?;
        }
    }

    // `loved` was merged into `starred` — one favourite flag per entry.
    // Databases written while it existed still carry the column and its index;
    // drop both. The index goes first: SQLite refuses to drop a column an index
    // still references.
    let _ = conn.execute("DROP INDEX IF EXISTS idx_entries_loved", []);
    if cols.iter().any(|c| c == "loved") {
        conn.execute("ALTER TABLE entries DROP COLUMN loved", [])?;
    }

    // Databases created before embeddings became a plain table carry a `vec0`
    // virtual table. Its contents are unreadable now (the C extension is gone),
    // and dropping a virtual table needs its module, so this is best-effort —
    // an orphaned table is harmless. Embeddings are derived data; rebuild them
    // with `pliny reindex`.
    let _ = conn.execute("DROP TABLE IF EXISTS entries_v0", []);

    Ok(())
}
