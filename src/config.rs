//! Application configuration — loaded from environment variables.
//!
//! Default paths follow OS conventions via the `dirs` crate:
//!   macOS:   ~/Library/Application Support/pliny
//!   Linux:   ~/.local/share/pliny
//!   Windows: %APPDATA%/pliny
//!
//! Override with PLINY_DATA_DIR, PLINY_MODEL_DIR environment variables.

use std::path::PathBuf;

/// All tunable values. No hardcoded paths anywhere else.
#[derive(Debug, Clone)]
pub struct Config {
    /// Directory holding the SQLite database and other local data.
    pub data_dir: PathBuf,
    /// TCP port the HTTP dashboard binds to. Default 3131.
    pub port: u16,
    /// Interface the HTTP dashboard binds to. Defaults to loopback.
    ///
    /// The API has NO authentication, so binding it to `0.0.0.0` publishes the
    /// whole knowledge base — read, write and delete — to anyone who can reach
    /// the port. The default is therefore `127.0.0.1`; exposing it is an
    /// explicit act (`PLINY_HOST=0.0.0.0`), and the server says so on startup.
    pub bind_host: String,
    /// Directory holding the ONNX embedding model (`all-MiniLM-L6-v2/`).
    pub model_dir: PathBuf,
}

impl Config {
    /// Build the config from the environment, falling back to OS-convention
    /// defaults for anything unset.
    pub fn from_env() -> Self {
        let default_data = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("pliny");

        let default_models = default_data.join("models");

        Self {
            data_dir: env_path("PLINY_DATA_DIR", default_data),
            port: env_u16("PLINY_PORT", 3131),
            bind_host: env_str("PLINY_HOST", "127.0.0.1"),
            model_dir: env_path("PLINY_MODEL_DIR", default_models),
        }
    }
}

/// The database file inside a data directory.
///
/// This filename was written out at thirteen call sites across the server, the
/// MCP server and the CLI. One of them drifting produces the failure the
/// self-hosting notes warn about: the CLI silently creating a second, empty
/// database while the service keeps writing to the first.
pub fn db_path(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("pliny.db")
}

/// Resolve the model directory from env or default.
pub fn model_dir() -> Option<PathBuf> {
    let path = std::env::var("PLINY_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("pliny")
                .join("models")
        });
    Some(path)
}

/// Read `key` from the environment, or return `default` when it is unset.
fn env_str(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

/// Read `key` as a `u16`, or return `default` when it is unset or unparseable.
fn env_u16(key: &str, default: u16) -> u16 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Read `key` as a filesystem path, or return `default` when it is unset.
fn env_path(key: &str, default: PathBuf) -> PathBuf {
    std::env::var(key)
        .ok()
        .map(PathBuf::from)
        .unwrap_or(default)
}
