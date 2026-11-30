# Quiet in Codex's side panel

A Codex plugin (local marketplace) whose MCP server opens Quiet in the thread's side panel as an MCP App
(`openai/ui` entrypoint `thread`, display mode `fullscreen` = the side panel). Not published anywhere.

- `plugins/quiet/`: first version. `server.mjs` (Node 18+, no dependencies) serves `panel.html`, a light
  reader that browses folders, searches, reads a note as Markdown and opens it in the Quiet app. Every
  tool is a read-only `quiet` command; `open_in_quiet` only navigates. No port is opened.
  `dev/host.mjs` frames the panel in a browser for development.
- `spike/wasm-probe.mjs`: the spike that runs Quiet itself (the wasm web build, `web/`) in the panel.

## Install (local, for testing)

```sh
codex plugin marketplace add <this folder>
codex plugin add quiet@quiet-local
```

Then refresh the Plugins page in the ChatGPT app (Codex) and start a **new** thread: a thread keeps the tool
list it started with, and a plugin's new MCP server is only picked up as a newly installed plugin.
Ask "Open my Quiet notes". To point it at a test library, add `"env": {"QUIET_MD_HOME": "<dir>"}` to the
server in `plugins/quiet/.mcp.json` before installing (the plugin is copied into `~/.codex/plugins/cache`).

## What the panel allows (measured 2026-11-29, ChatGPT app 26.1120)

- The iframe's origin is `https://mcp-registration-<hash>.web-sandbox.oaiusercontent.com`.
- With `_meta.ui.csp.connectDomains` / `resourceDomains` naming `http://127.0.0.1:<port>`: fetch, `<script>`,
  dynamic `import()` and `WebAssembly.compileStreaming` from that local server all work; inline wasm works.
  Undeclared hosts are blocked.
- `<base href>` is ignored: relative fetches go to the sandbox origin (404). The probe wraps `window.fetch`
  to send relative URLs to the local server.
- WebGPU is available: the web build renders exactly as the desktop app (home, sidebar, documents, images,
  caret). Tested with the site's demo library and with a library bundled on the spot by `web/bundle.py`.
- `.mcp.json` needs `"cwd": "."` for a relative `args` path; Codex resolves it to the plugin's cache folder.
