<!-- ARCHIVED 2026-10-31 — SUPERSEDED, DO NOT FOLLOW.

This document describes a plan that was never executed and is not a supported
path: publish a landing page to Cloudflare Pages and run a managed sync service on
Fly.io as `pliny.io` / `sync.pliny.io`, with an open-core commercial model.

Checked on 2026-10-31:
  pliny.io       resolves to Cloudflare but answers HTTP 530 (zone exists, no origin)
  sync.pliny.io  has NO DNS record at all
  the only deployment that exists is a systemd user unit on a home server, and it
                 reports {"configured":false,"state":"unconfigured"} — no hosted
                 sync server has ever been used

Pliny is self-hosted only (see docs/self-hosting.md). This file is kept as a dated
record of a direction that was decided against, not as instructions.

-->
# Pliny — the commercial and deployment picture

Design lives in `SPEC.md`; this file covers what runs where, who pays, and how the
two repos relate. Facts here have one home: the engine's invariants are in
`SPEC.md`, operational procedure is in `self-hosting.md`.

## Open-core model

Pliny is **open-core**. Everything that runs on your machine is open source
(MIT); the hosted service that costs money to run is closed source.

| Component | Repo | License | Runs on |
|---|---|---|---|
| Pliny client (capture, search, dashboard, MCP, Telegram) | `brsbyrk/pliny` | MIT | Your machine |
| Sync server (accounts, encrypted backup) | `brsbyrk/pliny-cloud` (private) | Proprietary | Hosted |

The free client is a complete product by itself. The paid service adds
**zero-knowledge backup**: encrypted, versioned snapshots of your knowledge base,
recoverable from any device.

## The two components

```
┌─────────────────────────┐            ┌──────────────────────────┐
│  Pliny client (open)     │            │  pliny-cloud (closed)    │
│                         │   HTTPS    │                          │
│  capture / search /     │ ──────────► │  auth (Argon2id)         │
│  dashboard / MCP        │            │  blob storage (ciphertext)│
│                         │ ◄────────── │  billing (subscription)  │
│  zero-knowledge crypto  │            │                          │
└─────────────────────────┘            └──────────────────────────┘
```

Separate processes, separate repos, no compile-time dependency either way. The
client speaks to whatever sync URL the user configures, including a self-hosted
one. The crypto and the snapshot rules are invariants 5–7 in `SPEC.md`.

## Threat model

The server cannot read your data: the raw password is never sent, and two
domain-separated Argon2id keys derive from it (encryption key on a random local
salt, auth key on a fixed one). Only the auth key travels.

| Actor | Can access | Cannot |
|---|---|---|
| Sync server (honest) | Ciphertext, account metadata | Plaintext — cannot decrypt |
| Sync server (compromised) | Ciphertext + auth keys | Plaintext — auth key ≠ encryption key |
| Network observer | Nothing (TLS required) | — |

**Requirement:** TLS is assumed. A host with no authentication is a different
matter — the dashboard API has none, so it binds loopback (see
`self-hosting.md`).

## Sync server API

### Authentication

| Method | Path | Body | Returns |
|---|---|---|---|
| POST | `/auth/signup` | `{ email, password }` | `{ token }` |
| POST | `/auth/login` | `{ email, password }` | `{ token }` |

`password` is the hex-encoded auth key, never the raw password.

### Backups (Bearer-token authenticated)

| Method | Path | Description |
|---|---|---|
| POST | `/api/backup` | Upload encrypted snapshot (raw bytes) |
| GET | `/api/backup/latest` | Download most recent snapshot |
| GET | `/api/backup/list` | List snapshot metadata |
| DELETE | `/api/backup/:id` | Delete a snapshot |

The client's own HTTP surface is documented in `self-hosting.md`.

## Billing (planned)

The sync server carries a `subscription` field on accounts, gated to `active` or
`inactive`. Billing is pluggable and unimplemented. The settled plan:

- **Paddle** as Merchant of Record — handles global sales tax and supports sellers
  in Turkey. (Lemon Squeezy is excluded: Stripe-owned, and its migration to Stripe
  Managed Payments does not support Turkey.)
- **Turkish şahıs şirketi** (sole proprietorship) receives payouts. No US entity.
- **Annual billing**: Paddle's 5% + $0.50 flat fee makes sub-$10 monthly tiers
  uneconomical (~17.5% effective at $4/mo).

Flow: a Paddle checkout issues the subscription → a webhook flips the field to
`active` → the backup endpoints enforce it on upload.

## Repositories

- **`brsbyrk/pliny`** — the open-source client: capture, hybrid search, collections,
  MCP server, dashboard, Telegram bot, and the zero-knowledge backup client.
- **`brsbyrk/pliny-cloud`** — the private sync server: accounts, session tokens,
  encrypted blob storage, billing hooks.

## Deferred

A **memory layer** (stating facts rather than saving documents) is designed and
**deferred** — see [`docs/memory.md`](memory.md). It is a different product, gated
on real demand.
