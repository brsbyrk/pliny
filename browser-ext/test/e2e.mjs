// Tests for the extension's background script.
//
// Part A (hermetic): loads the REAL background.js with a mocked browser API and
// points it at a local stub that speaks the server's contract, so every response
// shape and the POST request shape are checked deterministically.
// Part B (live, optional): the same code path against a running Pliny server.
//
// Usage:  pliny serve   (for part B; part A always runs)
//         node test/e2e.mjs
import { readFileSync } from "node:fs";
import { createServer } from "node:http";

const background = readFileSync(new URL("../background.js", import.meta.url), "utf8");
// The live section WRITES an entry, so it is opt-in: it runs only when a target
// is named. Defaulting to localhost:3131 meant that on the development box — where
// that port is the production service reading /data/pliny — a bare `npm test` put
// a fixture into the owner's real knowledge base. Measured: "Example Domain",
// https://example.com/, 2,580 entries.
const LIVE_SERVER = process.env.PLINY_TEST_SERVER || "";

let failureCount = 0;
function check(name, actual, expected) {
  const pass = JSON.stringify(actual) === JSON.stringify(expected);
  if (!pass) failureCount++;
  console.log(
    `${pass ? "PASS" : "FAIL"}  ${name}` +
      (pass ? "" : `\n        expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`),
  );
}

// ---------------------------------------------------------------------------
// Load background.js under one engine's global, then send it a save request.
// ---------------------------------------------------------------------------
let listener = null;
let serverUrl = "";
let lastRequest = null;

function makeApi() {
  return {
    storage: { sync: { get: async (def) => ({ ...def, serverUrl }) } },
    contextMenus: { create: () => {}, onClicked: { addListener: () => {} } },
    notifications: { create: async () => {} },
    runtime: {
      onInstalled: { addListener: () => {} },
      onMessage: { addListener: (fn) => void (listener = fn) },
    },
  };
}

async function save(engine, url) {
  listener = null;
  globalThis[engine] = makeApi();
  delete globalThis[engine === "chrome" ? "browser" : "chrome"];
  // eslint-disable-next-line no-eval
  eval(background);
  return new Promise((resolve) => {
    const keptOpen = listener({ action: "save", url }, {}, resolve);
    if (!keptOpen) resolve({ ok: false, message: "listener did not keep the channel open" });
  });
}

// ---------------------------------------------------------------------------
// Part A — every response shape and the request shape, against a stub.
// ---------------------------------------------------------------------------
let stubCode = 200;
let stubBody = {};

const stub = createServer((req, res) => {
  let body = "";
  req.on("data", (chunk) => void (body += chunk));
  req.on("end", () => {
    lastRequest = { method: req.method, path: req.url, contentType: req.headers["content-type"], body };
    res.writeHead(stubCode, { "Content-Type": "application/json" });
    res.end(JSON.stringify(stubBody));
  });
});

await new Promise((resolve) => stub.listen(0, "127.0.0.1", resolve));
serverUrl = `http://127.0.0.1:${stub.address().port}`;

for (const engine of ["chrome", "browser"]) {
  stubBody = { status: "ingested", entry_id: "abc123" };
  check(`${engine} · ingested maps to success`, await save(engine, "https://example.com/a"), {
    ok: true,
    title: "Saved to Pliny",
    message: "abc123",
  });

  stubBody = { status: "duplicate", entry_id: "abc123" };
  check(`${engine} · duplicate is still success`, await save(engine, "https://example.com/a"), {
    ok: true,
    title: "Already in Pliny",
    message: "abc123",
  });

  stubBody = { status: "no_content" };
  check(`${engine} · no_content is a clean failure`, await save(engine, "https://example.com/a"), {
    ok: false,
    title: "Nothing to save",
    message: "Could not extract content from this page",
  });

  // The server returns a JSON error body, which must reach the user.
  stubCode = 502;
  stubBody = { status: "error", error: "could not fetch or extract that URL" };
  const described = await save(engine, "https://example.com/a");
  check(`${engine} · server error message is surfaced`, described.message, "could not fetch or extract that URL");

  // A body-less error response must still produce a usable message.
  stubCode = 500;
  stubBody = {};
  const err = await save(engine, "https://example.com/a");
  check(`${engine} · body-less error still reports`, [err.ok, err.message], [false, "server error 500"]);
  stubCode = 200;
}

// The request the server receives must be exactly what it parses.
const savedUrl = "https://example.com/some/article";
await save("chrome", savedUrl);
check("request · method", lastRequest.method, "POST");
check("request · path", lastRequest.path, "/api/ingest/add-url");
check("request · content-type", lastRequest.contentType, "application/json");
check("request · body", JSON.parse(lastRequest.body), { url: savedUrl });

await new Promise((resolve) => stub.close(resolve));

// Unreachable server (port 9 is discarded): must be a clean, named error.
serverUrl = "http://127.0.0.1:9";
const unreachable = await save("chrome", savedUrl);
check("unreachable · clean failure", unreachable.ok, false);
check("unreachable · message names the server", unreachable.message.includes("cannot reach"), true);

// ---------------------------------------------------------------------------
// Part B — the same code path against a real Pliny server (skipped if absent).
// ---------------------------------------------------------------------------
if (!LIVE_SERVER) {
  console.log("SKIP  live server section (PLINY_TEST_SERVER is not set)");
} else {
  try {
    const res = await fetch(`${LIVE_SERVER}/api/health`, { signal: AbortSignal.timeout(2000) });
    if (!res.ok) throw new Error("bad health");
    serverUrl = LIVE_SERVER;

    const first = await save("chrome", "https://example.com/");
    check("live · save succeeds", first.ok, true);
    const repeat = await save("chrome", "https://example.com/");
    check("live · repeat is deduplicated", repeat.title, "Already in Pliny");
  } catch {
    console.log("SKIP  live server section (no server at " + LIVE_SERVER + ")");
  }
}

console.log(`\n${failureCount === 0 ? "ALL PASS" : `${failureCount} FAILURE(S)`}`);
process.exit(failureCount === 0 ? 0 : 1);
