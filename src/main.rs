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
    /// Print one random entry
    Random,
    /// Print entries from this day in earlier years
    OnThisDay,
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
    /// List, create and manage collections
    Collections {
        /// Action to run (default: list)
        #[command(subcommand)]
        action: Option<CollectionAction>,
    },
    /// Star entries as favourites, or remove the star with --off
    Star {
        /// Entry ids
        ids: Vec<String>,
        /// Remove the star instead of adding it
        #[arg(long)]
        off: bool,
    },
    /// Start the MCP server (stdio) for AI agents
    Mcp,
    /// Download the embedding model (enables semantic search)
    Setup,
    /// Rebuild embeddings for every entry (after a schema or model change)
    Reindex,
    /// Re-check captured URLs against their sources: same, changed or gone
    Revalidate {
        /// Only one source type (web, x, reddit, youtube, github)
        #[arg(long)]
        kind: Option<String>,
        /// How many entries to check, newest first
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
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

/// Actions on collections. `pliny collections` with no action lists them.
#[derive(Subcommand)]
enum CollectionAction {
    /// List every collection with its size
    List,
    /// Create a collection
    New {
        /// Collection name
        name: String,
    },
    /// Add entries to a collection
    Add {
        /// Collection name
        name: String,
        /// Entry ids
        ids: Vec<String>,
    },
    /// Remove entries from a collection
    Remove {
        /// Collection name
        name: String,
        /// Entry ids
        ids: Vec<String>,
    },
    /// Delete a collection (its entries stay in the library)
    Delete {
        /// Collection name
        name: String,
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
        Command::Random => {
            let config = pliny::config::Config::from_env();
            commands::random(&config)?;
        }
        Command::OnThisDay => {
            let config = pliny::config::Config::from_env();
            commands::on_this_day(&config)?;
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
        Command::Collections { action } => {
            let config = pliny::config::Config::from_env();
            match action.unwrap_or(CollectionAction::List) {
                CollectionAction::List => commands::collections_list(&config)?,
                CollectionAction::New { name } => commands::collections_new(&config, &name)?,
                CollectionAction::Add { name, ids } => {
                    commands::collections_add(&config, &name, &ids)?
                }
                CollectionAction::Remove { name, ids } => {
                    commands::collections_remove(&config, &name, &ids)?
                }
                CollectionAction::Delete { name } => commands::collections_delete(&config, &name)?,
            }
        }
        Command::Star { ids, off } => {
            let config = pliny::config::Config::from_env();
            commands::star(&config, &ids, off)?;
        }
        Command::Mcp => {
            let config = pliny::config::Config::from_env();
            pliny::mcp::run(&config).await?;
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
        Command::Revalidate { kind, limit } => {
            let config = pliny::config::Config::from_env();
            commands::revalidate(&config, kind.as_deref(), limit).await?;
        }
    }

    Ok(())
}
