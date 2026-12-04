#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::panic,
        reason = "a test may panic; a failing assertion is the point"
    )
)]
//! Pliny — personal knowledge engine.
//!
//! Capture anything, search everything. Single binary.

pub mod agent;
pub mod backup;
pub mod config;
pub mod core;
pub mod extractors;
pub mod feed;
pub mod import;
pub mod mcp;
pub mod message_source;
pub mod revalidate;
pub mod search;
pub mod server;
pub mod setup;
pub mod store;
