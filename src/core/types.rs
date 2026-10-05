//! Source types that Pliny can handle.

use serde::{Deserialize, Serialize};

/// Classification of a URL's source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceType {
    /// X/Twitter — tweets, threads, articles
    X,
    /// YouTube — videos with transcripts
    YouTube,
    /// GitHub — repository README or API metadata
    GitHub,
    /// Reddit — posts with comments
    Reddit,
    /// Generic web page — readability-based extraction
    Web,
    /// RSS/Atom feed entry
    Feed,
    /// Manual note — user-written text, no URL
    Note,
}

impl SourceType {
    /// Classify a URL into its source type.
    pub fn from_url(url: &url::Url) -> Self {
        let host = url.host_str().unwrap_or("").to_lowercase();

        if host.contains("x.com") || host.contains("twitter.com") {
            return Self::X;
        }
        if host.contains("youtube.com") || host.contains("youtu.be") {
            return Self::YouTube;
        }
        if host.contains("github.com") {
            return Self::GitHub;
        }
        if host.contains("reddit.com") {
            return Self::Reddit;
        }
        Self::Web
    }

    /// Human-readable label for stats/logging.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::X => "x",
            Self::YouTube => "youtube",
            Self::GitHub => "github",
            Self::Reddit => "reddit",
            Self::Web => "web",
            Self::Feed => "feed",
            Self::Note => "note",
        }
    }
}

/// Unique identifier for an entry (slug derived from title + hash).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntryId(pub String);

impl std::fmt::Display for EntryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Who (or what) authored an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Author {
    /// Captured directly from a human source (URL, manual note)
    Human,
    /// Synthesized or written by an AI agent
    Agent(String),
}

impl Author {
    pub fn as_str(&self) -> String {
        match self {
            Author::Human => "human".to_string(),
            Author::Agent(name) => format!("agent:{name}"),
        }
    }

    pub fn from_wire(s: &str) -> Self {
        if let Some(name) = s.strip_prefix("agent:") {
            Author::Agent(name.to_string())
        } else {
            Author::Human
        }
    }
}

/// The typed relationship between two entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionKind {
    /// Entry A supports/corroborates entry B
    Supports,
    /// Entry A contradicts entry B
    Contradicts,
    /// Entry A references/builds-on entry B
    References,
    /// Entry A was derived from entry B (synthesis)
    DerivedFrom,
}

impl ConnectionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConnectionKind::Supports => "supports",
            ConnectionKind::Contradicts => "contradicts",
            ConnectionKind::References => "references",
            ConnectionKind::DerivedFrom => "derived_from",
        }
    }

    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "supports" => Some(ConnectionKind::Supports),
            "contradicts" => Some(ConnectionKind::Contradicts),
            "references" => Some(ConnectionKind::References),
            "derived_from" => Some(ConnectionKind::DerivedFrom),
            _ => None,
        }
    }
}

/// A typed connection between two entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    pub from: EntryId,
    pub to: EntryId,
    pub kind: ConnectionKind,
    pub author: Author,
    pub note: String,
    pub confidence: f32,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// A captured knowledge entry — the central data type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: EntryId,
    pub source_url: String,
    pub title: String,
    pub content: String,
    pub source_type: SourceType,
    pub tags: Vec<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Who wrote this — human capture vs. AI synthesis
    pub author: Author,
    /// IDs of entries this was derived from (empty = original capture)
    pub derived_from: Vec<String>,
    /// Confidence 0.0–1.0 for AI-generated entries (1.0 for human captures)
    pub confidence: f32,
}

impl Entry {
    /// A human-captured entry (URL ingest, note, feed, import).
    pub fn captured(
        id: EntryId,
        source_url: String,
        title: String,
        content: String,
        source_type: SourceType,
        tags: Vec<String>,
    ) -> Self {
        Self {
            id,
            source_url,
            title,
            content,
            source_type,
            tags,
            created_at: chrono::Utc::now(),
            author: Author::Human,
            derived_from: Vec::new(),
            confidence: 1.0,
        }
    }

    /// An AI-synthesized entry derived from other entries.
    pub fn synthesized(
        id: EntryId,
        title: String,
        content: String,
        agent: &str,
        derived_from: Vec<String>,
        confidence: f32,
    ) -> Self {
        Self {
            id,
            source_url: String::new(),
            title,
            content,
            source_type: SourceType::Note,
            tags: vec!["synthesis".to_string()],
            created_at: chrono::Utc::now(),
            author: Author::Agent(agent.to_string()),
            derived_from,
            confidence,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn captured_entry_has_human_provenance() {
        let e = Entry::captured(
            EntryId("a".into()),
            "https://example.com".into(),
            "Title".into(),
            "Body".into(),
            SourceType::Web,
            vec![],
        );
        assert_eq!(e.author, Author::Human);
        assert!(e.derived_from.is_empty());
        assert_eq!(e.confidence, 1.0);
    }

    #[test]
    fn synthesized_entry_has_agent_provenance() {
        let e = Entry::synthesized(
            EntryId("s1".into()),
            "Summary".into(),
            "Synthesized text".into(),
            "pliny",
            vec!["a".into(), "b".into()],
            0.7,
        );
        assert_eq!(e.author, Author::Agent("pliny".into()));
        assert_eq!(e.derived_from, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(e.confidence, 0.7);
    }

    #[test]
    fn author_roundtrip() {
        assert_eq!(Author::from_wire("human"), Author::Human);
        assert_eq!(Author::from_wire("agent:claude"), Author::Agent("claude".into()));
        assert_eq!(Author::Agent("x".into()).as_str(), "agent:x");
    }

    #[test]
    fn connection_kind_roundtrip() {
        for k in [ConnectionKind::Supports, ConnectionKind::Contradicts, ConnectionKind::References, ConnectionKind::DerivedFrom] {
            assert_eq!(ConnectionKind::from_wire(k.as_str()), Some(k));
        }
        assert_eq!(ConnectionKind::from_wire("bogus"), None);
    }
}
