//! SQLite store — schema, FTS5, embeddings, provenance, and CRUD operations.

mod schema;

use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

/// Persistent store wrapping a SQLite connection with FTS5 + embeddings.
pub struct Store {
    /// The one SQLite connection, behind a `Mutex` so concurrent callers
    /// serialise instead of racing.
    conn: Mutex<Connection>,
}

/// Ask SQLite for a complete, transactionally-consistent copy of an open
/// database at `dest`.
///
/// The database runs in WAL mode, so reading the `.db` file alone misses every
/// commit still in the write-ahead log. `VACUUM INTO` runs inside a read
/// transaction and includes them, and is safe while other connections write.
///
/// ONE implementation: `backup::backup` calls it directly, and
/// `Store::backup_snapshot` exposes it to callers that already hold a store.
/// The two backup paths could not drift apart if they wanted to — and they had:
/// the dashboard staged a snapshot correctly while the CLI read the database
/// file itself and silently lost recent entries.
///
/// `VACUUM INTO` refuses an existing target, so the destination is removed first.
pub(crate) fn vacuum_into(conn: &rusqlite::Connection, dest: &Path) -> Result<()> {
    let _ = std::fs::remove_file(dest);
    conn.execute(
        "VACUUM INTO ?1",
        rusqlite::params![dest.to_string_lossy().as_ref()],
    )?;
    Ok(())
}

impl Store {
    /// Open (creating if needed) the database at `path`, apply the schema and
    /// migrations, and enable WAL mode and foreign keys.
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            conn: Mutex::new(Self::connect(path)?),
        })
    }

    /// Open `path`, enable WAL and foreign keys, and apply the schema.
    ///
    /// One place, so `open` and `reload` cannot disagree about what opening a
    /// database means.
    fn connect(path: &Path) -> Result<Connection> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        schema::apply(&conn)?;
        Ok(conn)
    }

    /// Point this store at the database at `path`, replacing the open connection.
    ///
    /// A restore REPLACES the file on disk. A connection opened before it keeps
    /// answering from its own page cache with the data that was just overwritten,
    /// and its next checkpoint can write that stale snapshot back over the
    /// restored file — so a live server must be made to read the file again.
    /// Measured before this existed: the file had 3 rows, `/api/stats` still said
    /// 4, and the dashboard reported the restore as successful.
    ///
    /// Applying the schema is deliberate: a backup taken by an older version is
    /// migrated on the way in, exactly as `open` would migrate it.
    pub fn reload(&self, path: &Path) -> Result<()> {
        let fresh = Self::connect(path)?;
        // Replace the connection rather than mutating it: dropping the old one
        // closes it, which releases its locks and its stale page cache.
        *self.conn.lock().expect("store lock poisoned") = fresh;
        Ok(())
    }

    /// Open a throwaway in-memory database with the schema applied — for tests.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        schema::apply(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Lock and borrow the connection. Panics if a previous holder panicked and
    /// poisoned the lock.
    pub fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("store lock poisoned")
    }

    /// Insert `entry` unless its id or its (non-empty) source URL already
    /// exists. Returns `true` when a row was written, `false` for a duplicate.
    pub fn insert(&self, entry: &crate::core::Entry) -> Result<bool> {
        let conn = self.conn();
        // Deduplicate on the primary key AND on the source URL.
        //
        // The id is the primary key, so an insert that skips this check fails
        // hard. Keying on the URL alone let two rows with the same id — the
        // same post shared twice with different tracking suffixes — reach the
        // INSERT, where the key rejected one and the importer counted it as an
        // error rather than a duplicate.
        let exists: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM entries
             WHERE id = ?1 OR (source_url <> '' AND source_url = ?2)",
            rusqlite::params![entry.id.to_string(), entry.source_url],
            |r| r.get(0),
        )?;
        if exists {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO entries (id, source_url, title, content, source_type, tags, created_at, modified_at, author, content_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9)",
            rusqlite::params![
                entry.id.to_string(), entry.source_url, entry.title, entry.content,
                entry.source_type.as_str(), serde_json::to_string(&entry.tags)?,
                entry.created_at.to_rfc3339(),
                entry.author.as_str(),
                content_hash(&entry.content),
            ],
        )?;
        Ok(true)
    }

    /// Number of entries in the store.
    pub fn count(&self) -> Result<usize> {
        self.conn()
            .query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))
            .map_err(Into::into)
    }

    /// Entries eligible for a revalidation check, newest first.
    ///
    /// Returns `(id, source_url, content, content_hash)`; the stored content is
    /// the baseline when the row predates `content_hash`. Rows without a URL are
    /// skipped — a note has no source to re-fetch.
    pub fn revalidation_candidates(
        &self,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RevalidationRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, source_url, content, content_hash FROM entries
             WHERE source_url <> '' AND (?1 IS NULL OR source_type = ?1)
             ORDER BY created_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![kind, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Delete an entry by ID. Returns true if it existed.
    pub fn delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn();
        let changes = conn.execute("DELETE FROM entries WHERE id = ?1", rusqlite::params![id])?;
        Ok(changes > 0)
    }

    /// Update an entry's title and content. Returns true if it existed.
    ///
    /// `content_hash` is deliberately NOT touched: it records what the SOURCE
    /// yielded at capture, so an edit leaves the two diverged and detectable.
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
    /// Write a consistent snapshot of the open database to `dest`.
    ///
    /// The store-side wrapper around [`vacuum_into`]; `backup::backup` calls
    /// that directly, because it has a path rather than a store.
    pub fn backup_snapshot(&self, dest: &std::path::Path) -> Result<()> {
        vacuum_into(&self.conn(), dest)
    }

    /// Set the starred flag explicitly. Reports whether anything changed.
    ///
    /// `toggle_star` flips, which is right for a click and wrong for a script:
    /// re-running `pliny star <id>` must not un-star what it just starred.
    pub fn set_starred(&self, id: &str, starred: bool) -> Result<bool> {
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE entries SET starred = ?2 WHERE id = ?1 AND starred <> ?2",
            rusqlite::params![id, starred as i32],
        )?;
        Ok(changed > 0)
    }

    /// Toggle starred status. Returns new state (true = starred).
    pub fn toggle_star(&self, id: &str) -> Result<bool> {
        let conn = self.conn();
        conn.execute(
            "UPDATE entries SET starred = CASE WHEN starred = 1 THEN 0 ELSE 1 END
             WHERE id = ?1",
            rusqlite::params![id],
        )?;
        conn.query_row(
            "SELECT starred FROM entries WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map(|s: i32| s == 1)
        .map_err(Into::into)
    }

    /// Store an embedding vector for an entry (384 f32 values as blob).
    pub fn insert_with_embedding(
        &self,
        entry: &crate::core::Entry,
        embedding: &[f32],
    ) -> Result<bool> {
        let inserted = self.insert(entry)?;
        if inserted {
            self.insert_embedding(&entry.id.to_string(), embedding)?;
        }
        Ok(inserted)
    }

    /// Read a metadata value about the database itself.
    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query_map(rusqlite::params![key], |r| r.get::<_, String>(0))?;
        Ok(rows.next().transpose()?)
    }

    /// Write a metadata value about the database itself.
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    /// The key under which the embedding model is recorded.
    const EMBED_MODEL_KEY: &'static str = "embed_model";

    /// Record which model produced the vectors now stored.
    pub fn mark_embeddings(&self, model: &str) -> Result<()> {
        self.set_meta(Self::EMBED_MODEL_KEY, model)
    }

    /// How many vectors are stored.
    pub fn count_embeddings(&self) -> Result<usize> {
        let conn = self.conn();
        Ok(conn.query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get(0))?)
    }

    /// Are the stored vectors comparable with vectors from `model`?
    ///
    /// Two different embedding models place text in different spaces. Cosine
    /// similarity between them is meaningless, and both supported models are
    /// 384-dimensional, so the shape cannot reveal the mismatch. Without this
    /// check, setting `PLINY_EMBED_MODEL` and forgetting `pliny reindex` would
    /// silently rank by a number that means nothing.
    ///
    /// A database that holds vectors but no record predates `PLINY_EMBED_MODEL`,
    /// and there was only one model then — so an unrecorded vector can only
    /// have come from the default.
    pub fn vectors_match(&self, model: &str) -> Result<bool> {
        if self.count_embeddings()? == 0 {
            return Ok(true);
        }
        match self.get_meta(Self::EMBED_MODEL_KEY)? {
            Some(recorded) => Ok(recorded == model),
            None => Ok(model == crate::search::DEFAULT_MODEL),
        }
    }

    /// Store a 384-dim embedding blob linked to an entry id.
    pub fn insert_embedding(&self, entry_id: &str, embedding: &[f32]) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT OR REPLACE INTO embeddings(entry_id, vec) VALUES (?1, ?2)",
            rusqlite::params![entry_id, f32_to_blob(embedding)],
        )?;
        Ok(())
    }

    /// Vector KNN search: a linear scan with cosine similarity.
    ///
    /// Embeddings are L2-normalised, so the dot product *is* the cosine
    /// similarity, and ranking by it preserves the ordering the previous
    /// vec0 (L2) index produced — for unit vectors the two orderings are
    /// identical. At personal scale (thousands of entries × 384 dims) this is
    /// sub-millisecond; an ANN index is a later optimisation, not a need.
    pub fn search_vec(&self, embedding: &[f32], limit: usize) -> Result<Vec<(String, f32)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT entry_id, vec FROM embeddings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;

        let mut scored: Vec<(String, f32)> = Vec::new();
        for row in rows {
            let (id, blob) = row?;
            let stored = blob_to_f32(&blob);
            // Skip dimensions that do not match rather than reading out of bounds.
            if stored.len() != embedding.len() {
                continue;
            }
            let dot: f32 = embedding
                .iter()
                .zip(stored.iter())
                .map(|(a, b)| a * b)
                .sum();
            scored.push((id, dot));
        }

        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);
        Ok(scored)
    }

    /// All `(id, title, content)` triples, for re-embedding (`pliny reindex`).
    pub fn entries_for_embedding(&self) -> Result<Vec<(String, String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, title, content FROM entries")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Hybrid RRF: fuse FTS5 + vector results.
    ///
    /// BOTH lists contribute candidates. A vector-only hit — a semantic match
    /// with no keyword overlap, which is the entire reason to run embeddings —
    /// must survive fusion. Building the result set from the FTS list alone
    /// would let fusion only *re-rank* keyword hits, never *recall* anything
    /// the keyword search missed.
    pub fn search_hybrid(
        &self,
        query: &str,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<crate::search::SearchResult>> {
        let fts = self.search_fts(query, limit * 2)?;
        let vec = self.search_vec(embedding, limit * 2)?;

        let mut scores: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
        const K: f32 = 60.0;
        for (i, r) in fts.iter().enumerate() {
            *scores.entry(r.id.clone()).or_default() += 1.0 / (K + i as f32 + 1.0);
        }
        for (i, (id, _)) in vec.iter().enumerate() {
            *scores.entry(id.clone()).or_default() += 1.0 / (K + i as f32 + 1.0);
        }

        let mut ranked: Vec<(String, f32)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(limit);

        // Reuse the FTS row when there is one — it carries the highlighted
        // snippet. Otherwise fetch the entry so the hit is still presented.
        let mut results = Vec::new();
        for (id, _) in ranked {
            if let Some(r) = fts.iter().find(|r| r.id == id) {
                results.push(r.clone());
            } else if let Some(r) = self.search_result_by_id(&id)? {
                results.push(r);
            }
        }
        Ok(results)
    }

    /// Knowledge base statistics.
    pub fn stats(&self) -> Result<Stats> {
        let conn = self.conn();
        let total = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;

        let mut stmt = conn.prepare(
            "SELECT source_type, COUNT(*) FROM entries GROUP BY source_type ORDER BY COUNT(*) DESC",
        )?;
        let mut by_source = std::collections::BTreeMap::new();
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?)))?;
        for r in rows {
            let (k, v) = r?;
            by_source.insert(k, v);
        }

        let mut stmt = conn.prepare("SELECT tags FROM entries WHERE tags != '[]'")?;
        let mut tag_counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for r in rows {
            let tags_str = r?;
            if let Ok(tags) = serde_json::from_str::<Vec<String>>(&tags_str) {
                for tag in tags {
                    *tag_counts.entry(tag).or_default() += 1;
                }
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

        let db_size = conn
            .path()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len() as f64 / 1_000_000.0)
            .unwrap_or(0.0);

        Ok(Stats {
            total,
            db_size_mb: db_size,
            by_source,
            top_tags,
            last_ingested: last,
        })
    }

    /// Return a random entry.
    pub fn random_entry(&self) -> Result<Option<crate::core::Entry>> {
        let conn = self.conn();
        let count: usize = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;
        if count == 0 {
            return Ok(None);
        }
        let mut stmt = conn.prepare(
            "SELECT id, source_url, title, content, source_type, tags, created_at, author
             FROM entries ORDER BY RANDOM() LIMIT 1",
        )?;
        let mut rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(5).unwrap_or_default();
            let created_at: String = row.get(6)?;
            let author_str: String = row.get(7).unwrap_or_default();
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
            })
        })?;
        Ok(rows.next().transpose()?)
    }

    /// Entries from this day in history (any year).
    pub fn on_this_day(&self) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred, coalesce(tags, '[]'), substr(content, 1, 1000)
             FROM entries WHERE strftime('%m-%d', created_at) = strftime('%m-%d', 'now')
             ORDER BY created_at DESC LIMIT 20"
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                keyword_match: false,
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
             GROUP BY c.id ORDER BY c.created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Every collection a user can file into, including the built-in Starred.
    ///
    /// `list_collections` returns only rows of the `collections` table, so
    /// Starred was missing from it — the dashboard showed a rail of
    /// `All · ★ Starred · <collections>` while the CLI, the MCP tools and
    /// `/api/collections` enumerated two of the three. An agent told that
    /// Starred is a collection could not find it, and the size of the same
    /// library depended on which surface asked.
    ///
    /// Starred is still not a row: it stays the `starred` column, so it cannot
    /// be renamed or deleted and there is nothing to keep in sync. This is the
    /// single place that presents it, and every surface reads this.
    pub fn list_all_collections(&self) -> Result<Vec<(String, String, usize)>> {
        let mut all = Vec::new();
        all.push((
            Self::STARRED_COLLECTION.to_string(),
            "Starred".to_string(),
            self.count_starred()? as usize,
        ));
        all.extend(self.list_collections()?);
        Ok(all)
    }

    /// The id the built-in Starred collection is reported under. It is not a
    /// row of `collections`, so it can never collide with a user's collection.
    pub const STARRED_COLLECTION: &'static str = "starred";

    /// Add an entry to a collection.
    pub fn add_to_collection(&self, collection_id: &str, entry_id: &str) -> Result<bool> {
        let conn = self.conn();
        let changes = conn.execute(
            "INSERT OR IGNORE INTO collection_entries (collection_id, entry_id) VALUES (?1, ?2)",
            rusqlite::params![collection_id, entry_id],
        )?;
        Ok(changes > 0)
    }

    /// Resolve a collection name to its id, case-insensitively.
    ///
    /// One implementation, shared by the CLI and the MCP server, so the two
    /// cannot disagree about what a name means.
    pub fn collection_id_by_name(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .list_collections()?
            .into_iter()
            .find(|(_, n, _)| n.eq_ignore_ascii_case(name))
            .map(|(id, _, _)| id))
    }

    /// Number of starred entries — the built-in Starred collection's size.
    pub fn count_starred(&self) -> Result<i64> {
        let conn = self.conn();
        Ok(
            conn.query_row("SELECT COUNT(*) FROM entries WHERE starred = 1", [], |r| {
                r.get(0)
            })?,
        )
    }

    /// Number of entries in a collection.
    pub fn count_in_collection(&self, collection_id: &str) -> Result<i64> {
        let conn = self.conn();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM collection_entries WHERE collection_id = ?1",
            rusqlite::params![collection_id],
            |r| r.get(0),
        )?)
    }

    /// Delete a collection and its memberships. True when a row was removed.
    ///
    /// `collection_entries` cascades on the parent id, so the memberships go too.
    /// The BUILT-IN collections (Starred) are not rows in this table — they live
    /// in `filtered`/`starred` — so there is nothing here that can delete one.
    pub fn delete_collection(&self, id: &str) -> Result<bool> {
        let conn = self.conn();
        let n = conn.execute(
            "DELETE FROM collections WHERE id = ?1",
            rusqlite::params![id],
        )?;
        Ok(n > 0)
    }

    /// Remove an entry from a collection. True when a membership was removed.
    pub fn remove_from_collection(&self, collection_id: &str, entry_id: &str) -> Result<bool> {
        let conn = self.conn();
        let n = conn.execute(
            "DELETE FROM collection_entries WHERE collection_id = ?1 AND entry_id = ?2",
            rusqlite::params![collection_id, entry_id],
        )?;
        Ok(n > 0)
    }

    /// Ids of the collections an entry belongs to.
    pub fn collections_for_entry(&self, entry_id: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT collection_id FROM collection_entries WHERE entry_id = ?1")?;
        let rows = stmt.query_map(rusqlite::params![entry_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get entries in a collection.
    pub fn list_all(&self, limit: usize) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred,
                    coalesce(tags, '[]'), substr(content, 1, 1000)
             FROM entries ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(rusqlite::params![limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                keyword_match: false,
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
                    coalesce(tags, '[]'), substr(content, 1, 1000)
             FROM entries WHERE starred = 1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                keyword_match: false,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get entries in a collection.
    pub fn get_collection_entries(
        &self,
        collection_id: &str,
        limit: usize,
    ) -> Result<Vec<crate::search::SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT e.id, e.title, e.source_url, e.source_type, e.created_at, e.starred,
                    coalesce(e.tags, '[]'), substr(e.content, 1, 1000)
             FROM entries e
             JOIN collection_entries ce ON e.id = ce.entry_id
             WHERE ce.collection_id = ?1
             ORDER BY e.created_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![collection_id, limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            Ok(crate::search::SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                keyword_match: false,
                snippet: row.get(7)?,
                tags: serde_json::from_str(&tags_str).unwrap_or_default(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

/// Knowledge base statistics.
#[derive(Debug, serde::Serialize)]
pub struct Stats {
    /// Total number of entries.
    pub total: usize,
    /// Database file size in megabytes (0.0 for an in-memory store).
    pub db_size_mb: f64,
    /// Entry count per source type, keyed by the wire string.
    pub by_source: std::collections::BTreeMap<String, usize>,
    /// The ten most-used tags with their counts, most frequent first.
    pub top_tags: Vec<(String, usize)>,
    /// The most recently created entry, or `None` when the store is empty.
    pub last_ingested: Option<LastEntry>,
}

/// A one-line summary of the most recent entry, for the stats view.
#[derive(Debug, serde::Serialize)]
pub struct LastEntry {
    /// Title of the most recent entry.
    pub title: String,
    /// Wire string of its source type.
    pub source_type: String,
    /// Its RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Pack `f32` values into little-endian bytes for the `embeddings.vec` blob.
fn f32_to_blob(data: &[f32]) -> Vec<u8> {
    data.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Unpack a little-endian blob back into `f32` values. Bytes past the last
/// whole 4-byte word are ignored.
fn blob_to_f32(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// Store an entry, embedding it when an embedder is supplied.
///
/// EVERY write path must go through here. An entry stored without an embedding
/// is still found by keyword search, so this defect stays invisible until
/// somebody searches by *meaning* — which is how it survived in six places at
/// once (CLI, dashboard API, MCP, Telegram, RSS, bookmark import).
pub fn store_entry(
    store: &Store,
    embedder: Option<&crate::search::Embedder>,
    entry: &crate::core::Entry,
) -> Result<bool> {
    match embedder {
        Some(embedder) => {
            let text = crate::search::Embedder::embed_entry(&entry.title, &entry.content);
            match embedder.embed(&text) {
                Ok(embedding) => store.insert_with_embedding(entry, &embedding),
                Err(_) => store.insert(entry),
            }
        }
        None => store.insert(entry),
    }
}

/// One row for a revalidation: id, source URL, stored text, capture hash.
pub type RevalidationRow = (String, String, String, Option<String>);

/// Fingerprint of an entry's text, insensitive to whitespace.
///
/// Whitespace is normalized because extraction spacing varies between runs: a
/// change in words is a change, a change in line breaks is not. SHA-256 because
/// the value is stored for years and must not depend on the Rust version's
/// hasher (std's `DefaultHasher` is explicitly unstable across releases).
pub fn content_hash(content: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalized = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let digest = Sha256::digest(normalized.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::core::{Entry, EntryId, SourceType};

    fn entry(id: &str) -> Entry {
        Entry::captured(
            EntryId(id.into()),
            format!("https://example.com/{id}"),
            id.into(),
            "content".into(),
            SourceType::Note,
            Vec::new(),
        )
    }

    #[test]
    fn collections_add_remove_and_delete() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("c1")).unwrap();
        let col = store.create_collection("Reading").unwrap();

        assert!(store.add_to_collection(&col, "c1").unwrap());
        assert_eq!(
            store.collections_for_entry("c1").unwrap(),
            vec![col.clone()]
        );
        assert_eq!(store.get_collection_entries(&col, 10).unwrap().len(), 1);

        assert!(store.remove_from_collection(&col, "c1").unwrap());
        assert!(store.collections_for_entry("c1").unwrap().is_empty());

        assert!(store.add_to_collection(&col, "c1").unwrap());
        assert!(store.delete_collection(&col).unwrap());
        // The memberships cascade with the collection.
        assert!(store.collections_for_entry("c1").unwrap().is_empty());
        assert!(store.get_collection_entries(&col, 10).unwrap().is_empty());
        assert_eq!(store.count_in_collection(&col).unwrap(), 0);
    }

    #[test]
    fn counts_are_per_view_not_per_library() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("a")).unwrap();
        store.insert(&entry("b")).unwrap();
        let col = store.create_collection("Reading").unwrap();
        store.add_to_collection(&col, "a").unwrap();
        store.toggle_star("a").unwrap();

        // The library total is 2; each view reports its own size, so the
        // dashboard can never show a library count under a filtered list.
        assert_eq!(store.count().unwrap(), 2);
        assert_eq!(store.count_starred().unwrap(), 1);
        assert_eq!(store.count_in_collection(&col).unwrap(), 1);
    }

    /// A database written while `loved` existed must still open, and the column
    /// (with its index) must be migrated away — `loved` was merged into `starred`.
    #[test]
    fn migration_drops_the_legacy_loved_column() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        conn.execute(
            "ALTER TABLE entries ADD COLUMN loved INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .unwrap();
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_entries_loved ON entries(loved) WHERE loved = 1",
            [],
        )
        .unwrap();
        // Re-applying the schema migrates it away and must not fail.
        crate::store::schema::apply(&conn).unwrap();

        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(entries)")
            .unwrap()
            .query_map([], |r| r.get(1))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        assert!(
            !cols.iter().any(|c| c == "loved"),
            "the loved column is dropped"
        );
    }

    /// A capture records the fingerprint of the text it stored; the value is
    /// SHA-256 in hex, so it survives this binary's replacement.
    #[test]
    fn a_captured_entry_records_the_hash_of_its_text() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("h1")).unwrap();
        let (_, _, content, hash) = store
            .revalidation_candidates(None, 1)
            .unwrap()
            .into_iter()
            .next()
            .expect("the inserted entry is a candidate");
        let expected = content_hash(&content);
        assert_eq!(hash.as_deref(), Some(expected.as_str()));
        assert_eq!(expected.len(), 64, "sha-256, hex encoded");
    }

    #[test]
    fn content_hash_ignores_whitespace_but_not_words() {
        assert_eq!(content_hash("a  b\nc"), content_hash("a b c"));
        assert_ne!(content_hash("a b c"), content_hash("a b d"));
    }

    /// A row written before `content_hash` existed has no baseline of its own;
    /// the migration adds the column, and the value stays NULL rather than being
    /// backfilled with today's hash, which would be a lie about the capture.
    #[test]
    fn migration_adds_content_hash_without_backfilling_it() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("m1")).unwrap();
        let conn = store.conn();
        conn.execute("ALTER TABLE entries DROP COLUMN content_hash", [])
            .unwrap();
        crate::store::schema::apply(&conn).unwrap();

        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(entries)")
            .unwrap()
            .query_map([], |r| r.get(1))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        assert!(
            cols.iter().any(|c| c == "content_hash"),
            "the migration adds the column"
        );
        let hash: Option<String> = conn
            .query_row(
                "SELECT content_hash FROM entries WHERE id = 'm1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hash, None, "the old row is not given a fabricated hash");
    }

    /// Editing an entry must not rewrite its capture hash: the divergence is what
    /// tells a revalidation that the text is no longer the source's text.
    #[test]
    fn an_edit_does_not_rewrite_the_capture_hash() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("e1")).unwrap();
        let before = store.revalidation_candidates(None, 1).unwrap()[0].3.clone();
        store.update("e1", "a new title", "edited content").unwrap();
        let after = store.revalidation_candidates(None, 1).unwrap()[0].3.clone();
        assert_eq!(
            before, after,
            "the capture hash is a receipt of the capture, not of the edit"
        );
        assert!(before.is_some(), "the insert wrote a hash");
    }

    /// The vector search must rank by cosine similarity. Embeddings are
    /// L2-normalised, so the dot product is the cosine; these inputs are
    /// normalised by hand to keep the expected order exact.
    #[test]
    fn vector_search_ranks_by_similarity() {
        let store = Store::open_in_memory().unwrap();
        let a = [1.0f32, 0.0, 0.0, 0.0];
        let b = [0.0f32, 1.0, 0.0, 0.0];
        let c = [
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
            0.0,
        ];

        for (id, v) in [("a", a), ("b", b), ("c", c)] {
            store.insert(&entry(id)).unwrap();
            store.insert_embedding(id, &v).unwrap();
        }

        // Query closest to `a`: a (cos 1.0), then c (0.707), then b (0.0).
        let hits = store.search_vec(&a, 3).unwrap();
        let order: Vec<&str> = hits.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(order, vec!["a", "c", "b"]);
        assert!(
            (hits[0].1 - 1.0).abs() < 1e-5,
            "self-similarity should be ~1.0"
        );

        // `limit` is honoured.
        assert_eq!(store.search_vec(&a, 1).unwrap().len(), 1);
    }

    /// Deleting an entry must remove its embedding (FK cascade).
    #[test]
    fn deleting_an_entry_cascades_to_its_embedding() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("x")).unwrap();
        store.insert_embedding("x", &[1.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!(
            store.search_vec(&[1.0, 0.0, 0.0, 0.0], 10).unwrap().len(),
            1
        );

        store.delete("x").unwrap();
        assert_eq!(
            store.search_vec(&[1.0, 0.0, 0.0, 0.0], 10).unwrap().len(),
            0,
            "embedding should be gone with its entry"
        );
    }

    /// A stored embedding of the wrong dimension is skipped, not misread.
    #[test]
    fn mismatched_dimension_is_skipped() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("short")).unwrap();
        store.insert_embedding("short", &[1.0, 0.0]).unwrap(); // 2-dim, not 4

        let hits = store.search_vec(&[1.0, 0.0, 0.0, 0.0], 10).unwrap();
        assert!(hits.is_empty(), "wrong-dimension vectors must not match");
    }

    /// The primary key is `id`, so dedup must check it. Keying on the URL alone
    /// let the same post shared twice under different tracking suffixes reach
    /// the INSERT, where the key rejected it — and the importer counted that as
    /// an error rather than a duplicate.
    #[test]
    fn same_id_with_a_different_url_is_a_duplicate_not_an_error() {
        let store = Store::open_in_memory().unwrap();
        let a = Entry::captured(
            EntryId("x-com-alice-status-1".into()),
            "https://x.com/alice/status/1?t=aaa".into(),
            "T".into(),
            "body".into(),
            SourceType::X,
            Vec::new(),
        );
        let mut b = a.clone();
        b.source_url = "https://x.com/alice/status/1?t=bbb".into();
        b.title = "T (shared again)".into();

        assert!(store.insert(&a).unwrap(), "first insert must store");
        assert!(
            !store.insert(&b).unwrap(),
            "the same id must report a duplicate"
        );
        assert_eq!(
            store.count().unwrap(),
            1,
            "and must not have stored a second row"
        );
    }

    /// Fusion must RECALL, not only re-rank. A semantic hit with no keyword
    /// overlap has no FTS row; an implementation that builds its result set
    /// from the FTS list alone silently drops it, which makes embeddings
    /// useless. This is the regression guard for that bug.
    #[test]
    fn hybrid_keeps_vector_only_hits() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("kw")).unwrap(); // matches the query by keyword
        store.insert(&entry("sem")).unwrap(); // shares no word with the query
        store.insert_embedding("kw", &[1.0, 0.0, 0.0, 0.0]).unwrap();
        store
            .insert_embedding("sem", &[0.0, 1.0, 0.0, 0.0])
            .unwrap();

        // Precondition: the keyword search really cannot see `sem`, so its
        // appearance below can only come from the vector list.
        let fts_ids: Vec<String> = store
            .search_fts("kw", 10)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert!(
            !fts_ids.contains(&"sem".to_string()),
            "precondition: 'sem' must not match the keyword search"
        );

        // Query embedding points at `sem`, not at the keyword hit.
        let results = store
            .search_hybrid("kw", &[0.0, 1.0, 0.0, 0.0], 10)
            .unwrap();
        let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();

        assert!(
            ids.contains(&"sem"),
            "vector-only hit must survive fusion, got {ids:?}"
        );
        assert!(
            ids.contains(&"kw"),
            "keyword hit must survive fusion, got {ids:?}"
        );

        // Fusion must also say WHICH hits the words matched. The vector leg has
        // no relevance floor, so a query matching nothing still returns its
        // nearest neighbour and every hit looks alike — measured on the live
        // server, `zzzqqqxyz` came back with all six entries of a six-entry
        // library. A surface can only be honest about that if the flag exists.
        let flagged = |id: &str| {
            results
                .iter()
                .find(|r| r.id == id)
                .unwrap_or_else(|| panic!("{id} missing from the fusion"))
                .keyword_match
        };
        assert!(
            flagged("kw"),
            "the keyword hit must be marked as matched by the words"
        );
        assert!(
            !flagged("sem"),
            "a neighbour reached only through the vectors is NOT a keyword match"
        );
    }

    /// The list views carry no query, so they must not claim a keyword match.
    #[test]
    fn list_views_do_not_claim_a_keyword_match() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&entry("a")).unwrap();
        store.set_starred("a", true).unwrap();

        for (name, rows) in [
            ("list_recent", store.list_recent(10).unwrap()),
            ("list_starred", store.list_starred().unwrap()),
            ("list_all", store.list_all(10).unwrap()),
        ] {
            assert!(
                rows.iter().all(|r| !r.keyword_match),
                "{name} has no query and must not report a keyword match"
            );
        }
    }
}
