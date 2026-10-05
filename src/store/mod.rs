//! SQLite store — schema, FTS5, vec0, and CRUD operations.

mod schema;

use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

/// Persistent store wrapping a SQLite connection with FTS5 + vec0.
pub struct Store {
    conn: Mutex<Connection>,
}

/// Register the sqlite-vec extension for every connection opened afterwards.
///
/// This is the crate's only `unsafe`: rusqlite's FFI takes a raw function
/// pointer, so the cast is unavoidable. It is isolated here, documented, and
/// called before any connection is created.
#[allow(unsafe_code)]
fn register_vec_extension() {
    // SAFETY: `sqlite3_vec_init` is the extension entry point with the signature
    // SQLite's auto-extension mechanism expects; the transmute is required only
    // to satisfy rusqlite's raw-pointer FFI type.
    unsafe {
        rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute(
            sqlite_vec::sqlite3_vec_init as *const (),
        )));
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        register_vec_extension();
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        schema::apply(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn open_in_memory() -> Result<Self> {
        register_vec_extension();
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        schema::apply(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("store lock poisoned")
    }

    pub fn insert(&self, entry: &crate::core::Entry) -> Result<bool> {
        let conn = self.conn();
        let exists: bool = if entry.source_url.is_empty() {
            // Notes have no source_url — dedup by content hash instead
            false // Always allow notes (content variation ensures uniqueness)
        } else {
            conn.query_row(
                "SELECT COUNT(*) > 0 FROM entries WHERE source_url = ?1",
                rusqlite::params![entry.source_url],
                |r| r.get(0),
            )?
        };
        if exists { return Ok(false); }
        conn.execute(
            "INSERT INTO entries (id, source_url, title, content, source_type, tags, created_at, modified_at, author, derived_from, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                entry.id.to_string(), entry.source_url, entry.title, entry.content,
                entry.source_type.as_str(), serde_json::to_string(&entry.tags)?,
                entry.created_at.to_rfc3339(),
                entry.author.as_str(),
                serde_json::to_string(&entry.derived_from)?,
                entry.confidence,
            ],
        )?;
        Ok(true)
    }

    pub fn count(&self) -> Result<usize> {
        self.conn().query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))
            .map_err(Into::into)
    }

    /// Delete an entry by ID. Returns true if it existed.
    pub fn delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn();
        let changes = conn.execute("DELETE FROM entries WHERE id = ?1", rusqlite::params![id])?;
        Ok(changes > 0)
    }

    /// Update an entry's title and content. Returns true if it existed.
    pub fn update(&self, id: &str, title: &str, content: &str) -> Result<bool> {
        let conn = self.conn();
        let changes = conn.execute(
            "UPDATE entries SET title = ?2, content = ?3, modified_at = datetime('now') WHERE id = ?1",
            rusqlite::params![id, title, content],
        )?;
        Ok(changes > 0)
    }

    /// Write a consistent snapshot of the database to `dest` (safe while the
    /// DB is open for writes — unlike reading the raw file in WAL mode).
    pub fn backup_snapshot(&self, dest: &std::path::Path) -> Result<()> {
        let conn = self.conn();
        // VACUUM INTO produces a fully-checkpointed, transactionally-consistent copy.
        conn.execute(
            "VACUUM INTO ?1",
            rusqlite::params![dest.to_string_lossy().as_ref()],
        )?;
        Ok(())
    }

    /// Toggle starred status. Returns new state (true = starred).
    pub fn toggle_star(&self, id: &str) -> Result<bool> {
        let conn = self.conn();
        conn.execute(
            "UPDATE entries SET starred = CASE WHEN starred = 1 THEN 0 ELSE 1 END
             WHERE id = ?1",
            rusqlite::params![id],
        )?;
        conn.query_row("SELECT starred FROM entries WHERE id = ?1", rusqlite::params![id], |r| r.get(0))
            .map(|s: i32| s == 1)
            .map_err(Into::into)
    }

    /// Store an embedding vector for an entry (384 f32 values as blob).
    pub fn insert_with_embedding(&self, entry: &crate::core::Entry, embedding: &[f32]) -> Result<bool> {
        let inserted = self.insert(entry)?;
        if inserted {
            self.insert_embedding(&entry.id.to_string(), embedding)?;
        }
        Ok(inserted)
    }

    /// Store a 384-dim embedding blob linked to an entry rowid.
    pub fn insert_embedding(&self, entry_id: &str, embedding: &[f32]) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT OR REPLACE INTO entries_v0(rowid, embedding)
             VALUES ((SELECT rowid FROM entries WHERE id = ?1), ?2)",
            rusqlite::params![entry_id, f32_to_blob(embedding)],
        )?;
        Ok(())
    }

    /// Vector KNN search via vec0.
    pub fn search_vec(&self, embedding: &[f32], limit: usize) -> Result<Vec<(String, f32)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT e.id, v.distance
             FROM entries_v0 v
             JOIN entries e ON e.rowid = v.rowid
             WHERE v.embedding MATCH ?1
             ORDER BY v.distance
             LIMIT ?2"
        )?;
        let rows = stmt.query_map(rusqlite::params![f32_to_blob(embedding), limit], |row| {
            Ok((row.get::<_, String>(0)?, 1.0 - row.get::<_, f32>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Hybrid RRF: fuse FTS5 + vector results.
    pub fn search_hybrid(&self, query: &str, embedding: &[f32], limit: usize) -> Result<Vec<crate::search::SearchResult>> {
        let fts = self.search_fts(query, limit * 2)?;
        let vec = self.search_vec(embedding, limit * 2)?;
        let mut scores: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
        const K: f32 = 60.0;
        for (i, r) in fts.iter().enumerate() { *scores.entry(r.id.clone()).or_default() += 1.0 / (K + i as f32 + 1.0); }
        for (i, (id, _)) in vec.iter().enumerate() { *scores.entry(id.clone()).or_default() += 1.0 / (K + i as f32 + 1.0); }
        let mut scored: Vec<_> = scores.into_iter().collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);

        let mut results = Vec::new();
        for (id, _) in &scored {
            if let Some(r) = fts.iter().find(|r| &r.id == id) {
                results.push(r.clone());
            }
        }
        Ok(results)
    }

    /// Knowledge base statistics.
    pub fn stats(&self) -> Result<Stats> {
        let conn = self.conn();
        let total = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;

        let mut stmt = conn.prepare(
            "SELECT source_type, COUNT(*) FROM entries GROUP BY source_type ORDER BY COUNT(*) DESC"
        )?;
        let mut by_source = std::collections::BTreeMap::new();
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?)))?;
        for r in rows { let (k, v) = r?; by_source.insert(k, v); }

        let mut stmt = conn.prepare("SELECT tags FROM entries WHERE tags != '[]'")?;
        let mut tag_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for r in rows {
            let tags_str = r?;
            if let Ok(tags) = serde_json::from_str::<Vec<String>>(&tags_str) {
                for tag in tags { *tag_counts.entry(tag).or_default() += 1; }
            }
        }
        let mut top_tags: Vec<_> = tag_counts.into_iter().collect();
        top_tags.sort_by_key(|a| std::cmp::Reverse(a.1));
        top_tags.truncate(10);

        let last = conn.query_row(
            "SELECT title, source_type, created_at FROM entries ORDER BY created_at DESC LIMIT 1",
            [],
            |r| Ok(LastEntry { title: r.get(0)?, source_type: r.get(1)?, created_at: r.get(2)? }),
        ).ok();

        let db_size = conn.path()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len() as f64 / 1_000_000.0)
            .unwrap_or(0.0);

        Ok(Stats { total, db_size_mb: db_size, by_source, top_tags, last_ingested: last })
    }

    /// Return a random entry.
    pub fn random_entry(&self) -> Result<Option<crate::core::Entry>> {
        let conn = self.conn();
        let count: usize = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;
        if count == 0 { return Ok(None); }
        let mut stmt = conn.prepare(
            "SELECT id, source_url, title, content, source_type, tags, created_at, author, derived_from, confidence
             FROM entries ORDER BY RANDOM() LIMIT 1"
        )?;
        let mut rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(5).unwrap_or_default();
            let created_at: String = row.get(6)?;
            let author_str: String = row.get(7).unwrap_or_default();
            let derived_str: String = row.get(8).unwrap_or_default();
            Ok(crate::core::Entry {
                id: crate::core::EntryId(row.get(0)?),
                source_url: row.get(1)?,
                title: row.get(2)?,
                content: row.get(3)?,
                source_type: {
                    let s: String = row.get(4)?;
                    match s.as_str() {
                        "x" => crate::core::SourceType::X,
                        "youtube" => crate::core::SourceType::YouTube,
                        "github" => crate::core::SourceType::GitHub,
                        "reddit" => crate::core::SourceType::Reddit,
                        "feed" => crate::core::SourceType::Feed,
                        "" | "note" => crate::core::SourceType::Note,
                        _ => crate::core::SourceType::Web,
                    }
                },
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
                created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
                author: crate::core::Author::from_wire(&author_str),
                derived_from: serde_json::from_str(&derived_str).unwrap_or_default(),
                confidence: row.get(9).unwrap_or(1.0),
            })
        })?;
        Ok(rows.next().transpose()?)
    }

    /// Entries from this day in history (any year).
    pub fn on_this_day(&self) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred, coalesce(tags, '[]'), substr(content, 1, 200)
             FROM entries WHERE strftime('%m-%d', created_at) = strftime('%m-%d', 'now')
             ORDER BY created_at DESC LIMIT 20"
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?, title: row.get(1)?, source_url: row.get(2)?,
                source_type: row.get(3)?, created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Create a new collection.
    pub fn create_collection(&self, name: &str) -> Result<String> {
        let conn = self.conn();
        let id = format!("col-{}", name.to_lowercase().replace(' ', "-"));
        conn.execute(
            "INSERT OR IGNORE INTO collections (id, name) VALUES (?1, ?2)",
            rusqlite::params![id, name],
        )?;
        Ok(id)
    }

    /// List all collections.
    pub fn list_collections(&self) -> Result<Vec<(String, String, usize)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.id, c.name, COUNT(ce.entry_id)
             FROM collections c LEFT JOIN collection_entries ce ON c.id = ce.collection_id
             GROUP BY c.id ORDER BY c.created_at DESC"
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Add an entry to a collection.
    pub fn add_to_collection(&self, collection_id: &str, entry_id: &str) -> Result<bool> {
        let conn = self.conn();
        let changes = conn.execute(
            "INSERT OR IGNORE INTO collection_entries (collection_id, entry_id) VALUES (?1, ?2)",
            rusqlite::params![collection_id, entry_id],
        )?;
        Ok(changes > 0)
    }

    /// Get entries in a collection.
    pub fn list_all(&self, limit: usize) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred,
                    coalesce(tags, '[]'), substr(content, 1, 200)
             FROM entries ORDER BY created_at DESC LIMIT ?1"
        )?;
        let rows = stmt.query_map(rusqlite::params![limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?, title: row.get(1)?, source_url: row.get(2)?,
                source_type: row.get(3)?, created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// List starred entries.
    pub fn list_starred(&self) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred,
                    coalesce(tags, '[]'), substr(content, 1, 200)
             FROM entries WHERE starred = 1 ORDER BY created_at DESC"
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?, title: row.get(1)?, source_url: row.get(2)?,
                source_type: row.get(3)?, created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get entries in a collection.
    pub fn get_collection_entries(&self, collection_id: &str, limit: usize) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT e.id, e.title, e.source_url, e.source_type, e.created_at, e.starred,
                    coalesce(e.tags, '[]'), substr(e.content, 1, 200)
             FROM entries e
             JOIN collection_entries ce ON e.id = ce.entry_id
             WHERE ce.collection_id = ?1
             ORDER BY e.created_at DESC LIMIT ?2"
        )?;
        let rows = stmt.query_map(rusqlite::params![collection_id, limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?, title: row.get(1)?, source_url: row.get(2)?,
                source_type: row.get(3)?, created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Add a typed connection between two entries.
    pub fn add_connection(&self, conn: &crate::core::Connection) -> Result<()> {
        let db = self.conn();
        db.execute(
            "INSERT INTO connections (from_id, to_id, kind, author, note, confidence, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                conn.from.to_string(),
                conn.to.to_string(),
                conn.kind.as_str(),
                conn.author.as_str(),
                conn.note,
                conn.confidence,
                conn.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    /// List connections from or to an entry.
    pub fn list_connections(&self, entry_id: &str) -> Result<Vec<crate::core::Connection>> {
        let db = self.conn();
        let mut stmt = db.prepare(
            "SELECT from_id, to_id, kind, author, note, confidence, created_at
             FROM connections WHERE from_id = ?1 OR to_id = ?1
             ORDER BY created_at DESC"
        )?;
        let rows = stmt.query_map(rusqlite::params![entry_id], |row| {
            let created_at: String = row.get(6)?;
            Ok(crate::core::Connection {
                from: crate::core::EntryId(row.get(0)?),
                to: crate::core::EntryId(row.get(1)?),
                kind: crate::core::ConnectionKind::from_wire(&row.get::<_, String>(2)?)
                    .unwrap_or(crate::core::ConnectionKind::References),
                author: crate::core::Author::from_wire(&row.get::<_, String>(3)?),
                note: row.get(4)?,
                confidence: row.get(5)?,
                created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

/// Knowledge base statistics.
#[derive(Debug, serde::Serialize)]
pub struct Stats {
    pub total: usize,
    pub db_size_mb: f64,
    pub by_source: std::collections::BTreeMap<String, usize>,
    pub top_tags: Vec<(String, usize)>,
    pub last_ingested: Option<LastEntry>,
}

#[derive(Debug, serde::Serialize)]
pub struct LastEntry {
    pub title: String,
    pub source_type: String,
    pub created_at: String,
}

fn f32_to_blob(data: &[f32]) -> Vec<u8> {
    data.iter().flat_map(|f| f.to_le_bytes()).collect()
}
