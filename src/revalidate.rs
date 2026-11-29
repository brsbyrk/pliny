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
    ///
    /// `Changed` reads as "differs", not "the source changed": the hash moves
    /// for three different reasons (the source, our extractor, dynamic content),
    /// and a label that claims the first names a cause the check did not measure.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Same => "same",
            Verdict::Changed => "differs",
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
    /// For a `differs` verdict: the first line pair that does not match
    /// (stored, fresh), truncated. The reader judges what moved.
    pub detail: Option<(String, String)>,
}

/// The first line pair that differs between two texts, each side truncated.
///
/// Lines are compared after trimming, so a reflow alone is not a difference —
/// the same normalization the hash uses. A side that ran out prints
/// `(nothing)`.
fn first_difference(stored: &str, fresh: &str) -> Option<(String, String)> {
    let mut old = stored.lines().filter(|l| !l.trim().is_empty());
    let mut new = fresh.lines().filter(|l| !l.trim().is_empty());
    loop {
        match (old.next(), new.next()) {
            (Some(a), Some(b)) if a.trim() == b.trim() => continue,
            (Some(a), Some(b)) => return Some((truncate(a), truncate(b))),
            (Some(a), None) => return Some((truncate(a), "(nothing)".to_string())),
            (None, Some(b)) => return Some(("(nothing)".to_string(), truncate(b))),
            (None, None) => return None,
        }
    }
}

/// One line, cut to fit a terminal row without wrapping.
fn truncate(line: &str) -> String {
    const MAX: usize = 110;
    let trimmed = line.trim();
    if trimmed.chars().count() <= MAX {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(MAX).collect();
    format!("{cut}…")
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
        let detail = match (&verdict, &fresh) {
            (Verdict::Changed, Fresh::Text(text)) => first_difference(&stored, text),
            _ => None,
        };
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
            detail,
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
    fn a_difference_is_labelled_differs_not_changed() {
        // The label must not claim a cause the check did not measure: the source,
        // our extractor and dynamic badges all move the hash.
        assert_eq!(Verdict::Changed.as_str(), "differs");
    }

    #[test]
    fn the_first_difference_names_the_line_pair() {
        let stored = "intro line\nword count: 12\nfooter";
        let fresh = "intro line\nword count: 13\nfooter";
        assert_eq!(
            first_difference(stored, fresh),
            Some(("word count: 12".to_string(), "word count: 13".to_string()))
        );
        // A reflow alone is not a difference, and a missing line is named.
        let reflowed = "intro line\n\nword count: 12\nfooter";
        assert_eq!(first_difference(stored, reflowed), None);
        assert_eq!(
            first_difference("a\nb", "a"),
            Some(("b".to_string(), "(nothing)".to_string()))
        );
    }

    #[test]
    fn a_long_line_is_truncated_for_the_row() {
        let long = "x".repeat(200);
        let (old, _) = first_difference(&long, "short").expect("a difference");
        assert_eq!(old.chars().count(), 111, "110 characters plus the ellipsis");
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
