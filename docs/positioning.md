# Pliny — positioning

The canonical statement of what Pliny is and who it is for. When another
document disagrees with this one, this one wins.

## In one line

**Pliny is a knowledge base that keeps its receipts, so an AI agent can read and
write there safely.**

## What Pliny is not

**Pliny is not a bookmark manager.** That market is already served, well and for
free. Competing there means losing.

The tools that own it — Karakeep, Linkwarden, Wallabag, Raindrop — already do
capture, tagging, full-text search, and mobile apps. A feature comparison is a
loss. Do not enter it.

## The problem

Every knowledge tool of the last twenty years was built for **a human who reads
and searches**. None were built for a case that is now common: **an AI agent is a
writer** into the knowledge base.

When an agent writes into your notes, you cannot answer basic questions:

- What did it derive this from?
- Is this my own thought, or a model's guess?
- How confident was it?
- Does it contradict something I saved last month?

Existing tools answer: *we do not know — it is just text in the pile.* They store
a thing you saved. They have no concept of who asserted it, or on what basis.

## The differentiator

Pliny records, for every entry:

| Field | Meaning |
|---|---|
| `author` | who asserted it — a human or an AI |
| `derived_from` | what it was built on |
| `confidence` | how sure the author was |
| connections | typed links: `supports`, `contradicts`, `references`, `derived-from` |

This is a **data model**, not a feature. That distinction is the whole strategy.

Agents read and write it through **MCP** — `search`, `ingest`, `note`,
`connect`, `list_connections`, `synthesize`.

## Why this is defensible

The moat is not the MCP server. A competitor can add one in a week.

The moat is that provenance **accumulates**. A rival can add a column tomorrow.
They cannot retroactively give ten thousand already-stored entries provenance
that was never recorded. Every entry Pliny holds widens a gap they cannot close.

Synthesis is deliberately **left to the agent**. Pliny is the substrate that
remembers where things came from. It is not a chat interface.

## Who it is for

People who use AI agents heavily for research and writing, and who care whether
the result is traceable. Researchers, analysts, writers, engineers.

A narrow audience. That is acceptable. It is not a mass market, and pretending
otherwise would be a mistake.

## What is not proven

Be honest about all four:

1. **No one has asked for this yet.** It is a thesis, not validated demand.
2. **It only matters if agents really write.** If users only capture links, Pliny
   is a worse Karakeep.
3. **Competitors can copy the MCP server.** They cannot copy a filled history of
   provenance, but they can copy the interface.
4. **Willingness to pay is unknown.** No price has been tested.

## The test that decides it

One question separates a product from a hobby:

> Does anyone use an agent to write into their own knowledge base — and care that
> the result is traceable?

- **Yes** → the receipts layer is a product. Build on it.
- **No** → Pliny is a hobby. Treat it as one, or stop.

Do not build more features before this is answered.

## The words

Use these. Do not drift.

- Say **"keeps its receipts"**, not "bookmark manager".
- Say **"a knowledge base your agent can write to safely"**, not "AI notes app".
- Say **"substrate"** or **"knowledge engine"**, not "second brain" — that term is
  crowded and means nothing specific.
- Never claim to be a better bookmark manager. It is not the fight.
