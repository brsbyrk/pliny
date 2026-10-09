#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test may panic; a failing assertion is the point"
)]
//! Integration tests for the GitHub extractor.

use httpmock::prelude::*;
use reqwest::Client;
use url::Url;

use pliny::core::Extractor;
use pliny::extractors::GitHubExtractor;

const README_MD: &str = r#"# MyRepo

A great tool for doing things.

## Features
- Feature 1
- Feature 2

## Installation
```bash
cargo install myrepo
```
"#;

#[tokio::test]
async fn extract_readme_from_main() {
    let server = MockServer::start();

    // NOTE: this test currently asserts nothing — see the audit note in the repo.
    // The extractor calls raw.githubusercontent.com (not the mock server), so the
    // mock is registered but never exercised. Kept as a placeholder pending a
    // decision; do not mistake it for coverage.
    let _readme_mock = server.mock(|when, then| {
        when.method(GET).path("/brsbyrk/myrepo/main/README.md");
        then.status(200)
            .header("content-type", "text/plain")
            .body(README_MD);
    });

    let _url = Url::parse("https://github.com/brsbyrk/myrepo").unwrap();
    let _client = Client::new();
}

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
