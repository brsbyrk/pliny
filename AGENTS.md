# AGENTS.md — Pliny

> House rules: see the `brs` canon, `AGENT.md`. This file states ONLY what is true HERE.
> Design record: `SPEC.md` (highest authority). Work plan: `PLAN.md`.
> Keep this file under **20,000 characters** — above that the harness truncates it and an
> agent never sees the middle. Check with `wc -c AGENTS.md`, never with a line count.

## What this is

A personal knowledge engine: one local SQLite database, a CLI, an HTTP API with an
embedded dashboard, an MCP server, and a Telegram bot. Rust backend, React SPA
embedded in the binary via `rust-embed`.

## Verification gate

Run all of it before any push. Read exit codes — never a grep over the output.
These are the canon's commands (`conventions/rust.md`), which are stricter than a
plain `cargo clippy`: `--all-targets` is what lints the test crates.

```sh
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cd ui && npx tsc --noEmit && npm run build   # config diagnostics, then the real build
cd browser-ext && npm run lint && npm test   # the extension ships too
```

`cargo test` with no filter is the gate. A single `cargo test <name>` proves
nothing about the rest. The current test count lives in `README.md` — do not
repeat it here, or the two will disagree.

**`tsc -b` and `tsc --noEmit` do different jobs, so the gate runs both.** `tsc -b`
reads the REFERENCED project configs and type-checks them; it never reports a
diagnostic against the root solution file. `tsc --noEmit` over that file type-checks
nothing (it has `files: []`) but DOES report configuration problems — which is how a
deprecated `baseUrl` (TS5101, fatal in TypeScript 7) sat invisible while every build
passed. Neither command covers the other.

**Every surface in the gate, or it rots.** `browser-ext/` is a shipped surface
(Chrome, Edge, Brave, Firefox) with its own `oxlint` and an e2e suite, and it was
in NO gate and NO doc: its lint was failing with two real errors and nothing ever
reported it. **A surface the gate cannot see is a surface nobody checks.**

**`cargo build` can skip a same-second edit** (`Finished in 0.37s`, no
`Compiling` line). `touch` the file first, or confirm a `Compiling` line.

## Layout

```
src/
  core/              Entry, EntryId, SourceType, Author, Extractor trait
  extractors/        web, x, youtube, github, reddit — ordered registry
  store/             SQLite (WAL), FTS5, embeddings, collections, schema + migrations
  search/            FTS5 query building, the ONNX embedder, RRF fusion
  mcp/               MCP stdio server — the tool set is listed in SPEC.md
  feed/              RSS/Atom monitor
  import/            browser, Pocket, Raindrop export parsers
  message_source/    Telegram bot, trait-based
  backup/            zero-knowledge sync client + crypto
  server/            Axum HTTP, API routes, embedded SPA fallback
  commands.rs        CLI implementations (BINARY ONLY — see below)
  config.rs          every env var and default; `db_path` names the DB file
  setup.rs           ONNX model download
browser-ext/         the browser extension (Chromium + Firefox); own lint + e2e
ui/
  src/App.tsx        the whole dashboard
  src/components/ui/ shadcn primitives — generated, do not hand-edit
  src/components/    ContentBody (markdown/HTML rendering)
tests/               api, cli, mcp, backup, import, feed, extractors
examples/            lang_probe, sim_probe — measurement instruments, keep them
docs/                deep notes: architecture, positioning, self-hosting, memory
out/                 session reports and scratch; `out/REPORT-<date>.md` has five sections
```

**`src/commands.rs` is binary-only.** It is `mod commands;` in `main.rs`, not in
`lib.rs`, so `crate::commands::*` fails from library code. A helper both the CLI
and the library need goes in the library (`src/setup.rs` is the precedent).

## Do not touch

- `ui/src/components/ui/*` — shadcn output. Regenerate with the CLI; hand edits
  are lost on the next `shadcn add`.
- `ui/dist/`, `target/`, `out/wt-*` — build output, gitignored.
- `/data/pliny` on the server — live data. Use the CLI, not `sqlite3` by hand.
- The `pliny-env` systemd unit — it holds the deploy's env; edit it on the box.

## Rules that bite here

- **One derivation per mechanism.** The DB filename, the backup snapshot, and the
  collection list each have exactly one implementation. Adding a second is how
  the CLI silently lost WAL-resident rows, and how the dashboard showed a
  collection the CLI could not see.
- **All four surfaces, or say you skipped one.** A feature reachable in the API
  and not in the CLI/MCP is half a feature.
- **SQLite sidecars APPEND to the name**: `pliny.db-wal`, not
  `with_extension("wal")` (which yields `pliny.wal`, a file SQLite never
  touches).
- **A guard is not evidence until it has been seen red.** Revert the fix, watch
  the test fail, restore. Two guards here passed with their fix removed.
- **`rm -rf` with an unresolved variable or glob is blocked.** Resolve paths
  literally.
- **Push only after the gate is green, and verify the push landed** — this
  branch has lost its upstream tracking once, and `git push` then produced a
  hint instead of a push. Confirm with `git ls-remote origin main` against
  `git rev-parse HEAD`.
- **A guard is not evidence until it has been seen red.** Revert the fix, watch
  the test fail for the right reason, restore. Two guards here passed with their
  fix removed — one because it asserted on a path the code never touched, one
  because the store had been closed and the file it checked was already gone.

## House-rule exceptions

- **The canon's `Cargo.lints.toml` snippet IS adopted** (lints `deny`, 246 sites
  documented). It is a paste-in block, so `sync.sh` never copies or checks it —
  do not re-paste it expecting a clean gate.
- **`ui/dist/` must exist before `cargo clippy`/`cargo build`.** `RustEmbed`
  fails on a missing directory and emits no lint output at all, so a fresh
  worktree needs `cd ui && npm ci && npm run build` first.
- **Canon-synced config must be re-checked** after any canon change:
  `~/Workspace/brs/scripts/check.sh ~/Workspace/pliny`.
- **Tests carry the lint allow-list themselves.** The crate-level test exemption
  does not reach `tests/`, which are separate crates; each root needs
  `#![allow(clippy::unwrap_used, clippy::panic, reason = "...")]`.
