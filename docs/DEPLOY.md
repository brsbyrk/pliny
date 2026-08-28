# Deployment Guide

This is the step-by-step checklist to take Pliny from "built" to "live." It
covers three things: buying the domain, deploying the landing page, and
deploying the sync server.

```
pliny.io (landing page, static)      →  Cloudflare Pages
sync.pliny.io (waitlist + sync API)  →  Fly.io (pliny-cloud)
```

---

## 0. Prerequisites

| Account | Purpose | Cost |
|---|---|---|
| Cloudflare | DNS + landing page hosting | Free |
| Fly.io | pliny-cloud hosting | Free tier to start |
| pliny.io domain | Brand | ~$10–30/yr |

---

## 1. Buy the domain

`pliny.io` is available (verified via RDAP). Buy it from Cloudflare Registrar
(at cost, no markup) or any registrar. **Cloudflare Registrar is recommended**
because you'll use Cloudflare for DNS anyway.

1. Cloudflare → **Domain Registration → Register a Domain** → `pliny.io`.
2. Complete purchase. DNS is auto-managed by Cloudflare.

---

## 2. Deploy the landing page (Cloudflare Pages)

The landing page is a static site at `site/` in the `brsbyrk/pliny` repo — no
build step, no server.

**Option A — Git integration (recommended):**

1. Cloudflare dashboard → **Workers & Pages → Create → Pages → Connect to Git**.
2. Select `brsbyrk/pliny`.
3. Build settings:
   - **Build command:** *(leave empty)*
   - **Build output directory:** `site`
4. **Save and Deploy.**

**Option B — Direct upload (no git):**

```bash
cd ~/Workspace/pliny
npx wrangler pages deploy site/ --project-name pliny
```

**Attach the custom domain:**

1. In the Pages project → **Custom domains → Set up a custom domain**.
2. Enter `pliny.io`, follow the prompt to create the DNS record (Cloudflare does it automatically).
3. Wait for TLS to provision (~1–5 min).

**Verify:** open `https://pliny.io` — you should see "Your knowledge, with receipts."

---

## 3. Deploy the sync server (Fly.io)

The sync server is in the private `brsbyrk/pliny-cloud` repo. It needs:

- A persistent volume (SQLite DB + encrypted backup blobs).
- TLS (Fly provides it automatically).

The repo already contains `Dockerfile` and `fly.toml`.

```bash
cd ~/Workspace/pliny-cloud

# 1. Install Fly CLI (once): https://fly.io/docs/flyctl/install/

# 2. Log in and create the app
fly launch          # or: fly apps create pliny-cloud

# 3. Create the persistent volume
fly volumes create pliny_data --size 1 --region ams

# 4. Deploy
fly deploy

# 5. Attach the custom domain (auto-TLS)
fly certs add sync.pliny.io
```

**Add the DNS record:**

`fly certs add` prints an IP. In Cloudflare DNS, add an **A record**:

| Type | Name | Content |
|---|---|---|
| A | `sync` | *(the IP `fly certs add` printed)* |

**Verify:**

```bash
curl https://sync.pliny.io/health
# → ok

curl -X POST https://sync.pliny.io/api/waitlist \
  -H 'Content-Type: application/json' -d '{"email":"test@example.com"}'
# → {"ok":true}
```

---

## 4. Point the landing page at your sync server

Edit `site/index.html` and change the `WAITLIST_URL` constant:

```js
const WAITLIST_URL = "https://sync.pliny.io/api/waitlist";
```

Commit and re-deploy the Pages project (git integration auto-deploys).

**Verify end-to-end:** open `https://pliny.io`, submit the waitlist form, then
check it landed:

```bash
fly ssh console -a pliny-cloud -C "sqlite3 /data/pliny-cloud.db 'select * from waitlist;'"
```

---

## 5. (Later) Turn on billing

**Settled plan:** Paddle (Merchant of Record) + a Turkish **şahıs şirketi**
(sole proprietorship) to receive payouts. No US company, no Stripe Atlas.

Why Paddle over Lemon Squeezy: Lemon Squeezy is Stripe-owned and migrating to
Stripe Managed Payments, which explicitly **excludes Turkey**. Paddle supports
sellers worldwide except sanctioned countries.

Pricing note: Paddle's 5% + $0.50 flat fee punishes sub-$10 *monthly* tiers
(~17.5% effective at $4/mo). Prefer a **single annual tier (~$48–96/yr)** so the
flat fee is negligible.

Steps when ready:

1. Sign up for Paddle; verify identity (individual / sole proprietorship works).
2. Create the subscription product (annual).
3. Point Paddle's webhook at `https://sync.pliny.io/api/billing/webhook`.
4. In the webhook handler, flip the account's `subscription` field to `active`.
5. Set payout to Payoneer or your Turkish bank.

The `subscription` column and gating hooks already exist in `pliny-cloud`; only
the webhook endpoint needs implementing when the Paddle account exists.

---

## Troubleshooting

| Symptom | Fix |
|---|---|
| `fly deploy` fails on build | Docker image wasn't tested locally (Docker not run during dev). Check `docker build .` output. |
| TLS cert stuck "pending" | Ensure the `sync` A record is proxied correctly and `fly certs check sync.pliny.io` shows OK. |
| Waitlist form errors in browser | Check the `WAITLIST_URL` constant matches the deployed server, and open the network tab to confirm no CORS failure. |
| Server loses data on redeploy | The volume isn't mounted. Confirm `[mounts]` in `fly.toml` and that `/data` is where `PLINY_CLOUD_DATA_DIR` points. |
