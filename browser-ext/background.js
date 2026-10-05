// Save to Pliny — background (MV3 service worker on Chromium, event page on Firefox).
//
// Cross-browser: Firefox exposes `browser`, Chromium exposes `chrome`. Both
// support promise-based MV3 APIs, so a single code path serves both. The one
// exception is `runtime.onMessage`, where Chrome requires the callback form.
const api = globalThis.browser ?? globalThis.chrome;

const DEFAULT_SERVER_URL = "http://localhost:3131";

async function getServerUrl() {
  const { serverUrl } = await api.storage.sync.get({ serverUrl: DEFAULT_SERVER_URL });
  return serverUrl;
}

/** POST a URL to Pliny. Throws on transport or server error. */
async function saveToPliny(url) {
  const serverUrl = await getServerUrl();

  let res;
  try {
    res = await fetch(`${serverUrl}/api/ingest/add-url`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ url }),
    });
  } catch {
    throw new Error(`cannot reach ${serverUrl}`);
  }
  if (!res.ok) {
    // Prefer the server's own message when it sends one.
    const detail = await res.json().catch(() => null);
    throw new Error(detail?.error || `server error ${res.status}`);
  }
  return res.json();
}

/** Map the server's response to a single user-facing result. One place, one meaning. */
function describeResult(result) {
  switch (result?.status) {
    case "ingested":
      return { ok: true, title: "Saved to Pliny", message: result.entry_id || "Saved" };
    case "duplicate":
      return { ok: true, title: "Already in Pliny", message: result.entry_id || "Already saved" };
    case "no_content":
      return { ok: false, title: "Nothing to save", message: "Could not extract content from this page" };
    default:
      return { ok: false, title: "Save failed", message: result?.error || "Unknown error" };
  }
}

async function report(title, message) {
  // Best-effort only: a notification failure must not break the save.
  try {
    await api.notifications.create({
      type: "basic",
      iconUrl: "icons/icon48.png",
      title,
      message,
    });
  } catch {
    /* notifications unavailable */
  }
}

// Context menus, created once on install (they persist across restarts).
api.runtime.onInstalled.addListener(() => {
  api.contextMenus.create({
    id: "save-page",
    title: "Save this page to Pliny",
    contexts: ["page"],
  });
  api.contextMenus.create({
    id: "save-link",
    title: "Save this link to Pliny",
    contexts: ["link"],
  });
});

api.contextMenus.onClicked.addListener(async (info) => {
  const url =
    info.menuItemId === "save-link"
      ? info.linkUrl
      : info.menuItemId === "save-page"
        ? info.pageUrl
        : null;
  if (!url) return;

  try {
    const { title, message } = describeResult(await saveToPliny(url));
    await report(title, message);
  } catch (err) {
    await report("Save failed", err.message);
  }
});

// Popup → background. Callback form with `return true`: Chrome's onMessage does
// not support returning a promise, and this form works in both engines.
api.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.action !== "save") return false;

  saveToPliny(message.url)
    .then((data) => sendResponse(describeResult(data)))
    .catch((err) => sendResponse({ ok: false, title: "Save failed", message: err.message }));
  return true; // keep the channel open for the async response
});
