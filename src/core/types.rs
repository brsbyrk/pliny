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

impl EntryId {
    /// An id for content the system authors itself — a note, a synthesized
    /// insight.
    ///
    /// It must be unique per write. A seconds-resolution timestamp is not: five
    /// notes written in the same second all received `note-1791578696`, the
    /// store correctly reported four of them as duplicates, and the tool still
    /// answered "Note saved" for each. The base kept one and the caller believed
    /// it had five.
    ///
    /// Millisecond resolution plus a hash of the content makes two genuinely
    /// identical writes in the same millisecond deduplicate, and every distinct
    /// write unique.
    pub fn authored(prefix: &str, title: &str, body: &str) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(title, &mut hasher);
        std::hash::Hash::hash(body, &mut hasher);
        let digest = std::hash::Hasher::finish(&hasher) as u32;
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        EntryId(format!("{prefix}-{millis}-{digest:08x}"))
    }

    /// A stable, collision-free id derived from a URL.
    ///
    /// Ids must come from the URL, never the title. Two posts by one author can
    /// share a title — an X page whose description carries no author falls back
    /// to the profile title, identical for every post that author made — and a
    /// title-derived id then collides on the primary key, so every post after
    /// the first is rejected and silently lost.
    ///
    /// Tracking parameters are stripped first, so the same page shared twice
    /// with different query suffixes still deduplicates.
    pub fn from_url(url: &str) -> Self {
        let normalized = normalize_url(url);
        let slug = slug_bounded(&normalized, 48);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&normalized, &mut hasher);
        let digest = std::hash::Hasher::finish(&hasher) as u32;
        EntryId(format!("{slug}-{digest:08x}"))
    }
}

/// Truncate to at most `max` bytes without splitting a character.
///
/// Slicing a `&str` at a fixed byte offset panics when that offset lands inside
/// a multi-byte character — one tweet containing `𝚝` killed an entire import
/// run. Every "take the first N" on user text must go through this.
pub fn truncate_chars(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Host + path, lowercased, without query or fragment.
fn normalize_url(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) => {
            u.set_query(None);
            u.set_fragment(None);
            let host = u
                .host_str()
                .unwrap_or("")
                .trim_start_matches("www.")
                .to_lowercase();
            let path = u.path().trim_end_matches('/');
            format!("{host}{path}")
        }
        Err(_) => url.to_string(),
    }
}

/// Slugify, bounded to `max` characters at a word boundary where possible.
fn slug_bounded(text: &str, max: usize) -> String {
    let slug: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.len() <= max {
        return if slug.is_empty() {
            "entry".to_string()
        } else {
            slug
        };
    }
    let cut = &slug[..max];
    match cut.rfind('-') {
        Some(i) if i > max / 2 => cut[..i].to_string(),
        _ => cut.to_string(),
    }
}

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
    /// Wire form stored in the database: `"human"`, or `"agent:<name>"` for an
    /// agent.
    pub fn as_str(&self) -> String {
        match self {
            Author::Human => "human".to_string(),
            Author::Agent(name) => format!("agent:{name}"),
        }
    }

    /// Parse the wire form back. Anything without the `agent:` prefix is
    /// treated as `Human`.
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
    /// Stable wire string stored in the database (`"supports"`,
    /// `"derived_from"`, …).
    pub fn as_str(&self) -> &'static str {
        match self {
            ConnectionKind::Supports => "supports",
            ConnectionKind::Contradicts => "contradicts",
            ConnectionKind::References => "references",
            ConnectionKind::DerivedFrom => "derived_from",
        }
    }

    /// Parse a wire string into a kind, or `None` when it is unrecognised so a
    /// corrupt row surfaces instead of being guessed at.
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
    /// Entry the relationship starts from (the subject).
    pub from: EntryId,
    /// Entry the relationship points to (the object).
    pub to: EntryId,
    /// What `from` does to `to` — supports, contradicts, and so on.
    pub kind: ConnectionKind,
    /// Who asserted the connection — a human or an agent.
    pub author: Author,
    /// Free-text justification for the link; may be empty.
    pub note: String,
    /// Confidence in the link, 0.0-1.0.
    pub confidence: f32,
    /// When the connection was recorded (UTC).
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// A captured knowledge entry — the central data type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Stable id derived from the source URL or the write; primary key in the store.
    pub id: EntryId,
    /// URL the entry was captured from; empty for notes and synthesized entries.
    pub source_url: String,
    /// Display title — the page title, the head of a tweet, or user-supplied text.
    pub title: String,
    /// Full extracted text body.
    pub content: String,
    /// Which extractor produced this entry.
    pub source_type: SourceType,
    /// User and auto tags; empty when the entry is untagged.
    pub tags: Vec<String>,
    /// Capture time, in UTC.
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
        assert_eq!(
            Author::from_wire("agent:claude"),
            Author::Agent("claude".into())
        );
        assert_eq!(Author::Agent("x".into()).as_str(), "agent:x");
    }

    #[test]
    fn connection_kind_roundtrip() {
        for k in [
            ConnectionKind::Supports,
            ConnectionKind::Contradicts,
            ConnectionKind::References,
            ConnectionKind::DerivedFrom,
        ] {
            assert_eq!(ConnectionKind::from_wire(k.as_str()), Some(k));
        }
        assert_eq!(ConnectionKind::from_wire("bogus"), None);
    }

    /// The collision that motivated `from_url`: two posts by one author whose
    /// pages carry the same title must still get different ids. With a
    /// title-derived id the second post was rejected by the primary key and
    /// silently lost.
    #[test]
    fn url_ids_do_not_collide_on_a_shared_title() {
        let a = EntryId::from_url("https://x.com/GoshawkTrades/status/1689725898113585152");
        let b = EntryId::from_url("https://x.com/GoshawkTrades/status/1707482899677634838");
        assert_ne!(a.0, b.0);
    }

    /// Tracking parameters must not create a second entry for the same page —
    /// X share links carry a different `?t=…&s=…` every time.
    #[test]
    fn url_ids_ignore_tracking_parameters() {
        let plain = EntryId::from_url("https://x.com/karpathy/status/1708195223904645236");
        let tracked = EntryId::from_url(
            "https://x.com/karpathy/status/1708195223904645236?t=KNanQ54Vj0YY_3DnjudMxg&s=08",
        );
        assert_eq!(plain.0, tracked.0);
    }

    /// `www.` and a trailing slash are the same page.
    #[test]
    fn url_ids_normalise_host_and_trailing_slash() {
        let a = EntryId::from_url("https://www.reddit.com/r/rust/comments/abc/post/");
        let b = EntryId::from_url("https://reddit.com/r/rust/comments/abc/post");
        assert_eq!(a.0, b.0);
    }

    /// A fixed byte offset lands inside a multi-byte character and panics.
    /// One tweet containing `𝚝` killed a 2812-link import run this way.
    #[test]
    fn truncate_never_splits_a_character() {
        // '𝚝' is 4 bytes; a naive &s[..60] cuts through it.
        let text = format!("{}𝚝{}", "a".repeat(58), "b".repeat(20));
        let cut = truncate_chars(&text, 60);
        assert!(cut.len() <= 60);
        assert_eq!(cut, "a".repeat(58), "must stop before the 4-byte character");

        // Every prefix boundary must be safe, whatever the offset.
        let mixed = "a𝚝b🙂c🦀d";
        for max in 0..mixed.len() + 4 {
            let _ = truncate_chars(mixed, max); // must not panic
        }
        assert_eq!(truncate_chars("short", 60), "short");
        assert_eq!(truncate_chars("", 10), "");
    }

    /// The measured defect: five DIFFERENT notes written inside one second all
    /// received `note-1791578696`. The store kept one, correctly reported the
    /// other four as duplicates, and the tool answered "Note saved" five times —
    /// so four notes were lost and the caller was told otherwise.
    #[test]
    fn authored_ids_are_unique_per_write() {
        let mut seen = std::collections::HashSet::new();
        for n in 0..500 {
            let id = EntryId::authored("note", "Shared title", &format!("body {n}"));
            assert!(
                seen.insert(id.0.clone()),
                "collision on distinct content: {}",
                id.0
            );
        }
    }

    /// Different content must never share an id, however fast it is written.
    #[test]
    fn authored_ids_separate_different_content() {
        let digest = |s: String| s.rsplit('-').next().unwrap().to_string();
        assert_ne!(
            digest(EntryId::authored("note", "T", "body one").0),
            digest(EntryId::authored("note", "T", "body two").0)
        );
        assert_ne!(
            digest(EntryId::authored("note", "T one", "body").0),
            digest(EntryId::authored("note", "T two", "body").0)
        );
    }

    /// The flip side: identical content still carries the same digest, so a
    /// genuine repeat is recognised rather than duplicated. That is only true
    /// because the content is part of the id.
    #[test]
    fn authored_ids_agree_for_identical_content() {
        let digest = |s: String| s.rsplit('-').next().unwrap().to_string();
        assert_eq!(
            digest(EntryId::authored("note", "T", "B").0),
            digest(EntryId::authored("note", "T", "B").0)
        );
    }
}
