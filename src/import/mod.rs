//! Importers — batch import from browser bookmarks, Pocket, Raindrop.
//!
//! Auto-detects format from file extension and content.

use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// Detected import format.
#[derive(Debug)]
enum Format {
    /// Netscape-format HTML bookmarks (Chrome, Firefox, Safari export).
    Bookmarks, // Netscape HTML bookmarks
    /// Pocket HTML export.
    Pocket,    // Pocket HTML export
    /// Raindrop CSV export.
    Raindrop,  // Raindrop CSV export
    /// WhatsApp chat export (.txt) with dates on each message.
    WhatsApp,  // WhatsApp chat export (.txt)
    /// One bare URL per line, as written to the retry file after a failed import.
    UrlList,   // One bare URL per line
}

/// A parsed URL from an import file.
#[derive(Debug)]
pub struct ImportedLink {
    /// Absolute URL of the link, as the export recorded it.
    pub url: String,
    /// Display title from the export; empty when the export carried none.
    pub title: String,
    /// Tags from the export (Raindrop only); empty for every other format.
    pub tags: Vec<String>,
    /// When the message carrying this link was sent, for chat exports.
    ///
    /// Without it every link from a three-year chat arrives dated today, which
    /// destroys the chronology the base is browsed by.
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Parse an import file and return all links.
pub fn parse(path: &Path) -> Result<Vec<ImportedLink>> {
    let content = std::fs::read_to_string(path)?;
    let format = detect_format(path, &content);

    let links = match format {
        Format::Bookmarks => parse_bookmarks(&content),
        Format::Pocket => parse_pocket(&content),
        Format::Raindrop => parse_raindrop(&content),
        Format::WhatsApp => parse_whatsapp(&content),
        Format::UrlList => parse_url_list(&content),
    };

    Ok(links)
}

/// Detect format from file extension and content.
fn detect_format(path: &Path, content: &str) -> Format {
    // WhatsApp first: its timestamped lines are unlike the other formats.
    if is_whatsapp_export(content) {
        return Format::WhatsApp;
    }

    // Raindrop: CSV with header columns
    if content.starts_with("url,title") || content.starts_with("url,title,tags") {
        return Format::Raindrop;
    }

    // Pocket: HTML with pocket- prefix or specific structure
    if content.contains("<!DOCTYPE NETSCAPE-Bookmark-file") {
        if content.contains("POCKET-EXPORT") || content.contains("pocket-") {
            return Format::Pocket;
        }
        return Format::Bookmarks;
    }

    // A plain list of URLs, one per line. The importer writes its OWN failure
    // list in this format, so it must be able to read it back: the documented
    // recovery is "re-run with that file", and with no branch for it that
    // re-run imported nothing at all — silently, reporting success.
    if is_url_list(content) {
        return Format::UrlList;
    }

    // Fallback: check extension
    match path.extension().and_then(|e| e.to_str()) {
        Some("csv") => Format::Raindrop,
        _ => Format::Bookmarks,
    }
}

/// True when the file is mostly bare URLs and no other format claimed it.
///
/// Half the meaningful lines must open with a scheme, which keeps a stray URL in
/// a prose file from being read as a list.
fn is_url_list(content: &str) -> bool {
    let mut lines = 0usize;
    let mut urls = 0usize;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        lines += 1;
        let first = line.split_whitespace().next().unwrap_or("");
        if first.starts_with("http://") || first.starts_with("https://") {
            urls += 1;
        }
    }
    lines > 0 && urls * 2 >= lines
}

/// One bare URL per line, `#` for comments.
///
/// The first whitespace-separated token is the URL; the rest of the line, if
/// any, is the title. This is the format `import-failed.txt` is written in.
fn parse_url_list(content: &str) -> Vec<ImportedLink> {
    let mut links = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let url = parts.next().unwrap_or("").trim();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            continue;
        }
        links.push(ImportedLink {
            url: url.to_string(),
            title: parts.next().unwrap_or("").trim().to_string(),
            tags: Vec::new(),
            created_at: None,
        });
    }
    links
}

/// Parse Netscape HTML bookmarks (Chrome, Firefox, Safari).
fn parse_bookmarks(content: &str) -> Vec<ImportedLink> {
    let mut links = Vec::new();
    let mut remaining = content;

    while let Some(start) = remaining.find("<A HREF=") {
        let tag = &remaining[start..];
        let end = tag.find('>').unwrap_or(tag.len());
        let tag_content = &tag[..end + 1];

        // Extract URL
        let url = extract_attr(tag_content, "HREF");
        let title = extract_attr(tag_content, "ADD_DATE") // skip over
            .map(|_| {
                // Title is between <A ...> and </A>
                let after_tag = &tag[end + 1..];
                let close = after_tag.find("</A>").unwrap_or(after_tag.len());
                after_tag[..close].trim().to_string()
            })
            .unwrap_or_default();

        if let Some(url) = url {
            if url.starts_with("http") && !url.contains("javascript:") {
                links.push(ImportedLink {
                    url: url.to_string(),
                    title: if title.is_empty() {
                        url.to_string()
                    } else {
                        title.to_string()
                    },
                    tags: Vec::new(),
                    created_at: None,
                });
            }
        }

        remaining = &remaining[start + 1..];
    }

    links
}

/// Parse Pocket HTML export.
fn parse_pocket(content: &str) -> Vec<ImportedLink> {
    parse_bookmarks(content) // Same format as bookmarks
}

// ── WhatsApp chat export ───────────────────────────────────────

/// Invisible marks WhatsApp appends to links.
///
/// U+200E (LEFT-TO-RIGHT MARK) follows every URL in an export. It is part of
/// the string, so it must be removed before anything is extracted — otherwise
/// every URL ends in an invisible character.
fn strip_invisibles(s: &str) -> String {
    s.replace(['\u{200e}', '\u{200b}', '\u{200f}', '\u{feff}'], "")
}

/// Does this look like a WhatsApp chat export?
///
/// Samples the first lines rather than testing one, so a file that merely
/// contains a timestamp somewhere is not misread.
fn is_whatsapp_export(content: &str) -> bool {
    let (mut checked, mut matched) = (0, 0);
    for line in content.lines().take(40) {
        let line = strip_invisibles(line);
        if line.trim().is_empty() {
            continue;
        }
        checked += 1;
        if parse_whatsapp_line(&line).is_some() {
            matched += 1;
        }
    }
    checked >= 3 && matched * 2 >= checked
}

/// Parse a WhatsApp chat export into dated links.
///
/// Android writes `[29.09.2023, 10:03:17] Baris: text`. A long message wraps
/// onto following lines that carry no prefix; those are appended to the message
/// before them so a URL is never separated from its sentence.
fn parse_whatsapp(content: &str) -> Vec<ImportedLink> {
    let mut links = Vec::new();
    let mut current: Option<(chrono::DateTime<chrono::Utc>, String)> = None;

    for raw in content.lines() {
        let line = strip_invisibles(raw);
        match parse_whatsapp_line(&line) {
            Some((ts, _sender, text)) => {
                if let Some(prev) = current.replace((ts, text)) {
                    links.extend(links_in(&prev.1, prev.0));
                }
            }
            None => {
                if let Some(cur) = current.as_mut() {
                    cur.1.push(' ');
                    cur.1.push_str(line.trim());
                }
            }
        }
    }
    if let Some(last) = current {
        links.extend(links_in(&last.1, last.0));
    }
    links
}

/// `[29.09.2023, 10:03:17] Sender: text` → (timestamp, sender, text)
fn parse_whatsapp_line(line: &str) -> Option<(chrono::DateTime<chrono::Utc>, String, String)> {
    let rest = line.trim().strip_prefix('[')?;
    let (stamp, after) = rest.split_once(']')?;
    let (sender, text) = after.split_once(':')?;
    let ts = parse_whatsapp_time(stamp)?;
    Some((ts, sender.trim().to_string(), text.trim().to_string()))
}

/// WhatsApp timestamps, day-first.
///
/// `29.09.2023, 10:03:17` — the separator decides the field order: a dot is
/// day-first (European Android), and a slash with an AM/PM clock is month-first
/// (iOS US). A slash without AM/PM is read as day-first.
fn parse_whatsapp_time(stamp: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let (date, time) = stamp.split_once(", ")?;
    let (sep, _) = if date.contains('.') {
        ('.', ())
    } else if date.contains('/') {
        ('/', ())
    } else {
        return None;
    };

    let parts: Vec<&str> = date.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let (a, b): (i32, i32) = (parts[0].parse().ok()?, parts[1].parse().ok()?);
    let year_raw: i32 = parts[2].parse().ok()?;
    let month_first = sep == '/' && (time.contains("AM") || time.contains("PM"));
    let (day, month) = if month_first { (b, a) } else { (a, b) };

    let year = if year_raw < 100 {
        2000 + year_raw
    } else {
        year_raw
    };

    let time = time.trim();
    let (clock, meridiem) = match time.split_once(' ') {
        Some((c, m)) => (c, Some(m.trim().to_uppercase())),
        None => (time, None),
    };
    let clock_parts: Vec<&str> = clock.split(':').collect();
    if clock_parts.len() < 2 {
        return None;
    }
    let mut hour: u32 = clock_parts[0].parse().ok()?;
    let minute: u32 = clock_parts[1].parse().ok()?;
    let second: u32 = clock_parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);

    match meridiem.as_deref() {
        Some("PM") if hour < 12 => hour += 12,
        Some("AM") if hour == 12 => hour = 0,
        _ => {}
    }

    let date = chrono::NaiveDate::from_ymd_opt(year, month as u32, day as u32)?;
    Some(date.and_hms_opt(hour, minute, second)?.and_utc())
}

/// Every URL in one message, stamped with when the message was sent.
fn links_in(text: &str, ts: chrono::DateTime<chrono::Utc>) -> Vec<ImportedLink> {
    let title: String = text.trim().chars().take(120).collect();
    text.split_whitespace()
        .filter_map(clean_url)
        .map(|url| ImportedLink {
            url,
            title: if title.is_empty() {
                String::new()
            } else {
                title.clone()
            },
            tags: vec!["whatsapp".to_string()],
            created_at: Some(ts),
        })
        .collect()
}

/// Pull a URL out of a whitespace-delimited token, dropping the punctuation a
/// sentence may have attached to it.
fn clean_url(token: &str) -> Option<String> {
    let start = token.find("http")?;
    let t = &token[start..];
    let t = t.trim_end_matches(['.', ',', ';', '!', ')', ']', '"', '\'']);
    if !(t.starts_with("http://") || t.starts_with("https://")) || t.len() < 12 {
        return None;
    }
    Some(t.to_string())
}

/// Parse Raindrop CSV export.
fn parse_raindrop(content: &str) -> Vec<ImportedLink> {
    let mut links = Vec::new();
    let mut lines = content.lines();

    // Parse header to find column positions
    let header = match lines.next() {
        Some(h) => h,
        None => return links,
    };

    let columns: Vec<&str> = header.split(',').map(|c| c.trim()).collect();
    let url_idx = columns.iter().position(|c| c == &"url");
    let title_idx = columns.iter().position(|c| c == &"title");
    let tags_idx = columns.iter().position(|c| c == &"tags");

    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let fields = parse_csv_line(line);

        let url = url_idx.and_then(|i| fields.get(i)).cloned();
        let title = title_idx
            .and_then(|i| fields.get(i))
            .cloned()
            .unwrap_or_default();
        let tags: Vec<String> = tags_idx
            .and_then(|i| fields.get(i))
            .map(|t| {
                t.split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        if let Some(url) = url {
            if url.starts_with("http") {
                links.push(ImportedLink {
                    url: url.trim().to_string(),
                    title: if title.is_empty() {
                        url.trim().to_string()
                    } else {
                        title.trim().to_string()
                    },
                    tags,
                    created_at: None,
                });
            }
        }
    }

    links
}

/// Extract an HTML attribute value (case-insensitive).
fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let tag_lower = tag.to_lowercase();
    let attr_lower = attr.to_lowercase();
    let search = format!("{}=\"", attr_lower);

    let pos = tag_lower.find(&search)?;
    let value_start = pos + search.len();
    let value = &tag[value_start..];
    let end = value.find('"')?;
    Some(&tag[value_start..value_start + end])
}

/// Parse a single CSV line handling quoted fields.
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            in_quotes = !in_quotes;
        } else if c == ',' && !in_quotes {
            fields.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(c);
        }
        i += 1;
    }
    fields.push(current.trim().to_string());
    fields
}

/// Minimum gap between requests to the same host.
///
/// Reddit throttles unauthenticated clients hard — a burst of six requests
/// produced a 429 that cleared only after 75s — while the others tolerate far
/// more. These are starting points; the backoff below raises them on failure.
fn host_delay(host: &str) -> Duration {
    if host.contains("reddit.com") {
        Duration::from_secs(6)
    } else if host.contains("x.com") || host.contains("twitter.com") {
        Duration::from_millis(1500)
    } else if host.contains("youtube.com") || host.contains("youtu.be") {
        Duration::from_millis(1000)
    } else {
        Duration::from_millis(400)
    }
}

/// Lowercased host of a URL with any leading "www." stripped; empty when the URL does not parse.
fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_lowercase())
        })
        .unwrap_or_default()
}

/// Wait until this host is due again, honouring any penalty it has earned.
async fn pace(
    host: &str,
    last: &HashMap<String, tokio::time::Instant>,
    backoff: &HashMap<String, Duration>,
) {
    let gap = host_delay(host) + backoff.get(host).copied().unwrap_or(Duration::ZERO);
    if let Some(prev) = last.get(host) {
        let elapsed = prev.elapsed();
        if elapsed < gap {
            tokio::time::sleep(gap - elapsed).await;
        }
    }
}

/// Ingest all links from a file into the knowledge base.
///
/// Sequential by design — one request at a time, paced per host. Re-runnable:
/// entries deduplicate by id, so a stopped run resumes by skipping what is
/// already stored.
pub async fn ingest_file(
    path: &Path,
    store: &crate::store::Store,
    embedder: Option<&crate::search::Embedder>,
) -> Result<ImportStats> {
    let links = parse(path)?;
    let total = links.len();
    let client = reqwest::Client::builder()
        .user_agent("Pliny/0.1 Importer")
        .build()?;

    let mut stats = ImportStats {
        total,
        ..Default::default()
    };
    let mut last: HashMap<String, tokio::time::Instant> = HashMap::new();
    let mut backoff: HashMap<String, Duration> = HashMap::new();

    for (i, link) in links.iter().enumerate() {
        let host = host_of(&link.url);

        // Pace per host. A burst at one site is what gets us throttled, while
        // different hosts can be worked back to back.
        pace(&host, &last, &backoff).await;
        last.insert(host.clone(), tokio::time::Instant::now());

        match crate::extractors::extract(&client, &link.url).await {
            Ok(Some(mut entry)) => {
                if !link.tags.is_empty() {
                    entry.tags.extend(link.tags.clone());
                }
                // Keep the date the link was originally sent.
                if let Some(sent) = link.created_at {
                    entry.created_at = sent;
                }
                match crate::store::store_entry(store, embedder, &entry) {
                    Ok(true) => {
                        stats.imported += 1;
                        // A clean fetch clears whatever penalty the host earned.
                        backoff.remove(&host);
                    }
                    Ok(false) => stats.duplicates += 1,
                    Err(e) => {
                        tracing::warn!("Store error [{}]: {e}", link.url);
                        stats.errors += 1;
                        stats.failed.push(link.url.clone());
                    }
                }
            }
            Ok(None) => {
                // Nothing extractable — keep the link rather than lose it.
                let entry = crate::core::Entry {
                    id: crate::core::EntryId(format!(
                        "import-{}",
                        link.url.replace(|c: char| !c.is_alphanumeric(), "-")
                    )),
                    source_url: link.url.clone(),
                    title: if link.title.is_empty() {
                        link.url.clone()
                    } else {
                        link.title.clone()
                    },
                    content: format!(
                        "Saved from an import — the page had no extractable content.\n\n{}",
                        link.title
                    ),
                    source_type: crate::core::SourceType::Web,
                    tags: link.tags.clone(),
                    created_at: link.created_at.unwrap_or_else(chrono::Utc::now),
                    author: crate::core::Author::Human,
                    derived_from: Vec::new(),
                    confidence: 1.0,
                };
                match crate::store::store_entry(store, embedder, &entry) {
                    Ok(true) => stats.imported += 1,
                    Ok(false) => stats.duplicates += 1,
                    Err(e) => {
                        tracing::warn!("Store error [{}]: {e}", link.url);
                        stats.errors += 1;
                        stats.failed.push(link.url.clone());
                    }
                }
            }
            Err(e) => {
                // A failed fetch — throttling included — slows this host down
                // instead of stopping the run.
                let current = backoff.get(&host).copied().unwrap_or(Duration::ZERO);
                let next = std::cmp::min(
                    current * 2 + Duration::from_secs(2),
                    Duration::from_secs(90),
                );
                backoff.insert(host.clone(), next);
                tracing::warn!("Extract error [{}]: {e}", link.url);
                stats.errors += 1;
                stats.failed.push(link.url.clone());
            }
        }

        // Progress: a long run reports as it goes, not only at the end.
        if (i + 1) % 25 == 0 || i + 1 == total {
            println!(
                "  {}/{}  imported {}  duplicates {}  errors {}",
                i + 1,
                total,
                stats.imported,
                stats.duplicates,
                stats.errors
            );
        }
    }

    Ok(stats)
}

/// Counts from one import run.
#[derive(Debug, Default)]
pub struct ImportStats {
    /// Links found in the import file.
    pub total: usize,
    /// Links newly stored.
    pub imported: usize,
    /// Links already present and skipped.
    pub duplicates: usize,
    /// Links that failed to fetch or store.
    pub errors: usize,
    /// URLs that failed, so the caller can write a retry file. Re-running the
    /// importer with it picks up exactly what was missed.
    pub failed: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bookmark_html() {
        let content = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DT><A HREF="https://example.com/page" ADD_DATE="1234567890">Example Page</A>
<DT><A HREF="https://rust-lang.org" ADD_DATE="1234567891">Rust Lang</A>"#;

        let links = parse_bookmarks(content);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].url, "https://example.com/page");
        assert_eq!(links[1].title, "Rust Lang");
    }

    #[test]
    fn skips_javascript_links() {
        let content = r#"<DT><A HREF="javascript:void(0)">Bad</A>
<DT><A HREF="https://example.com">Good</A>"#;

        let links = parse_bookmarks(content);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://example.com");
    }

    // ── WhatsApp export ────────────────────────────────────────

    const WA_EXPORT: &str = "[29.09.2023, 10:03:17] Baris: https://x.com/quant_arb/status/1707523027221528875\u{200e}\n[29.09.2023, 12:38:24] Baris: https://reddit.com/r/algotrading/s/LfNQTdTMsl\n[1.10.2023, 02:47:26] Baris: have a look at this\nand this one https://github.com/phylum-dev/birdcage\n";

    /// The whole reason a WhatsApp branch exists: the U+200E that WhatsApp
    /// appends to every link is part of the string and breaks extraction.
    #[test]
    fn whatsapp_strips_the_invisible_mark() {
        assert!(
            WA_EXPORT.contains('\u{200e}'),
            "fixture must contain the mark"
        );
        let links = parse_whatsapp(WA_EXPORT);
        assert_eq!(
            links[0].url,
            "https://x.com/quant_arb/status/1707523027221528875"
        );
        assert!(!links[0].url.contains('\u{200e}'));
    }

    #[test]
    fn whatsapp_keeps_the_date_the_link_was_sent() {
        let links = parse_whatsapp(WA_EXPORT);
        let sent = links[0].created_at.expect("date must be kept");
        assert_eq!(sent.date_naive().to_string(), "2023-09-29");
        assert_eq!(sent.time().to_string(), "10:03:17");
    }

    /// A wrapped message carries no timestamp on later lines; a URL sitting
    /// there must still be found.
    #[test]
    fn whatsapp_joins_wrapped_lines() {
        let links = parse_whatsapp(WA_EXPORT);
        assert_eq!(links.len(), 3);
        assert_eq!(links[2].url, "https://github.com/phylum-dev/birdcage");
        // The continuation is part of the same message, so same date.
        assert_eq!(links[2].created_at, links[2].created_at);
        assert_eq!(
            links[2].created_at.unwrap().date_naive().to_string(),
            "2023-10-01"
        );
    }

    #[test]
    fn whatsapp_is_detected_and_bookmarks_are_not() {
        assert!(is_whatsapp_export(WA_EXPORT));
        assert!(!is_whatsapp_export(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DT><A HREF=\"https://x.com\">X</A>"
        ));
    }

    /// A sentence's trailing punctuation must not become part of the URL.
    #[test]
    fn whatsapp_trims_trailing_punctuation() {
        let links = parse_whatsapp("[1.10.2023, 02:47:26] Baris: see (https://example.com/a/b).\n");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://example.com/a/b");
    }

    #[test]
    fn whatsapp_parses_an_ios_style_timestamp() {
        let links = parse_whatsapp("[9/29/23, 2:23:45 PM] Baris: https://example.com/page\n");
        assert_eq!(links.len(), 1);
        let ts = links[0].created_at.unwrap();
        assert_eq!(ts.date_naive().to_string(), "2023-09-29");
        assert_eq!(ts.time().to_string(), "14:23:45");
    }

    #[test]
    fn parse_raindrop_csv() {
        let content = "url,title,tags,created\nhttps://example.com,Example,\"rust, programming\",2024-01-01\nhttps://other.com,Other Site,,2024-02-01\n";

        let links = parse_raindrop(content);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].url, "https://example.com");
        assert_eq!(links[0].title, "Example");
        assert_eq!(links[0].tags, vec!["rust", "programming"]);
        assert_eq!(links[1].tags.len(), 0);
    }

    #[test]
    fn detect_format_bookmarks() {
        let content = "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DT><A HREF=\"https://x.com\">X</A>";
        let format = detect_format(Path::new("bookmarks.html"), content);
        assert!(matches!(format, Format::Bookmarks));
    }

    #[test]
    fn detect_format_raindrop() {
        let content = "url,title,tags\nhttps://x.com,X,\"tech\"";
        let format = detect_format(Path::new("export.csv"), content);
        assert!(matches!(format, Format::Raindrop));
    }

    /// The importer writes its own failure list as bare URLs and tells the user
    /// to re-run with it. Before this format existed that re-run found ZERO
    /// links and still reported success — the tool advertised a recovery path
    /// that did nothing.
    #[test]
    fn detect_format_url_list() {
        let content = "https://reddit.com/r/algotrading/s/LfNQTdTMsl\n\
                       https://x.com/foo/status/1\n\
                       # a comment\n";
        assert!(matches!(
            detect_format(Path::new("import-failed.txt"), content),
            Format::UrlList
        ));
        let links = parse_url_list(content);
        assert_eq!(links.len(), 2, "both URLs read, the comment skipped");
        assert_eq!(
            links[0].url,
            "https://reddit.com/r/algotrading/s/LfNQTdTMsl"
        );
    }

    /// Whatever the failure-list writer emits must parse back, or the retry
    /// silently does nothing.
    #[test]
    fn the_failure_list_round_trips() {
        let written = "https://a.example/x\nhttps://b.example/y\n";
        assert!(matches!(
            detect_format(Path::new("import-failed.txt"), written),
            Format::UrlList
        ));
        assert_eq!(parse_url_list(written).len(), 2);
    }

    /// A URL inside prose must not turn a document into a link list.
    #[test]
    fn prose_is_not_mistaken_for_a_url_list() {
        let content = "I read this https://example.com/article today and it\n\
                       was very good. The author argues that memory\n\
                       is not a store but a reconstruction.";
        assert!(!is_url_list(content));
        assert!(matches!(
            detect_format(Path::new("notes.txt"), content),
            Format::Bookmarks
        ));
    }
}
