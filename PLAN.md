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
- **The agent surface is declared, not ad hoc.** `src/agent/mod.rs` declares all
  eleven operations as avlu capabilities and three scopes — `reader` (the four
  observing ones, `Read` only), `editor` (reads plus the six writes), `admin`
  (adds `delete_collection`). Handlers delegate to the existing `McpServer` tool
  methods, so the fenced path and the MCP path cannot drift apart. Eight tests in
  `tests/agent_surface.rs`, and each one asserts what the fence PREVENTS: a reader
  naming `note`, a granted name without its effect class, an undeclared
  capability, a writer reaching `delete_collection`, and a write that returns a
  plan without running (proved by reading `list_collections` back through the
  fence, before and after `approve`).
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
- **`tools/call ingest` answers on both transports.** `tool_ingest` blocked on
  the runtime that was already driving it, so every call panicked
  (`Cannot start a runtime from within a runtime`): over stdio the server died,
  over `POST /mcp` the connection dropped. The dispatcher is async now and awaits
  the extractor. Guards, both seen red:
  `an_ingest_over_mcp_stores_the_page_and_attributes_it_to_the_agent` (stdio: the
  reply was missing entirely) and `mcp_over_http_ingests_a_page_and_returns_it`
  (HTTP: panic at the old `block_on` line). Deployed 2026-11-28 (`1335ae4`): the
  running binary was built at 14:33:11Z and started at 14:33:21Z; a 404 URL over
  `POST /mcp` answers HTTP 200 `Could not extract` with no panic, and a real
  ingest through the deployed release binary on a scratch store stored
  `example.com`, found it by search and recorded `author = agent:mcp`.
- **Phase 0 is measured: Pliny holds receipts, not evidence.** Three reviewed
  items were ingested through `POST /mcp` and read back. Web: the page is stored
  (5,320 chars; 5,633 on re-extract today), but 12 of the 13 numbers the note
  took from the paper are absent and 0 of 63 table rows survive. Video: the
  transcript is 10,432 chars in the dir and 0 in Pliny — `timedtext` answered
  200 with zero bytes on six URL variants — and the entry had shown an empty
  `Transcript:` heading; it now says `[No transcript available]`. Guards, both
  seen red: `an_empty_caption_body_is_not_a_transcript`,
  `a_player_response_with_trailing_script_still_parses`. X: the tweet is stored
  (232 chars); its article was unreadable at review and still is. Two entries in
  the base are now `agent:mcp`.
- **Phase 1 exists and its change claim is narrowed.** `content_hash` (SHA-256 of
  the whitespace-normalised text) is written by the single write path, nullable,
  never backfilled, never rewritten by an edit; `pliny revalidate` reports
  same / differs / gone / edited / failed and prints the first differing line
  pair for `differs`. Measured on 20 entries: 8 same, 7 differ (3 caused by our
  own extractor fix, 4 by README churn), 2 gone, 3 failed (Reddit refused 3 of 4
  fetches from the box). Read-only, and CLI-only by declaration in `SPEC.md`.
- **The template is adopted.** Two items, two analysts that never saw the hand notes:
  the paper run reproduced the hand note's bottom line and every one of its six
  limits, and added four it had missed (the benchmark's shape and threshold, the
  study's AI-assistance confound, prior art, the missing docs). The X run stopped
  at "nothing changes today" where the hand note had reviewed the subject — a
  rule clash with the `link-review` skill, not a summary. Three amendments
  followed: STEP 0, SOURCE extended to media, "the item dir is a capture, not a
  mirror". Outputs in `out/phase2-2026-11-29/`.
- **A video entry now carries its transcript.** The player request is made as a
  caption-capable client carrying the page's visitor id; the tracks are fetched as
  `json3`. Measured: 665 / 19 / 169 cues on three videos, and an ingest that
  stored 10,494 characters whose wording matches the item dir's own
  `transcript.txt`. No PO token, no JavaScript runtime, no new dependency. The
  English-only rule is deliberate: a Short listed 20 auto-generated tracks with
  Bengali first.
- **The Hermes client speaks MCP to `POST /mcp`.** `mcp_servers.pliny` is a URL
  entry with `enabled: true`; `command` and `args` were unset, so the ssh stdio
  bridge is out of the config. `hermes mcp test pliny` connected in 646 ms and
  listed 11 tools, and a fresh session called `mcp__pliny__search` and got a real
  entry id — the only proof that an agent's toolset loads. `~/bin/pliny-mcp` on
  the box is now unused; it was kept, not deleted.
- **A Telegram poll failure says what the API said, and a command never becomes a
  note.** The poll logged `Telegram API returned ok=false` and dropped
  `error_code`/`description`, so the failures logged since 2026-11-26 were
  undiagnosable; `/status` had been stored as a note once. Both calls now format
  the code and the reason, the Bot API origin is a field (`API_BASE`) so the
  failure path is testable, and `is_bot_command` ignores Telegram's own command
  syntax while leaving `/r/rust` as content. Guards, both seen red:
  `a_failed_poll_names_the_api_reason` (mutation dropped code and reason) and
  `a_bot_command_is_not_stored_as_a_note` (guard disabled → the command became an
  entry). Deployed 2026-11-29 (`f6c26da`): a competing `getUpdates` — run
  deliberately to exercise the path — produced the first legible failure in this
  log: `Telegram getUpdates failed: error_code 409, Conflict: terminated by other
  getUpdates request`. The bot recovered on the next poll (0 errors after).
- **No test asserts nothing.** Two placeholders in the extractor suites
  (`github_extractor::extract_readme_from_main`,
  `reddit_extractor::extract_post_with_comments`) registered an httpmock server
  the extractor never calls and asserted nothing — they were 2 of 154. Deleted
  2026-11-28: the extractors fetch fixed hosts, so a mock cannot intercept them
  without a base-URL seam, which is not worth a refactor for two tests. 152
  tests, each with an assertion.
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

Not proven: see `Unverified` in `out/REPORT-2026-11-28.md`.

## Next, numbered

1. **Phase 3 — the loop in use** for one week. The clock starts on the next real
   link: capture, evidence, the amended template, file with the item dir cited.
   It runs in the background of everything else; the gate is that no note is
   written without its `brs@192.168.1.106:/data/extract/<item>/` line.
2. **A similarity floor for the vector leg.** Measured harmful on the only data
   we have: gibberish scored +0.1408 against a real query's +0.0889. —
   recommendation: **skip**; `keyword_matches` gives the honesty a floor would
   pretend to give. Revisit with a labelled corpus.
3. **`rated/` feedback loop** — nothing consumes a rating today. —
   recommendation: **skip**, the same write-only shape as the removed graph.
4. **A ratatui CLI mirroring the dashboard.** Deferred by the owner. —
   recommendation: **skip until asked**; the CLI verbs cover the surface and a
   TUI is a second UI to keep honest.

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
