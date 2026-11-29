# YouTube captions — task: obtain the transcript

Status: **open** (owner asked 2026-11-29 for a PO-token fix task, not for the
promise to be dropped). Until this lands, a video entry is metadata only and says
`[No transcript available]`.

## What is measured

- `https://www.youtube.com/api/timedtext?...` answers **HTTP 200 with 0 bytes**
  from the box on every variant tried: the `baseUrl` from
  `ytInitialPlayerResponse`, the same with `fmt=json3`, `fmt=srv1`, `fmt=srv3`,
  the plain `lang=en&v=<id>` form, and the plain form with `fmt=json3`.
- The watch page DOES carry `captionTracks` (measured: 2 tracks, `en` and
  `en`+`asr`), so discovery is not the problem — delivery is.
- An innertube `youtubei/v1/get_transcript` probe (params from
  `getTranscriptEndpoint`, key and client version from the page) answers **400**
  without a visitor/PO context.
- Two defects found on the way are fixed: an empty caption body was stored as a
  transcript heading with no text, and the player blob was mis-cut at
  `;</script>` / `};var ` (commit `968cc54`).

## Why the current method fails

YouTube now requires a Proof-of-Origin (PO) token, or a fully contextualised
innertube request, for caption delivery to non-browser clients. The timedtext URL
alone is served empty to this server. This is not a parsing bug.

## Options, with the trade

1. **Innertube `get_transcript` with a full context** — page `INNERTUBE_API_KEY`,
   `INNERTUBE_CLIENT_VERSION`, `visitorData` from `ytInitialData`, the
   `getTranscriptEndpoint.params`, and the `clientScreen: WATCH` context. Pure
   Rust, no new dependency. Unproven; the 400 above lacked the visitor context.
2. **timedtext with a PO token** — needs a BotGuard/PO-token provider. Pure Rust
   in principle, but it implements a moving anti-bot mechanism that must be kept
   alive; high maintenance risk for one extractor.
3. **Local `yt-dlp`** — OSS and local, so it fits the no-hosted-services rule, and
   it already solves PO tokens. Cost: a Python binary becomes a runtime
   dependency of a single-binary Rust tool, and its output must still be parsed
   and attributed.
4. **Drop the promise** — the fallback if 1–3 fail: a video entry is still a
   valid receipt, and the dir holds the transcript.

**Recommendation: try option 1 first, time-boxed.** It costs one probe and adds
no dependency. If it fails on three videos, decide between 3 and 4 — do not
start with 3, because it changes the deployment's dependency shape.

## Falsifier

A probe returns **at least one transcript segment** for **three different
videos** — one of them auto-generated (`kind=asr`) — with no third-party service
and no secret. Anything less does not close this task.

## Acceptance

`ingest` of a video URL stores real transcript text; the entry's content contains
cues that also appear in the item dir's `transcript.txt`; the "no transcript"
path still exists for videos that truly have none.

## Files and evidence

- `/data/extract/2026-11-08-yt-ncm-stanford/` — a video with a 10,432-char
  transcript and `subtitles.en.vtt`; the reference for acceptance.
- `/tmp/yt.html`, `/tmp/yt-pliny.html` on the box — the two page variants used
  for the parse measurements (re-fetchable; /tmp is not a workspace).
- `out/REPORT-2026-11-29.md` — the Phase 0 record.
