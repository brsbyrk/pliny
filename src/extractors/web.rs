//! Web article extractor using readability.

use anyhow::Result;
use async_trait::async_trait;
use std::io::Cursor;
use url::Url;

use crate::core::{Author, Entry, EntryId, Extractor, SourceType};

/// Catch-all source for ordinary articles, extracted from the page HTML with readability.
pub struct WebExtractor;

#[async_trait]
impl Extractor for WebExtractor {
    fn can_handle(&self, _url: &Url) -> bool {
        // Web is the catch-all — always returns true.
        // It must be registered LAST in the extractor chain.
        true
    }

    async fn extract(&self, client: &reqwest::Client, url: &Url) -> Result<Option<Entry>> {
        let response = client.get(url.as_str()).send().await?;

        // A page that failed to load must NOT read as "no content": a throttle
        // or a server error would then be stored as an empty entry.
        if !response.status().is_success() {
            return super::failed_fetch(url.as_str(), response.status());
        }

        // Reject non-HTML content
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !content_type.contains("text/html") && !content_type.is_empty() {
            return Ok(None);
        }

        let html = response.text().await?;

        // Run readability extraction
        let mut cursor = Cursor::new(html.as_bytes());
        let product = readability::extractor::extract(&mut cursor, url)?;

        // Reject empty or near-empty content
        let text = product.text.trim().to_string();
        if text.len() < 50 {
            return Ok(None);
        }

        let id = EntryId::from_url(url.as_str());

        Ok(Some(Entry {
            id,
            source_url: url.to_string(),
            title: product.title,
            content: text,
            source_type: SourceType::Web,
            tags: Vec::new(),
            created_at: chrono::Utc::now(),
            author: Author::Human,
            derived_from: Vec::new(),
            confidence: 1.0,
        }))
    }

    fn name(&self) -> &'static str {
        "web"
    }
}
