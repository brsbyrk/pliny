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

1. **Add tests for `/api/sync/*`.** The backup/restore paths are covered, the
   four HTTP endpoints that drive them are not, and one of them (`sync_backup`)
   changed this session. — recommendation: **do it**, it is the last untested
   surface and the change was recent.
2. **Make `build.rs` fail when the UI build fails.** It merely warns, so a stale
   `ui/dist` ships inside a green binary — which is exactly what happened on the
   first deploy. Left alone for now because making it fatal changes build
   behaviour on both machines. — recommendation: **do it**, the deploy cost is
   one `npm ci` and the silence is how a wrong dashboard reaches the owner.
3. **Put the extension's lint and e2e in CI.** They are in the gate now, so they
   run when a person runs the gate — nothing runs them automatically, and the
   lint was red for an unknown length of time before this session. —
   recommendation: **do it**, a gate that depends on remembering is the same
   shape as the deploy that shipped a stale UI.
4. **A ratatui CLI mirroring the dashboard.** Deferred by the owner ("do it
   later"). — recommendation: **skip until asked**, the CLI verbs already cover
   the surface and a TUI is a second UI to keep honest.
5. **A similarity floor for the vector leg.** Measured to be harmful on the only
   data we have: gibberish scored +0.1408 against a real query's +0.0889. —
   recommendation: **skip**; `keyword_matches` gives the honesty a floor would be
   pretending to give. Revisit with a labelled corpus, not with an intuition.
6. **`rated/` feedback loop** — nothing consumes a rating today. —
   recommendation: **skip**, it is the same write-only shape as the removed graph.

## Open items

- **The API has no authentication and no CORS.** Binding is explicit, so this is
  a deployment decision, not a defect. — default: loopback stays the default
  forever; anything public goes behind an authenticating proxy.
- **`build.rs` only warns when the UI build fails**, so a green build can serve
  an empty dashboard. — default: leave it; making it fatal changes both machines.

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
