//! Reddit extractor — post RSS feed.
//!
//! ## Why not the JSON API
//!
//! This used to fetch `reddit.com/comments/{id}.json` with a bot-style user
//! agent (`Pliny/0.1; +https://...`). Reddit now refuses that. Measured
//! 2026-10-07 against a real post:
//!
//! | request                        | result |
//! |--------------------------------|--------|
//! | `.json`, bot UA                | 403    |
//! | `.json`, browser UA            | 403    |
//! | `.json`, full browser headers  | 403    |
//! | HTML page, browser UA only     | 403    |
//! | HTML page, full browser headers| 200    |
//! | `.rss`, browser UA             | 200    |
//!
//! The header set matters as much as the agent string, and the structured
//! endpoint that still answers is the per-post RSS feed: it returns the post
//! text *and* the comments as Atom entries.
//!
//! ## Strategy
//!
//! 1. Resolve to the canonical post URL. `/s/` share links name no post, so the
//!    redirect is followed to find out which one they point at.
//! 2. Fetch `{canonical}.rss` with browser headers.
//! 3. Parse the Atom feed: first entry is the post, the rest are comments.
//!
//! Reddit throttles unauthenticated clients hard — a burst of six requests
//! produced a 429 that cleared after 75s — so batch callers must pace this
//! extractor. See the import pacing table.

use anyhow::Result;
use async_trait::async_trait;
use url::Url;

use crate::core::{Author, Entry, EntryId, Extractor, SourceType};

/// Reddit source: reads the post's Atom feed, which carries the post body and its comments.
pub struct RedditExtractor;

/// Comments kept per post. The feed carries every top-level comment; a handful
/// is enough context without tripling the stored text.
const MAX_COMMENTS: usize = 8;

/// Reddit serves content to this and refuses anything that looks like a bot.
const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

#[async_trait]
impl Extractor for RedditExtractor {
    fn can_handle(&self, url: &Url) -> bool {
        url.host_str().unwrap_or("").contains("reddit.com")
    }

    async fn extract(&self, client: &reqwest::Client, url: &Url) -> Result<Option<Entry>> {
        // A canonical URL already names the post. A /s/ share link does not, so
        // it has to be followed to find out where it goes.
        let mut canonical = if extract_post_id(url).is_some() {
            url.clone()
        } else {
            // A /s/ share link names no post, so it must be followed. The STATUS
            // matters: a throttled resolution leaves us on the share URL, whose
            // feed does not exist, and that then reads as "no content" — turning
            // a temporary rate limit into a permanent empty entry.
            let resp = browser_get(client, url.as_str()).send().await?;
            if !resp.status().is_success() {
                return super::failed_fetch(url.as_str(), resp.status());
            }
            resp.url().clone()
        };
        // The share redirect carries tracking parameters. Store the clean post
        // URL so the same post saved twice deduplicates.
        canonical.set_query(None);
        canonical.set_fragment(None);

        let resp = browser_get(client, &rss_url(&canonical)).send().await?;
        if !resp.status().is_success() {
            return super::failed_fetch(&rss_url(&canonical), resp.status());
        }
        let body = resp.bytes().await?;

        let feed = match feed_rs::parser::parse(&body[..]) {
            Ok(feed) => feed,
            Err(_) => return Ok(None),
        };

        let mut entries = feed.entries.iter();
        let post = match entries.next() {
            Some(post) => post,
            None => return Ok(None),
        };

        let title = post
            .title
            .as_ref()
            .map(|t| t.content.trim().to_string())
            .unwrap_or_default();
        if title.is_empty()
            || title.eq_ignore_ascii_case("[removed]")
            || title.eq_ignore_ascii_case("[deleted]")
        {
            return Ok(None);
        }

        let subreddit = subreddit_of(&canonical);
        let body_text = entry_text(post);

        let mut content = String::new();
        if !subreddit.is_empty() {
            content.push_str(&format!("r/{subreddit}\n\n"));
        }
        content.push_str(if body_text.is_empty() {
            "[link post — no body text]"
        } else {
            &body_text
        });

        let comments: Vec<String> = entries
            .filter_map(|e| {
                let text = entry_text(e);
                if text.is_empty() {
                    return None;
                }
                let raw_title = e.title.as_ref().map(|t| t.content.as_str()).unwrap_or("");
                Some(match comment_author(raw_title) {
                    Some(user) => format!("u/{user}:\n{text}"),
                    None => text,
                })
            })
            .take(MAX_COMMENTS)
            .collect();

        if !comments.is_empty() {
            content.push_str("\n\n---\n\nComments:\n\n");
            content.push_str(&comments.join("\n\n"));
        }

        Ok(Some(Entry {
            id: EntryId::from_url(canonical.as_str()),
            // The canonical URL, not the /s/ share link we were handed.
            source_url: canonical.to_string(),
            title,
            content: content.trim().to_string(),
            source_type: SourceType::Reddit,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
            author: Author::Human,
            derived_from: Vec::new(),
            confidence: 1.0,
        }))
    }

    fn name(&self) -> &'static str {
        "reddit"
    }
}

// ── HTTP ───────────────────────────────────────────────────────

/// Reddit checks the whole header set, not just the agent string.
fn browser_get(client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    client
        .get(url)
        .header("User-Agent", BROWSER_UA)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "en-US,en;q=0.9")
}

/// `{canonical}.rss`, with query and fragment removed.
fn rss_url(canonical: &Url) -> String {
    let mut s = canonical.to_string();
    if let Some(i) = s.find('?') {
        s.truncate(i);
    }
    if let Some(i) = s.find('#') {
        s.truncate(i);
    }
    while s.ends_with('/') {
        s.pop();
    }
    format!("{s}.rss")
}

// ── URL parsing ────────────────────────────────────────────────

/// The post ID a canonical URL names, if it names one.
///
/// A `/s/` share link returns `None`; the caller resolves it instead.
fn extract_post_id(url: &Url) -> Option<String> {
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();

    if let Some(pos) = segments.iter().position(|&s| s == "comments") {
        if pos + 1 < segments.len() {
            let id = segments[pos + 1];
            if id.chars().all(|c| c.is_alphanumeric()) && id.len() >= 4 {
                return Some(id.to_string());
            }
        }
    }
    None
}

/// The subreddit a canonical post URL belongs to, if present.
fn subreddit_of(url: &Url) -> String {
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    match segments.first() {
        Some(&"r") | Some(&"R") => segments.get(1).copied().unwrap_or("").to_string(),
        _ => String::new(),
    }
}

/// Reddit titles a comment entry `/u/author on <post title>`.
fn comment_author(title: &str) -> Option<String> {
    let rest = title.strip_prefix("/u/")?;
    let (user, _) = rest.split_once(" on ")?;
    let user = user.trim();
    if user.is_empty() {
        None
    } else {
        Some(user.to_string())
    }
}

// ── Content ────────────────────────────────────────────────────

/// Readable text of an Atom entry.
fn entry_text(entry: &feed_rs::model::Entry) -> String {
    let raw = entry
        .content
        .as_ref()
        .and_then(|c| c.body.clone())
        .or_else(|| entry.summary.as_ref().map(|s| s.content.clone()))
        .unwrap_or_default();
    html_to_text(&raw)
}

/// Strip markup to readable text.
///
/// The feed may escape its HTML once or twice, so entities are unescaped until
/// stable BEFORE tags are removed — stripping first would leave escaped markup
/// untouched, and unescaping only afterwards would leave the tags in.
fn html_to_text(raw: &str) -> String {
    let mut s = raw.to_string();
    for _ in 0..3 {
        let next = unescape(&s);
        if next == s {
            break;
        }
        s = next;
    }

    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    collapse(&unescape(&out))
}

/// Decode the HTML entities Reddit's Atom feed emits in entry text.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Collapse every run of whitespace to a single space and trim the ends.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_post_id_from_comments_url() {
        let url = Url::parse("https://www.reddit.com/r/rust/comments/abc123/some_post/").unwrap();
        assert_eq!(extract_post_id(&url).unwrap(), "abc123");
    }

    #[test]
    fn extract_post_id_short_comments_path() {
        let url = Url::parse("https://reddit.com/comments/xyz789/title").unwrap();
        assert_eq!(extract_post_id(&url).unwrap(), "xyz789");
    }

    /// A /s/ share link names no post, so it must be resolved by redirect.
    #[test]
    fn share_link_has_no_post_id() {
        let url = Url::parse("https://www.reddit.com/r/algotrading/s/LfNQTdTMsl").unwrap();
        assert!(extract_post_id(&url).is_none());
    }

    #[test]
    fn extract_post_id_no_comments() {
        let url = Url::parse("https://reddit.com/r/rust").unwrap();
        assert!(extract_post_id(&url).is_none());
    }

    #[test]
    fn rss_url_strips_query_and_trailing_slash() {
        let url =
            Url::parse("https://www.reddit.com/r/x/comments/abc/t/?share_id=1&utm=2").unwrap();
        assert_eq!(
            rss_url(&url),
            "https://www.reddit.com/r/x/comments/abc/t.rss"
        );
    }

    #[test]
    fn subreddit_is_read_from_the_path() {
        let url = Url::parse("https://www.reddit.com/r/algotrading/comments/16uzyat/w/").unwrap();
        assert_eq!(subreddit_of(&url), "algotrading");
    }

    #[test]
    fn comment_author_is_parsed_from_the_title() {
        assert_eq!(
            comment_author("/u/VagrantBytes on Websockets"),
            Some("VagrantBytes".to_string())
        );
        assert_eq!(comment_author("Websockets"), None);
    }

    /// The feed escapes its HTML, so tags can only be removed after unescaping.
    #[test]
    fn html_is_unescaped_then_stripped() {
        let raw = "&lt;div class=&quot;md&quot;&gt;&lt;p&gt;Would love your feedback&lt;/p&gt;&lt;/div&gt;";
        assert_eq!(html_to_text(raw), "Would love your feedback");
    }

    #[test]
    fn double_escaped_markup_is_handled() {
        assert_eq!(html_to_text("&amp;lt;p&amp;gt;hi&amp;lt;/p&amp;gt;"), "hi");
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(html_to_text("a &amp;amp; b"), "a & b");
    }
}
