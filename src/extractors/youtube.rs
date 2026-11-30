//! YouTube extractor — oembed metadata + a real transcript.
//!
//! ## Strategy (no external dependencies)
//!
//! 1. **Metadata**: the oembed API for title, author, description.
//! 2. **Transcript**: a player request from a caption-capable client
//!    (`PLAYER_CLIENT`), then the caption track's `json3` body.
//!
//! The obvious paths do not work from a server and this file exists because of
//! that. Measured 2026-11-30: the caption URLs inside the watch page's own player
//! response answer **200 with zero bytes**, and `youtubei/v1/get_transcript`
//! answers **400 FAILED_PRECONDITION** even with the page's API key, client
//! version, visitor id and transcript params. A player request from the
//! `PLAYER_CLIENT` client — which carries the visitor id — returns caption URLs
//! that answer with real cues. No proof-of-origin token and no JavaScript
//! runtime are involved.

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

// ── The caption-capable player client ───────────────────────────
//
// These are wire facts about one client of YouTube's player API: the name, the
// version and the device it claims to be. They are data, not logic — when the
// client is retired the constants change and nothing else does.

/// Client name sent in the player context.
const PLAYER_CLIENT: &str = "VISIONOS";
/// Client version that client currently reports.
const PLAYER_CLIENT_VERSION: &str = "1.02";
/// Numeric id of that client, sent as `X-YouTube-Client-Name`.
const PLAYER_CLIENT_ID: &str = "101";
/// User agent that client reports; the player request must match it.
const PLAYER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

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

    // The caption-capable client first: the page's own caption URLs are served
    // empty to this host (measured 2026-11-30, six URL variants).
    if let Some(text) = innertube_transcript(client, video_id, &html).await {
        return Some(text);
    }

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

/// The page's innertube credentials: the API key it publishes and the visitor id
/// it mints. `None` when the page carries no key.
///
/// The visitor id is the field a bare player request lacks: without it the same
/// POST answers `LOGIN_REQUIRED` for every video (measured 2026-11-30).
///
/// Whitespace around the colon is optional: the page writes
/// `"INNERTUBE_API_KEY":"…"` with no space, while the pretty-printed variants
/// carry one. A pattern that assumes either shape silently finds nothing, which
/// reads downstream as "this video has no captions".
fn innertube_context(html: &str) -> Option<(String, Option<String>)> {
    let key = first_capture(html, r#""INNERTUBE_API_KEY"\s*:\s*"([^"]+)""#)?;
    let visitor = first_capture(html, r#""VISITOR_DATA"\s*:\s*"([^"]+)""#);
    Some((key, visitor))
}

/// The first capture group of `pattern` in `text`, or `None`.
fn first_capture(text: &str, pattern: &str) -> Option<String> {
    let re = regex::Regex::new(pattern).ok()?;
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Ask the caption-capable client for the player response, then fetch the
/// selected caption track as `json3` and flatten it.
///
/// `None` on any failure, so the caller can fall back to whatever the page
/// offered and then to "no transcript".
async fn innertube_transcript(
    client: &reqwest::Client,
    video_id: &str,
    html: &str,
) -> Option<String> {
    let Some((key, visitor)) = innertube_context(html) else {
        tracing::debug!(video_id, "innertube: the page carries no API key");
        return None;
    };
    let Some(visitor) = visitor else {
        tracing::debug!(video_id, "innertube: the page carries no visitor id");
        return None;
    };
    let body = serde_json::json!({
        "context": { "client": {
            "clientName": PLAYER_CLIENT,
            "clientVersion": PLAYER_CLIENT_VERSION,
            "deviceMake": "Apple",
            "deviceModel": "RealityDevice17,1",
            "userAgent": PLAYER_UA,
            "osName": "visionOS",
            "osVersion": "26.5.23O471",
            "hl": "en",
            "gl": "US",
            "visitorData": visitor,
        }},
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let response = client
        .post(format!(
            "https://www.youtube.com/youtubei/v1/player?key={key}&prettyPrint=false"
        ))
        .header("User-Agent", PLAYER_UA)
        .header("Content-Type", "application/json")
        .header("X-YouTube-Client-Name", PLAYER_CLIENT_ID)
        .header("X-YouTube-Client-Version", PLAYER_CLIENT_VERSION)
        .header("X-Goog-Visitor-Id", &visitor)
        .header("Origin", "https://www.youtube.com")
        .json(&body)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        tracing::debug!(video_id, status = %response.status(), "innertube: player request refused");
        return None;
    }
    let player: serde_json::Value = response.json().await.ok()?;
    let Some(tracks) = player
        .get("captions")
        .and_then(|c| c.get("playerCaptionsTracklistRenderer"))
        .and_then(|r| r.get("captionTracks"))
        .and_then(|t| t.as_array())
    else {
        tracing::debug!(
            video_id,
            playability = player
                .get("playabilityStatus")
                .and_then(|p| p.get("status"))
                .and_then(|s| s.as_str())
                .unwrap_or("?"),
            "innertube: the player response carries no caption tracks"
        );
        return None;
    };
    let Some(track_url) = select_caption_track(tracks) else {
        tracing::debug!(
            video_id,
            tracks = tracks.len(),
            "innertube: no English track"
        );
        return None;
    };

    let captions = client
        .get(format!("{track_url}&fmt=json3"))
        .header("User-Agent", PLAYER_UA)
        .header(
            "Referer",
            format!("https://www.youtube.com/watch?v={video_id}"),
        )
        .send()
        .await
        .ok()?;
    if !captions.status().is_success() {
        tracing::debug!(video_id, status = %captions.status(), "innertube: caption fetch refused");
        return None;
    }
    let body = captions.text().await.ok()?;
    let text = parse_json3(&body);
    if text.is_none() {
        tracing::debug!(
            video_id,
            bytes = body.len(),
            "innertube: the caption body had no cues"
        );
    }
    text
}

/// Pick the track to store: English only, hand-written before auto-generated.
///
/// A foreign track is not a substitute. Measured 2026-11-30 on a Short with 20
/// auto-generated tracks: the first was Bengali, and storing it would put a
/// Bengali transcript under an English video's entry — a false record, which is
/// worse than none.
fn select_caption_track(tracks: &[serde_json::Value]) -> Option<String> {
    let english = |t: &serde_json::Value| {
        t.get("languageCode")
            .and_then(|v| v.as_str())
            .is_some_and(|l| l.starts_with("en"))
    };
    let auto_generated =
        |t: &serde_json::Value| t.get("kind").and_then(|v| v.as_str()) == Some("asr");
    let url = |t: &serde_json::Value| {
        t.get("baseUrl")
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    tracks
        .iter()
        .find(|t| english(t) && !auto_generated(t))
        .and_then(url)
        .or_else(|| tracks.iter().find(|t| english(t)).and_then(url))
}

/// The `json3` caption body as one line of text. `None` when it carries no cues.
fn parse_json3(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let events = value.get("events")?.as_array()?;
    let mut out = String::new();
    for event in events {
        let Some(segs) = event.get("segs").and_then(|s| s.as_array()) else {
            continue;
        };
        for seg in segs {
            if let Some(text) = seg.get("utf8").and_then(|u| u.as_str()) {
                out.push_str(text);
            }
        }
        out.push(' ');
    }
    let text = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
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

    // ── The caption-capable client ──────────────────────────────

    #[test]
    fn the_page_yields_the_innertube_key_and_visitor() {
        // The live page writes the pair with NO space after the colon; the first
        // version of this pattern required one and found nothing on every real
        // page, which the unit fixture had been written to match.
        let compact =
            r#"<script>{"INNERTUBE_API_KEY":"KEY123","VISITOR_DATA":"VISITOR456","x":1}</script>"#;
        let (key, visitor) = innertube_context(compact).expect("context");
        assert_eq!(key, "KEY123");
        assert_eq!(visitor.as_deref(), Some("VISITOR456"));
        // A spaced variant must also parse.
        let spaced = r#"{"INNERTUBE_API_KEY": "KEY789", "VISITOR_DATA": "V2"}"#;
        let (key, visitor) = innertube_context(spaced).expect("spaced context");
        assert_eq!(key, "KEY789");
        assert_eq!(visitor.as_deref(), Some("V2"));
        // A page without the key is not a page we can ask.
        assert!(innertube_context("<html>no player here</html>").is_none());
    }

    #[test]
    fn a_hand_written_english_track_wins_over_an_auto_generated_one() {
        let tracks = serde_json::json!([
            {"languageCode": "en", "kind": "asr", "baseUrl": "https://example.com/asr"},
            {"languageCode": "en", "baseUrl": "https://example.com/manual"},
        ]);
        assert_eq!(
            select_caption_track(tracks.as_array().unwrap()).as_deref(),
            Some("https://example.com/manual")
        );
        // With only an auto-generated track, that one is used.
        let asr_only = serde_json::json!([
            {"languageCode": "en", "kind": "asr", "baseUrl": "https://example.com/asr"},
        ]);
        assert_eq!(
            select_caption_track(asr_only.as_array().unwrap()).as_deref(),
            Some("https://example.com/asr")
        );
    }

    #[test]
    fn a_foreign_track_is_not_stored_as_english() {
        // Measured 2026-11-30: a Short listed 20 auto-generated tracks and the
        // first was Bengali; storing it would file a Bengali transcript under an
        // English video.
        let tracks = serde_json::json!([
            {"languageCode": "bn", "kind": "asr", "baseUrl": "https://example.com/bn"},
            {"languageCode": "de-DE", "kind": "asr", "baseUrl": "https://example.com/de"},
        ]);
        assert_eq!(select_caption_track(tracks.as_array().unwrap()), None);
    }

    #[test]
    fn json3_cues_become_one_line_and_an_empty_body_is_none() {
        let body = r#"{"events":[{"segs":[{"utf8":"And perhaps"}]},{"segs":[{"utf8":"the ultimate\ngoal "}]}]}"#;
        assert_eq!(
            parse_json3(body).as_deref(),
            Some("And perhaps the ultimate goal")
        );
        assert_eq!(parse_json3(r#"{"events":[]}"#), None);
        assert_eq!(parse_json3("not json"), None);
    }
}
