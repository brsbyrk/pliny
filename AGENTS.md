# AGENTS.md — Pliny

> House rules: see the `brs` canon, `AGENT.md`. This file states ONLY what is true HERE.
> Design record: `SPEC.md` (highest authority). Work plan: `PLAN.md`.
> Keep this file under **20,000 characters** — above that the harness truncates it and an
> agent never sees the middle. Check with `wc -c AGENTS.md`, never with a line count.

## What this is

A personal knowledge engine: one local SQLite database, a CLI, an HTTP API with an
embedded dashboard, an MCP server, and a Telegram bot. Rust backend, React SPA
embedded in the binary via `rust-embed`.

## Where work happens

Development runs on the always-on box, like every other project in `~/workspace`:

```
brs@192.168.1.106:~/workspace/pliny    the canonical checkout
/Users/baris/Workspace/pliny           a mirror on the Mac, not the source of truth
```

**Call `cargo` by path over ssh.** A non-interactive `ssh` session does not have
`~/.cargo/bin` on `PATH`, so a bare `cargo` exits 127 — and inside a deploy
script that failure is easy to miss while the rest of the script reports success.
`node` and `npm` are on `PATH` and fine.

```sh
ssh brs@192.168.1.106 'cd ~/workspace/pliny && ~/.cargo/bin/cargo test --all-features'
```

The canon is cloned there too (`~/workspace/brs`), so the last gate step runs on
the box as written. Verified: `check.sh` exits 0, "4 canon files match (rust)".

**This checkout is ALSO the deployment.** The systemd user unit `pliny` runs
`~/workspace/pliny/target/release/pliny` with `PLINY_DATA_DIR=/data/pliny`, so an
uncommitted experiment in this tree is one `systemctl --user restart pliny` away
from serving 2,580 real entries. Three rules follow:

- Pull only `main` commits that are green in CI (`git pull --ff-only`).
- Build `--release` and restart only from a CLEAN tree: `git status --porcelain`
  must print nothing.
- Interactive work (the dashboard, the sync flow) runs
  `./target/debug/pliny serve` on a free port with a scratch `PLINY_DATA_DIR` —
  never port 3131, never `/data/pliny`.

## Verification gate

Run all of it before any push. Read exit codes — never a grep over the output.
These are the canon's commands (`conventions/rust.md`), which are stricter than a
plain `cargo clippy`: `--all-targets` is what lints the test crates.

```sh
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cd ui && npx tsc --noEmit && npm run build   # config diagnostics, then the real build
cd browser-ext && npm run lint && npm test   # live section SKIPS unless PLINY_TEST_SERVER names a server
```

`cargo test` with no filter is the gate. A single `cargo test <name>` proves
nothing about the rest. **No document states a test count** — the suite reports
its own. `README.md` used to carry one, it had drifted to "136 tests" against a
real 147, and this file pointed at it as the authority.

**`tsc -b` and `tsc --noEmit` do different jobs, so the gate runs both.** `tsc -b`
reads the REFERENCED project configs and type-checks them; it never reports a
diagnostic against the root solution file. `tsc --noEmit` over that file type-checks
nothing (it has `files: []`) but DOES report configuration problems — which is how a
deprecated `baseUrl` (TS5101, fatal in TypeScript 7) sat invisible while every build
passed. Neither command covers the other.

**The extension's live section WRITES an entry, so it is opt-in.** It used to
default to `localhost:3131`; on the development box that port is the production
service reading `/data/pliny`, so a bare `npm test` put an "Example Domain" entry
into the owner's real knowledge base. Now it skips unless `PLINY_TEST_SERVER`
names a target. To run it for real against throwaway data:

```sh
PLINY_PORT=3241 PLINY_DATA_DIR=$(mktemp -d) ./target/debug/pliny serve &
cd browser-ext && PLINY_TEST_SERVER=http://127.0.0.1:3241 npm test
```

CI sets the variable itself, and its guard fails the run if the section skips.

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
  mcp/               MCP server: one dispatcher, two transports (stdio and POST /mcp)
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
docs/                deep notes: positioning, self-hosting, memory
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
- The `pliny` systemd **user** unit on the box — it holds the deploy's env itself
  (`PLINY_DATA_DIR`, `PLINY_MODEL_DIR`, `PLINY_PORT`, `PLINY_HOST`). There is no
  separate `pliny-env` unit; that name appears nowhere else.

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
  `~/workspace/brs/scripts/check.sh ~/workspace/pliny` on the box, or
  `~/Workspace/brs/scripts/check.sh ~/Workspace/pliny` on the Mac mirror.
- **Tests carry the lint allow-list themselves.** The crate-level test exemption
  does not reach `tests/`, which are separate crates; each root needs
  `#![allow(clippy::unwrap_used, clippy::panic, reason = "...")]`.
