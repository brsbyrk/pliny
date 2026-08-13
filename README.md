# Pliny

**Personal knowledge engine — capture anything, search everything.** Single Rust binary.

Send Pliny a URL and it extracts, stores, and makes it searchable — articles, tweets, GitHub repos, YouTube videos, Reddit threads, RSS feeds, and your own notes. Full-text + semantic (embedding) search over everything you've ever saved.

## Why Pliny?

Browser bookmarks rot. You save something, then never find it again because you can't remember the title. Pliny indexes the **content**, not just the link — so you search by *meaning*, not by exact wording.

```
pliny ingest https://simonwillison.net/2024/Jan/7/...
pliny search "how does sqlite-vec work"
```

## Features

- **5 extractors** — Web (readability), X/Twitter (threads included), GitHub (README), YouTube (captions), Reddit (comments)
- **Manual notes** — save plain-text thoughts alongside URLs
- **Hybrid search** — FTS5 full-text + 384-dim ONNX embeddings fused with RRF
- **Browser dashboard** — React + shadcn/ui, light/dark theme
- **RSS monitor** — poll feeds, auto-ingest new posts
- **Importers** — browser bookmarks, Pocket, Raindrop
- **Collections** — group entries by topic
- **Telegram bot** — send a link, get it ingested
- **Rediscovery** — browse by month, star/archive, random, "on this day"

## Install

```bash
git clone https://github.com/brsbyrk/pliny.git
cd pliny
cargo build --release
```

One binary, no external dependencies. The React dashboard is embedded via `rust-embed`.

## Usage

```bash
# Capture
pliny ingest <url>              # any URL — auto-detected extractor
pliny note "your text here"     # manual note
pliny rss feeds.txt             # monitor RSS/Atom feeds
pliny import bookmarks.html     # browser/Pocket/Raindrop export

# Search
pliny search "rust async"       # full-text + semantic
pliny stats                     # source breakdown, top tags
pliny export                    # markdown reading list

# Serve the dashboard
pliny serve                     # http://localhost:3131
```

## Optional: embeddings

Without a model, search falls back to FTS5 (keyword) only. For semantic search:

```bash
python scripts/setup-model.py   # downloads all-MiniLM-L6-v2 (86MB ONNX)
```

Embeddings are generated at ingest time and stored in a `vec0` table (sqlite-vec). If the model isn't present, Pliny still works — just without semantic ranking.

## Telegram bot

```bash
PLINY_TELEGRAM_TOKEN=your-bot-token pliny serve
```

Send a URL to your bot → it's extracted and stored. Plain text becomes a note.

## Architecture

```
src/
├── core/          Entry, SourceType, Extractor trait (async extract + enrich)
├── extractors/    Web, X, YouTube, GitHub, Reddit — ordered registry
├── store/         SQLite + FTS5 + vec0 (sqlite-vec), schema
├── search/        FTS5, ONNX embedder, hybrid RRF fusion
├── feed/          RSS/Atom monitor
├── import/        bookmarks, Pocket, Raindrop parsers
├── message_source/  Telegram bot (trait-based, extensible)
├── server/        Axum HTTP + embedded SPA
└── commands.rs    CLI command implementations
```

**Extractor pattern** — every extractor implements `Extractor`:
- `can_handle(url)` — does this extractor apply?
- `extract(client, url)` — always works (og:meta, raw README, oembed)
- `enrich(client, entry)` — best-effort (fxtwitter, GitHub API, captions)

Primary extraction has zero external API dependency; enrichment is optional and silent on failure.

**MessageSource pattern** — every chat platform implements `MessageSource`:
- `name()` / `start()` / `reply()`

Telegram is first; Slack/WhatsApp drop in the same way.

## Data

Stored at OS-specific data directory (`~/Library/Application Support/pliny/` on macOS, `~/.local/share/pliny/` on Linux). Override with `PLINY_DATA_DIR`.

## Tests

```bash
cargo test    # 85 tests — extractors, store, search, API, import, feed
```

## License

MIT
