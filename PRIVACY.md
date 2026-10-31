# Privacy Policy

**Last updated: October 2026**

Pliny is a **local-first** knowledge engine. Your data is stored on your own machine, in a SQLite database, by default. This policy explains what Pliny does and does not do with your data.

## The short version

- **Your content stays on your machine by default.** All entries (URLs, notes,
  articles, tweets, repositories) are stored locally in a SQLite file. Pliny
  collects no telemetry and sells nothing.
- **Nothing leaves the device unless you turn on sync.** Pliny ships no account and
  operates no server. If you choose to back up, you create an account on a sync
  server *you* run and point Pliny at it — and that server only ever receives
  **ciphertext**: the encryption key is derived on your device from your password
  and a locally generated salt, and is never sent.
- **You control every request.** Pliny makes network requests only for the actions
  listed below, each of which you initiate.

## What Pliny stores

Pliny stores, on your local filesystem:
- The content you capture or write (titles, text, URLs, source types).
- Your stars, collections, and tags.
- Embedding vectors (numeric representations) used for semantic search — derived from your content and stored alongside it in the same local database.

## Where data lives

Data is stored in your operating system's standard application data directory:

| OS | Location |
|---|---|
| macOS | `~/Library/Application Support/pliny/` |
| Linux | `~/.local/share/pliny/` |
| Windows | `%APPDATA%\pliny\` |

The embedding model is stored under the same directory (or a directory you choose via `PLINY_MODEL_DIR`).

## Network requests

Pliny makes network requests only for these user-initiated actions:

1. **Capturing a URL** — Pliny fetches the URL you provide to extract its content.
2. **RSS feeds** — Pliny polls the feeds you configure.
3. **Model download** — `pliny setup` downloads the embedding model from Hugging Face (once).
4. **Optional integrations** — if you set `PLINY_TELEGRAM_TOKEN`, Pliny connects to the Telegram API to run your bot.
5. **Sync, only if you configure it** — `pliny account` signs up or logs in to the
   sync server you name; `pliny backup` uploads an **encrypted** snapshot;
   `pliny restore` downloads one and decrypts it locally. The server sees your
   email, a client-side auth key derived from your password, and ciphertext. It
   never sees your password, your encryption key, or your entries.

**Pliny operates no server.** The sync server is one you run yourself; nothing is
sent to the project's authors.

## Third-party services

- **Telegram** (optional): if you enable the bot, messages you send to it are processed by Telegram's API. See Telegram's privacy policy.
- **Hugging Face** (optional): model files are downloaded from huggingface.co on setup.

## Data deletion

Because your data is stored locally, you are in full control. Deleting an entry
(in the dashboard, or with `DELETE /api/entry/:id`) removes it from your local
database. The CLI has no delete verb. Uninstalling Pliny and deleting its data
directory removes all Pliny data — and because sync uploads ciphertext you
encrypted locally, a backup on your server is unreadable without the password
and the `sync.json` salt on this device.

## Changes

Encrypted backups already leave the device when you ask them to, under the terms
above. Any future change to what leaves a device will be written here before it
ships.

**Questions:** open an issue on the GitHub repository.
