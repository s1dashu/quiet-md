#!/usr/bin/env python3
"""Other apps timed the way run.py times Quiet, from outside, with nothing injected (appwatch.m):
exec to the window shown, to its first capture that isn't a flat colour (drawn) and to the capture
from which nothing changes (settled); memory (footprint, the process and its children, summed) at
the end. For comparisons (docs/performance/industry-metrics.md): Quiet can run here too, timed the
same way.

    python3 tools/perf/launch/other.py --out DIR [--runs 10] [--cold] [--file BIG.md] [--seconds 6] LABEL=APP ...

APP is an .app bundle. Each app runs once unmeasured first (its caches, its first-run setup), then
--runs times. --file opens that document in each (as a command-line argument, which AppKit, Electron
and Sublime all take as an open). --cold pushes the app's binary and its biggest files out of the page
cache before each run, as run.py's cold scenarios do. An app already running is left alone and
skipped: a second launch would only hand over to it. The apps' own state is kept apart where they
allow it (VS Code and its forks: a user-data folder under --out; Quiet: a library there), and windows
from the last session are not restored (-ApplePersistenceIgnoreState). Only processes started here
are stopped. Writes runs.jsonl and prints medians.
"""
import argparse, json, os, plistlib, shutil, signal, statistics, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import HERE, Usage, evict, tool, prefs


def children(pid):
    out = subprocess.run(['pgrep', '-P', str(pid)], capture_output=True, text=True).stdout.split()
    kids = [int(k) for k in out]
    return kids + [g for k in kids for g in children(k)]


def pids(exe):
    return [int(x) for x in subprocess.run(['pgrep', '-f', f'^{exe}'], capture_output=True, text=True).stdout.split()]


class Proc:
    def __init__(self, pid): self.pid = pid
    def wait(self, seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            try: os.kill(self.pid, 0)
            except ProcessLookupError: return True
            time.sleep(0.1)
        return False


def exe_of(app):
    info = plistlib.loads((Path(app) / 'Contents/Info.plist').read_bytes())
    return Path(app) / 'Contents/MacOS' / info['CFBundleExecutable'], info.get('CFBundleIdentifier', '')


def argv_for(label, app, exe, bid, work, file):
    a = ['-ApplePersistenceIgnoreState', 'YES']
    if bid == 'com.apple.TextEdit':
        a += ['-NSShowAppCentricOpenPanelInsteadOfUntitledFile', 'NO']  # an untitled document, not the open panel
    if (Path(app) / 'Contents/Frameworks/Electron Framework.framework').is_dir() and bid != 'abnerworks.Typora':
        # VS Code and its forks: a profile of their own, nothing restored, no welcome page
        # (no -ApplePersistenceIgnoreState: Code reads it as -s, --status, and quits)
        a = ['--user-data-dir', str(work / 'user-data'), '--extensions-dir', str(work / 'extensions'), '--disable-extensions',
              '--skip-welcome', '--skip-release-notes', '--disable-workspace-trust', '--new-window']
    return a


def one(label, app, args, tools, usage, work, env):
    exe, bid = exe_of(app)
    flags = argv_for(label, app, exe, bid, args.out / label, args.file)
    # Through Launch Services, as a double-click does (TextEdit and Notes quit at once when exec'd by
    # hand); the times count from the exec, which the kernel records, so what `open` does before it
    # is left out alike for every app. The document goes as an open event, as from the Finder.
    quiet = [x for k, v in env.items() if k.startswith(('QUIET_', 'DO_NOT')) for x in ('--env', f'{k}={v}')]
    before = set(pids(exe))
    subprocess.run(['open', '-n', '-F', '-a', app, *quiet, '--stdout', str(work / 'app.out'), '--stderr', str(work / 'app.out'), *([str(args.file)] if args.file else []), '--args', *flags], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    new = [q for q in pids(exe) if q not in before]
    if not new: return dict(app=label, file=bool(args.file), error='no process')
    p = Proc(min(new))  # the first: an Electron app starts more of its own binary (a relaunch, a crash reporter)
    w = subprocess.Popen([str(tools['appwatch']), str(p.pid), str(args.seconds)], stdout=subprocess.PIPE, text=True)
    got = {}
    for line in w.stdout:
        k, *v = line.split()
        got[k] = [float(x) for x in v]
    w.wait()
    tree = [p.pid, *children(p.pid)]
    mem = [usage.read(q) for q in tree]
    for q in reversed(tree):
        try: os.kill(q, signal.SIGTERM)
        except ProcessLookupError: pass
    if not p.wait(10):
        for q in tree:
            try: os.kill(q, signal.SIGKILL)
            except ProcessLookupError: pass
    r = dict(app=label, file=bool(args.file))
    s = got.get('start', [None])[0]
    if s:
        for k in ('window', 'drawn', 'settled'):
            if k in got: r[k] = round((got[k][0] - s) * 1e3, 1)
        if 'settled' in got: r['captures'] = int(got['settled'][1])
    r['footprint_mib'] = round(sum(m['footprint'] for m in mem if m), 1)
    r['peak_mib'] = round(sum(m['peak'] for m in mem if m), 1)
    r['processes'] = len([m for m in mem if m])
    return r


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', type=Path, required=True)
    ap.add_argument('--runs', type=int, default=10)
    ap.add_argument('--seconds', type=float, default=6)
    ap.add_argument('--file', type=Path)
    ap.add_argument('--cold', action='store_true')
    ap.add_argument('--pause', type=float, default=1.5)
    ap.add_argument('--quiet-lib', type=Path, help="a library template for Quiet (run.py's fixtures/blank); else an empty one, which gets the guides")
    ap.add_argument('apps', nargs='+')
    args = ap.parse_args()
    # absolute: an app launched through Launch Services starts in /
    args.out = args.out.resolve(); args.file = args.file and args.file.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    tools = dict(appwatch=tool(args.out, 'appwatch', 'appwatch.m', ['-fobjc-arc', '-framework', 'Cocoa']))
    usage = Usage()
    apps = [a.split('=', 1) for a in args.apps]
    env = {k: v for k, v in os.environ.items() if not k.startswith(('FDL_', 'QPERF_', 'QUIET_', 'DYLD_'))}
    lib = args.out / 'quiet-lib'
    if args.quiet_lib and not lib.exists(): shutil.copytree(args.quiet_lib, lib, symlinks=True)
    lib.mkdir(exist_ok=True); prefs(lib, 'other')
    env.update(QUIET_MD_HOME=str(lib), QUIET_NO_TELEMETRY='1', DO_NOT_TRACK='1')
    results = args.out / 'runs.jsonl'
    for label, app in apps:
        exe, _ = exe_of(app)
        if pids(exe):
            print(f'{label}: already running, skipped', file=sys.stderr); continue
        for i in range(-1, args.runs):
            work = args.out / label / str(i)
            work.mkdir(parents=True, exist_ok=True)
            cached = None
            if args.cold and i >= 0:
                big = sorted((f for f in Path(app).rglob('*') if f.is_file() and not f.is_symlink()), key=lambda f: -f.stat().st_size)[:20]
                cached = evict([exe, *big, *([args.file] if args.file else [])])
            r = one(label, app, args, tools, usage, work, env)
            r['run'] = i; r['cold'] = args.cold
            if cached is not None: r['evicted'] = cached
            print(label, i, json.dumps({k: r.get(k) for k in ('window', 'drawn', 'settled', 'footprint_mib')}), flush=True)
            if i >= 0:
                with results.open('a') as f: f.write(json.dumps(r) + '\n')
            time.sleep(args.pause)
    rows = [json.loads(l) for l in results.read_text().splitlines()] if results.exists() else []
    for label, _ in apps:
        rs = [r for r in rows if r['app'] == label and r['cold'] == args.cold and r['file'] == bool(args.file)]
        med = lambda k: (lambda v: round(statistics.median(v)) if v else None)([r[k] for r in rs if r.get(k) is not None])
        print(f'{label:12} n={len(rs):2} window {med("window")} drawn {med("drawn")} settled {med("settled")} footprint {med("footprint_mib")} MiB peak {med("peak_mib")}')


if __name__ == '__main__':
    main()
