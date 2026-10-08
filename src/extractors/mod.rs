//! Content extractors — each source type has its own module.
//!
//! Extractors are registered in order. The first extractor that
//! `can_handle` a URL wins. Web is always last (catch-all).
//!
//! ## Extraction pipeline (per URL)
//!
//! 1. Find matching extractor via `can_handle()`
//! 2. Run `extract()` → primary content (always works)
//! 3. Run `enrich()` → best-effort enhancement (may fail silently)

mod github;
mod reddit;
mod twitter;
mod web;
mod youtube;

pub use github::GitHubExtractor;
pub use reddit::RedditExtractor;
pub use twitter::XExtractor;
pub use web::WebExtractor;
pub use youtube::YouTubeExtractor;

use anyhow::Result;
use url::Url;

use crate::core::{Entry, Extractor};

/// A status a later attempt can plausibly fix.
///
/// A throttle or a transient server error must surface as an ERROR, never as
/// "no content". Reported as no content it becomes an empty entry and the link
/// is lost for good — which is how 341 of 412 Reddit links in a real
/// 2812-link import turned into placeholders reading "the page had no
/// extractable content".
pub fn is_retryable(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// Classify a failed fetch.
///
/// `Err` when a retry can fix it, so the caller records a retryable failure and
/// keeps the link. `Ok(None)` only for a response that genuinely holds nothing
/// — a 404, or a 403 the site will send every time.
pub fn failed_fetch(url: &str, status: reqwest::StatusCode) -> Result<Option<Entry>> {
    if is_retryable(status) {
        anyhow::bail!("GET {url} -> HTTP {status}; retryable, not stored as empty content");
    }
    Ok(None)
}

/// All registered extractors in priority order.
pub fn registry() -> Vec<Box<dyn Extractor>> {
    vec![
        Box::new(XExtractor),
        Box::new(YouTubeExtractor),
        Box::new(GitHubExtractor),
        Box::new(RedditExtractor),
        Box::new(WebExtractor),
    ]
}

/// Run the full extraction pipeline for a URL.
///
/// 1. Find matching extractor
/// 2. Primary extraction (must succeed)
/// 3. Best-effort enrichment (silent on failure)
pub async fn extract(client: &reqwest::Client, url_str: &str) -> Result<Option<Entry>> {
    let url = Url::parse(url_str)?;

    for ext in registry() {
        if ext.can_handle(&url) {
            let mut entry = match ext.extract(client, &url).await? {
                Some(e) => e,
                None => return Ok(None),
            };

            // Best-effort enrichment — never fails the whole pipeline.
            if let Err(e) = ext.enrich(client, &mut entry).await {
                tracing::warn!(
                    "[{}] enrichment failed (non-fatal): {e}",
                    ext.name()
                );
            }

            return Ok(Some(entry));
        }
    }

    // Fallback: web extractor as catch-all
    WebExtractor.extract(client, &url).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    /// A throttle must be retryable. Reported as "no content" it was stored as an
    /// empty entry — which is how 341 Reddit links in a real import became
    /// placeholders.
    #[test]
    fn throttles_and_server_errors_are_retryable() {
        assert!(is_retryable(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(is_retryable(StatusCode::BAD_GATEWAY));
        assert!(is_retryable(StatusCode::SERVICE_UNAVAILABLE));
    }

    /// ...and a page that simply is not there is NOT retryable, or every dead
    /// link would be retried forever.
    #[test]
    fn a_dead_or_forbidden_page_is_not_retryable() {
        assert!(!is_retryable(StatusCode::NOT_FOUND));
        assert!(!is_retryable(StatusCode::FORBIDDEN));
        assert!(!is_retryable(StatusCode::OK));
    }

    /// The classification must BRANCH, not merely compute: a throttle has to
    /// come back as an error the importer records for retry, and a dead page as
    /// "nothing here".
    #[test]
    fn a_throttled_fetch_is_an_error_and_a_dead_page_is_not() {
        assert!(failed_fetch("https://example.com/x", StatusCode::TOO_MANY_REQUESTS).is_err());
        assert!(failed_fetch("https://example.com/x", StatusCode::INTERNAL_SERVER_ERROR).is_err());
        assert!(matches!(
            failed_fetch("https://example.com/x", StatusCode::NOT_FOUND),
            Ok(None)
        ));
    }
}
