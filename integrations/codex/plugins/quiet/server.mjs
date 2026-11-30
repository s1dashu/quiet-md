#!/usr/bin/env node
// Quiet in the agent's side panel: an MCP server (stdio, JSON-RPC one message per line) with one MCP App.
// Codex shows the app as a tab in the thread's side panel (`openai/ui` entrypoint `thread`, fullscreen).
// The page asks for data with app-only tools; every tool is a read-only `quiet` command line, except
// `open_in_quiet`, which only navigates the desktop app. No port is opened, nothing is written.
// No dependencies: Node 18+ and the `quiet` command (QUIET_BIN, PATH, ~/.local/bin or the app bundle).

import { spawn } from 'node:child_process'
import { existsSync, readFileSync, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, extname, join, resolve, sep } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
const VERSION = '0.1.0'
const URI = 'ui://quiet/panel'
const MIME = 'text/html;profile=mcp-app'

function findQuiet() {
  if (process.env.QUIET_BIN) return process.env.QUIET_BIN
  for (const d of (process.env.PATH || '').split(':')) if (d && existsSync(join(d, 'quiet'))) return join(d, 'quiet')
  const tries = [join(homedir(), '.local/bin/quiet'), '/Applications/Quiet.app/Contents/MacOS/quiet', '/Applications/quiet.md.app/Contents/MacOS/quiet']
  return tries.find(p => existsSync(p)) || 'quiet'
}
const QUIET = findQuiet()

/// Runs `quiet ARGS --json`; resolves to the parsed output, rejects with the CLI's own error.
function quiet(args) {
  return new Promise((ok, fail) => {
    const p = spawn(QUIET, [...args, '--json'], { stdio: ['ignore', 'pipe', 'pipe'] })
    let out = '', err = ''
    p.stdout.on('data', d => out += d); p.stderr.on('data', d => err += d)
    p.on('error', e => fail(new Error(e.code === 'ENOENT' ? `找不到 quiet 命令（${QUIET}）。在 Quiet 的 设置 › 连接 Agent 里安装命令行工具，或设置 QUIET_BIN。` : e.message)))
    p.on('close', code => {
      let v; try { v = JSON.parse(out || err) } catch { v = undefined }
      if (code === 0 && v !== undefined) return ok(v)
      fail(new Error(v?.error ? `${v.error.message}${v.error.hint ? `（${v.error.hint}）` : ''}` : (err || out || `quiet exited ${code}`).trim()))
    })
  })
}

// Images in a note are absolute paths into its folder's `.assets`; the panel's sandbox can load none
// of them, so the ones inside a top-level folder come back inline (small ones, a budget per note).
const IMAGE_TYPES = { '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.svg': 'image/svg+xml' }
async function inlineImages(text) {
  const roots = (await quiet(['ls'])).filter(f => f.available && f.dir).map(f => resolve(f.dir) + sep)
  let budget = 6 << 20
  return text.replace(/<img src="([^"]+)"/g, (all, src) => {
    const p = resolve(src), type = IMAGE_TYPES[extname(p).toLowerCase()]
    if (!type || !roots.some(r => p.startsWith(r))) return all
    try {
      const n = statSync(p).size
      if (n > 2 << 20 || n > budget) return all
      budget -= n
      return `<img src="data:${type};base64,${readFileSync(p).toString('base64')}"`
    } catch { return all }
  })
}

const str = (d) => ({ type: 'string', description: d })
const APP_ONLY = { ui: { resourceUri: URI, visibility: ['app'] }, 'ui/resourceUri': URI }
const READ_ONLY = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }

const TOOLS = [
  {
    name: 'open_quiet_panel',
    title: 'Open Quiet',
    description: 'Open the Quiet notes panel beside the conversation: browse folders, search and read notes, and open one in the Quiet app. Give `path` (a document path or title, as `quiet` takes it) to open that note in the panel.',
    inputSchema: { type: 'object', properties: { path: str('A document to show first (optional)') } },
    annotations: READ_ONLY,
    _meta: { ui: { resourceUri: URI }, 'ui/resourceUri': URI, 'openai/ui': { entrypoints: [{ type: 'thread' }], preferredModelDisplayMode: 'fullscreen' } },
    run: async ({ path }) => ({ text: path ? `Quiet panel opened at ${path}.` : 'Quiet panel opened.', data: { path: path || null } }),
  },
  {
    name: 'panel_list', title: 'List a folder', description: 'The folders and documents in a folder; no path lists the top-level folders.',
    inputSchema: { type: 'object', properties: { path: str('Folder path, e.g. "Quiet Notes/Work"') } }, annotations: READ_ONLY, _meta: APP_ONLY,
    run: async ({ path }) => ({ data: { path: path || '', items: await quiet(path ? ['ls', path] : ['ls']) } }),
  },
  {
    name: 'panel_search', title: 'Search notes', description: 'Search every document for words.',
    inputSchema: { type: 'object', properties: { query: str('Words to find'), in: str('Only inside this folder') }, required: ['query'] }, annotations: READ_ONLY, _meta: APP_ONLY,
    run: async ({ query, in: folder }) => ({ data: await quiet(['find', ...String(query).split(/\s+/).filter(Boolean), '--limit', '30', ...(folder ? ['--in', folder] : [])]) }),
  },
  {
    name: 'panel_read', title: 'Read a note', description: 'A document as Markdown, with its outline.',
    inputSchema: { type: 'object', properties: { path: str('Document path, title or id') }, required: ['path'] }, annotations: READ_ONLY, _meta: APP_ONLY,
    run: async ({ path }) => {
      const doc = await quiet(['read', path, '--as', 'md', '--max-chars', '200000'])
      return { data: { ...doc, text: await inlineImages(doc.text || '') } }
    },
  },
  {
    name: 'panel_table', title: 'Read a database', description: 'A database\'s rows as Markdown.',
    inputSchema: { type: 'object', properties: { path: str('Database path') }, required: ['path'] }, annotations: READ_ONLY, _meta: APP_ONLY,
    run: async ({ path }) => ({ data: await quiet(['table', path, '--limit', '200']) }),
  },
  {
    name: 'open_in_quiet', title: 'Open in Quiet', description: 'Show a document (optionally at a block, DOC#REF) or a folder in the Quiet desktop app. It only navigates.',
    inputSchema: { type: 'object', properties: { path: str('Document path, DOC#REF, or a folder'), folder: { type: 'boolean' } }, required: ['path'] },
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false }, _meta: { ui: { resourceUri: URI, visibility: ['model', 'app'] }, 'ui/resourceUri': URI },
    run: async ({ path, folder }) => ({ text: `Opened ${path} in Quiet.`, data: await quiet(folder ? ['open', '--folder', path] : ['open', path]) }),
  },
]

function panelHtml() { return readFileSync(join(HERE, 'panel.html'), 'utf8') }

async function handle(msg) {
  const { method, params } = msg
  switch (method) {
    case 'initialize':
      return {
        protocolVersion: params?.protocolVersion || '2025-06-18',
        capabilities: { tools: { listChanged: false }, resources: { listChanged: false } },
        serverInfo: { name: 'quiet', title: 'Quiet', version: VERSION },
        instructions: 'Quiet is the user\'s notes app. `open_quiet_panel` shows their notes beside the conversation; `open_in_quiet` shows one in the desktop app. To read or change notes use the `quiet` command line (run `quiet guide` first).',
      }
    case 'ping': return {}
    case 'tools/list': return { tools: TOOLS.map(({ run, ...t }) => t) }
    case 'tools/call': {
      const t = TOOLS.find(t => t.name === params?.name)
      if (!t) throw Object.assign(new Error(`no tool ${params?.name}`), { code: -32602 })
      try {
        const r = await t.run(params.arguments || {})
        return { content: [{ type: 'text', text: r.text ?? JSON.stringify(r.data) }], structuredContent: r.data }
      } catch (e) { return { content: [{ type: 'text', text: e.message }], isError: true } }
    }
    case 'resources/list': return { resources: [{ uri: URI, name: 'Quiet panel', mimeType: MIME }] }
    case 'resources/templates/list': return { resourceTemplates: [] }
    case 'resources/read':
      if (params?.uri !== URI) throw Object.assign(new Error(`no resource ${params?.uri}`), { code: -32602 })
      return { contents: [{ uri: URI, mimeType: MIME, text: panelHtml(), _meta: {
        ui: { prefersBorder: false, csp: { connectDomains: [], resourceDomains: [] } },
        'openai/ui': { preferredDisplayMode: 'fullscreen', availableDisplayModes: ['inline', 'fullscreen'] },
      } }] }
    default: throw Object.assign(new Error(`method not found: ${method}`), { code: -32601 })
  }
}

const send = (m) => process.stdout.write(JSON.stringify(m) + '\n')
createInterface({ input: process.stdin }).on('line', async (line) => {
  if (!line.trim()) return
  let msg; try { msg = JSON.parse(line) } catch { return send({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'parse error' } }) }
  if (msg.id === undefined) return // notifications
  try { send({ jsonrpc: '2.0', id: msg.id, result: await handle(msg) }) }
  catch (e) { send({ jsonrpc: '2.0', id: msg.id, error: { code: e.code || -32603, message: e.message } }) }
})
