# Pliny — agent workflow

How an agent does link review against Pliny. Scope: **this file wins on procedure**; `positioning.md`
wins on what the product is for, `SPEC.md` wins on the engine. If this file and the code disagree, the
code is right and this file is a defect.

## The three stores, one job each

| Store | Holds | Never holds |
|---|---|---|
| **Pliny** | the entry: url, author, captured_at, the page/post text, tags, and the receipt | the PDF, the video, the note's prose, and — today — a YouTube transcript |
| `/data/extract/<item>/` | the evidence blob: source.json, transcript/article, frames, downloaded PDF | the conclusion |
| **BBB** | the human note a person actually reads | machine truth |

Three stores is fine when each has one job. It is not fine when a claim only exists as English inside a
note — that is the gap this workflow closes by making the *evidence path* explicit rather than by
adding a claims table.

**Measured 2026-11-29 (Phase 0).** For the three items checked, the numbers the notes quoted came from
the item dir, not from Pliny — the paper's tables, the video's transcript, the unreadable article.
**A Pliny entry is a receipt.** The note must carry the dir path, or the claim has no evidence behind it.

## The loop

1. **Capture** — `pliny ingest <url>` from a shell, or `tools/call ingest` when the
   agent does it: both run the same extractor and the MCP write is stored as
   `author = agent:mcp`. Pliny owns this; it already handles X / GitHub / Reddit / YouTube
   / web with the hard-won failure modes (404 vs 429, Reddit RSS, `EntryId::from_url`).
2. **Evidence** — `/data/extract/extract.sh <url>` when the item needs an artefact Pliny should not
   store: a PDF, a video, a filmstrip, a 90-second transcript. Write nothing else.
3. **Analyse** — the template below, run against the item dir. The output is a note draft.
4. **File** — note into BBB, one line in the note pointing at the item dir, and **offer** filing. The
   owner decides.
5. **Revalidate** — later, and only when asked: has the source changed since capture?

## Evidence labels — non-negotiable

Every factual sentence in the output carries one:

- **SOURCE** — stated in the item's own text. Needs a locator: section, table, page, timestamp.
- **MEASURED** — you ran something. Give the command and its output. If you did not run it, it is not
  this.
- **INFERRED** — your reasoning from SOURCE or MEASURED. Say what it rests on.
- **UNVERIFIED** — could not check. Say why: no artefact, no code, source is a video with no audio.
- **OPEN** — a question the item raises and does not settle.

**Never upgrade a label.** A vendor's benchmark is SOURCE. A number re-typed from a table is not
MEASURED. A plausible mechanism you did not test is INFERRED, not SOURCE.

Two more rules that carry most of the value:

- **Quote numbers exactly, with unit and provenance.** If the animation and the table disagree, report
  both. A single drifted digit is the difference between a check and a summary.
- **Omissions are the product.** What the framing leaves out — baselines, sample size, costs, failures,
  the row that lost — is usually the only part a reader cannot get from skimming the source.

## The template prompt

Copy this whole block. Replace the two bracketed inputs. It is model-agnostic by design: the labels
carry the honesty, not the model.

```
You are analysing ONE item from a link store. Report what the source says, what you verified,
and what you did not. Do not summarise for the sake of summarising.

INPUTS
- item dir: [PATH]      (source.json = url, title, how the text was obtained;
                         transcript.txt | article.md = the source text;
                         media = PDF, video, frames, filmstrip)
- adjacent notes: [PATHS or "none"]   (the owner's prior notes on related items)

STEP 0 — WHICH REVIEW IS THIS
  Readable text in the dir  → the review is of the ITEM: proceed below.
  A POINTER (body unreadable: an X Article, a login wall, a removed page) → say so in the bottom
  line, then either
    (a) review the SUBJECT from named public sources — the default, because the link was saved for
        the subject — giving each source and the date it was read; or
    (b) stop at a limit report when no public source carries the mechanism.
  Never mix the two: a subject review must not imply the item was read, and a limit report must not
  borrow the subject's authority.
  The item dir is a CAPTURE, not a mirror: when its text disagrees with the live source (a draft
  with placeholder metadata, an older README), report both and say which is which.

EVIDENCE LABELS — every factual sentence carries exactly one:
  SOURCE      stated in the item's own text or shown in its own media (screenshot, cover image);
              give a locator (section / table / page / timestamp / file)
  MEASURED    I ran something; include the command and what it printed
  INFERRED    my reasoning from SOURCE or MEASURED; name what it rests on
  UNVERIFIED  could not check; say why
  OPEN        a question the item raises and does not settle
Never upgrade a label. A vendor claim is SOURCE. A number not re-derived is not MEASURED.

PROCEDURE
1. Identify the item: author, date, kind (paper / post / video / repo / promo), size, where it lives.
   If it has an artefact (PDF, repo, code, weights), name whether it is available.
2. Extract the claims the item actually makes. Prefer numbers, mechanisms, and causal claims over
   adjectives.
3. Verify against the source at the level of effort the claim deserves: a claim the owner might act
   on gets checked against the artefact; decoration does not. Say which you checked.
4. Find what the framing omits: baselines the item beats but does not mention, rows that lost, costs,
   sample sizes, stipulations in the setup, contradictory numbers elsewhere in the same source.
5. State the failure modes: where it breaks, what it cannot do, what the author admits.
6. Decide relevance for THIS owner — does it change a decision, a plan, or nothing? If nothing, say
   "nothing changes today" and stop. Do not invent relevance.
7. State what you did not do: did not run it, did not read past X, no repo found, no audio track.

OUTPUT — markdown, in this order
## What it is            one line, then artefact availability
## Bottom line           2-4 sentences: what survives checking, what does not
## Claims                claim | label | locator   (table)
## What it omits         bullets, each naming the specific thing left out
## Where it breaks       failure modes, limits, costs — SOURCE where the author admits them
## What I checked, how   the commands/probes actually run
## Relevance             for this owner; or "nothing changes today"
## Files                 absolute paths

CONSTRAINTS
- No claim without a label. No number without provenance. No relevance you did not argue.
- If the item has no verifiable content (a promo, a mood piece), say so in the bottom line and give
  the reading that is still useful.
```

## Phases, with gates

Each phase has a falsifier. A phase that cannot be falsified is a wish.

| # | Phase | Done when | Falsifier |
|---|---|---|---|
| 0 | **Ingest fidelity** — ingest 3 existing items and compare the entry's text against the item dir — **DONE 2026-11-29** | you can name, for each, whether the numbers you quoted survive in Pliny | if the extracted text drops tables and transcripts, the evidence stays in `/data/extract` and Pliny stores a pointer — record which |
| 1 | **Receipt expiry** — `content_hash` at capture + a `revalidate` verb that re-fetches, re-extracts, compares — **DONE 2026-11-29, claim falsified** | 20 items re-checked, each flagged same / changed / gone | if more than a small fraction of flags are spurious (dynamic pages, paywalls, A/B), delete the verb |
| 2 | **Template adopted** — this file + the prompt, run on 2 items already analysed by hand — **DONE 2026-11-29, adopted with three amendments** | the output reproduces the known-good note's bottom line and its omissions section | if the template produces prose that cannot be told from a summary, the labels are not doing work — rewrite the prompt, not the notes |
| 3 | **Loop in use** — one week of real links through steps 1–4 | notes cite their item dir; BBB filing is offered every time | if no note cites an item dir after a week, the loop is theatre; cut it back to capture only |

**Phase 0 result (2026-11-29).** Three reviewed items, ingested through `POST /mcp` and read back:

| item | in the dir | in Pliny | numbers the note took from the item / surviving |
|---|---|---|---|
| web `declarative-dragging` | `paper.txt`, 84,076 chars, 63 table rows | the landing page, 5,320 chars (5,633 on re-extract today) | 13 / 1 (the year "2026") |
| video `nv5_PH2uPVI` | `transcript.txt`, 10,432 chars | metadata only, 82 chars | 6 / 0 |
| X `jev` | the tweet, 182 chars; the article unreadable | the tweet, 232 chars | 0 grounded in the item; the note's 40 numbers come from independent evidence, as its title says |

The caption endpoint answered 200 with zero bytes on six URL variants, and the entry used to show an
empty `Transcript:` heading; it now says `[No transcript available]`. **Conclusion: the evidence stays
in `/data/extract`; Pliny holds the receipt.**

**Phase 1 result (2026-11-29).** 20 entries, four per source, checked against a snapshot of the live
base: **8 same, 7 differ, 2 gone, 3 failed**. The "changed" claim did not survive its own falsifier:
3 of the 7 came from our extractor fix (a uniform +20 characters — the empty `Transcript:` heading
replaced by the honest text), and 4 of the 7 are README churn (a badge/stats block, one small link
addition). The label is now **`differs`**, and the verb prints the first differing line pair so the
reader judges what moved. Reddit could not be checked at all — 3 of 4 `.json` fetches failed from
this box. `same` and `gone` held for 12 of 20. The verb writes nothing.

**Phase 2 result (2026-11-29).** Two items, two independent analysts that never saw the hand notes;
each dir's prior `note.md` was listed but never opened (both transcripts checked). Outputs:
`out/phase2-2026-11-29/`.

| item | the hand note's bottom line | reproduced? |
|---|---|---|
| paper | a real contribution with a real ceiling: state enumeration is the hard part, and the abstraction moves the cost there without solving it | **yes** — same core, and all six failure modes named |
| X pointer | a subject review of Jev from the benchmark, the survey and two audits, with the article's unreadability stated as a limit | **no** — the template stops at "nothing changes today" |

The paper run reproduced every omission the hand note had (repositional drag only, coincident
targets throw, no multi-touch, the enumeration cliff, quadratic reorder, SVG only) **and four it had
missed**: the "0–40 % vs 80 %" headline rests on one task, one model, one-shot answers, five trials
and author scoring — and at score ≥3 plain React also reaches 4/5; the 13 participants were
single-exposure, authors present, free to use any AI assistance (amount unreported); Apparatus (2015)
and g9 (2016) already used speculative rendering to drive drags; the README says no documentation
exists.

The X run is not a template failure but a **rule clash**: the hand note was written under the
`link-review` skill, which says to review the subject from named public sources; this template said
stop. Neither output reads as a summary, so the falsifier did not fire.

What the run also found: `paper.txt` in the item dir is an **earlier draft** (venue `Conference
'XX`, DOI `XXXXXXX`) while the live PDF carries `10.1145/3830398.3830556`; the repo is at 864 stars
now against 489 at read; npm serves `dragology@0.2.0` with no documentation.

Three amendments to the prompt, made rather than deferred: **STEP 0** (item review vs subject review
vs limit report), **SOURCE** extended to the item's own media, and "the item dir is a capture, not a
mirror".

**Phase 1 is the only code.** Everything else is a document and a habit.

## Out of scope, with the reason

- **A claims table with verdicts.** Removed once already for lacking a consumer, and the shape is worse
  than it looks: one `verdict` column collapses five different questions (stated / faithfully
  represented / omitted / invented / decision-changing) and the one that mattered most is an absence,
  which does not fit a column with values. Population also costs a model call per document — the exact
  dependency this workflow exists to avoid.
- **Embedding-based dedupe of claims.** Measured on this data: gibberish scored +0.1408 against a real
  query's +0.0889, so the vector leg cannot separate nonsense from a question. Revisit only when
  there is a labelled corpus to test against.
- **Analysis inside the Rust core.** Pliny stores receipts; a model call is not a receipt. Verdicts, if
  they ever exist, arrive as data through MCP with `author: agent:<name>`.

## Related

- `positioning.md` — what Pliny is for, and the features that were cut for lacking a consumer.
- `SPEC.md` — engine invariants.
- `PLAN.md` — current status and the numbered queue.
