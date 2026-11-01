<!-- ARCHIVED 2026-10-31 — SUPERSEDED, DO NOT DEPLOY.

The landing page for the hosting plan that was decided against: publish to
Cloudflare Pages, run a managed sync service on Fly.io as pliny.io. Checked on
2026-10-31: pliny.io resolves to Cloudflare and answers HTTP 530 (zone exists, no
origin), sync.pliny.io has no DNS record, and the only deployment is a systemd user
unit on a home server.

It also advertises features that no longer exist ("typed connections" that "become
a graph", a "confidence score" with derived sources) — all removed from the engine.

Kept as a dated record. Pliny is self-hosted only; see docs/self-hosting.md.
-->

# site/ — archived landing page

Three files: `index.html` and `assets/`. Static, no build step, in no gate.

Retired together with `out/archive/DEPLOY-2026-10-31.md`, which told you how to
publish it. Nothing references it: not `build.rs`, not `.github/workflows/gate.yml`.

If a landing page is ever wanted, write a new one against the current feature set
rather than reviving this one — it sells a graph, typed connections and a
confidence score, none of which the engine has.
