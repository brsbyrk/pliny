# Save to Pliny — browser extension

One-click capture from your browser to Pliny. Works with Chrome, Edge, Brave, and any Chromium browser (Manifest V3).

## Install (developer mode)

1. Run Pliny: `pliny serve` (dashboard at `http://localhost:3131`).
2. Open `chrome://extensions` (or `edge://extensions`).
3. Enable **Developer mode** (top-right).
4. Click **Load unpacked** and select this `browser-ext/` folder.

## Usage

- **Toolbar button** → save the current page.
- **Right-click a page** → "Save this page to Pliny".
- **Right-click a link** → "Save this link to Pliny".

## Configuration

Right-click the extension icon → **Options** to change the server URL (default `http://localhost:3131`). Useful if Pliny runs on another machine — e.g. `http://192.168.1.105:3131`.

## Notes

- The extension posts to `/api/ingest/add-url`, so the Pliny server must be running.
- No data is stored in the browser; the only setting saved is the server URL (via `chrome.storage.sync`).
