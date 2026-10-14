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
/// triggers, the embeddings table, indexes, collections and connections. Every
/// statement is `IF NOT EXISTS`, so applying it to a live database is a no-op.
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS entries (
    id           TEXT PRIMARY KEY,
    source_url   TEXT NOT NULL,
    title        TEXT NOT NULL,
    content      TEXT NOT NULL,
    source_type  TEXT NOT NULL DEFAULT 'web',
    tags         TEXT NOT NULL DEFAULT '[]',
    auto_tags    TEXT,
    starred      INTEGER NOT NULL DEFAULT 0,
    archived     INTEGER NOT NULL DEFAULT 0,
    loved        INTEGER NOT NULL DEFAULT 0,
    author       TEXT NOT NULL DEFAULT 'human',
    derived_from TEXT NOT NULL DEFAULT '[]',
    confidence   REAL NOT NULL DEFAULT 1.0,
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

-- Provenance (human vs. AI authorship)
CREATE TABLE IF NOT EXISTS connections (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    from_id    TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    to_id      TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,          -- supports | contradicts | references | derived_from
    author     TEXT NOT NULL DEFAULT 'human',
    note       TEXT NOT NULL DEFAULT '',
    confidence REAL NOT NULL DEFAULT 1.0,
    created_at TEXT DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_connections_from ON connections(from_id);
CREATE INDEX IF NOT EXISTS idx_connections_to ON connections(to_id);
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
    if !cols.iter().any(|c| c == "derived_from") {
        conn.execute(
            "ALTER TABLE entries ADD COLUMN derived_from TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "confidence") {
        conn.execute(
            "ALTER TABLE entries ADD COLUMN confidence REAL NOT NULL DEFAULT 1.0",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "loved") {
        conn.execute(
            "ALTER TABLE entries ADD COLUMN loved INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }

    // The `loved` index is created HERE, not in SCHEMA_SQL: SCHEMA_SQL runs
    // BEFORE this migration, so on a database that predates the column an index
    // on `loved` fails with "no such column" and the whole open errors out.
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_entries_loved ON entries(loved) WHERE loved = 1",
        [],
    )?;

    // Databases created before embeddings became a plain table carry a `vec0`
    // virtual table. Its contents are unreadable now (the C extension is gone),
    // and dropping a virtual table needs its module, so this is best-effort —
    // an orphaned table is harmless. Embeddings are derived data; rebuild them
    // with `pliny reindex`.
    let _ = conn.execute("DROP TABLE IF EXISTS entries_v0", []);

    Ok(())
}
