# Self-hosting Pliny on a local server

How Pliny runs on the home server, and how to operate it. This is separate from
Pliny is deployed by running it yourself, as described here. There is no hosted
service, no landing page to publish and no managed sync server — an earlier plan
along those lines is archived in `out/archive/` and is not a path we support.
server.

## Where things live

| Thing | Path |
|---|---|
| Source (also the dev clone) | `~/workspace/pliny` on `brs@192.168.1.106` |
| Database + model | `/data/pliny` (`PLINY_DATA_DIR`), model at `/data/pliny/models` |
| Service unit | `~/.config/systemd/user/pliny.service` |
| Dashboard + API | `http://192.168.1.106:3131` |

The data lives under `/data`, not `$HOME`, so it survives a home-directory wipe
and sits with the other services. `/data` is data only; repos live in
`~/workspace`.

## Service

Runs as a **user** systemd unit, not a system one — the box has no passwordless
sudo.

```bash
systemctl --user status pliny      # state
systemctl --user restart pliny     # after a rebuild
journalctl --user -u pliny -f      # live log
```

`loginctl show-user brs | grep Linger` must report `Linger=yes`. Without linger,
the service is killed the moment the last SSH session closes — it would look
fine in testing and be dead overnight.

```bash
loginctl enable-linger brs         # works without sudo
```

## Build and deploy a change

```bash
cd ~/workspace/pliny && git pull --ff-only
cd ui && npm ci && cd ..           # unconditional -- see the trap below
~/.cargo/bin/cargo build --release
systemctl --user restart pliny
# then verify what is SERVED, not what you built:
curl -s http://127.0.0.1:3131/ | grep -o '/assets/[^"]*'   # asset hash must change
```

### Trap: a stale UI is shipped silently, and "node_modules exists" does not catch it

`build.rs` runs the frontend build and used to print only a **warning** if it
failed, so the Rust build succeeded anyway and the binary embedded whatever
`ui/dist` last held. **That is fixed: it now asserts the build's exit status and
that `ui/dist/index.html` exists, so a broken dashboard fails `cargo build`.**
The trap below is kept because the second half — "the directory exists" proving
nothing — is still the reason to check the artifact rather than trust the build.

Measured 2026-10-14, and the shape of it matters: the deploy step guarded with
`[ -d ui/node_modules ]`, which PASSED — the directory was there — while the
install predated the shadcn work and `tsc` failed with
`Cannot find module 'radix-ui'` on every new primitive. The release build printed
`warning: pliny@0.1.0: UI build failed with status: exit status: 2` and finished
normally, so the server served the OLD dashboard.
**The question that matters is not whether the directory exists but whether it
matches the lockfile.**

- Run `npm ci` **unconditionally** on every deploy. It is cheap and it is the
  only thing that makes the install current.
- The build now fails loudly on its own. Still check the artifact: the bundle the
  server is actually serving must contain a string that only the new build has.
  A rebuild that never got restarted looks exactly like a successful deploy.

```bash
# verify the dashboard that is actually being served, not the one you built
ASSET=$(curl -s http://127.0.0.1:3131/ | grep -o '/assets/[^"]*\.js' | head -1)
curl -s "http://127.0.0.1:3131$ASSET" | grep -c "<a string the new build introduces>"
```

### Trap: `cargo` is not on PATH over SSH

Non-interactive SSH does not read the shell profile, so use the full path
(`~/.cargo/bin/cargo`) or `bash -lc`.

## Exposure

The dashboard binds **`127.0.0.1`** unless told otherwise. The API has no
authentication, so binding it anywhere else publishes the whole knowledge base —
read, write and delete — to everyone who can reach the port.

This server is reached over the LAN, so its unit opts in explicitly:

```ini
Environment=PLINY_HOST=0.0.0.0
```

On startup a non-loopback bind logs the address together with a warning naming
the consequence. Keep the default on a laptop that joins untrusted networks, or
put an authenticating reverse proxy in front.

## Environment

`PLINY_DATA_DIR` and `PLINY_MODEL_DIR` are set in two places, and they must agree:

1. `~/.config/systemd/user/pliny.service` — for the service.
2. `~/.profile` — for the CLI in a login shell.

`PLINY_HOST` belongs **only** in the unit. The CLI does not serve anything, and
`PLINY_EMBED_MODEL` changes which vectors are written — see "Embedding models"
below before setting it.

Put them in `~/.profile`, **not** at the end of `~/.bashrc`. Ubuntu's `.bashrc`
returns early when the shell is not interactive, so exports appended there never
run for `ssh host 'command'` or `bash -lc`. Symptom: the CLI silently creates a
second, empty database at `~/.local/share/pliny/` while the service keeps writing
to `/data/pliny`.

## Operating

```bash
pliny stats                       # CLI, sees the same DB as the service
pliny ingest <url>
pliny search "how does RRF work"
pliny revalidate --limit 20       # re-check captured URLs: same / changed / gone
pliny mcp                         # MCP server for AI agents (stdio; POST /mcp has the same tools)
```

`sqlite3` is **not installed** on the server. Inspect the database with Python:

```bash
python3 -c "import sqlite3;c=sqlite3.connect('/data/pliny/pliny.db');print(c.execute('SELECT COUNT(*) FROM entries').fetchone())"
```

## Backups

`pliny backup` uploads an encrypted snapshot to the sync server. It is safe while
the service runs: it asks SQLite for a consistent copy under a read transaction,
so the snapshot includes commits still sitting in the write-ahead log.

Copying `/data/pliny/pliny.db` by hand is **not** safe, for two reasons. The
database runs in WAL mode, so recent commits live in `pliny.db-wal` and a copy of
the `.db` alone is missing them — this is silent, and the copy still opens and
looks fine. Copying a file mid-write also captures a torn state. Copy all three
files (`pliny.db`, `pliny.db-wal`, `pliny.db-shm`), or stop the service first.

A restore removes the sidecars before it installs the new file. SQLite replays a
write-ahead log it finds beside a database, so leaving them would let the
database being replaced partially undo the restore.

## Embedding models

The default model is `all-MiniLM-L6-v2`, an English model. `PLINY_EMBED_MODEL`
selects another one, for example the multilingual
`paraphrase-multilingual-MiniLM-L12-v2`.

Changing it does **not** re-embed anything, and the two models place text in
different spaces — both are 384-dimensional, so nothing about the data reveals
the mismatch. Vectors from one model compared against the other produce a number
that looks like a relevance score and means nothing.

Pliny therefore records which model produced the stored vectors and refuses the
embedder when the configured model differs, logging the reason and falling back
to keyword search. Run `pliny reindex` after a change; it rebuilds every vector
and records the model it used. A database written before this record existed
holds vectors from the default model, which is the only model that could have
produced them.

## Pushing to GitHub from the server

The unit's git identity is set, but the remote is HTTPS and the SSH key is
**not registered** with GitHub, so `git push` from here fails. To enable it, add
the server's public key (`~/.ssh/id_ed25519_github.pub`) under GitHub →
Settings → SSH and GPG keys. Until then, push from the Mac and `git pull` here.

## Exposing Pliny to an agent over MCP

Eleven tools: `search`, `ingest`, `note`, `get_entry`, `list_collections`,
`list_collection_entries`, `create_collection`, `add_to_collection`,
`remove_from_collection`, `delete_collection`, `star`. The CLI covers the same
ground with 18 verbs; if you add one surface, add the other.

**Two transports, one dispatcher.** Both call the same code, so they cannot
diverge:

| Transport | How | When |
|---|---|---|
| stdio | `pliny mcp` as a subprocess | the agent runs on this machine |
| HTTP | `POST /mcp` with a JSON-RPC body | the agent runs anywhere else |

### Remote: `POST /mcp`

The knowledge base lives on the server, and so does the HTTP API. Asking it for
tools needs no shell on the box:

```sh
curl -s http://192.168.1.106:3131/mcp \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

Register it as an HTTP MCP server rather than a command:

```sh
hermes mcp add pliny --url http://192.168.1.106:3131/mcp --connect-timeout 90
```

Notes that come from the transport, not from taste:

- **A notification gets 202 and no body.** `notifications/initialized` is the
  usual one; a client that reads a body there is reading nothing.
- **`GET /mcp` answers 405 with `Allow: POST`.** This server offers no
  server-initiated stream, and without that route the SPA fallback would answer a
  GET with HTML.
- **Malformed JSON is 400 with JSON-RPC code `-32700`.**

**It can write.** `note`, `ingest` and the collection tools change the database,
and the API has no authentication. It binds `127.0.0.1` unless `PLINY_HOST` says
otherwise, exactly like the dashboard: do not put `/mcp` on a network you would
not give shell access to. The always-on box binds `0.0.0.0` for the LAN on
purpose.

### Local: stdio

`pliny mcp` still speaks JSON-RPC over stdin/stdout, which is what a desktop
agent wants when the database is on the same machine.

If you point an agent at stdio **on another machine**, you are back to an ssh
bridge — and that is the arrangement this HTTP transport exists to replace:

```
ssh -o ConnectTimeout=10 -o BatchMode=yes -o ServerAliveInterval=30 \
    brs@192.168.1.106 /home/brs/bin/pliny-mcp
```

`~/bin/pliny-mcp` is a two-line wrapper that pins `PLINY_DATA_DIR=/data/pliny` and
`PLINY_MODEL_DIR=/data/pliny/models`, because without them `pliny` resolves
OS-default paths and the agent silently sees an empty knowledge base. Prefer
`POST /mcp` and the wrapper can go.

**Logs must go to stderr.** A stdio JSON-RPC server may write only protocol
messages to stdout; one INFO line makes a strict client see malformed JSON. The
tracing subscriber is therefore initialised with `.with_writer(std::io::stderr)`
in `src/main.rs`.

