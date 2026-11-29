# SPEC — Pliny

The design record. **Highest authority in this repo**: where another document
disagrees with this one, this one wins. Update it in the same commit that changes
a decision.

## What it is

A personal knowledge engine. It captures a URL or a note into one local SQLite
database, makes it searchable by keyword and by meaning, and exposes it four
ways: a CLI, an HTTP API with an embedded dashboard, an MCP server for agents,
and a Telegram bot. Content is extracted on the machine; there is no service in
the middle.

One user, one database file, no accounts. It is deliberately not a team tool, a
browser-sync service, or a feed reader with unread state.

## Invariants

These are the properties that must hold. Each has a test or a measured check
behind it; the ones that do not are named in `PLAN.md`.

1. **One write path.** Every entry reaches the database through
   `Store::insert_with_embedding`. Nothing writes `entries` directly.
2. **The FTS index follows the table.** `entries_fts` is an external-content
   FTS5 table maintained by triggers, so a row and its index cannot disagree.
3. **Search input is data, never syntax.** A query is quoted into a literal FTS5
   expression. Punctuation-only input returns nothing; it never errors.
4. **Vectors record their producer.** `meta.embed_model` names the model that
   produced the stored vectors. A configured model that differs disables the
   vector leg rather than comparing two vector spaces.
5. **An unreadable sync config is never overwritten.** A `sync.json` that exists
   but cannot be parsed is reported as `corrupt` (with the path), not as "not
   configured", and `/api/sync/account` answers 409 rather than replacing it. That
   file holds the salt the existing backups were encrypted with; a fresh salt
   makes every one of them undecryptable with the password the user still has.
6. **Backup is a consistent snapshot.** `VACUUM INTO` under a read transaction,
   then client-side encryption. Reading the `.db` file is not a backup: the
   database is in WAL mode and uncheckpointed commits live in `pliny.db-wal`.
7. **Restore leaves no stale log, and takes effect immediately.** The new file is
   staged, `-wal`/`-shm` are removed, then a rename installs it. SQLite replays a
   WAL it finds beside a database, so leaving one would partially undo the restore.
   The running process must then reopen the database (`Store::reload`): a
   connection opened before the restore keeps answering from its own page cache
   with the data that was just overwritten, and its next checkpoint can write that
   stale snapshot back over the restored file. Measured without it: the file held
   3 rows, `/api/stats` said 4, and the dashboard reported the restore as successful.
8. **The zero-knowledge claim holds.** The client derives two keys from one
   password: an encryption key (random local salt) and an auth key (fixed domain
   salt). Only the auth key is sent. The server stores ciphertext and cannot
   derive the encryption key.
9. **The API has no authentication.** It binds `127.0.0.1` by default. Binding
   it anywhere else is an explicit act (`PLINY_HOST`) and logs what it exposes.
10. **Every surface enumerates the same sets.** A collection, a count, or a
   search result means the same thing in the CLI, the MCP tools, the HTTP API and
   the dashboard. One derivation feeds all four.
11. **A fact has one home.** The database filename appears in exactly one
    function; the snapshot logic in exactly one; the collection list in exactly
    one. Two implementations of one mechanism is how they drift.
12. **Actor identity is recorded.** `author` is `human` or `agent:mcp`. MCP
    writes are marked as such, so the column is not a constant.

## Decisions, and why

**The typed-connection graph was removed.** It stored `connect`/`synthesize`
edges and never traversed them: one-hop reads only, no recursive query, no
visited set, and the search never ranked on `derived_from` or `confidence`
(`confidence` was never read at all). Accumulate-and-never-consume is a column,
not a moat. Removed with its tools, routes, panels and the `deepseek_api_key`
setting. Do not reintroduce it without a consumer.

**One favourite flag, named "starred".** A link is *starred*, never *loved*.
`loved` was a second flag for the same intent; it was merged into `starred` and
the column dropped. A wish-list semantic is not what this is.

**Starred is a collection by construction.** The rail presents
`All · ★ Starred · <collections>`, but Starred is the `starred` column, not a row
of `collections` — so it cannot be renamed or deleted and there is nothing to keep
in sync. `Store::list_all_collections` is the single place that presents it, and
all four surfaces read that. An earlier split had the dashboard showing three
collections where the CLI, MCP and API showed two.

**Search is hybrid RRF, and the vector leg must RECALL.** Fusion must be able to
return a semantic hit with no keyword overlap; an implementation that builds its
result set from the keyword list alone only ever re-ranks. `hybrid_keeps_vector_only_hits`
is the regression guard.

**There is no similarity floor, and the reason is measured.** A query matching
nothing still returns its nearest neighbours, because the vector leg has no
relevance floor. Measured on a six-entry library: `zzzqqqxyz` returned all six.
A floor is *not* the fix — the best vector score for that gibberish (+0.1408) was
higher than for a legitimate query (+0.0889, `rust async`), so an absolute
threshold would keep the noise and drop the real match. Instead every result
carries `keyword_match`, and the count is reported as `keyword_matches`, so a
surface can say "no keyword match — closest by meaning" rather than implying
relevance it cannot establish. `examples/sim_probe.rs` re-derives the numbers.

**The multilingual model is opt-in, and it was measured.** `PLINY_EMBED_MODEL`
selects a second ONNX model. It is not a swap-in win: cross-lingual separation
failed its target, and it scored *worse* than the English model on the English
control. The default stays `all-MiniLM-L6-v2`. Running the probe lives in
`examples/lang_probe.rs`.

**Extraction never depends on a third-party API, and enrichment is optional.**
Every extractor implements `can_handle(url)`, `extract(client, url)` — which
always works from the page itself (og:meta, raw README, oembed) — and
`enrich(client, entry)`, which is best-effort and silent on failure (fxtwitter,
the GitHub API, captions). A capture must succeed when every enrichment service
is down, so an extractor that can only work via an API is not acceptable.

**Dedup keys on the id, or on a non-empty `source_url`.** Notes have no URL, so
the second clause must skip empty values or every note after the first is a
duplicate. Note ids include a millisecond and are unique per write, so a repeated
note duplicates by design; `ingest` is idempotent and reports "already saved".

**A dropping column is a migration, and the index goes first.** SQLite refuses
`DROP COLUMN` while an index references the column. Dead columns are removed as a
class, not one at a time (`loved`, `derived_from`, `confidence`, `archived`,
`auto_tags`).

**`build.rs` FAILS when the UI build fails.** It asserts the exit status and that
`ui/dist/index.html` exists, so a broken dashboard cannot ship inside a green
binary. This paragraph used to say the opposite — that a warning was left in place
deliberately — after that decision was reversed, which its own header forbids.
Falsified the way the canon requires: break the UI build and `cargo build` exits
101; restore it and it exits 0. A warning nobody reads is not a gate.

## Surfaces

| Surface | Entry | Tools / verbs |
| --- | --- | --- |
| CLI | `pliny <verb>` | 18 verbs |
| HTTP API | `pliny serve` | `/api/*`, embedded SPA |
| MCP | `pliny mcp` (stdio) and `POST /mcp` (HTTP) | 11 tools, one JSON-RPC dispatcher |
| Telegram | `pliny serve` + `PLINY_TELEGRAM_TOKEN` | bot |

Adding a feature to one surface means adding it to the others in the same change.
The CLI and MCP have no other way to reach it. **Declared exception: `pliny
revalidate` is CLI-only by design** — it is an owner maintenance verb that reads
and reports, not an entry feature, and giving it an API would invite a client to
treat a receipt as a live mirror.

**Every tool an MCP surface advertises must be CALLED by a test on each
transport.** A `tools/list` assertion proves presence, not function: `ingest`
panicked on every call — `Cannot start a runtime from within a runtime` — for as
long as the suite checked only the list and called only `note` and `search`.

## The document set

The canon's six (`brs`, `conventions/documents.md`), and what each owns:

| Document | Reader | Changes when |
| --- | --- | --- |
| `README.md` | a stranger | the entry point changes |
| `AGENTS.md` | an agent working here | a rule or the layout changes; under 20,000 chars |
| `SPEC.md` (this file) | someone changing the design | a decision changes |
| `PLAN.md` | the next session | every session |
| `out/REPORT-<date>.md` | the owner, weekly | every session that changes code |
| `docs/` | someone going deep | as produced |

`docs/` is the deep tier, below this file. `positioning.md` is canonical for what
the product is for and who it is for; the rest are the commercial and operational
picture. A fact has ONE home — where another document repeats one, it is a
duplicate to delete, not redundancy.

## Related documents

- `AGENTS.md` — working rules, layout, the gate.
- `out/archive/architecture-2026-10-31.md` — ARCHIVED. A system overview and an
  open-core commercial model for a hosted service that was never built. Kept as a
  dated record; it is not a description of this program.
- `docs/positioning.md` — what the product is for, and what was cut.
- `docs/self-hosting.md` — the always-on instance and its traps.
- `docs/memory.md` — a deferred design note, not a commitment.