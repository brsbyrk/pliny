#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration tests for the GitHub extractor.
//!
//! A README-extraction test was deleted on 2026-11-28: it registered an
//! httpmock server the extractor never calls (it fetches
//! raw.githubusercontent.com by fixed URL), so it asserted nothing and counted
//! as green coverage. Making it real needs a base-URL seam in the extractor;
//! that is not worth a refactor for one test. See `PLAN.md`.

use url::Url;

use pliny::core::Extractor;
use pliny::extractors::GitHubExtractor;

#[tokio::test]
async fn can_handle_github_urls() {
    let extractor = GitHubExtractor;
    assert!(extractor.can_handle(&Url::parse("https://github.com/user/repo").unwrap()));
    assert!(extractor.can_handle(&Url::parse("https://github.com/rust-lang/rust").unwrap()));
}

#[tokio::test]
async fn does_not_handle_non_github() {
    let extractor = GitHubExtractor;
    assert!(!extractor.can_handle(&Url::parse("https://gitlab.com/user/repo").unwrap()));
    assert!(!extractor.can_handle(&Url::parse("https://example.com").unwrap()));
}

#[tokio::test]
async fn name_is_github() {
    assert_eq!(GitHubExtractor.name(), "github");
}
