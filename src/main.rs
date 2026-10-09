//! Pliny CLI — single binary for capture, search, and serving.

use clap::{Parser, Subcommand};

mod commands;

/// Command-line arguments for the `pliny` binary.
#[derive(Parser)]
#[command(name = "pliny", about = "Personal knowledge engine", version)]
struct Cli {
    /// The action to run. clap derives one variant per top-level command.
    #[command(subcommand)]
    command: Command,
}

/// Every top-level action the CLI accepts.
///
/// Each variant's own doc comment becomes its line in `pliny --help`, so these
/// strings are the user-facing description of a command rather than notes for a
/// maintainer.
#[derive(Subcommand)]
enum Command {
    /// Ingest a URL into your knowledge base
    Ingest {
        /// URL to capture
        url: String,
    },
    /// Save a manual note
    Note {
        /// Note content
        content: String,
        /// Optional title (default: first line)
        #[arg(short, long)]
        title: Option<String>,
    },
    /// Start the dashboard server
    Serve,
    /// Search your knowledge base
    Search {
        /// Search query
        query: String,
    },
    /// Monitor RSS/Atom feeds
    Rss {
        /// Path to feeds file (one URL per line)
        file: String,
    },
    /// Import bookmarks from browser/Pocket/Raindrop export
    Import {
        /// Path to import file
        file: String,
        /// Parse and report only: write nothing to the knowledge base
        #[arg(long)]
        dry_run: bool,
    },
    /// Show knowledge base statistics
    Stats,
    /// Export entries as markdown
    Export {
        /// Only starred entries
        #[arg(long)]
        starred: bool,
        /// Filter by collection name
        #[arg(long)]
        collection: Option<String>,
        /// Output file (prints to stdout if omitted)
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Start the MCP server (stdio) for AI agents
    Mcp,
    /// Download the embedding model (enables semantic search)
    Setup,
    /// Rebuild embeddings for every entry (after a schema or model change)
    Reindex,
    /// Configure the sync account (email + server URL)
    Account {
        /// Email address for the sync account
        email: String,
        /// Sync server URL (e.g. https://sync.pliny.app)
        server_url: String,
        /// Password (used to derive auth + encryption keys, never stored)
        #[arg(short, long, env = "PLINY_SYNC_PASSWORD")]
        password: String,
    },
    /// Encrypt and upload a backup to the sync server
    Backup {
        /// Encryption password
        #[arg(short, long, env = "PLINY_SYNC_PASSWORD")]
        password: String,
    },
    /// Restore the latest backup from the sync server
    Restore {
        /// Encryption password
        #[arg(short, long, env = "PLINY_SYNC_PASSWORD")]
        password: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Logs go to STDERR, never stdout.
    //
    // `pliny mcp` speaks JSON-RPC over stdout, one message per line. The default
    // writer is stdout, so a single INFO line lands in the middle of the protocol
    // stream: measured at 134 bytes of "Embedder loaded" on stdout with stderr
    // empty. Tolerant clients skip it; a strict one sees malformed JSON-RPC and
    // reports a broken server. Logs belong on stderr for a CLI too.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "pliny=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Command::Ingest { url } => {
            let config = pliny::config::Config::from_env();
            commands::ingest(&config, &url).await?;
        }
        Command::Note { content, title } => {
            let config = pliny::config::Config::from_env();
            commands::note(&config, &content, title.as_deref()).await?;
        }
        Command::Serve => {
            let config = pliny::config::Config::from_env();
            pliny::server::serve(&config).await?;
        }
        Command::Search { query } => {
            let config = pliny::config::Config::from_env();
            commands::search(&config, &query).await?;
        }
        Command::Rss { file } => {
            let config = pliny::config::Config::from_env();
            commands::rss(&config, &file).await?;
        }
        Command::Import { file, dry_run } => {
            let config = pliny::config::Config::from_env();
            commands::import_file(&config, &file, dry_run).await?;
        }
        Command::Stats => {
            let config = pliny::config::Config::from_env();
            commands::stats(&config).await?;
        }
        Command::Export {
            starred,
            collection,
            output,
        } => {
            let config = pliny::config::Config::from_env();
            commands::export_entries(&config, starred, collection.as_deref(), output.as_deref())
                .await?;
        }
        Command::Mcp => {
            let config = pliny::config::Config::from_env();
            pliny::mcp::run(&config)?;
        }
        Command::Setup => {
            let config = pliny::config::Config::from_env();
            let downloaded = pliny::setup::ensure_model(&config).await?;
            if downloaded {
                println!("Embedding model downloaded. Semantic search enabled.");
            } else {
                println!("Embedding model already present.");
            }
        }
        Command::Reindex => {
            let config = pliny::config::Config::from_env();
            commands::reindex(&config)?;
        }
        Command::Account {
            email,
            server_url,
            password,
        } => {
            let config = pliny::config::Config::from_env();
            commands::account_setup(&config, &email, &server_url, &password).await?;
        }
        Command::Backup { password } => {
            let config = pliny::config::Config::from_env();
            commands::backup(&config, &password).await?;
        }
        Command::Restore { password } => {
            let config = pliny::config::Config::from_env();
            commands::restore(&config, &password).await?;
        }
    }

    Ok(())
}
