#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration tests for the Reddit extractor.
//!
//! A comment-thread test was deleted on 2026-11-28: it registered an httpmock
//! server the extractor never calls (it fetches www.reddit.com by fixed URL),
//! so it asserted nothing and counted as green coverage. Making it real needs a
//! base-URL seam in the extractor; that is not worth a refactor for one test.
//! See `PLAN.md`.

use url::Url;

use pliny::core::Extractor;
use pliny::extractors::RedditExtractor;

#[tokio::test]
async fn can_handle_reddit_urls() {
    let extractor = RedditExtractor;
    assert!(extractor.can_handle(&Url::parse("https://reddit.com/r/rust/comments/abc/").unwrap()));
    assert!(extractor.can_handle(&Url::parse("https://www.reddit.com/r/programming/").unwrap()));
}

#[tokio::test]
async fn does_not_handle_non_reddit() {
    let extractor = RedditExtractor;
    assert!(!extractor.can_handle(&Url::parse("https://twitter.com/user/status/123").unwrap()));
    assert!(!extractor.can_handle(&Url::parse("https://news.ycombinator.com").unwrap()));
}

#[tokio::test]
async fn name_is_reddit() {
    assert_eq!(RedditExtractor.name(), "reddit");
}
