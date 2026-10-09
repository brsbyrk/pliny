//! X/Twitter extractor.
//!
//! ## Strategy (Option C: og:meta primary + fxtwitter enrichment)
//!
//! 1. **Primary (`extract`)**: Scrape `<meta property="og:description">` from the
//!    tweet page. Always works — even for deleted tweets. No external API dependency.
//! 2. **Enrichment (`enrich`)**: Call fxtwitter API (3s timeout) for thread assembly,
//!    media URLs, and engagement stats. Best-effort — failure is silent.

use anyhow::Result;
use async_trait::async_trait;
use scraper::{Html, Selector};
use serde::Deserialize;
use url::Url;

use crate::core::{Author, Entry, EntryId, Extractor, SourceType};

/// X/Twitter source: scrapes the post's `og:meta` tags and enriches with the fxtwitter API.
pub struct XExtractor;

#[async_trait]
impl Extractor for XExtractor {
    fn can_handle(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or("");
        host.contains("x.com") || host.contains("twitter.com")
    }

    async fn extract(&self, client: &reqwest::Client, url: &Url) -> Result<Option<Entry>> {
        let response = client
            .get(url.as_str())
            .header("User-Agent", USER_AGENT)
            .send()
            .await?;

        // A deleted post answers 404 — but with a full HTML page that still
        // carries og: tags ("Post Not Found - X | 404 Error"). Reading the body
        // unchecked stored that error page as if it were the tweet. A throttle,
        // though, is temporary and must be retried, not stored as empty.
        if !response.status().is_success() {
            return super::failed_fetch(url.as_str(), response.status());
        }

        let html = response.text().await?;

        let document = Html::parse_document(&html);

        // Extract og:description — contains "Author: tweet text..."
        let og_selector = Selector::parse(r#"meta[property="og:description"]"#)
            .map_err(|e| anyhow::anyhow!("invalid og:description selector: {e:?}"))?;
        let og_text = document
            .select(&og_selector)
            .find_map(|el| el.value().attr("content"))
            .map(|s| s.to_string());

        let Some(og_text) = og_text else {
            return Ok(None);
        };

        // Parse "Author: tweet text" from og:description
        let (author, text) = parse_og_description(&og_text);

        // Reject empty or "this tweet is unavailable"
        if text.is_empty() || text.contains("This Tweet is unavailable") {
            return Ok(None);
        }

        // Extract og:title for the author name
        let title_selector = Selector::parse(r#"meta[property="og:title"]"#)
            .map_err(|e| anyhow::anyhow!("invalid og:title selector: {e:?}"))?;
        let og_title = document
            .select(&title_selector)
            .find_map(|el| el.value().attr("content"))
            .unwrap_or("Untitled");

        let title = if let Some(author) = &author {
            format!("{author}: {}", crate::core::truncate_chars(&text, 60))
        } else {
            og_title.to_string()
        };

        let content = if let Some(author) = &author {
            format!("{author} (@X):\n\n{text}")
        } else {
            text.clone()
        };

        // From the URL, never the title. Several posts by one author share a
        // title when the page carries no author, and would collide on the id —
        // and when the description has no author, the title falls back to the
        // profile title, identical for every post that author made.
        let id = EntryId::from_url(url.as_str());

        Ok(Some(Entry {
            id,
            source_url: url.to_string(),
            title,
            content,
            source_type: SourceType::X,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
            author: Author::Human,
            derived_from: Vec::new(),
            confidence: 1.0,
        }))
    }

    async fn enrich(&self, client: &reqwest::Client, entry: &mut Entry) -> Result<()> {
        // Extract tweet ID from URL
        let tweet_id = extract_tweet_id(&entry.source_url);
        let Some(tweet_id) = tweet_id else {
            return Ok(());
        };

        // Try fxtwitter with 3s timeout
        let api_url = format!("https://api.fxtwitter.com/status/{tweet_id}");
        let Ok(response) = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            client.get(&api_url).send(),
        )
        .await
        else {
            return Ok(());
        };

        let Ok(response) = response else {
            return Ok(());
        };

        if !response.status().is_success() {
            return Ok(());
        }

        let Ok(data) = response.json::<FxTwitterResponse>().await else {
            return Ok(());
        };

        let tweet = &data.tweet;

        // Enrich title with author info
        let author_name = &tweet.author.name;
        let screen_name = &tweet.author.screen_name;
        entry.title = format!(
            "{author_name} (@{screen_name}): {}",
            crate::core::truncate_chars(&tweet.text, 60)
        );

        // Build enriched content
        let mut content = format!("{author_name} (@{screen_name}):\n\n{}\n", tweet.text);

        // Add media references
        let photos: Vec<_> = tweet
            .media
            .photos
            .iter()
            .filter_map(|p| p.url.as_deref())
            .collect();
        if !photos.is_empty() {
            content.push_str("\n📷 Images:\n");
            for url in &photos {
                content.push_str(&format!("  {url}\n"));
            }
        }

        // Add engagement
        content.push_str(&format!(
            "\n❤️ {}  🔄 {}",
            tweet.public_metrics.like_count, tweet.public_metrics.retweet_count
        ));

        // Thread assembly: append subsequent tweets
        if !data.thread.is_empty() {
            content.push_str("\n\n🧵 Thread:");
            for t in &data.thread {
                if t.id == tweet_id {
                    continue;
                } // skip the original tweet
                content.push_str(&format!(
                    "\n\n{} (@{}):\n{}",
                    t.author.name, t.author.screen_name, t.text
                ));
            }
        }

        entry.content = content;

        Ok(())
    }

    fn name(&self) -> &'static str {
        "x"
    }
}

/// Browser-like `User-Agent`; X serves the `og:` tags to this.
const USER_AGENT: &str = "Mozilla/5.0 (compatible; Pliny/0.1; +https://github.com/brsbyrk/pliny)";

// ── og:description parsing ──────────────────────────────────────

/// Parse "Author Name: tweet text" from og:description.
/// Returns (author, text) — author is None if no colon separator found.
fn parse_og_description(desc: &str) -> (Option<String>, String) {
    // og:description format: "Author: text of the tweet..."
    if let Some((author_part, text)) = desc.split_once(": ") {
        // Only treat as author:text if the author part looks like a name
        // (not a URL, not starting with "http", reasonable length)
        if !author_part.starts_with("http") && author_part.len() >= 2 && author_part.len() <= 80 {
            return (Some(author_part.to_string()), text.to_string());
        }
    }
    (None, desc.to_string())
}

// ── URL helpers ─────────────────────────────────────────────────

/// Extract numeric tweet ID from an X/Twitter URL.
fn extract_tweet_id(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let path = parsed.path();
    // Match /user/status/1234567890 or /user/status/1234567890/photo/1
    let segments: Vec<&str> = path.split('/').collect();
    if let Some(pos) = segments.iter().position(|&s| s == "status") {
        if pos + 1 < segments.len() {
            let id = segments[pos + 1];
            if id.chars().all(|c| c.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
    }
    None
}

// ── Slug generation ─────────────────────────────────────────────

// ── fxtwitter API types ─────────────────────────────────────────

#[derive(Debug, Deserialize)]
/// Top-level fxtwitter `/status/{id}` response: the post plus the rest of its thread.
struct FxTwitterResponse {
    /// The post the URL names.
    tweet: FxTweet,
    #[serde(default)]
    /// Every other post in the thread; empty when the post stands alone.
    thread: Vec<FxThreadTweet>,
}

#[derive(Debug, Deserialize)]
/// One post that follows in a thread.
struct FxThreadTweet {
    /// Numeric post id.
    id: String,
    /// Full text of the post.
    text: String,
    /// Who wrote it.
    author: FxAuthor,
}

#[derive(Debug, Deserialize)]
/// The post itself, with its author, media and engagement.
struct FxTweet {
    /// Full text of the post.
    text: String,
    /// Who wrote it.
    author: FxAuthor,
    #[serde(default)]
    /// Attached photos; empty when the post has none.
    media: FxMedia,
    #[serde(default)]
    /// Like and retweet counts.
    public_metrics: FxMetrics,
}

#[derive(Debug, Deserialize)]
/// A post author as the API names them.
struct FxAuthor {
    /// Display name, e.g. `Andrej Karpathy`.
    name: String,
    /// Handle without the leading `@`.
    screen_name: String,
}

#[derive(Debug, Default, Deserialize)]
/// Media attached to a post; empty when the API omits the field.
struct FxMedia {
    #[serde(default)]
    /// Photos attached to the post.
    photos: Vec<FxPhoto>,
}

#[derive(Debug, Deserialize)]
/// One photo attached to a post.
struct FxPhoto {
    /// Direct image URL; `None` when the API omits it.
    url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
/// Engagement counts; an absent field deserialises to zero.
struct FxMetrics {
    #[serde(default)]
    /// Number of likes.
    like_count: u64,
    #[serde(default)]
    /// Number of retweets.
    retweet_count: u64,
}

// ── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_og_simple_tweet() {
        let (author, text) =
            parse_og_description("Andrej Karpathy: Just read this paper on transformers");
        assert_eq!(author.unwrap(), "Andrej Karpathy");
        assert_eq!(text, "Just read this paper on transformers");
    }

    #[test]
    fn parse_og_no_author() {
        let (author, text) = parse_og_description("https://example.com/article");
        assert!(author.is_none());
        assert_eq!(text, "https://example.com/article");
    }

    #[test]
    fn parse_og_long_author() {
        // Names longer than 80 chars treated as no-author
        let long = "A".repeat(81);
        let desc = format!("{long}: some text");
        let (author, _) = parse_og_description(&desc);
        assert!(author.is_none());
    }

    #[test]
    fn extract_tweet_id_from_status_url() {
        let id = extract_tweet_id("https://x.com/karpathy/status/1234567890123456789");
        assert_eq!(id.unwrap(), "1234567890123456789");
    }

    #[test]
    fn extract_tweet_id_with_trailing_path() {
        let id = extract_tweet_id("https://twitter.com/user/status/999/photo/1");
        assert_eq!(id.unwrap(), "999");
    }

    #[test]
    fn extract_tweet_id_no_status() {
        let id = extract_tweet_id("https://x.com/karpathy");
        assert!(id.is_none());
    }

    // ── fxtwitter JSON deserialization ──

    #[test]
    fn deserialize_fxtwitter_response_with_media() {
        let json = r#"{
            "tweet": {
                "text": "Check out this photo!",
                "author": { "name": "Test User", "screen_name": "testuser" },
                "media": {
                    "photos": [{ "url": "https://pbs.twimg.com/media/photo.jpg" }]
                },
                "public_metrics": { "like_count": 42, "retweet_count": 7 }
            }
        }"#;

        let data: FxTwitterResponse = serde_json::from_str(json).unwrap();
        assert_eq!(data.tweet.text, "Check out this photo!");
        assert_eq!(data.tweet.author.name, "Test User");
        assert_eq!(data.tweet.author.screen_name, "testuser");
        assert_eq!(data.tweet.media.photos.len(), 1);
        assert_eq!(
            data.tweet.media.photos[0].url.as_deref().unwrap(),
            "https://pbs.twimg.com/media/photo.jpg"
        );
        assert_eq!(data.tweet.public_metrics.like_count, 42);
        assert_eq!(data.tweet.public_metrics.retweet_count, 7);
    }

    #[test]
    fn deserialize_fxtwitter_response_no_media() {
        let json = r#"{
            "tweet": {
                "text": "Just a text tweet",
                "author": { "name": "User", "screen_name": "user" },
                "media": {},
                "public_metrics": {}
            }
        }"#;

        let data: FxTwitterResponse = serde_json::from_str(json).unwrap();
        assert_eq!(data.tweet.text, "Just a text tweet");
        assert!(data.tweet.media.photos.is_empty());
        assert_eq!(data.tweet.public_metrics.like_count, 0);
        assert!(data.thread.is_empty());
    }

    #[test]
    fn deserialize_fxtwitter_thread() {
        let json = r#"{
            "tweet": {
                "text": "First tweet",
                "author": { "name": "User", "screen_name": "user" },
                "media": {},
                "public_metrics": {}
            },
            "thread": [
                { "id": "1", "text": "First tweet", "author": { "name": "User", "screen_name": "user" } },
                { "id": "2", "text": "Second tweet in thread", "author": { "name": "User", "screen_name": "user" } },
                { "id": "3", "text": "Final thought", "author": { "name": "User", "screen_name": "user" } }
            ]
        }"#;

        let data: FxTwitterResponse = serde_json::from_str(json).unwrap();
        assert_eq!(data.thread.len(), 3);
        assert_eq!(data.thread[1].text, "Second tweet in thread");
        assert_eq!(data.thread[2].id, "3");
    }
}
