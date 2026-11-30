#!/usr/bin/env node
// A stand-in host for working on the panel in a browser: it serves a page that frames panel.html the way
// an MCP Apps host does (answers ui/initialize, forwards tools/call to server.mjs over stdio).
// Development only; it listens on 127.0.0.1. Usage: QUIET_MD_HOME=<test library> node dev/host.mjs [port]

import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
const port = Number(process.argv[2] || 8790)
const mcp = spawn(process.execPath, [join(ROOT, 'server.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] })
const waiting = new Map(); let id = 1
createInterface({ input: mcp.stdout }).on('line', l => { const m = JSON.parse(l); waiting.get(m.id)?.(m); waiting.delete(m.id) })
const ask = (method, params) => new Promise(ok => { const n = id++; waiting.set(n, ok); mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n') })

const HOST = `<!doctype html><meta charset="utf-8"><title>Quiet panel · dev host</title>
<style>body{margin:0;display:flex;height:100vh;font:13px system-ui;background:#f4f4f5}#chat{flex:1;padding:24px;color:#71717a}
iframe{width:min(520px,60vw);border:0;border-left:1px solid #e4e4e7;background:#fff}</style>
<div id="chat">Conversation (stand-in). Theme: <a href="?theme=light">light</a> · <a href="?theme=dark">dark</a> · <a href="?open=Markdown%20example">open a note</a></div>
<iframe id="f" sandbox="allow-scripts allow-same-origin"></iframe>
<script>
const q = new URLSearchParams(location.search), f = document.getElementById('f')
const theme = q.get('theme') || 'light', open = q.get('open')
window.addEventListener('message', async (ev) => {
  const m = ev.data; if (!m || m.jsonrpc !== '2.0' || m.id === undefined) return
  const reply = (r) => f.contentWindow.postMessage({ jsonrpc: '2.0', id: m.id, ...r }, '*')
  if (m.method === 'ui/initialize') {
    reply({ result: { protocolVersion: '2026-01-26', hostInfo: { name: 'dev-host', version: '0' }, hostCapabilities: {}, hostContext: { theme, locale: q.get('locale') || navigator.language, displayMode: 'fullscreen' } } })
    if (open) setTimeout(() => f.contentWindow.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/tool-result', params: { structuredContent: { path: open } } }, '*'), 50)
  } else if (m.method === 'ui/open-link') { window.open(m.params.url); reply({ result: {} }) }
  else { const r = await fetch('/rpc', { method: 'POST', body: JSON.stringify({ method: m.method, params: m.params }) }).then(r => r.json()); reply(r.error ? { error: r.error } : { result: r.result }) }
})
fetch('/rpc', { method: 'POST', body: JSON.stringify({ method: 'resources/read', params: { uri: 'ui://quiet/panel' } }) }).then(r => r.json()).then(r => { f.srcdoc = r.result.contents[0].text })
</script>`

createServer(async (req, res) => {
  if (req.method === 'POST' && req.url === '/rpc') {
    let body = ''; for await (const c of req) body += c
    const { method, params } = JSON.parse(body)
    res.setHeader('content-type', 'application/json'); return res.end(JSON.stringify(await ask(method, params)))
  }
  res.setHeader('content-type', 'text/html; charset=utf-8'); res.end(HOST)
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}/`))
