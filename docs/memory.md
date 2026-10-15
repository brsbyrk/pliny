# Memory Layer — DEFERRED design note

> **Status: DEFERRED. This is not a build plan.**
>
> Pliny today is a *document store*: you save links and text, and search them.
> A memory layer is a *belief store*: you state facts and Pliny holds them as
> assertions with evidence. Those are different products.
>
> This note exists so the design is captured and ready if — and only if — real
> users ask for it. **Do not build from this without re-reading §7 (open
> questions) and confirming the trigger in §0.**
>
> Revisit trigger: users asking *"can I just tell Pliny a fact about myself?"*
> or an MCP agent needing to write structured beliefs back, not just documents.

---

## 0. Why this is deferred

- Change is not additive: it alters Pliny's core model (§5), not a feature slot.
- It requires a **producer** (a model) — which reopens the settled decision that
  *synthesis is not Pliny's job*.
- It requires a **subject model** (who is "me") that Pliny does not have.
- It requires **temporal validity** — a naive store serves stale facts forever.

None of these are hard individually; together they are a second product.

---

## 1. The model: raw vs derived (certum / verum)

The discipline comes from [`vico`](https://github.com/brsbyrk/vico) — named for
Giambattista Vico: *certum* (documented, given) vs *verum* (understood, made).

```
raw capture (IMMUTABLE)  →  producer  →  candidates  →  adjudicate/merge/link  →  Entity / Mention / Claim
      certum                                (a model)          (vico)                    verum (rebuildable)
```

- **Raw is never modified.** Every derived record is a *rebuildable projection*
  of raw. Anything not rebuildable was raw and was misfiled.
- Consequence: an existing corpus of entries can be re-derived later. **This is
  why adopting the split now makes memory additive later.**

## 2. The three primitives

| Primitive | Is | Carries |
|---|---|---|
| **Entity** | A thing (person, place, project) | stable id, kind, canonical span |
| **Mention** | An occurrence in text | the span it was observed at |
| **Claim** | An assertion | subject, predicate, object, **evidence → mention → span → raw**, confidence |

**A claim cannot exist without evidence.** This is vico's rule (`Claim` has
private fields, no `Default`) — a claim-without-evidence is not expressible.
That property is what makes this a *provenance* feature, not an NLP feature.

## 3. What vico provides vs what Pliny supplies

**vico provides** (pure, no I/O, domain-neutral):

- `Entity`, `Mention`, `Claim`, `Evidence`, `MentionRef`
- `link()` / `merge()` + `EntityRegistry` — *linking proposes; identity decides*
- `KindSchema` — the extractable vocabulary is **DATA, supplied at the call site**
- `ScorePolicy` / `Thresholds` — confidence cut-offs are **POLICY, no defaults**
- `Anchoring` — observed vs canonical span (`Ahmet'e` → `Ahmet`)
- `TimeSpan`, `Staleness`, `TimeBucket` — temporal validity
- `Derivation`, `InputRef`, `ProducerRegistry` — which producer made what
- `IdentityLedger`, content-addressed ids

**Pliny must supply:**

- The **domain schema** (what kinds exist: person, place, project, …)
- The **producer** (the extractor that emits candidates)
- The **subject model** (who "I" refers to)
- The **storage/adapters** (vico declares ports; adapters fill them)
- The **rendering** (the graph/UI)

## 4. The producer — the critical dependency

vico adjudicates; it does not extract. Something must turn text into candidates.

**The elegant resolution (keeps "synthesis is not Pliny's job" TRUE):**

> **Pliny is the substrate. The MCP-connected agent is the producer.**

An agent reads raw captures, emits candidate entities/claims, and vico's
machinery adjudicates, links, and records them with evidence. Pliny never calls
a model itself — it exposes the projection API over MCP. Pliny holds the
structure; the intelligence is whatever is attached.

This is the *only* version of this feature that stays consistent with the
current architecture and the settled synthesis decision.

## 5. Worked examples

### "I like ice cream"

- Raw: the text, stored immutably.
- Producer emits: candidate `Claim{ subject: <self>, predicate: likes, object: ice_cream }` + a `Mention` over the span.
- vico: attaches `Evidence → Mention → Span → Raw`; adjudicates; links `<self>` to the **user entity**.
- Result: `probe(self)` returns it. *Precondition: a subject model must exist* (§7).

Without a producer: it is a note, and text stays text.

### "My daughter is 2 years old"

- Entity: "my daughter" → `Entity` (kind: person).
- Linking: later mentions ("my kid", her name, "she") resolve to the same entity via `link`/`merge`.
- Claim: `{ subject: daughter, predicate: has_age, object: 2, valid: <TimeSpan from now> }`.
- **Temporal**: the claim is time-anchored, so it goes *stale* — vico's `Staleness` marks it. A naive store would serve "2" forever.
- Connections: every claim about `daughter` consolidates under one entity.

So: entity — yes; connected info — yes; **and time is not optional.**

## 6. Architectural deltas to Pliny

| Area | Today | With memory layer |
|---|---|---|
| Store model | `entries` = raw + derived fused | raw captures immutable; derived projections separate |
| Entities | none | `entities` + `entity_mentions` + resolution policy |
| Assertions | none (only documents) | `claims` with evidence FK to raw |
| Subject | none | a user/self entity |
| Time | `created_at` only | claim validity spans + staleness |
| Extraction | extractors (web/X/YT/…) → entries | + a **producer port** (candidates in, nothing written) |
| Rebuild | n/a | derivation plan; projections recomputable from raw |

**Nothing here is decided. It is a sketch of the shape of the change.**

## 7. Open questions (must be answered before building)

1. **Subject model** — how does Pliny know "I/me/my" is the user? A configured self-entity? A per-install identity?
2. **Producer** — which one? An MCP agent (agent-driven), a local model, or a hosted API? Who pays for it?
3. **Who may write claims** — the human only, or any connected agent? (Ties to the provenance `author` field.)
4. **Confidence policy** — vico requires thresholds with no defaults. What are Pliny's cut-offs per action?
5. **Entity resolution** — what is the merge policy? (vico refuses to guess.)
6. **Contradiction handling** — when two claims conflict, auto-flag (Hermes-style: shared entity + low similarity) or leave to the user?
7. **Temporal** — do claims expire, or are they point-in-time assertions that persist as history?
8. **Raw/derived migration** — do existing `entries` become raw captures, or is raw a new layer?
9. **Scale** — entity linking and contradiction detection are superlinear; what is the guard for a large corpus?

## 8. Non-goals

- Not a chat interface (that is the agent's job, over MCP).
- Not an LLM feature inside Pliny — Pliny stores and renders; it does not infer.
- Not a replacement for entries — documents remain first-class.
- Not a rewrite of the document store.

## 9. Prior art (studied, and where it disagrees)

**Hermes' `holographic` memory provider** (local SQLite + FTS5 + entities +
trust + HRR) proves the pattern works at this scale. Where this design differs:

- Hermes stores **atomic facts** with a **feedback-trained trust score**; the
  design here stores **claims with evidence**, where trust would be provenance
  (`author`, plus a per-claim confidence). **Note:** a per-claim `confidence` is
  new in this design. Pliny REMOVED the column of that name — it was never read,
  and a stored `1.0` that nothing consults is worse than no field at all. Nothing
  here is built; no column exists.
- Hermes uses **HRR** (vector-symbolic) for compositional queries; this design
  deliberately **skips HRR** — dense embeddings cover the need, and a VSA sits
  awkwardly in a single Rust binary. (It previously cited "the explicit typed
  graph" as well; Pliny removed that graph, so it is not available to lean on. The
  skip still holds, on embeddings and FTS5.)
- **Worth stealing from Hermes:** asymmetric feedback (`+0.05` helpful / `−0.10`
  unhelpful), and automatic contradiction detection (shared entity + low
  content similarity). Both map onto this design's claim model. They do NOT map
  onto the shipped product: Pliny today has no claims table and no trust score, so
  there is nothing for them to act on until this note is built.
