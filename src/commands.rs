//! CLI command implementations.

use anyhow::{Context, Result};

/// Re-embed every entry (rebuilds semantic search after a schema or model change).
pub fn reindex(config: &pliny::config::Config) -> Result<()> {
    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;
    let embedder =
        load_embedder().context("embedding model not found — run `pliny setup` first")?;

    let entries = store.entries_for_embedding()?;
    let total = entries.len();
    for (id, title, content) in &entries {
        let text = pliny::search::Embedder::embed_entry(title, content);
        let emb = embedder.embed(&text)?;
        store.insert_embedding(id, &emb)?;
    }
    // Record the producer, so a later model switch can be detected instead of
    // silently mixing two vector spaces.
    store.mark_embeddings(embedder.model_name())?;
    println!("Reindexed {total} entries with {}.", embedder.model_name());
    Ok(())
}

/// Load the embedder for a command that will EMBED or SEARCH. Refuses when the
/// stored vectors came from another model, so no command can mix two spaces.
fn load_embedder_for(store: &pliny::store::Store) -> Option<pliny::search::Embedder> {
    pliny::search::load_for(store)
}

/// Load the embedder once if the model is available. UNGUARDED: only `reindex`
/// should use this, because rebuilding is exactly what fixes a mismatch.
fn load_embedder() -> Option<pliny::search::Embedder> {
    pliny::config::model_dir().and_then(|d| {
        if pliny::search::Embedder::is_available(&d) {
            pliny::search::Embedder::load(&d).ok()
        } else {
            None
        }
    })
}

/// Insert an entry, embedding it first if the model is available.
///
/// Thin wrapper over the shared write path, so there is exactly ONE
/// implementation of "store with an embedding when we can".
fn insert_with_embedding(
    store: &pliny::store::Store,
    embedder: &Option<pliny::search::Embedder>,
    entry: &pliny::core::Entry,
) -> Result<bool> {
    pliny::store::store_entry(store, embedder.as_ref(), entry)
}

/// Ingest a single URL into the knowledge base.
pub async fn ingest(config: &pliny::config::Config, url: &str) -> Result<()> {
    let client = reqwest::Client::builder().user_agent("Pliny/0.1").build()?;

    tracing::info!("Extracting: {url}");

    let entry = match pliny::extractors::extract(&client, url).await? {
        Some(e) => e,
        None => {
            tracing::warn!("No content extracted from: {url}");
            return Ok(());
        }
    };

    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;
    let embedder = load_embedder_for(&store);

    let inserted = insert_with_embedding(&store, &embedder, &entry)?;
    tracing::info!(
        "{}: {} [{}] ({} chars)",
        if inserted {
            "Ingested"
        } else {
            "Already saved"
        },
        entry.id,
        entry.source_type.as_str(),
        entry.content.len()
    );

    Ok(())
}

/// Search the knowledge base.
pub async fn search(config: &pliny::config::Config, query: &str) -> Result<()> {
    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;

    // Same hybrid path as the dashboard and MCP: fuse FTS5 with vector
    // similarity when the embedding model is available.
    let results = match load_embedder_for(&store) {
        Some(embedder) => match embedder.embed(query) {
            Ok(embedding) => store.search_hybrid(query, &embedding, 20)?,
            Err(_) => store.search_fts(query, 20)?,
        },
        None => store.search_fts(query, 20)?,
    };

    if results.is_empty() {
        println!("No results for: {query}");
        return Ok(());
    }

    println!("{} result(s) for: {query}\n", results.len());
    for r in &results {
        println!("  [{}] {}", r.source_type, r.title);
        println!("    {}…\n", pliny::core::truncate_chars(&r.snippet, 120));
    }

    Ok(())
}

/// Monitor RSS/Atom feeds.
pub async fn rss(config: &pliny::config::Config, file: &str) -> Result<()> {
    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;

    let monitor = pliny::feed::FeedMonitor::from_file(
        std::path::Path::new(file),
        3600,
        load_embedder_for(&store).map(std::sync::Arc::new),
    )?;

    monitor.run_loop(store).await
}

/// Show knowledge base statistics.
pub async fn stats(config: &pliny::config::Config) -> Result<()> {
    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;

    let s = store.stats()?;

    println!("Pliny — Knowledge Base Stats\n");
    println!("  Total entries:  {}", s.total);
    println!("  Database:       {} MB", s.db_size_mb);
    println!();

    if s.total == 0 {
        println!("  No entries yet. Start with: pliny ingest <url>");
        return Ok(());
    }

    println!("  By source:");
    let max_label = s.by_source.keys().map(|k| k.len()).max().unwrap_or(0);
    for (source, count) in &s.by_source {
        let bar = "█".repeat(*count);
        println!(
            "    {:<width$}  {:>4}  {}",
            source,
            count,
            bar,
            width = max_label
        );
    }

    if !s.top_tags.is_empty() {
        println!("\n  Top tags:");
        for (tag, count) in &s.top_tags {
            println!("    {:<20}  {:>4}", tag, count);
        }
    }

    if let Some(last) = &s.last_ingested {
        println!("\n  Last ingested:  {} [{}]", last.title, last.source_type);
        println!("                  {}", last.created_at);
    }

    Ok(())
}

/// Export entries as a markdown reading list.
pub async fn export_entries(
    config: &pliny::config::Config,
    starred: bool,
    collection: Option<&str>,
    output_file: Option<&str>,
) -> Result<()> {
    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;

    // Get entries
    let entries: Vec<_> = if starred {
        store.list_starred()?
    } else if let Some(col_name) = collection {
        let cols = store.list_collections()?;
        let col_id = cols
            .iter()
            .find(|(_, name, _)| name.to_lowercase() == col_name.to_lowercase())
            .map(|(id, _, _)| id.clone());
        match col_id {
            Some(id) => store.get_collection_entries(&id, 1000)?,
            None => {
                eprintln!("Collection not found: {col_name}");
                return Ok(());
            }
        }
    } else {
        store.list_all(1000)?
    };

    let mut md = String::new();
    md.push_str("# 📚 Pliny Reading List\n\n");
    if starred {
        md.push_str("*(starred entries only)*\n\n");
    }
    if let Some(c) = collection {
        md.push_str(&format!("*collection: {c}*\n\n"));
    }

    // Group by source type
    let sources = ["web", "github", "x", "youtube", "reddit", "note", "feed"];
    for src in &sources {
        let group: Vec<_> = entries.iter().filter(|e| e.source_type == *src).collect();
        if group.is_empty() {
            continue;
        }
        let label = match *src {
            "web" => "🌐 Web",
            "github" => "🐙 GitHub",
            "x" => "🐦 X",
            "youtube" => "▶️ YouTube",
            "reddit" => "💬 Reddit",
            "note" => "📝 Notes",
            "feed" => "📡 Feed",
            _ => src,
        };
        md.push_str(&format!("\n## {label}\n\n"));
        for e in &group {
            let date = &e.created_at[..10];
            let star = if e.starred { " ⭐" } else { "" };
            if e.source_url.is_empty() {
                md.push_str(&format!(
                    "- **{title}** — *{date}*{star}\n  {snippet}\n\n",
                    title = e.title,
                    snippet = e.snippet
                ));
            } else {
                md.push_str(&format!(
                    "- [{title}]({url}) — *{date}*{star}\n  {snippet}\n\n",
                    title = e.title,
                    url = e.source_url,
                    snippet = e.snippet
                ));
            }
        }
    }

    if entries.is_empty() {
        md.push_str("No entries to export.\n");
    }

    // Write
    if let Some(path) = output_file {
        std::fs::write(path, &md)?;
        eprintln!("Exported {} entries to {path}", entries.len());
    } else {
        println!("{md}");
    }

    Ok(())
}

/// Import bookmarks from a file (browser export, Pocket, Raindrop).
pub async fn import_file(config: &pliny::config::Config, path: &str, dry_run: bool) -> Result<()> {
    let file_path = std::path::Path::new(path);

    if !file_path.exists() {
        anyhow::bail!("File not found: {path}");
    }

    // Dry run: report what WOULD be imported and write nothing. This is the
    // chance to sanity-check a parse before it touches the knowledge base.
    if dry_run {
        let links = pliny::import::parse(file_path)?;
        let mut hosts: std::collections::BTreeMap<String, usize> = Default::default();
        let mut dated = 0usize;
        for link in &links {
            let host = url::Url::parse(&link.url)
                .ok()
                .and_then(|u| {
                    u.host_str()
                        .map(|h| h.trim_start_matches("www.").to_lowercase())
                })
                .unwrap_or_else(|| "(unparseable)".to_string());
            *hosts.entry(host).or_default() += 1;
            if link.created_at.is_some() {
                dated += 1;
            }
        }

        println!("DRY RUN — nothing written.\n");
        println!("  links parsed: {}\n", links.len());
        println!("  by host:");
        let mut ranked: Vec<_> = hosts.into_iter().collect();
        ranked.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (host, n) in ranked.iter().take(15) {
            println!("    {:>5}  {}", n, host);
        }
        println!("\n  carrying a date from the source: {}", dated);
        println!("  carrying no date:                {}", links.len() - dated);
        return Ok(());
    }

    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;

    println!("Importing from: {path}");
    println!(
        "Paced per host (Reddit is throttled hardest). Re-runnable — a stopped run resumes.\n"
    );

    let embedder = load_embedder_for(&store);
    let stats = pliny::import::ingest_file(file_path, &store, embedder.as_ref()).await?;

    println!("\nImport complete:");
    println!("  Total:      {}", stats.total);
    println!("  Imported:   {}", stats.imported);
    println!("  Duplicates: {}", stats.duplicates);
    println!("  Errors:     {}", stats.errors);

    // Leave the failures somewhere they can be retried from, rather than only
    // in a log line that scrolls away.
    //
    // One file per run. A fixed name meant each run destroyed the previous
    // run's list: re-running the Reddit retry erased the 17 failures still
    // outstanding from the original import — while printing "Re-run with that
    // file to retry only those."
    if !stats.failed.is_empty() {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let retry = config.data_dir.join(format!("import-failed-{stamp}.txt"));
        match std::fs::write(&retry, stats.failed.join("\n") + "\n") {
            Ok(()) => {
                println!("  Failed URLs written to: {}", retry.display());
                println!("  Re-run with that file to retry only those.");
            }
            // Reporting nothing here loses the retry list entirely, and the run
            // still looks clean.
            Err(e) => eprintln!("  Could not write the retry list {}: {e}", retry.display()),
        }
    }

    Ok(())
}

/// Save a manual note.
pub async fn note(
    config: &pliny::config::Config,
    content: &str,
    title: Option<&str>,
) -> Result<()> {
    use pliny::core::{Entry, EntryId, SourceType};

    let title = title.map(|t| t.to_string()).unwrap_or_else(|| {
        content
            .lines()
            .next()
            .unwrap_or("Untitled")
            .chars()
            .take(80)
            .collect()
    });

    // Ids must be unique per write. The old form embedded a slug plus a timestamp
    // taken modulo 100000 — a window that repeats every ~27 hours — so two notes
    // sharing a title inside one window collided on the primary key and the second
    // was reported as a duplicate. See EntryId::authored, which also makes the
    // slug computation above unnecessary.
    let entry = Entry::captured(
        EntryId::authored("note", &title, content),
        String::new(),
        title,
        content.to_string(),
        SourceType::Note,
        Vec::new(),
    );

    let db_path = pliny::config::db_path(&config.data_dir);
    let store = pliny::store::Store::open(&db_path)?;
    let embedder = load_embedder_for(&store);

    let inserted = insert_with_embedding(&store, &embedder, &entry)?;
    println!(
        "{} note: {} ({} chars)",
        if inserted { "Saved" } else { "Already exists" },
        entry.title,
        entry.content.len()
    );

    Ok(())
}

/// Configure the sync account (email + server URL, generates a salt) and
/// register it on the sync server.
pub async fn account_setup(
    config: &pliny::config::Config,
    email: &str,
    server_url: &str,
    password: &str,
) -> Result<()> {
    let cfg = pliny::backup::SyncConfig {
        server_url: server_url.trim_end_matches('/').to_string(),
        email: email.to_string(),
        salt: pliny::backup::crypto::generate_salt().to_vec(),
    };

    // Register on the server first; only persist config on success.
    pliny::backup::signup(&cfg, password).await?;
    pliny::backup::save_config(&config.data_dir, &cfg)?;

    println!("Sync account registered: {email} → {}", cfg.server_url);
    println!("(password is never stored — you'll enter it at backup/restore time)");
    Ok(())
}

/// Encrypt and upload the local database.
pub async fn backup(config: &pliny::config::Config, password: &str) -> Result<()> {
    let sync = pliny::backup::load_config(&config.data_dir)?
        .context("no sync account configured — run `pliny account` first")?;
    let db_path = pliny::config::db_path(&config.data_dir);
    pliny::backup::backup(&sync, password, &db_path).await?;
    println!("Backup uploaded to {}", sync.server_url);
    Ok(())
}

/// Download, decrypt, and restore the latest backup.
pub async fn restore(config: &pliny::config::Config, password: &str) -> Result<()> {
    let sync = pliny::backup::load_config(&config.data_dir)?
        .context("no sync account configured — run `pliny account` first")?;
    let db_path = pliny::config::db_path(&config.data_dir);
    pliny::backup::restore(&sync, password, &db_path).await?;
    println!("Restored latest backup from {}", sync.server_url);
    Ok(())
}

/// Open the store for a CLI command.
fn open_store(config: &pliny::config::Config) -> Result<pliny::store::Store> {
    pliny::store::Store::open(&pliny::config::db_path(&config.data_dir))
}

/// Resolve a collection name to its id, or fail with the name the user typed.
fn collection_id(store: &pliny::store::Store, name: &str) -> Result<String> {
    store
        .collection_id_by_name(name)?
        .ok_or_else(|| anyhow::anyhow!("no collection named {name:?}"))
}

/// List every collection with its size.
pub fn collections_list(config: &pliny::config::Config) -> Result<()> {
    let store = open_store(config)?;
    // `list_all_collections`, not `list_collections`: the dashboard rail shows
    // Starred too, and the two surfaces must not enumerate different sets.
    let cols = store.list_all_collections()?;
    if cols.is_empty() {
        println!("No collections yet — create one with `pliny collections new <name>`.");
        return Ok(());
    }
    for (_, name, count) in &cols {
        println!("{name:<28} {count:>6}");
    }
    Ok(())
}

/// Create a collection. An existing name is reported, not treated as an error.
pub fn collections_new(config: &pliny::config::Config, name: &str) -> Result<()> {
    let store = open_store(config)?;
    let existed = store
        .list_collections()?
        .iter()
        .any(|(_, n, _)| n.eq_ignore_ascii_case(name));
    let id = store.create_collection(name)?;
    if existed {
        println!("Collection already exists: {name} [{id}]");
    } else {
        println!("Created collection: {name} [{id}]");
    }
    Ok(())
}

/// Add entries to a collection. A membership is a foreign key, so an unknown
/// entry id is reported rather than silently dropped.
pub fn collections_add(config: &pliny::config::Config, name: &str, ids: &[String]) -> Result<()> {
    let store = open_store(config)?;
    let col = collection_id(&store, name)?;
    let (mut added, mut already, mut failed) = (0, 0, 0);
    for id in ids {
        match store.add_to_collection(&col, id) {
            Ok(true) => {
                added += 1;
                println!("Added {id} to {name}");
            }
            Ok(false) => {
                already += 1;
                println!("{id} is already in {name}");
            }
            Err(e) => {
                failed += 1;
                eprintln!("{id}: {e}");
            }
        }
    }
    println!("{added} added, {already} already present.");
    // Exit non-zero when any id failed. Every id still gets its own line first,
    // so one run reports all of them — but a script must not read a failed
    // membership write as success. `collections add <collection> <bad-id>` used
    // to print "FOREIGN KEY constraint failed" and exit 0.
    if failed > 0 {
        anyhow::bail!("{failed} of {} ids could not be added", ids.len());
    }
    Ok(())
}

/// Remove entries from a collection.
pub fn collections_remove(
    config: &pliny::config::Config,
    name: &str,
    ids: &[String],
) -> Result<()> {
    let store = open_store(config)?;
    let col = collection_id(&store, name)?;
    let (mut removed, mut failed) = (0, 0);
    for id in ids {
        // An id that is not in the LIBRARY at all is a typo and must be loud; an
        // id that simply is not in this collection is a friendly no-op, which is
        // what makes re-running the command safe. The store cannot tell them
        // apart -- it reports `Ok(false)` for both -- so ask it first.
        if store.get_entry(id)?.is_none() {
            eprintln!("No such entry: {id}");
            failed += 1;
            continue;
        }
        match store.remove_from_collection(&col, id) {
            Ok(true) => {
                removed += 1;
                println!("Removed {id} from {name}");
            }
            Ok(false) => println!("{id} was not in {name}"),
            Err(e) => {
                failed += 1;
                eprintln!("{id}: {e}");
            }
        }
    }
    println!("{removed} removed.");
    if failed > 0 {
        anyhow::bail!("{failed} of {} ids could not be removed", ids.len());
    }
    Ok(())
}

/// Delete a collection. The entries themselves stay in the library.
pub fn collections_delete(config: &pliny::config::Config, name: &str) -> Result<()> {
    let store = open_store(config)?;
    let col = collection_id(&store, name)?;
    let size = store.count_in_collection(&col).unwrap_or(0);
    if store.delete_collection(&col)? {
        println!("Deleted collection: {name}. Its {size} entries stay in your library.");
    } else {
        println!("Collection already gone: {name}");
    }
    Ok(())
}

/// Star entries, or unstar them with `--off`. Idempotent, so re-running it is safe.
pub fn star(config: &pliny::config::Config, ids: &[String], off: bool) -> Result<()> {
    let store = open_store(config)?;
    let want = !off;
    let mut unknown = 0;
    for id in ids {
        if store.get_entry(id)?.is_none() {
            eprintln!("No such entry: {id}");
            unknown += 1;
            continue;
        }
        let changed = store.set_starred(id, want)?;
        let verb = if want { "Starred" } else { "Unstarred" };
        println!("{verb} {id}{}", if changed { "" } else { " (already)" });
    }
    if unknown > 0 {
        anyhow::bail!("{unknown} of {} ids do not exist", ids.len());
    }
    Ok(())
}

/// Print one random entry — the CLI half of the `random` endpoint.
pub fn random(config: &pliny::config::Config) -> Result<()> {
    let store = open_store(config)?;
    match store.random_entry()? {
        Some(e) => {
            println!("{}", e.title);
            if !e.source_url.is_empty() {
                println!("{}", e.source_url);
            }
            println!("[{}] {}", e.source_type.as_str(), e.id.0);
        }
        None => println!("The knowledge base is empty."),
    }
    Ok(())
}

/// Print entries captured on today's month and day in earlier years.
pub fn on_this_day(config: &pliny::config::Config) -> Result<()> {
    let store = open_store(config)?;
    let entries = store.on_this_day()?;
    if entries.is_empty() {
        println!("Nothing from this day in earlier years.");
        return Ok(());
    }
    println!("On this day ({}):", entries.len());
    for e in entries {
        println!("  {} [{}] {}", e.title, e.source_type, e.id);
    }
    Ok(())
}

/// Re-check captured URLs against their sources: same, changed, gone or failed.
///
/// Read-only. A receipt records the capture, so a changed source is reported and
/// the entry is never rewritten — that is a separate, deliberate act.
pub async fn revalidate(
    config: &pliny::config::Config,
    kind: Option<&str>,
    limit: usize,
) -> Result<()> {
    const TYPES: [&str; 5] = ["web", "x", "reddit", "youtube", "github"];
    if let Some(kind) = kind {
        if !TYPES.contains(&kind) {
            anyhow::bail!("unknown --kind {kind}; one of {}", TYPES.join(", "));
        }
    }

    let db_path = pliny::config::db_path(&config.data_dir);
    let store = std::sync::Arc::new(pliny::store::Store::open(&db_path)?);
    let checked = pliny::revalidate::run(store, kind, limit).await?;

    if checked.is_empty() {
        println!("Nothing to revalidate.");
        return Ok(());
    }

    println!(
        "{:<44} {:<8} {:>7} {:>7}  url",
        "id", "verdict", "chars", "now"
    );
    let mut same = 0;
    let mut changed = 0;
    let mut gone = 0;
    let mut edited = 0;
    let mut failed = 0;
    for c in &checked {
        let now = c
            .fresh_chars
            .map_or_else(|| "-".to_string(), |n| n.to_string());
        println!(
            "{:<44} {:<8} {:>7} {:>7}  {}",
            c.id,
            c.verdict.as_str(),
            c.stored_chars,
            now,
            c.url
        );
        if let Some((stored_line, fresh_line)) = &c.detail {
            println!("    - {stored_line}");
            println!("    + {fresh_line}");
        }
        match c.verdict {
            pliny::revalidate::Verdict::Same => same += 1,
            pliny::revalidate::Verdict::Changed => changed += 1,
            pliny::revalidate::Verdict::Gone => gone += 1,
            pliny::revalidate::Verdict::Edited => edited += 1,
            pliny::revalidate::Verdict::Failed => failed += 1,
        }
    }
    println!(
        "\n{same} same, {changed} differs, {gone} gone, {edited} edited, {failed} failed of {}",
        checked.len()
    );
    println!("Nothing was written: a receipt records the capture, not the latest fetch.");
    Ok(())
}
