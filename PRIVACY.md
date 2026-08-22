# Privacy Policy

**Last updated: August 2026**

Pliny is a **local-first** knowledge engine. Your data is stored on your own machine, in a SQLite database, by default. This policy explains what Pliny does and does not do with your data.

## The short version

- **Your content never leaves your machine.** All entries (URLs, notes, articles, tweets, repositories) are stored locally in a SQLite file.
- **There is no account, no server, and no telemetry.** Pliny does not collect, transmit, or sell any of your data.
- **You control any external requests.** Pliny only makes network requests when you explicitly ask it to (capturing a URL, importing a feed), and those requests are made directly from your device to the source you requested.

## What Pliny stores

Pliny stores, on your local filesystem:
- The content you capture or write (titles, text, URLs, source types).
- Your stars, collections, connections, and tags.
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

None of these transmit your *stored* content to any Pliny-operated server, because **Pliny does not operate any server**.

## Third-party services

- **Telegram** (optional): if you enable the bot, messages you send to it are processed by Telegram's API. See Telegram's privacy policy.
- **Hugging Face** (optional): model files are downloaded from huggingface.co on setup.

## Data deletion

Because your data is stored locally, you are in full control. Deleting an entry (via the app, CLI, or API) removes it from your local database. Uninstalling Pliny and deleting its data directory removes all Pliny data.

## Changes

If a future hosted/service version of Pliny is released, this policy will be updated before any data ever leaves a device, and you will be notified.

**Questions:** open an issue on the GitHub repository.
