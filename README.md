# Pliny

**A local-first knowledge base that an AI agent can read and write safely.**

Send Pliny a URL and it extracts, stores, and indexes the content — articles,
tweets, GitHub repos, YouTube videos, Reddit threads, RSS feeds — alongside your
own notes. Every entry records **who put it there, where it came from, and
when**.

Single Rust binary. Local-first. No external dependencies.

> **Not a bookmark manager.** That market is served well and for free. Pliny is
> built to be written into by an agent as well as by you. See
> [docs/positioning.md](docs/positioning.md).

## The problem

Knowledge tools assume a human who reads and searches. They were not built for a
case that is now common: **an AI agent writes into your knowledge base**.

Once an agent writes, you cannot answer basic questions. Did I save this or did
the agent? Where did it come from? When?

Most tools answer: *we don't know — it is just text in the pile.*

## What each entry records

| Field | Meaning |
|---|---|
| `author` | who wrote it into the base — `human`, or `agent:<name>` for anything an agent saved |
| `source_url` | where it came from; empty for your own notes |
| `created_at` | when it was captured |
| `tags` | your tags and automatically derived ones |
| collection | which collection it belongs to, if any |

`author` is not decoration in practice: writes through MCP are recorded as
`agent:mcp`, so the dashboard can show **Agent · mcp** rather than claiming you
typed it.

## Four ways in

All four reach the same base.

```bash
pliny ingest <url>            # CLI — the verbs are listed under Usage, below
pliny mcp                     # MCP server on stdio, for a local agent
# POST /mcp                    # the same tools over HTTP, for a remote one
pliny serve                   # HTTP API + dashboard
```

The fourth is the Telegram bot; see [Telegram bot](#telegram-bot).

**MCP tools** (11): `search`, `ingest`, `note`, `get_entry`, `list_collections`,
`list_collection_entries`, `create_collection`, `add_to_collection`,
`remove_from_collection`, `delete_collection`, `star`.

**CLI**: 18 verbs, made to be scripted and run headless — capture, search,
`collections`, `star`, `random`, `on-this-day`, backup and restore. Two things it
does **not** have are deleting and editing an entry; that is `DELETE` and `PATCH`
on `/api/entry/:id`, or the dashboard.

## What it does today

- **Extraction** — Web (readability), X/Twitter (threads), GitHub (README), YouTube (captions), Reddit (comments)
- **Notes** — plain text, alongside URLs, in the same search
- **Hybrid search** — FTS5 full-text + 384-dim ONNX embeddings, fused with RRF
- **Collections** — group entries; available in the CLI, MCP, HTTP API and dashboard
- **Authorship** — every entry says whether a human or an agent put it there
- **MCP server** — AI agents read and write, over stdio or POST /mcp
- **Dashboard** — React + shadcn/ui, embedded in the binary, light/dark
- **Browser extension** — Chrome, Edge, Brave, Firefox
- **RSS monitor** — poll feeds, auto-ingest new posts
- **Importers** — browser bookmarks, Pocket, Raindrop
- **Telegram bot** — send a link, it is ingested
- **Rediscovery** — browse by month, star, `random`, `on-this-day`
- **Encrypted sync** — zero-knowledge backup to a server you control
- **Export** — markdown reading list

## Install

The source is **not published yet** — the repository is private — so there is
nothing to clone today. From a checkout:

```bash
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

# Organise
pliny collections                       # list them, with sizes
pliny collections new "Reading list"    # create
pliny collections add "Reading list" <id> [<id>...]
pliny collections remove "Reading list" <id>
pliny collections delete "Reading list" # entries stay in the library
pliny star <id> [<id>...]               # favourite; idempotent
pliny star --off <id>                   # remove the star

# Rediscover
pliny random                    # one random entry
pliny on-this-day               # captured on this day in earlier years

# Serve
pliny serve                     # dashboard + API on http://127.0.0.1:3131

The dashboard binds `127.0.0.1`. The API has **no authentication**, so publishing
it to a network is an explicit act: `PLINY_HOST=0.0.0.0`. A non-loopback bind logs
a warning naming what that exposes.

# For agents
pliny mcp                       # MCP server (stdio, for an agent on this machine)
# POST /mcp                     # MCP over HTTP (for an agent elsewhere) — same 11 tools

# Serve the dashboard
```

`collections` and `star` are **idempotent**, so they are safe to re-run from a
script. A bad id fails loudly with a non-zero exit rather than being skipped.

## Search

Search is hybrid: an FTS5 keyword leg and a vector leg, fused by reciprocal rank.
Without a model downloaded, it falls back to keyword search only.

The vector leg has **no relevance floor** — it returns the nearest entries in the
library whatever you type. So a query that matches nothing still returns results,
and the dashboard says so, above the list:

> 24 entries · no keyword match — closest by meaning

Every result reports whether the query's own words appear in it (`keyword_match`,
and `keyword_matches` as a count in the API). This is deliberate: a score
threshold was measured and rejected, because the best vector score for gibberish
was *higher* than for a real query, so a cut-off would keep the noise and drop the
real match.

```bash
pliny setup      # downloads all-MiniLM-L6-v2 (86MB ONNX)
pliny reindex    # rebuild embeddings after a schema or model change
```

Embeddings are stored in a plain SQLite table and searched with an exact scan.
The crate contains **zero `unsafe`** — `unsafe_code` is denied at the compiler
level, with no exceptions.

The model that produced the stored vectors is recorded. Comparing vectors from two
different models yields a number that looks like a relevance score and means
nothing, and both supported models are 384-dimensional, so the mismatch is
invisible in the data: set `PLINY_EMBED_MODEL` and Pliny falls back to keyword
search until `pliny reindex` rebuilds the vectors.

## Sync (optional)

Client-side encryption, so the server only ever holds ciphertext:

```bash
pliny account -p 'your password' you@example.com https://your-server
pliny backup  -p 'your password'   # encrypt, then upload
pliny restore -p 'your password'   # pull the latest backup
```

`-p/--password` is required by all three, or set `PLINY_SYNC_PASSWORD`. The
password is never stored: the encryption key is derived on this device from it and
a local salt, and only an auth key is sent.

## Telegram bot

```bash
PLINY_TELEGRAM_TOKEN=your-bot-token pliny serve
```

Send a URL to your bot → it is extracted and stored. Plain text becomes a note.

## Architecture

The layout, the units and the extractor contract are in `AGENTS.md`; the design
record — invariants, decisions and the reasons for them — is `SPEC.md`, which
wins wherever another document disagrees with it.

## Data

Stored at the OS-specific data directory (`~/Library/Application Support/pliny/` on macOS, `~/.local/share/pliny/` on Linux). Override with `PLINY_DATA_DIR`.

The database runs in WAL mode, so `pliny.db-wal` holds recent commits. Copying
`pliny.db` alone loses them; use `pliny backup`, which asks SQLite for a
consistent snapshot and is safe to run while the server is up.

## Tests

```bash
cargo test     # extractors, store, search, API, MCP, CLI, backup, import, feed
```

The suite reports its own count, and no document repeats it. This line used to
say "136 tests" while the suite ran 147 — and `AGENTS.md` pointed here as the
authority on the number, so the stale figure was the one an agent would read.

## License

MIT — see [`LICENSE`](LICENSE). The licence file is in the repository; the
repository itself is private for now.
