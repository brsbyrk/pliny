//! YouTube extractor — oembed metadata + timedtext captions.
//!
//! ## Strategy (no external dependencies)
//!
//! 1. **Primary (`extract`)**: YouTube oembed API for title, author, description.
//!    Also tries to fetch auto-generated captions via timedtext API.
//! 2. **Enrichment (`enrich`)**: No-op — primary already does everything.

use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use url::Url;

use crate::core::{Author, Entry, EntryId, Extractor, SourceType};

/// YouTube source: reads the oembed metadata and, when available, the auto-generated transcript.
pub struct YouTubeExtractor;

#[async_trait]
impl Extractor for YouTubeExtractor {
    fn can_handle(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or("");
        host.contains("youtube.com") || host.contains("youtu.be")
    }

    async fn extract(&self, client: &reqwest::Client, url: &Url) -> Result<Option<Entry>> {
        let video_id = match extract_video_id(url) {
            Some(id) => id,
            None => return Ok(None),
        };

        // 1. Fetch oembed metadata
        let oembed_url = format!(
            "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={video_id}&format=json"
        );
        let oembed: OEmbed = client.get(&oembed_url).send().await?.json().await?;

        let title = oembed.title.clone();
        let author = oembed.author_name.clone();

        // 2. Try to fetch auto-generated captions (best-effort)
        let transcript = fetch_transcript(client, &video_id).await;

        // Build content
        let author_line = format!("{author} (@YouTube)");
        let mut content = format!(
            "{author_line}\n\n{oembed_desc}",
            oembed_desc = if transcript.is_some() {
                String::new()
            } else {
                format!(
                    "Description: {}\n\n[No transcript available]",
                    oembed.description.as_deref().unwrap_or("(no description)")
                )
            }
        );

        if let Some(transcript) = transcript {
            content = format!(
                "{author} (@YouTube)\n\n{desc}\n\n---\n\nTranscript:\n\n{transcript}",
                author = author,
                desc = oembed.description.as_deref().unwrap_or("(no description)"),
                transcript = transcript
            );
        }

        let id = EntryId::from_url(url.as_str());

        Ok(Some(Entry {
            id,
            source_url: url.to_string(),
            title,
            content,
            source_type: SourceType::YouTube,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
            author: Author::Human,
        }))
    }

    fn name(&self) -> &'static str {
        "youtube"
    }
}

/// Browser-like `User-Agent`; the watch page and caption tracks are served to this.
const USER_AGENT: &str = "Mozilla/5.0 (compatible; Pliny/0.1; +https://github.com/brsbyrk/pliny)";

// ── Video ID extraction ────────────────────────────────────────

/// Pull the 11-character video id out of a watch, `youtu.be` or `/shorts/` URL. `None` when the URL names no video.
fn extract_video_id(url: &Url) -> Option<String> {
    let host = url.host_str()?;

    // youtu.be/{id}
    if host.contains("youtu.be") {
        return url
            .path()
            .trim_start_matches('/')
            .split('?')
            .next()
            .filter(|s| !s.is_empty() && s.len() >= 11)
            .map(|s| s.to_string());
    }

    // youtube.com/watch?v={id}
    // youtube.com/shorts/{id}
    if host.contains("youtube.com") {
        let path = url.path();

        // /shorts/{id}
        if path.starts_with("/shorts/") {
            return path
                .trim_start_matches("/shorts/")
                .split('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
        }

        // /watch?v={id}
        for (key, value) in url.query_pairs() {
            if key == "v" {
                return Some(value.to_string());
            }
        }
    }

    None
}

// ── Transcript fetching (timedtext API) ─────────────────────────

/// Fetch the auto-generated English captions and flatten them to plain text. `None` when the video has no caption track or any step fails.
async fn fetch_transcript(client: &reqwest::Client, video_id: &str) -> Option<String> {
    // YouTube's timedtext API for auto-generated English captions
    let url = format!("https://www.youtube.com/watch?v={video_id}");

    // Fetch the watch page to find the caption track URL. Check the status:
    // a missing video answers 404 with an error page, not a player response.
    let page = client
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .ok()?;
    if !page.status().is_success() {
        return None;
    }
    let html = page.text().await.ok()?;

    // Extract the caption track URL from player_response JSON
    // YouTube embeds this in ytInitialPlayerResponse
    let caption_url = extract_caption_url(&html)?;

    // Fetch and parse the caption XML. Caption URLs expire, and an expired one
    // returns an error page that must not be parsed as a transcript.
    let captions = client
        .get(&caption_url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .ok()?;
    if !captions.status().is_success() {
        return None;
    }
    let xml = captions.text().await.ok()?;

    transcript_from_xml(&xml)
}

/// Extract the first English caption track URL from ytInitialPlayerResponse.
///
/// This is the same approach yt-dlp uses: parse the player response JSON
/// embedded in the watch page, navigate to caption tracks, pick English.
fn extract_caption_url(html: &str) -> Option<String> {
    // Find the ytInitialPlayerResponse JSON blob
    let marker = "var ytInitialPlayerResponse = ";
    let start = html.find(marker)? + marker.len();
    let slice = &html[start..];

    // The blob is followed by more JavaScript inside the same <script>. Cutting
    // at ";</script>" swallowed that JS and cutting at "};var " dropped the
    // closing brace, so both markers failed on some page variants. Parse the
    // FIRST JSON value and ignore whatever trails it.
    let mut values = serde_json::Deserializer::from_str(slice).into_iter::<serde_json::Value>();
    let player_response = values.next()?.ok()?;

    // Navigate: captions → playerCaptionsTracklistRenderer → captionTracks
    let tracks = player_response
        .get("captions")?
        .get("playerCaptionsTracklistRenderer")?
        .get("captionTracks")?
        .as_array()?;

    // Find first English track (languageCode "en" or "en-US", etc.)
    for track in tracks {
        let lang = track.get("languageCode")?.as_str()?;
        if lang.starts_with("en") {
            return track.get("baseUrl")?.as_str().map(|s| s.to_string());
        }
    }

    None
}

/// Parse YouTube timedtext XML into plain text.
fn parse_timedtext(xml: &str) -> Result<String> {
    // Simple regex-based parsing — faster than full XML parser for this format
    let re = regex::Regex::new(r#"<text[^>]*>(.*?)</text>"#)
        .map_err(|e| anyhow::anyhow!("timedtext regex: {e}"))?;
    let mut lines: Vec<String> = Vec::new();

    for cap in re.captures_iter(xml) {
        if let Some(text) = cap.get(1) {
            let decoded = decode_xml_entities(text.as_str());
            let trimmed = decoded.trim().to_string();
            if !trimmed.is_empty() {
                lines.push(trimmed);
            }
        }
    }

    Ok(lines.join(" "))
}

/// Caption XML to transcript text, or `None` when the body carries no cues.
///
/// An empty body is NOT a transcript. YouTube answers 200 with zero bytes when
/// it withholds captions, and storing that produced an entry whose text read
/// `Transcript:` followed by nothing — the record claimed a transcript section
/// for a video whose transcript Pliny never had.
fn transcript_from_xml(xml: &str) -> Option<String> {
    parse_timedtext(xml)
        .ok()
        .filter(|text| !text.trim().is_empty())
}

/// Replace the XML entities YouTube emits inside caption text with the characters they stand for.
fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

// ── Slug ───────────────────────────────────────────────────────

// ── API types ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
/// The oembed JSON YouTube returns for a video.
struct OEmbed {
    /// Video title.
    title: String,
    #[serde(rename = "author_name")]
    /// Channel name that published the video.
    author_name: String,
    #[serde(default)]
    /// Video description; `None` when the video has none.
    description: Option<String>,
}

// ── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_video_id_from_watch_url() {
        let url = Url::parse("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(extract_video_id(&url).unwrap(), "dQw4w9WgXcQ");
    }

    #[test]
    fn extract_video_id_from_short_url() {
        let url = Url::parse("https://youtu.be/dQw4w9WgXcQ").unwrap();
        assert_eq!(extract_video_id(&url).unwrap(), "dQw4w9WgXcQ");
    }

    #[test]
    fn extract_video_id_from_shorts() {
        let url = Url::parse("https://www.youtube.com/shorts/abc123def45").unwrap();
        assert_eq!(extract_video_id(&url).unwrap(), "abc123def45");
    }

    #[test]
    fn extract_video_id_with_extra_params() {
        let url = Url::parse("https://www.youtube.com/watch?v=video123&t=30&list=PLxyz").unwrap();
        assert_eq!(extract_video_id(&url).unwrap(), "video123");
    }

    #[test]
    fn extract_video_id_no_v_param() {
        let url = Url::parse("https://www.youtube.com/feed/trending").unwrap();
        assert!(extract_video_id(&url).is_none());
    }

    #[test]
    fn parse_timedtext_simple() {
        let xml = r#"<?xml version="1.0"?><transcript><text start="0.0" dur="1.5">Hello world</text><text start="1.5" dur="2.0">This is a test</text></transcript>"#;
        let text = parse_timedtext(xml).unwrap();
        assert!(text.contains("Hello world"));
        assert!(text.contains("This is a test"));
    }

    #[test]
    fn parse_timedtext_with_xml_entities() {
        let xml = r#"<text start="0">Hello &amp; welcome to &lt;Rust&gt;</text>"#;
        let text = parse_timedtext(xml).unwrap();
        assert!(text.contains("Hello & welcome to <Rust>"));
    }

    #[test]
    fn parse_timedtext_empty() {
        assert_eq!(parse_timedtext("").unwrap(), "");
    }

    #[test]
    fn an_empty_caption_body_is_not_a_transcript() {
        // Measured 2026-11-29: timedtext answered 200 with zero bytes for every
        // URL variant tried, and the entry still showed a "Transcript:" heading.
        assert_eq!(transcript_from_xml(""), None);
        assert_eq!(transcript_from_xml("  \n\t"), None);
        assert_eq!(
            transcript_from_xml(r#"<text start="0">a cue</text>"#).as_deref(),
            Some("a cue")
        );
    }

    #[test]
    fn a_player_response_with_trailing_script_still_parses() {
        // The real page carries JavaScript after the blob inside the same
        // <script>; cutting at ";</script>" swallowed it and the parse failed.
        let html = r#"<script>var ytInitialPlayerResponse = {"captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[{"languageCode":"en","baseUrl":"https://example.com/c"}]}}};var other = 1;</script>"#;
        assert_eq!(
            extract_caption_url(html).as_deref(),
            Some("https://example.com/c")
        );
    }

    #[test]
    fn a_marker_like_string_inside_the_json_does_not_cut_it() {
        let html = r#"var ytInitialPlayerResponse = {"a":"};var ","captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[{"languageCode":"en-US","baseUrl":"https://example.com/d"}]}}};</script>"#;
        assert_eq!(
            extract_caption_url(html).as_deref(),
            Some("https://example.com/d")
        );
    }
}
