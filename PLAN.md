# PLAN — Pliny

Live document. Edit it as work lands. A stale status IS the defect.

## Objective

Keep the knowledge engine correct, small, and usable by one person and by agents.
The priority is that every claim the product makes about a stored entry is true:
what a search returned, what a backup contains, who wrote it, and which surface
you asked. Feature growth is explicitly not the goal — the typed-connection graph
was removed for lacking a consumer, and `docs/positioning.md` records what was cut
and why.

## Where it stands

Proven by a green gate and by tests that have been seen to fail:

- **Search treats input as data.** `AND`, `"`, `*`, `NOT`, `NEAR(` and five
  others no longer answer HTTP 500. Guard: `hostile_query_text_is_data_not_syntax`.
- **Search says how much matched.** `keyword_match` per hit and `keyword_matches`
  in the payload. Guard: `hybrid_keeps_vector_only_hits` (falsified by mutating
  the vector-only path).
- **Backups contain WAL-resident rows.** Guard:
  `a_snapshot_taken_while_the_store_is_open_has_every_row` (falsified).
- **Restore leaves no stale WAL.** Guard:
  `installing_a_database_leaves_no_stale_wal` (falsified).
- **One implementation per mechanism.** `store::vacuum_into`, `config::db_path`,
  `Store::list_all_collections`.
- **All four surfaces agree** on the collection list.
- **CLI and MCP have tests** (`tests/cli.rs`, `tests/mcp.rs`) driving the real
  binary over the real protocol.
- **The API binds loopback** unless `PLINY_HOST` says otherwise; a non-loopback
  bind logs what it exposes. The server's unit sets it explicitly.
- **The crate is edition 2024** with `rust-version = "1.87"`, in step with
  `clippy.toml`'s `msrv`. Nothing source-breaking was needed; verified at runtime
  that the tightened temporary scopes did not disturb the store's single lock
  (40 concurrent requests, 40/40) or restart persistence.
- **A failed dashboard build fails the build.** `build.rs` used to warn and carry
  on, which is how a stale UI shipped in a green binary. Falsified: broken UI ->
  `cargo build` exits 101; healthy -> 0.
- **The four `/api/sync/*` endpoints have tests** (`tests/api.rs`, 9 of them),
  driven through the router against a hand-written sync server that hands back
  what was actually uploaded. They run on a FILE-backed store, because
  `/api/sync/backup` snapshots `config::db_path(&data_dir)` and an in-memory one
  would back up nothing while every assertion passed. Falsified: reintroducing
  the old raw-copy snapshot inside `snapshot()` makes the round trip restore
  **0 rows instead of 4**. Also pinned: the upload is ciphertext, not a raw
  database (a raw one starts with `SQLite format 3`); 7-character passwords are
  rejected and 8 accepted; a failed signup leaves no `sync.json`; the email is
  lowercased and a trailing `/` trimmed.
- **An unreadable sync config cannot be silently replaced.** `sync_status` reports
  `ready` / `unconfigured` / `corrupt` (with the file path) rather than a bool, and
  `/api/sync/account` answers **409** instead of overwriting a config that exists
  but will not parse — that file still holds the salt the existing backups were
  encrypted with. Falsified both ways: removing the guard turns the refusal into a
  **200**, and relabelling corrupt as `unconfigured` fails the status test.
- **A restore takes effect without a restart.** `sync_restore` replaces the
  database file, so the running process reopens it (`Store::reload`) before it
  answers. Found by driving the real dashboard: the file held 3 rows, `/api/stats`
  said 4, and the panel reported "Restored". Falsified: with the reload removed,
  `sync_restore_takes_effect_without_a_restart` fails **4 vs 3**. Verified live:
  the header count went 4 → 3 with no restart, and `/api/stats` and the file agree.
- **CI runs the gate** on `main` and on pull requests
  (`.github/workflows/gate.yml`), including a runtime step that starts the real
  binary so the extension's live section runs rather than skipping. Green on the
  commit that added it and on the one after.

- **The always-on box serves the LAN dashboard**, and it opts in explicitly:
  `PLINY_HOST=0.0.0.0` in its unit. Deployed 2026-10-14 after 19 commits and
  verified from the LAN address, with the 8 previously-failing queries confirmed
  green there.
- **The canon is applied**, config and documents: `check.sh` exits 0 against
  `63d1fb2`, and `SPEC.md`, `AGENTS.md`, `PLAN.md` and the report all exist.
- **The served dashboard is verified fresh**, not assumed: `npm ci`, rebuild, and
  the bundle must contain a string only the new build introduces. The deploy that
  shipped a stale UI is why this check exists.

Not proven: see `Unverified` in `out/REPORT-2026-10-14.md`.

## Next, numbered

1. **A ratatui CLI mirroring the dashboard.** Deferred by the owner ("do it
   later"). — recommendation: **skip until asked**, the CLI verbs already cover
   the surface and a TUI is a second UI to keep honest.
2. **A similarity floor for the vector leg.** Measured to be harmful on the only
   data we have: gibberish scored +0.1408 against a real query's +0.0889. —
   recommendation: **skip**; `keyword_matches` gives the honesty a floor would be
   pretending to give. Revisit with a labelled corpus, not with an intuition.
3. **`rated/` feedback loop** — nothing consumes a rating today. —
   recommendation: **skip**, it is the same write-only shape as the removed graph.
4. **Agent workflow** — how a link becomes a note. `docs/agent-workflow.md` carries the procedure,
   the template prompt and four phases, each with a falsifier; only Phase 1 (receipt expiry) is code.
   — recommendation: **do Phase 0 next.** It is an hour, and it decides where the evidence lives:
   Pliny or `/data/extract`.

## Open items

- **The API has no authentication and no CORS.** Binding is explicit, so this is
  a deployment decision, not a defect. — default: loopback stays the default
  forever; anything public goes behind an authenticating proxy.
- **`build.rs` only warns when the UI build fails**, so a green build can serve
  an empty dashboard. — CLOSED 2026-10-30: it does not warn any more. `build.rs`
  asserts the effect and `.expect`s, so a broken UI build exits non-zero
  (falsified: broken UI → `cargo build` exits 101). This entry was stale — it
  contradicted the Proven list above — which is the whole reason a report now
  carries an `Unverified` section instead of a list that outlives its truth.

## How to verify

Same gate as `AGENTS.md`, plus the canon check:

```sh
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cd ui && npm run build
cd browser-ext && npm run lint && npm test
~/Workspace/brs/scripts/check.sh ~/Workspace/pliny
```

## Reports

Session reports live in `out/REPORT-<date>.md`. See the `brs` canon,
`conventions/documents.md`, for the five required sections.
