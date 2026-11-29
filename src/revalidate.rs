//! Revalidation — did the source change since capture?
//!
//! A stored entry is a receipt, and this module never rewrites one. It re-fetches
//! the URL, extracts the text again and reports what it found. The baseline is
//! the text the base holds; the `content_hash` column is the capture-time
//! fingerprint, and a divergence between the two means the entry was edited
//! after capture — worth saying, because then the comparison is no longer
//! against the source.

use anyhow::Result;
use std::sync::Arc;

use crate::store::{Store, content_hash};

/// What one re-check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The extracted text is unchanged.
    Same,
    /// The source yields different text.
    Changed,
    /// The source no longer yields content (404, deleted, empty page).
    Gone,
    /// The entry's text no longer matches its capture hash: edited after capture,
    /// so there is no honest baseline to compare the source against.
    Edited,
    /// The check itself failed (network, DNS, timeout). Nothing is claimed.
    Failed,
}

impl Verdict {
    /// Short label for the table and the summary line.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Same => "same",
            Verdict::Changed => "changed",
            Verdict::Gone => "gone",
            Verdict::Edited => "edited",
            Verdict::Failed => "failed",
        }
    }
}

/// What re-fetching the source produced.
pub enum Fresh {
    /// Extracted text.
    Text(String),
    /// The extractor found no content.
    Gone,
    /// The fetch or extraction errored.
    Failed,
}

/// Classify one re-check.
///
/// Pure, so every branch is testable without the network.
pub fn classify(stored: &str, captured_hash: Option<&str>, fresh: &Fresh) -> Verdict {
    if let Some(captured) = captured_hash {
        if captured != content_hash(stored) {
            return Verdict::Edited;
        }
    }
    match fresh {
        Fresh::Failed => Verdict::Failed,
        Fresh::Gone => Verdict::Gone,
        Fresh::Text(text) if content_hash(text) == content_hash(stored) => Verdict::Same,
        Fresh::Text(_) => Verdict::Changed,
    }
}

/// One row of a revalidation run.
pub struct Checked {
    /// Entry id.
    pub id: String,
    /// Source URL that was re-fetched.
    pub url: String,
    /// What the check found.
    pub verdict: Verdict,
    /// Length of the stored content, in characters.
    pub stored_chars: usize,
    /// Length of the freshly extracted content, when there was one.
    pub fresh_chars: Option<usize>,
}

/// Re-fetch and compare up to `limit` entries, newest first, optionally one type.
///
/// Read-only: nothing is written, and the entry is not updated even when the
/// source changed. A receipt records the capture, not the latest fetch.
pub async fn run(store: Arc<Store>, kind: Option<&str>, limit: usize) -> Result<Vec<Checked>> {
    let client = reqwest::Client::builder().user_agent("Pliny/0.1").build()?;
    let rows = store.revalidation_candidates(kind, limit)?;
    let mut out = Vec::with_capacity(rows.len());

    for (id, url, stored, captured) in rows {
        let fresh = match crate::extractors::extract(&client, &url).await {
            Ok(Some(entry)) => Fresh::Text(entry.content),
            Ok(None) => Fresh::Gone,
            Err(_) => Fresh::Failed,
        };
        let verdict = classify(&stored, captured.as_deref(), &fresh);
        let fresh_chars = match &fresh {
            Fresh::Text(text) => Some(text.chars().count()),
            Fresh::Gone | Fresh::Failed => None,
        };
        out.push(Checked {
            id,
            url,
            verdict,
            stored_chars: stored.chars().count(),
            fresh_chars,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORED: &str = "The abstract as captured.";

    #[test]
    fn identical_text_is_same() {
        assert_eq!(
            classify(STORED, None, &Fresh::Text(STORED.to_string())),
            Verdict::Same
        );
    }

    #[test]
    fn whitespace_only_difference_is_still_same() {
        let reflowed = "The abstract\n   as captured.\n".to_string();
        assert_eq!(
            classify(STORED, None, &Fresh::Text(reflowed)),
            Verdict::Same
        );
    }

    #[test]
    fn different_text_is_changed() {
        assert_eq!(
            classify(STORED, None, &Fresh::Text("A new abstract.".to_string())),
            Verdict::Changed
        );
    }

    #[test]
    fn no_content_is_gone_and_an_error_is_failed() {
        assert_eq!(classify(STORED, None, &Fresh::Gone), Verdict::Gone);
        assert_eq!(classify(STORED, None, &Fresh::Failed), Verdict::Failed);
    }

    #[test]
    fn an_edit_after_capture_is_named_and_short_circuits() {
        let captured = content_hash(STORED);
        // The content was edited, so the captured hash no longer matches it.
        let edited = "The abstract, edited by hand.";
        assert_eq!(
            classify(edited, Some(&captured), &Fresh::Text(edited.to_string())),
            Verdict::Edited,
            "an edited entry must not be compared against its source"
        );
    }
}
