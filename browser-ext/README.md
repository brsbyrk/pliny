# Save to Pliny — browser extension

One-click capture from your browser into Pliny. Cross-browser: a single codebase
serves Chromium browsers and Firefox.

## Browser support

| Browser | Status | Notes |
|---|---|---|
| **Chrome, Edge, Brave, Opera, Vivaldi** | ✅ Works | Load `manifest.json` |
| **Firefox** | ✅ Works | Load `manifest.firefox.json` (Firefox MV3 uses an event page, not a service worker) |
| **Safari** | ❌ Not supported | Safari extensions need an Xcode app wrapper and an Apple Developer account — see below |

The two manifests exist because Manifest V3 is not identical across engines:
Chromium runs the background script as a **service worker**
(`"background": { "service_worker": ... }`), while Firefox uses an **event page**
(`"background": { "scripts": [...] }`). The JavaScript itself is shared — it
targets the promise-based API that both engines expose.

## Install

**Chromium (Chrome / Edge / Brave / Opera)**

1. Run Pliny: `pliny serve` (dashboard at `http://localhost:3131`).
2. Open `chrome://extensions` (or `edge://extensions`).
3. Enable **Developer mode**.
4. **Load unpacked** → select this `browser-ext/` folder.

**Firefox**

1. Copy `manifest.firefox.json` over `manifest.json`
   (`cp manifest.firefox.json manifest.json`), or load the folder as a temporary
   add-on after renaming it.
2. Open `about:debugging#/runtime/this-firefox`.
3. **Load Temporary Add-on…** → select `manifest.json`.

> Permanent Firefox installs need signing via
> [addons.mozilla.org](https://addons.mozilla.org). A temporary add-on is removed
> when Firefox restarts.

## Usage

- **Toolbar button** → save the current page.
- **Right-click a page** → "Save this page to Pliny".
- **Right-click a link** → "Save this link to Pliny".

## Configuration

Right-click the extension icon → **Options** to set the server URL
(default `http://localhost:3131`). Point it at another machine if Pliny runs
elsewhere, e.g. `http://192.168.1.105:3131`.

## Permissions — why so broad?

`host_permissions` covers `http://*/*` and `https://*/*` because the Pliny
**server URL is user-configurable**: it may be localhost, a LAN address, or a
remote domain, and a background `fetch` needs host permission for whichever
origin is configured. Nothing is read from the pages you browse — the extension
only reads the current tab's URL and posts it to your server.

## Development

```bash
npm install
npm run lint        # oxlint (same linter as the dashboard)
npm test            # drives the real background.js against a stub + a live server
```

`npm test` loads `background.js` with a mocked browser API and checks every
server response shape and the POST request shape, under both engine shims
(Chromium's `chrome` and Firefox's `browser`). The live-server section is skipped
when no Pliny server is running.

## Notes

- The extension posts to `/api/ingest/add-url`, so the Pliny server must be running.
- No page content is stored in the browser; the only saved setting is the server URL.

## Why not Safari

Safari web extensions must be wrapped in a native macOS/iOS app, converted with
Apple's `safari-web-extension-converter`, and distributed through the App Store
(Apple Developer Program, $99/yr). That is a separate packaging project, not a
manifest tweak — so Safari is deliberately out of scope for now.
