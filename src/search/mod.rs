//! Search engine — FTS5, vector, and hybrid RRF.

mod embed;
pub use embed::{Embedder, DEFAULT_MODEL, EMBEDDING_DIM, MODEL_ENV};

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use crate::store::Store;

/// A search result — entry metadata + snippet.
#[derive(Debug, Serialize, Clone)]
pub struct SearchResult {
    /// Entry id of the match.
    pub id: String,
    /// Entry title.
    pub title: String,
    /// URL the entry came from; empty for notes.
    pub source_url: String,
    /// Wire string of the source type, e.g. `"x"` or `"web"`.
    pub source_type: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// Highlighted excerpt: the FTS5 `snippet()` for keyword hits, the first
    /// 200 characters of the body otherwise.
    pub snippet: String,
    /// Entry tags; empty when none.
    pub tags: Vec<String>,
    /// Whether the entry is starred.
    pub starred: bool,
    /// Whether the entry is loved — a personal favourite, separate from starred.
    pub loved: bool,
}

impl Store {
    /// Full-text search via FTS5 with BM25 ranking.
    pub fn search_fts(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT e.id, e.title, e.source_url, e.source_type, e.created_at, e.starred, e.tags,
                    snippet(entries_fts, 0, '<mark>', '</mark>', '…', 40) AS snippet, e.loved
             FROM entries_fts
             JOIN entries e ON e.rowid = entries_fts.rowid
             WHERE entries_fts MATCH ?
             ORDER BY rank
             LIMIT ?",
        )?;

        let rows = stmt.query_map(params![query, limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
            Ok(SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                loved: row.get::<_, i32>(8)? != 0,
                snippet: row.get(7)?,
                tags,
            })
        })?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// List recent entries.
    pub fn list_recent(&self, limit: usize) -> Result<Vec<SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred, coalesce(tags, '[]') as tags,
                    substr(content, 1, 1000) AS snippet, loved
             FROM entries
             ORDER BY created_at DESC
             LIMIT ?"
        )?;

        let rows = stmt.query_map(params![limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
            Ok(SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                loved: row.get::<_, i32>(8)? != 0,
                snippet: row.get(7)?,
                tags,
            })
        })?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    /// List entries within a date range.
    pub fn list_by_date(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchResult>> {
        let conn = self.conn();
        let from = from.unwrap_or("1970-01-01");
        let to = to.unwrap_or("2099-12-31");
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred, tags,
                    substr(content, 1, 1000) AS snippet, loved
             FROM entries
             WHERE created_at >= ?1 AND created_at <= ?2
             ORDER BY created_at DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(rusqlite::params![from, to, limit], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
            Ok(SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                loved: row.get::<_, i32>(8)? != 0,
                snippet: row.get(7)?,
                tags,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get a single entry by ID.
    pub fn get_entry(&self, id: &str) -> Result<Option<crate::core::Entry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, source_url, title, content, source_type, tags, created_at, author, derived_from, confidence
             FROM entries WHERE id = ?"
        )?;

        let mut rows = stmt.query_map(params![id], |row| {
            let tags_str: String = row.get(5).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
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
                        "" => crate::core::SourceType::Note,
                        "note" => crate::core::SourceType::Note,
                        _ => crate::core::SourceType::Web,
                    }
                },
                tags,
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

    /// Fetch one entry as a search result, for presentation of vector-only hits
    /// (a semantic match has no FTS row and therefore no highlighted snippet).
    pub fn search_result_by_id(&self, id: &str) -> Result<Option<SearchResult>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_url, source_type, created_at, starred, coalesce(tags, '[]') as tags,
                    substr(content, 1, 1000) AS snippet, loved
             FROM entries WHERE id = ?"
        )?;

        let mut rows = stmt.query_map(params![id], |row| {
            let tags_str: String = row.get(6).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
            Ok(SearchResult {
                id: row.get(0)?,
                title: row.get(1)?,
                source_url: row.get(2)?,
                source_type: row.get(3)?,
                created_at: row.get(4)?,
                starred: row.get::<_, i32>(5)? != 0,
                loved: row.get::<_, i32>(8)? != 0,
                snippet: row.get(7)?,
                tags,
            })
        })?;

        Ok(rows.next().transpose()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Entry, EntryId, SourceType};

    fn sample_entry(id: &str, title: &str, content: &str) -> Entry {
        Entry::captured(
            EntryId(id.into()),
            format!("https://example.com/{id}"),
            title.into(),
            content.into(),
            SourceType::Web,
            Vec::new(),
        )
    }

    #[test]
    fn search_fts_finds_entry() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert(&sample_entry(
                "1",
                "Rust Programming Guide",
                "How to write async code in Rust with Tokio",
            ))
            .unwrap();
        store
            .insert(&sample_entry(
                "2",
                "Python Tips",
                "List comprehensions and generators",
            ))
            .unwrap();

        let results = store.search_fts("Rust async", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "1");
    }

    #[test]
    fn search_fts_no_match() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&sample_entry("1", "Rust", "content")).unwrap();

        let results = store.search_fts("zzzxyznonexistent", 10).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn list_recent_returns_ordered() {
        let store = Store::open_in_memory().unwrap();
        store.insert(&sample_entry("a", "First", "one")).unwrap();
        store.insert(&sample_entry("b", "Second", "two")).unwrap();

        let results = store.list_recent(10).unwrap();
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn get_entry_returns_full_content() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert(&sample_entry("test-id", "Test Title", "Full content here"))
            .unwrap();

        let entry = store
            .get_entry("test-id")
            .unwrap()
            .expect("should find entry");
        assert_eq!(entry.title, "Test Title");
        assert_eq!(entry.content, "Full content here");
    }

    #[test]
    fn get_entry_not_found() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.get_entry("nonexistent").unwrap().is_none());
    }

    #[test]
    fn stats_counts_sources() {
        use crate::core::{Entry, EntryId, SourceType};

        let store = Store::open_in_memory().unwrap();
        store
            .insert(&Entry::captured(
                EntryId("a".into()),
                "x.com".into(),
                "A".into(),
                "a".into(),
                SourceType::X,
                vec!["ai".into(), "rust".into()],
            ))
            .unwrap();
        store
            .insert(&Entry::captured(
                EntryId("b".into()),
                "y.com".into(),
                "B".into(),
                "b".into(),
                SourceType::Web,
                vec![],
            ))
            .unwrap();

        let stats = store.stats().unwrap();
        assert_eq!(stats.total, 2);
        assert_eq!(stats.by_source.get("x").unwrap(), &1);
        assert_eq!(stats.by_source.get("web").unwrap(), &1);
        assert_eq!(stats.top_tags.len(), 2);
        assert!(stats.top_tags.contains(&("ai".to_string(), 1)));
    }

    #[test]
    fn stats_empty_returns_zero() {
        let store = Store::open_in_memory().unwrap();
        let stats = store.stats().unwrap();
        assert_eq!(stats.total, 0);
        assert!(stats.by_source.is_empty());
        assert!(stats.top_tags.is_empty());
    }
}
