# Pliny

**A knowledge base that keeps its receipts — so an AI agent can read and write there safely.**

Send Pliny a URL and it extracts, stores, and indexes the content — articles, tweets, GitHub repos, YouTube videos, Reddit threads, RSS feeds — alongside your own notes. Then it records *who asserted each thing, and what it was built on*.

Single Rust binary. Local-first. No external dependencies.

> **Not a bookmark manager.** That market is served well and for free. Pliny keeps
> provenance, which is a different job. See [docs/positioning.md](docs/positioning.md).

## The problem

Knowledge tools were built for a human who reads and searches. They were not built for a case that is now common: **an AI agent writes into your knowledge base**.

When an agent writes, you cannot answer basic questions. What did it derive this from? Is this your thought or a model's guess? Does it contradict what you saved last month?

Most tools answer: *we don't know — it is just text in the pile.*

## What makes Pliny different

Every entry carries provenance:

| Field | Meaning |
|---|---|
| `author` | who asserted it — `human` or `ai` |
| `derived_from` | what it was built on |
| `confidence` | how sure the author was |
| connections | typed links — `supports`, `contradicts`, `references`, `derived-from` |

Agents read and write the base through **MCP**:

```bash
pliny mcp      # stdio MCP server: search, ingest, note, connect, list_connections, synthesize
```

Synthesis is left to the agent. Pliny is the substrate that remembers where things came from — not a chat interface.

The moat is that provenance **accumulates**. A competitor can add an MCP server in a week. They cannot retroactively give already-stored entries provenance that was never recorded.

## What it does today

- **Extraction** — Web (readability), X/Twitter (threads), GitHub (README), YouTube (captions), Reddit (comments)
- **Notes** — plain text, alongside URLs, same search
- **Hybrid search** — FTS5 full-text + 384-dim ONNX embeddings, fused with RRF
- **Provenance** — author, `derived_from`, confidence, typed connections
- **MCP server** — AI agents read and write via stdio
- **Dashboard** — React + shadcn/ui, embedded in the binary, light/dark
- **Browser extension** — Chrome, Edge, Brave, Firefox
- **RSS monitor** — poll feeds, auto-ingest new posts
- **Importers** — browser bookmarks, Pocket, Raindrop
- **Collections** — group entries by topic
- **Telegram bot** — send a link, it is ingested
- **Rediscovery** — browse by month, star, random, "on this day"
- **Encrypted sync** — zero-knowledge backup to a server you control
- **Export** — markdown reading list

## Install

```bash
git clone https://github.com/brsbyrk/pliny.git
cd pliny
cargo build --release
```

One binary, no external dependencies. The dashboard is embedded via `rust-embed`.

Running it as an always-on service on your own server? See [docs/self-hosting.md](docs/self-hosting.md).

## Usage

```bash
# Capture
pliny ingest <url>              # any URL — auto-detected extractor
pliny note "your text here"     # manual note
pliny rss feeds.txt             # monitor RSS/Atom feeds
pliny import bookmarks.html     # browser/Pocket/Raindrop export

# Search
pliny search "rust async"       # full-text + semantic
pliny stats                     # source breakdown
pliny export                    # markdown reading list

# For agents
pliny mcp                       # MCP server (stdio) — search, ingest, note, connect

# Serve the dashboard
pliny serve                     # http://localhost:3131
```

## Semantic search

Without a model, search falls back to FTS5 keyword search only.

```bash
pliny setup      # downloads all-MiniLM-L6-v2 (86MB ONNX)
pliny reindex    # rebuild embeddings after a schema or model change
```

Embeddings are stored in a plain SQLite table and searched with an exact scan.
The crate contains **zero `unsafe`** — `unsafe_code` is denied at the compiler
level, with no exceptions.

## Sync (optional)

Client-side encryption, so the server only ever holds ciphertext:

```bash
pliny account you@example.com https://your-server
pliny backup                    # encrypt, then upload
pliny restore                   # pull the latest backup
```

## Telegram bot

```bash
PLINY_TELEGRAM_TOKEN=your-bot-token pliny serve
```

Send a URL to your bot → it is extracted and stored. Plain text becomes a note.

## Architecture

```
src/
├── core/            Entry, SourceType, Author, Connection, Extractor trait
├── extractors/      Web, X, YouTube, GitHub, Reddit — ordered registry
├── store/           SQLite, FTS5, embeddings table, provenance, schema
├── search/          FTS5, ONNX embedder, hybrid RRF fusion
├── mcp/             MCP stdio server for AI agents
├── feed/            RSS/Atom monitor
├── import/          bookmarks, Pocket, Raindrop parsers
├── message_source/  Telegram bot (trait-based, extensible)
├── backup/          zero-knowledge sync client
├── server/          Axum HTTP + embedded SPA
└── commands.rs      CLI command implementations
```

**Extractor pattern** — every extractor implements `Extractor`:
- `can_handle(url)` — does this extractor apply?
- `extract(client, url)` — always works (og:meta, raw README, oembed)
- `enrich(client, entry)` — best-effort (fxtwitter, GitHub API, captions)

Primary extraction has no external API dependency. Enrichment is optional and silent on failure.

## Data

Stored at the OS-specific data directory (`~/Library/Application Support/pliny/` on macOS, `~/.local/share/pliny/` on Linux). Override with `PLINY_DATA_DIR`.

## Tests

```bash
cargo test     # 95 tests — extractors, store, search, API, MCP, backup, import, feed
```

## License

MIT
