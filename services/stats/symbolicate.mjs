// Turns crash reports' "module + offset" frames into functions and lines, with the debug files each
// release keeps in the private R2 bucket quiet-md-symbols (scripts/upload-symbols.sh), and stores
// them in crash_symbols for the dashboard's 崩溃 page. Runs on a Mac (atos for macOS crashes;
// llvm-symbolizer, from Homebrew's llvm, for Windows, Linux and Android) through wrangler.
//
//   node symbolicate.mjs                       every (crash, version, system) not resolved yet
//   node symbolicate.mjs --env staging         the staging database
//   node symbolicate.mjs --all                 again for all
//   node symbolicate.mjs --symbols <file>      this debug file for every report (tests, local builds)
//
// Debug files are cached in ~/Library/Caches/quiet-md-symbols/<version>/<os>-<arch>/.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (k) => { const i = args.indexOf(k); return i >= 0 ? args[i + 1] : undefined; };
const staging = opt('--env') === 'staging';
const DB = staging ? 'quiet-md-stats-staging' : 'quiet-md-stats';
const BUCKET = 'quiet-md-symbols';
const CACHE = join(homedir(), 'Library/Caches/quiet-md-symbols');
const own = (m) => /^(lib)?quiet_md(\.exe|\.so)?$/.test(m);

function wrangler(...a) {
  return execFileSync('npx', ['-y', 'wrangler@4', ...a, ...(staging ? ['--env', 'staging'] : [])], { cwd: here, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'] });
}
function query(sql) { return JSON.parse(wrangler('d1', 'execute', DB, '--remote', '--json', '--command', sql))[0].results; }

/// The debug files for a release, from the bucket into the cache; null when it has none.
function symbols(version, os, arch) {
  if (opt('--symbols')) return { main: opt('--symbols') };
  const dir = join(CACHE, version, `${os}-${arch}`);
  mkdirSync(dir, { recursive: true });
  const get = (name) => {
    const to = join(dir, name);
    if (existsSync(to)) return to;
    try { wrangler('r2', 'object', 'get', `${BUCKET}/${version}/${os}-${arch}/${name}`, '--remote', '--file', to); return existsSync(to) ? to : null; } catch { return null; }
  };
  if (os === 'macos') {
    const zip = get('quiet_md.dSYM.zip');
    if (!zip) return null;
    const dwarf = (d) => join(d, 'quiet_md.dSYM/Contents/Resources/DWARF/quiet_md');
    if (!existsSync(dwarf(dir))) execFileSync('ditto', ['-x', '-k', zip, dir]);
    return existsSync(dwarf(dir)) ? { main: dwarf(dir) } : null;
  }
  if (os === 'windows') { const exe = get('quiet_md.exe'), pdb = get('quiet_md.pdb'); return exe && pdb ? { main: exe } : null; }
  if (os === 'linux') { const bin = get('quiet_md'), dwp = get('quiet_md.dwp'); return bin ? { main: bin, dwp } : null; }
  if (os === 'android') { const so = get('libquiet_md.so'); return so ? { main: so } : null; }
  return null;
}

function llvmSymbolizer() {
  for (const p of ['/opt/homebrew/opt/llvm/bin/llvm-symbolizer', '/usr/local/opt/llvm/bin/llvm-symbolizer']) if (existsSync(p)) return p;
  try { return execFileSync('which', ['llvm-symbolizer'], { encoding: 'utf8' }).trim() || null; } catch { return null; }
}

function demangle(names) {
  try { return execFileSync('rustfilt', [], { input: names.join('\n'), encoding: 'utf8' }).split('\n'); } catch { return names; }
}

/// [function, file:line] for each address (already the address to look up), in order.
function resolve(sym, os, arch, addrs) {
  if (!addrs.length) return [];
  if (os === 'macos') {
    const out = execFileSync('atos', ['-o', sym.main, '-arch', arch === 'aarch64' ? 'arm64' : 'x86_64', '-l', '0x100000000', ...addrs.map((a) => '0x' + a.toString(16))], { encoding: 'utf8' }).trim().split('\n');
    return out.map((l) => {
      const m = l.match(/^(.*?) \(in [^)]*\)(?: \(([^)]*)\))?(?: \+ \d+)?$/);
      return m ? [m[1], m[2] || ''] : [l, ''];
    });
  }
  const tool = llvmSymbolizer();
  if (!tool) { console.warn('llvm-symbolizer not found (brew install llvm): frames stay as offsets'); return addrs.map(() => ['', '']); }
  const a = ['--demangle', '--functions=linkage', '--obj', sym.main, ...(sym.dwp ? ['--dwp', sym.dwp] : [])];
  const out = execFileSync(tool, a, { input: addrs.map((x) => '0x' + x.toString(16)).join('\n'), encoding: 'utf8' }).trim().split(/\n\n/);
  return out.map((b) => { const [f, loc] = b.split('\n'); return [f === '??' ? '' : f, (loc || '').replace(/^\?\?:0(:0)?$/, '')]; });
}

/// Frames that are the panic machinery, the crash handler or the runtime, not where it went wrong.
const MACHINERY = /^(std::|core::|alloc::|rust_begin_unwind|rust_panic|__rust|_rust|panic_|quiet_md::crash::(install|panicked|frames)|quiet_md::logging::|<alloc::boxed::Box<F,A> as core::ops::function::Fn)/;

function symbolicate(row, sym) {
  const r = JSON.parse(row.report);
  // Frame 0 of the system's report is where it stopped; the others are return addresses, one past the call.
  const base = r.os === 'windows' ? 0x140000000 : r.os === 'macos' ? 0x100000000 : 0;
  const mine = r.frames.map((f, i) => own(f[0]) ? base + f[1] - (i > 0 || r.kind !== 'ips' ? 1 : 0) : null);
  const addrs = mine.filter((a) => a !== null);
  const got = resolve(sym, r.os, r.arch, addrs);
  const names = demangle(got.map((g) => g[0]));
  let k = 0;
  const lines = r.frames.map((f, i) => {
    if (mine[i] === null) return { own: false, text: `#${String(i).padStart(2, '0')} ${f[0]} +0x${f[1].toString(16)}` };
    const fn = (names[k] || '').replace(/::h[0-9a-f]{16}$/, ''), loc = got[k][1]; k++;
    return { own: true, fn, text: `#${String(i).padStart(2, '0')} ${f[0]} ${fn || '+0x' + f[1].toString(16)}${loc ? '  ' + loc : ''}`, loc };
  });
  const first = lines.find((l) => l.own && l.fn && !MACHINERY.test(l.fn));
  const where = r.kind === 'panic' ? r.location : first ? `${first.fn}${first.loc ? ' (' + first.loc + ')' : ''}` : '';
  const title = r.kind === 'panic' ? `panic: ${r.message || '(no message)'} @ ${where}${first ? ' in ' + first.fn : ''}` : `${r.code} in ${where || '?'}`;
  return { title: title.slice(0, 300), text: lines.map((l) => l.text).join('\n') };
}

const sql = (s) => `'${String(s).replace(/'/g, "''")}'`;
const pending = query(`SELECT r.sig, r.version, r.os, r.arch, r.report FROM crash_reports r
  JOIN (SELECT MAX(id) AS id FROM crash_reports GROUP BY sig, version, os, arch) m ON m.id = r.id
  ${args.includes('--all') ? '' : 'WHERE NOT EXISTS (SELECT 1 FROM crash_symbols s WHERE s.sig = r.sig AND s.version = r.version AND s.os = r.os AND s.arch = r.arch)'}`);
const writes = [];
for (const row of pending) {
  const sym = symbols(row.version, row.os, row.arch);
  if (!sym) { console.log(`no debug files for ${row.version} ${row.os}-${row.arch} (${row.sig})`); continue; }
  const s = symbolicate(row, sym);
  console.log(`${row.sig} ${row.version} ${row.os}-${row.arch}: ${s.title}`);
  writes.push(`INSERT OR REPLACE INTO crash_symbols (sig, version, os, arch, title, text, at) VALUES (${[row.sig, row.version, row.os, row.arch, s.title, s.text, new Date().toISOString()].map(sql).join(', ')});`);
}
if (writes.length) {
  const f = join(mkdtempSync(join(tmpdir(), 'quiet-sym-')), 'w.sql');
  writeFileSync(f, writes.join('\n'));
  wrangler('d1', 'execute', DB, '--remote', '--file', f);
}
console.log(`${writes.length} of ${pending.length} resolved`);
