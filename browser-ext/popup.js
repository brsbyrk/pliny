// Save to Pliny — popup.
const api = globalThis.browser ?? globalThis.chrome;

const pageTitle = document.getElementById("page-title");
const pageUrl = document.getElementById("page-url");
const btnSave = document.getElementById("btn-save");
const status = document.getElementById("status");

function setStatus(kind, text) {
  status.className = `status ${kind}`;
  status.textContent = text;
}

function resetButton() {
  btnSave.disabled = false;
  btnSave.textContent = "Save to Pliny";
}

// Show the active tab. `tabs.query` works via activeTab (opening the popup is a
// user gesture) without requesting the broad `tabs` permission.
async function showActiveTab() {
  try {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    if (tab) {
      pageTitle.textContent = tab.title || "(untitled)";
      pageUrl.textContent = tab.url || "";
    } else {
      pageTitle.textContent = "(no tab)";
      btnSave.disabled = true;
    }
  } catch {
    pageTitle.textContent = "(unavailable)";
    btnSave.disabled = true;
  }
}
showActiveTab();

btnSave.addEventListener("click", async () => {
  const url = pageUrl.textContent;
  if (!url) return;

  btnSave.disabled = true;
  btnSave.textContent = "Saving...";
  setStatus("", "");

  let result;
  try {
    result = await api.runtime.sendMessage({ action: "save", url });
  } catch {
    setStatus("error", "❌ Server unreachable");
    resetButton();
    return;
  }

  if (result?.ok) {
    setStatus("success", `✅ ${result.title}`);
    setTimeout(() => window.close(), 1500);
  } else {
    setStatus("error", `❌ ${result?.message || "Unknown error"}`);
    resetButton();
  }
});
