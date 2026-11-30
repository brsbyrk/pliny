# YouTube captions — task: obtain the transcript

Status: **DONE 2026-11-30.** A video entry now stores real caption text. The
`[No transcript available]` path remains for videos that have no English track.

## The answer

Ask the player API from a **caption-capable client** and carry the page's
**visitor id**. That is the whole trick: `PLAYER_CLIENT` (VISIONOS, client id 101)
with `visitorData` in the context and `X-Goog-Visitor-Id` on the request returns
caption URLs that answer with real cues. No proof-of-origin token, no JavaScript
runtime, no new dependency.

Constants live in `src/extractors/youtube.rs` as data (`PLAYER_CLIENT`,
`PLAYER_CLIENT_VERSION`, `PLAYER_CLIENT_ID`, `PLAYER_UA`); the device strings in
the context are wire facts of that client.

## What is measured (all 2026-11-30, from the box)

| probe | result |
|---|---|
| page's own caption `baseUrl` (six variants: as-is, `fmt=json3/srv1/srv3`, plain `lang`+`v`) | **200 with 0 bytes** |
| `youtubei/v1/get_transcript` with API key, client version, `visitorData`, `getTranscriptEndpoint.params`, `clientScreen: WATCH` | **400 FAILED_PRECONDITION** ("Precondition check failed") on three videos |
| player API, VISIONOS context, **no** visitor id | **LOGIN_REQUIRED** on all three |
| player API, VISIONOS context, **with** visitor id | **OK**, `captionTracks` present |
| `json3` caption fetch for those tracks | **200** — 73,943 bytes / 665 cues (manual `en`), 5,153 / 19 (`asr`), 29,070 / 169 (`asr`) |
| local `yt-dlp` 2026.11.23 (kept as a control, not a dependency) | downloads the same captions; the third request hit **HTTP 429** rate limiting |

Track selection is **English only, hand-written before auto-generated**. One Short
listed 20 auto-generated tracks with Bengali first; storing the first track would
file a Bengali transcript under an English video.

## Falsifier (met)

At least one transcript segment for three different videos, one of them
auto-generated, with no third-party service and no secret: **three of three, two
auto-generated**, first cue "What if I".

## Acceptance

- `ingest` of a video URL stores real transcript text.
- The `[No transcript available]` path still exists for videos with no English
  track.
- Cues agree with the item dir's own transcript: `e2e` evidence recorded in
  `out/REPORT-2026-11-29.md`.

## Files and evidence

- `/data/extract/2026-11-08-yt-ncm-stanford/` — the reference video: a 10,432-char
  `transcript.txt` and `subtitles.en.vtt`, captured with a different tool.
- `/data/tmp-ytout/` on the box — the control run (`nv5_PH2uPVI.en.vtt`,
  `4oeoNUUgKSA.en.vtt`), removed after the acceptance was recorded; the two files
  are reproducible in one `yt-dlp --write-auto-subs` call.
- `docs/agent-workflow.md` — Phase 0, which found the empty-caption defect.
