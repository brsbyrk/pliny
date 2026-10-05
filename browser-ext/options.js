// Save to Pliny — options.
const api = globalThis.browser ?? globalThis.chrome;

// Keep this default identical to background.js — one value, one meaning.
const DEFAULT_SERVER_URL = "http://localhost:3131";

// Accept only http(s) URLs so a typo cannot silently break every save.
function normaliseServerUrl(raw) {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!/^https?:\/\/.+/i.test(trimmed)) return null;
  return trimmed;
}

const input = document.getElementById("server-url");
const btnSave = document.getElementById("btn-save-options");
const status = document.getElementById("status");

function setStatus(kind, text) {
  status.className = `status ${kind}`;
  status.textContent = text;
}

async function load() {
  const { serverUrl } = await api.storage.sync.get({ serverUrl: DEFAULT_SERVER_URL });
  input.value = serverUrl;
}
load();

btnSave.addEventListener("click", async () => {
  const url = normaliseServerUrl(input.value);
  if (!url) {
    setStatus("error", "❌ Enter a full http(s) URL");
    return;
  }
  input.value = url;
  await api.storage.sync.set({ serverUrl: url });
  setStatus("success", "✅ Saved");
  setTimeout(() => setStatus("", ""), 2000);
});
