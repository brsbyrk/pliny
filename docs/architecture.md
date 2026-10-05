# Pliny Architecture

This document describes the full commercial architecture of Pliny — the
open-source client and the closed-source sync service — with emphasis on the
security model, since that is the product's core promise.

## Open-core model

Pliny is **open-core**. Everything that runs on your machine is open source
(MIT); the hosted services that cost money to run are closed source.

| Component | Repo | License | Runs on |
|---|---|---|---|
| Pliny client (capture, search, dashboard, MCP) | `brsbyrk/pliny` | MIT | Your machine |
| Sync server (accounts, encrypted backup) | `brsbyrk/pliny-cloud` (private) | Proprietary | Hosted |

The free, open-source client is a complete product by itself. The paid service
adds **zero-knowledge backup/sync**: encrypted, versioned snapshots of your
knowledge base, recoverable from any device.

## System overview

```
┌─────────────────────────┐            ┌──────────────────────────┐
│  Pliny client (open)     │            │  pliny-cloud (closed)    │
│                         │   HTTPS    │                          │
│  capture / search /     │ ──────────► │  auth (Argon2id)        │
│  dashboard / MCP        │            │  blob storage (ciphertext)│
│                         │ ◄────────── │  billing (subscription)  │
│  zero-knowledge crypto  │            │                          │
└─────────────────────────┘            └──────────────────────────┘
```

The client and server are separate processes and separate repos. They
communicate only over HTTPS via a small JSON/HTTP API. Neither has a compile-time
dependency on the other; the client speaks to whatever sync-server URL the user
configures (including a self-hosted one, if they choose to run the open client
against their own server).

## Zero-knowledge security model

The server **cannot read your data**. This is achieved by never sending the
raw password and deriving two independent keys from it with domain-separated
Argon2id:

```
password ──┬── Argon2id(random local salt) ──► encryption key  → AES-256-GCM
           │                                       (never leaves device)
           └── Argon2id("pliny-auth-v1") ──────► auth key       → sent for login
```

- **Encryption key** — derives from the password + a random salt stored *only*
  on your device. Used for AES-256-GCM encryption of the database.
- **Auth key** — derives from the password + a fixed domain-separation salt.
  This is the credential sent to the server for login. Because Argon2id is
  one-way and the salts differ, a server that receives the auth key **cannot
  derive the encryption key**.

The server therefore stores only ciphertext. Even a full database leak on the
server side reveals nothing about the content of backups.

### Threat model

| Actor | What they can access | What they cannot |
|---|---|---|
| Sync server (honest) | Ciphertext, account metadata | Plaintext — cannot decrypt |
| Sync server (compromised) | Ciphertext + auth keys | Plaintext — auth key ≠ encryption key |
| Network observer | Nothing (HTTPS/TLS required) | — |

**Requirement:** the sync server must be deployed behind TLS. The zero-knowledge
guarantee assumes the auth key is not observable in transit.

## Data flow — backup

1. `pliny backup` (or dashboard "Backup now") prompts for the password.
2. The client derives the encryption key and auth key.
3. The client logs in (`POST /auth/login`) with email + auth key; receives a
   session token.
4. The client creates a consistent snapshot of the database with
   `VACUUM INTO` (safe while the DB is open in WAL mode — unlike copying the
   raw file).
5. The snapshot is encrypted with AES-256-GCM (random nonce per backup).
6. The ciphertext is uploaded (`POST /api/backup`) with the session token.

## Data flow — restore

1. The client logs in (email + auth key → session token).
2. The client downloads the latest backup (`GET /api/backup/latest`).
3. The client decrypts it with the encryption key.
4. The decrypted database is written to the local data directory.

## API contract

### Authentication

| Method | Path | Body | Returns |
|---|---|---|---|
| POST | `/auth/signup` | `{ email, password }` | `{ token }` |
| POST | `/auth/login` | `{ email, password }` | `{ token }` |

`password` is the hex-encoded auth key (never the raw password).

### Backups (Bearer-token authenticated)

| Method | Path | Description |
|---|---|---|
| POST | `/api/backup` | Upload encrypted snapshot (raw bytes) |
| GET | `/api/backup/latest` | Download most recent snapshot |
| GET | `/api/backup/list` | List snapshot metadata |
| DELETE | `/api/backup/:id` | Delete a snapshot |

## Billing (planned)

The sync server has a `subscription` field on accounts, gated to `active` or
`inactive`. Billing is pluggable and currently unimplemented. The settled plan:

- **Paddle** as Merchant of Record — handles global sales tax, supports sellers
  in Turkey. (Lemon Squeezy is excluded: Stripe-owned and migrating to Stripe
  Managed Payments, which does not support Turkey.)
- **Turkish şahıs şirketi** (sole proprietorship) receives the payouts. No US
  entity required.
- **Annual billing** recommended: Paddle's 5% + $0.50 flat fee makes sub-$10
  monthly tiers uneconomical (~17.5% effective at $4/mo).

Flow: a Paddle checkout issues the subscription → a webhook notifies the sync
server to flip `subscription` to `active` → the backup endpoints enforce the
subscription on upload.

## Repositories

- **`brsbyrk/pliny`** — open-source client. Capture, hybrid search, provenance
  graph, MCP server, dashboard, Telegram bot, and the zero-knowledge backup
  client.
- **`brsbyrk/pliny-cloud`** — private sync server. Accounts, session tokens,
  encrypted blob storage, billing hooks.

## Future / deferred

A **memory layer** (stating facts rather than saving documents) is designed but
**deferred** — see [`docs/memory.md`](memory.md). It is a different product and
is gated on real user demand.
