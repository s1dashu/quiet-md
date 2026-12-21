#!/usr/bin/env python3
"""Launch, open and input-response timing for Quiet builds (README.md).

    python3 tools/perf/launch/run.py --fixtures <dir> --out <dir> \
        --app 0.1.14=<bundle.app> --app 0.2.1=<bundle.app> [--runs 5] [--capture 400] scenario ...

Each run starts the app with qperf.dylib injected, its own library copy under $TMPDIR
(QUIET_MD_HOME) and its own log folder, waits the scenario's seconds and quits it. Builds
alternate run by run. Output: <out>/runs.jsonl (one line per run) and a summary table.
Times are ms since the process's exec (the kernel's start time).
"""
import argparse, json, os, re, shutil, signal, statistics, struct, subprocess, sys, tempfile, threading, time, zlib, ctypes
from pathlib import Path

HERE = Path(__file__).resolve().parent

# mode: 'first' copies the template for every run (the library seen for the first time by this
# build: index, migration, the guides on an empty one); 'warm' keeps one copy, opened once
# before the measured runs. open: a file in the library named on the command line.
SCENARIOS = {
    'launch-empty-first': dict(fixture='empty', mode='first', seconds=5),
    'launch-guides': dict(fixture='empty', mode='warm', seconds=5),
    'launch-1k': dict(fixture='notes-1k', mode='warm', seconds=5),
    'open-10k-first': dict(fixture='notes-10k', mode='first', seconds=15),
    'open-10k': dict(fixture='notes-10k', mode='warm', seconds=8),
    'open-normal': dict(fixture='normal', mode='warm', open='Normal.md', seconds=5),
    'open-100mb': dict(fixture='md-100mb', mode='warm', open='Big.md', seconds=45),
    # Input probes start this many ms after exec, then every interval.
    'type-normal': dict(fixture='normal', mode='warm', open='Normal.md', seconds=9,
                        probe=dict(QPERF_PROBE='type', QPERF_PROBE_START_MS=3000, QPERF_PROBE_INTERVAL_MS=120, QPERF_PROBE_COUNT=40)),
    'scroll-normal': dict(fixture='normal', mode='warm', open='Normal.md', seconds=9, capture=0,
                          probe=dict(QPERF_PROBE='scroll', QPERF_PROBE_START_MS=3000, QPERF_PROBE_INTERVAL_MS=4, QPERF_PROBE_COUNT=1000,
                                     QPERF_PROBE_DELTA=-6)),
    'launch-flat-10k': dict(fixture='flat-10k', mode='warm', seconds=8),
    # Memory 30 s after launch on 15,000 notes in one folder (docs/MEMORY.md); run with --capture 0.
    'launch-flat-15k': dict(fixture='flat-15k', mode='warm', seconds=30),
    'launch-flat-15k-3s': dict(fixture='flat-15k', mode='warm', seconds=3),
    'open-50mb': dict(fixture='md-50mb', mode='warm', open='Big.md', seconds=30),
    # A 50 MB Markdown file (goals.md 7b): an x every 25 ms from 100 ms (typeable), then typing, the
    # scrollbar dragged down and back, and memory once it settles. The typing scenarios write the file.
    'typeable-50mb': dict(fixture='md-50mb', mode='warm', open='Big.md', seconds=12, typed=True,
                          probe=dict(QPERF_PROBE='type', QPERF_PROBE_START_MS=100, QPERF_PROBE_INTERVAL_MS=25, QPERF_PROBE_COUNT=200)),
    'type-50mb': dict(fixture='md-50mb', mode='warm', open='Big.md', seconds=20, capture=0, typed=True,
                      probe=dict(QPERF_PROBE='type', QPERF_PROBE_START_MS=8000, QPERF_PROBE_INTERVAL_MS=60, QPERF_PROBE_COUNT=100)),
    'drag-50mb': dict(fixture='md-50mb', mode='warm', open='Big.md', seconds=22, capture=0,
                      probe=dict(QPERF_PROBE='drag', QPERF_PROBE_START_MS=8000, QPERF_PROBE_INTERVAL_MS=16, QPERF_PROBE_COUNT=362,
                                 QPERF_PROBE_DELTA=2, QPERF_PROBE_XPT=4, QPERF_PROBE_Y=0.08)),
    'mem-50mb': dict(fixture='md-50mb', mode='warm', open='Big.md', seconds=40, idle=30, capture=0, footprint=True),
    # The sidebar's list: All notes (10,000 rows) expanded, wheel at 250 Hz.
    'scroll-list-sidebar': dict(fixture='flat-10k', mode='warm', seconds=10, capture=0,
                                probe=dict(QPERF_PROBE='scroll', QPERF_PROBE_START_MS=4000, QPERF_PROBE_INTERVAL_MS=4, QPERF_PROBE_COUNT=1000,
                                           QPERF_PROBE_DELTA=-6, QPERF_PROBE_X=0.08)),
    # The gate (suite.py, docs/performance/gate.md). launch-*: until the window, first frame, content and
    # the app's own launch marks; `idle`: the scenario's last seconds are the app left alone.
    'launch-blank': dict(fixture='blank', mode='warm', seconds=6, idle=3),
    'launch-library': dict(fixture='guides', mode='warm', seconds=6, idle=3),
    'launch-15k': dict(fixture='flat-15k', mode='warm', seconds=8, idle=3),
    # A usual library: 500 Markdown notes in a few levels of folders, short and long, some pictures (fixtures.py md-500).
    'launch-md500': dict(fixture='md-500', mode='warm', seconds=6, idle=3),
    # Cold: before each run the page cache is emptied of the app and its library (evict.py: memory taken
    # by another process until the system has dropped them, then given back), as after a restart; `evicted`
    # in the run's line says how much of them was still cached (0 %: as intended).
    'launch-blank-cold': dict(fixture='blank', mode='warm', cold='evict', seconds=6, idle=3),
    'launch-md500-cold': dict(fixture='md-500', mode='warm', cold='evict', seconds=6, idle=3),
    'launch-15k-cold': dict(fixture='flat-15k', mode='warm', cold='evict', seconds=8, idle=3),
    # The bundle copied afresh before each run (left in the page cache): what a binary new to the system
    # costs apart from reading it, as at the first launch after an update.
    'launch-blank-new': dict(fixture='blank', mode='warm', cold='new', seconds=6, idle=3),
    # Ready to type: a note opened at launch (named on the command line), an x every 25 ms from 100 ms
    # after exec; when the first that lands in it shows on screen.
    'typeable-note': dict(fixture='normal', mode='warm', open='Normal.md', seconds=8, typed=True,
                             probe=dict(QPERF_PROBE='type', QPERF_PROBE_START_MS=100, QPERF_PROBE_INTERVAL_MS=25, QPERF_PROBE_COUNT=160)),
    # Memory by category after 40 s, and idle over the last 30 s (footprint -p at the end; no read-backs).
    'mem-blank': dict(fixture='blank', mode='warm', seconds=40, idle=30, capture=0, footprint=True),
    'mem-library': dict(fixture='guides', mode='warm', seconds=40, idle=30, capture=0, footprint=True),
    'mem-15k': dict(fixture='flat-15k', mode='warm', seconds=40, idle=30, capture=0, footprint=True),
    'mem-photos': dict(fixture='photos', mode='warm', seconds=40, idle=30, capture=0, footprint=True),
    # Five Mermaid diagrams on show, and the same page closed (⌘W) at 5 s: what closing it gives back
    # (a diagram's pixels go 30 s after the last frame that drew it, the sweep every 10 s).
    'mem-mermaid': dict(fixture='mermaid', mode='warm', open='Diagrams.md', seconds=50, idle=20, capture=0, footprint=True),
    'mem-mermaid-closed': dict(fixture='mermaid', mode='warm', open='Diagrams.md', seconds=50, idle=20, capture=0, footprint=True,
                               probe=dict(QPERF_PROBE='keys', QPERF_PROBE_KEYS='cmd+w', QPERF_PROBE_START_MS=5000, QPERF_PROBE_COUNT=1)),
    # Idle: five minutes left alone on the guides, after a minute to settle.
    'idle-library': dict(fixture='guides', mode='warm', seconds=360, idle=300, capture=0),
    'idle-15k': dict(fixture='flat-15k', mode='warm', seconds=120, idle=90, capture=0),
    # Frames: the main thread's work per frame (qperf ticks) while typing, wheel-scrolling, dragging
    # the scrollbar, hovering folder cards.
    'type-long': dict(fixture='long', mode='warm', open='Long.md', seconds=14, capture=0, typed=True,
                      probe=dict(QPERF_PROBE='type', QPERF_PROBE_START_MS=5000, QPERF_PROBE_INTERVAL_MS=60, QPERF_PROBE_COUNT=100)),
    'scroll-long': dict(fixture='long', mode='warm', open='Long.md', seconds=12, capture=0,
                        probe=dict(QPERF_PROBE='scroll', QPERF_PROBE_START_MS=5000, QPERF_PROBE_INTERVAL_MS=8, QPERF_PROBE_COUNT=600,
                                   QPERF_PROBE_DELTA=-12)),
    'drag-long': dict(fixture='long', mode='warm', open='Long.md', seconds=14, capture=0,
                      probe=dict(QPERF_PROBE='drag', QPERF_PROBE_START_MS=5000, QPERF_PROBE_INTERVAL_MS=16, QPERF_PROBE_COUNT=362,
                                 QPERF_PROBE_DELTA=2, QPERF_PROBE_XPT=4, QPERF_PROBE_Y=0.08)),
    'hover-gallery': dict(fixture='gallery', mode='warm', prefs=dict(start_folder=True), seconds=14, capture=0,
                          probe=dict(QPERF_PROBE='hover', QPERF_PROBE_START_MS=5000, QPERF_PROBE_INTERVAL_MS=400, QPERF_PROBE_COUNT=20,
                                     QPERF_PROBE_X=0.32, QPERF_PROBE_Y=0.25, QPERF_PROBE_X2=0.52, QPERF_PROBE_Y2=0.25)),
    # Mermaid: a note of five diagrams opened at launch, until they are all drawn and on screen.
    'mermaid-open': dict(fixture='mermaid', mode='warm', open='Diagrams.md', seconds=10, idle=3),
    # Search (⌘J) on 15,000 notes: the dialog opened, then a query typed a key at a time, each
    # key's frame carrying its results (the search runs as the dialog draws).
    'search-15k': dict(fixture='flat-15k', mode='warm', seconds=14, capture=0,
                       probe=dict(QPERF_PROBE='keys', QPERF_PROBE_KEYS='cmd+j,w,o,r,k,space,l,o,n,g,delete,delete,delete,delete,delete,m,e,n',
                                  QPERF_PROBE_START_MS=5000, QPERF_PROBE_INTERVAL_MS=300, QPERF_PROBE_COUNT=18)),
    'respond-100mb': dict(fixture='md-100mb', mode='warm', open='Big.md', seconds=40,
                          probe=dict(QPERF_PROBE='scroll', QPERF_PROBE_START_MS=500, QPERF_PROBE_INTERVAL_MS=250, QPERF_PROBE_COUNT=140,
                                     QPERF_PROBE_DELTA=-40, QPERF_PROBE_ALTERNATE=1)),
}


class Violation(Exception):
    pass


class Usage:
    """proc_pid_rusage (rusage_info_v4): CPU, footprint and its lifetime peak."""
    def __init__(self):
        self.proc = ctypes.CDLL('/usr/lib/libproc.dylib')
        tb = (ctypes.c_uint32 * 2)()
        ctypes.CDLL('/usr/lib/libSystem.B.dylib').mach_timebase_info(ctypes.byref(tb))
        self.tick = tb[0] / tb[1] / 1e9

    def read(self, pid):
        v = (ctypes.c_uint64 * 64)()
        if self.proc.proc_pid_rusage(pid, 4, ctypes.byref(v)):
            return None
        # rusage_info_v4 after its 16-byte uuid: 2 user, 3 system time; 4 package-idle and 5 interrupt
        # wakeups; 9 footprint; 18/19 disk bytes read/written; 30 lifetime peak; 31 instructions, 32 cycles.
        return dict(at=time.monotonic(), epoch=time.time(), cpu=(v[2] + v[3]) * self.tick, footprint=v[9] / 2**20, peak=v[30] / 2**20,
                    wakeups=v[4] + v[5], instructions=v[31], cycles=v[32], read=v[18], written=v[19])


def tool(out, name, src, flags):
    exe = out / 'bin' / name
    if not exe.exists() or exe.stat().st_mtime < (HERE / src).stat().st_mtime:
        exe.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(['clang', '-O2', *flags, str(HERE / src), '-o', str(exe)], check=True)
    return exe


def png(path, w, h, rgb):
    rows = b''.join(b'\0' + rgb[y * w * 3:(y + 1) * w * 3] for y in range(h))
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(rows, 6)) + chunk(b'IEND', b''))


def parse(log):
    ev = dict(frames={}, probes=[], ticks=[])
    for line in log.read_text(errors='replace').splitlines():
        if not line.startswith('qperf '):
            continue
        kind, *kv = line[6:].split()
        d = dict(x.split('=', 1) for x in kv if '=' in x)
        if kind == 'start':
            ev['load'] = float(d['load'])
        elif kind == 'occlusion':
            ev['visible'] = d['visible'] == '1'
        elif kind == 'order':
            ev['order'] = float(d['t']); ev['fps'] = int(d['fps']); ev['scale'] = float(d['scale'])
        elif kind == 'commit':
            ev['frames'][int(d['n'])] = dict(commit=float(d['t']), layer=d['layer'], **({'work': float(d['work'])} if 'work' in d else {}), **({'tx': True} if 'tx' in d else {}))
        elif kind == 'presented':
            ev['frames'].setdefault(int(d['n']), {})['presented'] = float(d['t'])
        elif kind == 'done':
            f = ev['frames'].setdefault(int(d['n']), {})
            f['done'] = float(d['t'])
            if float(d['target']) >= 0: f['target'] = float(d['target'])
        elif kind == 'thumb':
            ev['frames'].setdefault(int(d['n']), {})['thumb'] = (int(d['w']), int(d['h']))
        elif kind == 'tick':
            ev['ticks'].append((float(d['t']), float(d['ms'])))
        elif kind == 'probe':
            ev['probes'].append(dict(i=int(d['i']), queued=float(d.get('queued', d['t'])), ran=float(d['t']), done=float(d.get('done', d['t']))))
    return ev


def shown_at(f, period):
    """When a frame reached the display: Metal's presentedTime when it gives one (it does for
    frames shown while the display link runs steadily, e.g. scrolling). Otherwise the display
    link's target time for it, or the first refresh after the GPU finished if that was later;
    while scrolling, presentedTime was 0-2 refreshes after that target (mostly one: 7 ms at
    144 Hz). A frame without a target: when the GPU finished it."""
    if 'presented' in f:
        return f['presented']
    if 'done' not in f:
        return None
    if 'target' not in f:
        return f['done']
    late = f['done'] - f['target']
    return f['target'] if late <= 0 else f['target'] + period * -(-late // period)


def on_glass(frames, ns, i, period=1000 / 60):
    for n in ns[i:]:
        t = shown_at(frames[n], period)
        if t is not None:
            return t
    return None


def analyse(ev, work, diff_exe, keep_png):
    fr = ev['frames']
    res = dict(load=ev.get('load'), order=ev.get('order'), fps=ev.get('fps'), frames=len(fr))
    if not fr:
        return res
    ns = sorted(n for n in fr if 'commit' in fr[n])
    main_layer = fr[ns[-1]]['layer']
    ns = [n for n in ns if fr[n]['layer'] == main_layer]
    res['first_commit'] = fr[ns[0]]['commit']
    period = 1000 / (ev.get('fps') or 60)
    res['first_present'] = on_glass(fr, ns, 0, period)
    thumbs = [n for n in ns if 'thumb' in fr[n] and (work / f'f{n:05d}.rgb').exists()]
    if thumbs:
        w, h = fr[thumbs[-1]]['thumb']
        thumbs = [n for n in thumbs if fr[n]['thumb'] == (w, h)]
        out = subprocess.run([diff_exe, str(w), str(h), str(work / f'f{thumbs[-1]:05d}.rgb'),
                              *[str(work / f'f{n:05d}.rgb') for n in thumbs]], capture_output=True, text=True, check=True).stdout.split('\n')
        rows = [tuple(map(float, l.split())) for l in out if l.strip()]
        to_ref = {n: r[0] for n, r in zip(thumbs, rows)}
        to_prev = {n: r[1] for n, r in zip(thumbs, rows)}
        # Content: the first frame from which every later frame looks like the last one
        # (under 0.3% of pixels differ: a caret blink, a counter).
        content = thumbs[-1]
        for n in reversed(thumbs):
            if to_ref[n] < 0.003:
                content = n
            else:
                break
        res['content'] = on_glass(fr, ns, ns.index(content), period)
        res['content_frame'] = content
        if fr[content].get('tx') and 'presented' not in fr[content]:
            res['content_tx_commit'] = fr[content]['commit']  # drawn before the window showed: when it shows (one())
        res['captured'] = len(thumbs)
        if keep_png:
            for label, n in (('first', thumbs[0]), ('content', content), ('last', thumbs[-1])):
                png(work / f'{label}.png', w, h, (work / f'f{n:05d}.rgb').read_bytes())
        # Input probes: the first frame after the event ran that changed (4+ pixels at 1/4 scale).
        if ev['probes'] and thumbs:
            lat = []
            for p in ev['probes']:
                hit = next((n for n in thumbs if fr[n]['commit'] >= p['ran'] and to_prev[n] * w * h >= 4), None)
                g = on_glass(fr, ns, ns.index(hit), period) if hit else None
                lat.append(dict(i=p['i'], queued=p['queued'], wait=round(p['ran'] - p['queued'], 2),
                                to_glass=round(g - p['queued'], 2) if g else None))
            res['probe_latency'] = lat
    if ev['probes'] and not thumbs:
        # Continuous scrolling: frames on glass while the events came, against the display's rate.
        p0, p1 = ev['probes'][0]['queued'], ev['probes'][-1]['queued']
        period = 1000 / (ev.get('fps') or 60)
        # Only frames Metal says were on the display; one it rendered but never showed is dropped.
        shown = sorted(fr[n]['presented'] for n in ns if 'presented' in fr[n] and p0 + 30 <= fr[n]['presented'] <= p1)
        unshown = [n for n in ns if 'presented' not in fr[n] and 'done' in fr[n] and p0 + 30 <= fr[n]['done'] <= p1]
        gaps = [b - a for a, b in zip(shown, shown[1:])]
        late = [n for n in ns if 'target' in fr[n] and fr[n]['done'] > fr[n]['target'] and p0 + 30 <= fr[n]['done'] <= p1]
        res['scroll'] = dict(seconds=round((p1 - p0 - 30) / 1000, 3), presented=len(shown), refresh_hz=ev.get('fps'),
                             expected=int((p1 - p0 - 30) / period),
                             missed=sum(max(0, round(g / period) - 1) for g in gaps),
                             gap_p50=round(statistics.median(gaps), 2) if gaps else None,
                             gap_max=round(max(gaps), 2) if gaps else None,
                             late=len(late), unshown=len(unshown),
                             wait_p50=round(statistics.median(p['ran'] - p['queued'] for p in ev['probes']), 2),
                             wait_max=round(max(p['ran'] - p['queued'] for p in ev['probes']), 2))
    return res


def frame_work(ev, t0, t1):
    """Main-thread work of the frames drawn between t0 and t1 (ms since exec): each commit's work=
    (from the main thread's wake, or the frame before, to the frame handed to the GPU). Display-link
    ticks that drew nothing are counted apart (idle_ticks): the display link left running."""
    fr = [f for f in ev['frames'].values() if 'commit' in f and t0 <= f['commit'] <= t1]
    commits = sorted(f['commit'] for f in fr)
    drew = [f['work'] for f in fr if 'work' in f]
    idle, i = 0, 0
    for t, ms in sorted(ev['ticks']):
        if not t0 <= t <= t1: continue
        while i < len(commits) and commits[i] < t: i += 1
        if i < len(commits) and commits[i] <= t + ms + 0.05: i += 1
        else: idle += 1
    if not drew:
        return dict(frames=0, idle_ticks=idle, commits=len(commits))
    q = lambda p: round(sorted(drew)[min(len(drew) - 1, int(len(drew) * p))], 2)
    # Apple's hitch rate (ms of pause per second, docs/performance/industry-metrics.md) as the frames'
    # work past one 120 Hz frame each, per second of the stretch; a hang, Apple's too: a frame's work
    # over 250 ms (the main thread unresponsive that long; a stall that draws no frame isn't counted).
    secs = max((t1 - t0) / 1e3, 1e-3)
    return dict(frames=len(drew), commits=len(commits), idle_ticks=idle, p50=q(.5), p95=q(.95), max=round(max(drew), 2),
                mean=round(statistics.mean(drew), 2), over_8ms=sum(1 for x in drew if x > 8.33), over_16ms=sum(1 for x in drew if x > 16.67),
                hitch_ms_per_s=round(sum(max(0., x - 8.33) for x in drew) / secs, 2), hangs=sum(1 for x in drew if x > 250))


def marks(path, start):
    """QUIET_PERF_MARKS lines (fdl_core::perf), in ms since exec: the first of each mark, and each
    span's start and length (a span seen more than once: its lengths summed, its first start)."""
    if not path.exists() or not start:
        return None
    m, spans, last = {}, {}, {}
    for line in path.read_text(errors='replace').splitlines():
        kind, what, *kv = line.split()
        d = dict(x.split('=', 1) for x in kv if '=' in x)
        t = round(float(d['epoch']) - start * 1e3, 2)
        if kind == 'mark':
            m.setdefault(what, t)
            last[what] = t
        elif kind == 'span':
            s = spans.setdefault(what, dict(at=t, ms=0., thread=d.get('thread')))
            s['ms'] = round(s['ms'] + float(d['ms']), 3)
    return dict(marks=m, spans=spans, marks_last={k: v for k, v in last.items() if v != m[k]})


def footprint_categories(text):
    """`footprint -p` by the categories docs/MEMORY.md uses, in MiB (as tools/perf/mem_probe.py)."""
    unit = lambda v, u: float(v) * {'B': 1 / 1048576, 'KB': 1 / 1024, 'MB': 1, 'GB': 1024}[u]
    cats = {}
    for m in re.finditer(r'^\s*([\d.]+) (\w+)\s+[\d.]+ \w+\s+[\d.]+ \w+\s+\d+\s+(.+)$', text, re.M):
        name = m.group(3).strip().lower().replace('_', ' ')
        cats[name] = cats.get(name, 0) + unit(m.group(1), m.group(2))
    g = lambda *ks: round(sum(cats.get(k, 0) for k in ks), 1)
    total = re.search(r'Footprint: ([\d.]+) (\w+)', text)
    out = dict(total=round(unit(*total.groups()), 1) if total else None,
               pixels=g('malloc large', 'untagged (vm allocate)', 'untagged'), small=g('malloc small', 'malloc tiny', 'malloc nano'),
               gpu=g('ioaccelerator (graphics)', 'ioaccelerator', 'owned physical footprint (unmapped) (graphics)'),
               surface=g('iosurface'), cg=g('cg image'), code=g('text', '__text', 'dylib', 'mapped file'))
    known = sum(v for k, v in out.items() if k != 'total' and v)
    if out['total']: out['other'] = round(out['total'] - known, 1)
    out['top'] = sorted(((round(v, 1), k) for k, v in cats.items()), reverse=True)[:12]
    return out


def xs(lib):
    """The x's in the library's documents: the typing probes' keys that reached one (`typed`)."""
    return sum(f.read_text(errors='replace').count('x') for f in lib.rglob('*') if f.suffix in ('.xml', '.md') and '.quiet' not in f.parts)


def evict(files):
    """The page cache emptied of these files (evict.py): memory taken until none is cached, up to all
    but 1.5 GiB of it, then given back. Returns evict.py's report (cached_pct: 0 when it worked)."""
    total = int(subprocess.run(['sysctl', '-n', 'hw.memsize'], capture_output=True, text=True).stdout) / 2**30
    # A binary new to the system stays partly cached for a while after its first launch, whatever
    # the pressure (a third of Quiet's, copied here minutes before: the system's own look at it):
    # tried again for up to two minutes.
    run = lambda cap: json.loads(subprocess.run([sys.executable, str(HERE / 'evict.py'), str(cap), *map(str, files)], capture_output=True, text=True, check=True).stdout)
    for _ in range(4):
        out = run(total - 1.5)
        if not any(out['cached_pct'].values()): break
        time.sleep(20)
    # The pressure also pushed out what every app shares (AppKit, Metal, the window server's): a launch
    # right after it measured that too, ~1 s for anything (the AppKit control as well). The system
    # takes it back in a few seconds of its own work; the files named, which nothing else touches,
    # stay out. What is measured is this app cold on a running system, as after a restart.
    time.sleep(25)
    settled = run(0)
    out['settled_pct'] = settled['cached_pct']
    return out


def prefs(lib, version, extra=None):
    q = lib / '.quiet'
    q.mkdir(parents=True, exist_ok=True)
    p = q / 'preferences.json'
    d = json.loads(p.read_text()) if p.exists() else {}
    d.update(english=True, auto_update=False, seen_version=version, **(extra or {}))
    p.write_text(json.dumps(d))


def one(args, label, app, name, sc, lib, work, tools, usage, keep_png):
    work.mkdir(parents=True, exist_ok=True)
    exe = Path(app.rsplit('@', 1)[0]) / 'Contents/MacOS/quiet_md'
    env = {k: v for k, v in os.environ.items() if not k.startswith(('FDL_', 'QPERF_', 'QUIET_'))}
    capture = args.force_capture if args.force_capture is not None else sc.get('capture', args.capture)
    marks_log = work / 'marks.log'
    if marks_log.exists(): marks_log.unlink()
    env.update(QUIET_MD_HOME=str(lib), QUIET_NO_TELEMETRY='1', DO_NOT_TRACK='1', QUIET_MD_LOG_DIR=str(work / 'logs'), QUIET_PERF_MARKS=str(marks_log),
               QPERF_LOG=str(work / 'qperf.log'), QPERF_DIR=str(work), QPERF_CAPTURE=str(capture),
               DYLD_INSERT_LIBRARIES=str(tools['dylib']), QPERF_FRONT='1')
    park = app.rsplit('@', 1)[1] if '@' in app else args.park
    if park != 'edge':
        env['QPERF_PARK'] = park
    env.update({k: str(v) for k, v in sc.get('probe', {}).items()})
    if args.allocs:
        env['QPERF_ALLOCS'] = '1'
    if args.profile:  # the main thread's stacks from exec (qperf), for profile.py; written when it ends, so within the run
        env.update(QPERF_PROFILE=str(min(args.profile, int(sc['seconds'] * 1000) - 300)), QPERF_PROFILE_OUT=str(work / 'profile.txt'), QPERF_PROFILE_US=str(args.profile_us))
        if args.profile_all: env['QPERF_PROFILE_ALL'] = '1'
    if args.malloc_stacks:
        env['MallocStackLogging'] = '1'
    # Other work on the machine moves every number: wait (up to --quiet-wait s) for the load to drop.
    waited = 0
    while os.getloadavg()[0] > args.quiet_load and waited < args.quiet_wait:
        time.sleep(5); waited += 5
    load = round(os.getloadavg()[0], 2)
    typed_before = xs(lib) if sc.get('typed') else None
    # No App Nap: the test window is barely on screen and the app never in front, so macOS would
    # throttle its timers (and qperf's probes) as it does a background app's; a user's window in view isn't.
    argv = [str(exe), '-ApplePersistenceIgnoreState', 'YES', '-NSAppSleepDisabled', 'YES', *args.arg] + ([str(lib / sc['open'])] if sc.get('open') else [])
    with (work / 'app.out').open('w') as out:
        p = subprocess.Popen(argv, env=env, stdout=out, stderr=out)
    seen = {}
    guard = subprocess.Popen([tools['winguard'], str(p.pid), str((args.seconds or sc['seconds']) + 15)], stdout=subprocess.PIPE, text=True)
    def watch():
        for line in guard.stdout:
            word, *v = line.split()
            if word == 'window':
                seen['window_epoch'] = float(v[0]); seen['bounds'] = [float(x) for x in v[1:]]
            elif word == 'violation':
                seen['violation'] = [float(x) for x in v]
    t = threading.Thread(target=watch); t.start()
    sampler = None
    if args.sample:
        # A call-stack profile (macOS `sample`, 1 ms interval) from launch or from --sample-at seconds
        # after it: use a build with symbols.
        def start_sampler():
            nonlocal sampler
            if args.sample_at: time.sleep(args.sample_at)
            if p.poll() is None:
                sampler = subprocess.Popen(['sample', str(p.pid), str(args.sample), '1', '-mayDie', '-file', str(work / 'sample.txt')],
                                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        threading.Thread(target=start_sampler, daemon=True).start()
    samples = []
    end = time.monotonic() + (args.seconds or sc['seconds'])
    while time.monotonic() < end and p.poll() is None:
        u = usage.read(p.pid)
        if u: samples.append(u)
        time.sleep(0.05 if time.monotonic() < end - (args.seconds or sc['seconds']) + 3 else 0.25)
    final = usage.read(p.pid)
    if args.malloc_stacks and p.poll() is None:
        # Live heap by allocating stack (MallocStackLogging): what holds the memory, by code path.
        with (work / 'malloc_history.txt').open('w') as f:
            subprocess.run(['malloc_history', str(p.pid), '-allBySize'], stdout=f, stderr=subprocess.DEVNULL)
    if (args.footprint or sc.get('footprint')) and p.poll() is None:
        # The memory by category (macOS `footprint`) just before the app quits.
        with (work / 'footprint.txt').open('w') as f:
            subprocess.run(['footprint', '-p', str(p.pid)], stdout=f, stderr=subprocess.DEVNULL)
    p.send_signal(signal.SIGTERM)
    try: p.wait(timeout=10)
    except subprocess.TimeoutExpired: p.kill(); p.wait()
    guard.wait(); t.join()
    if sampler: sampler.wait()
    if 'violation' in seen:
        raise Violation(f'{label} {name}: a window showed at {seen["violation"]} (x y w h), outside the outer screen edges; app killed')
    ev = parse(work / 'qperf.log')
    res = dict(build=label, scenario=name, **analyse(ev, work, tools['thumbdiff'], keep_png))
    res['load_avg'] = load
    # The file typed into, as it was saved: a page opened from its first part must be saved whole.
    if sc.get('open') and (lib / sc['open']).exists(): res['open_bytes'] = (lib / sc['open']).stat().st_size
    if waited: res['waited_for_quiet_s'] = waited
    start = None
    for line in (work / 'qperf.log').read_text().splitlines():
        if line.startswith('qperf start'):
            start = float(re.search(r'epoch=([\d.]+)', line).group(1))
    if ev.get('visible') is False:
        # Covered when the run ended (the screen locked, most often): nothing was drawn to time.
        res['occluded'] = True
        print(f'warning: {label} {name}: the window was covered (screen locked?): no frame timings', file=sys.stderr)
    meta = [f.stat().st_mtime for f in (lib / '.quiet' / 'meta').rglob('*') if f.is_file()] if (lib / '.quiet' / 'meta').is_dir() else []
    if start and meta and max(meta) > start:
        # The last metadata write of the run (a first open ends by writing every note's shard):
        # timed from the files, so it holds behind a lock screen too.
        res['meta_written'] = round((max(meta) - start) * 1e3, 2)
    if start and 'window_epoch' in seen:
        res['window'] = round((seen['window_epoch'] - start) * 1e3, 2)
        res['bounds'] = seen['bounds']
        # The window on screen with a frame in it: the window server showing it, or the first frame
        # drawn into it if that came later. A frame drawn in a Core Animation transaction before the
        # window shows (GPUI's first) is what it shows with; first_present only counts frames the
        # display reports, which that one isn't.
        if res.get('first_commit') is not None:
            res['shown'] = round(max(res['window'], res['first_commit']), 2)
        if res.get('content_tx_commit') is not None:
            res['content'] = round(max(res['window'], res.pop('content_tx_commit')), 2)
    if final:
        # Read-back buffers stay in the app's graphics footprint (Metal keeps what was freed), and more
        # of them in a build that draws more frames: memory counts only from runs without them.
        suffix = '' if capture == 0 else '_with_readback'
        res['footprint_mib' + suffix] = round(final['footprint'], 1)
        res['peak_mib' + suffix] = round(final['peak'], 1)
        idle = [s for s in samples if s['at'] >= final['at'] - args.idle_seconds]
        if idle and final['at'] > idle[0]['at']:
            res['idle_cpu_pct'] = round(100 * (final['cpu'] - idle[0]['cpu']) / (final['at'] - idle[0]['at']), 2)
        res['cpu_s'] = round(final['cpu'], 3)
        res['instructions_m'] = round(final['instructions'] / 1e6, 1)
        res['wakeups'] = final['wakeups']
        res['disk_read_mib'] = round(final['read'] / 2**20, 1); res['disk_written_mib'] = round(final['written'] / 2**20, 1)
        # The quiet part of a run (the scenario's `idle` seconds before its end): the app left alone.
        if sc.get('idle') and start:
            a = next((x for x in samples if x['at'] >= final['at'] - sc['idle']), None)
            if a and final['at'] > a['at']:
                dt = final['at'] - a['at']
                t0, t1 = (a['epoch'] - start) * 1e3, (final['epoch'] - start) * 1e3
                fw = frame_work(ev, t0, t1)
                res['idle'] = dict(seconds=round(dt, 1), cpu_pct=round(100 * (final['cpu'] - a['cpu']) / dt, 3),
                                   wakeups_per_s=round((final['wakeups'] - a['wakeups']) / dt, 2),
                                   instructions_m_per_s=round((final['instructions'] - a['instructions']) / dt / 1e6, 2),
                                   frames_per_s=round(fw['commits'] / dt, 2), ticks_per_s=round((fw['frames'] + fw['idle_ticks']) / dt, 2))
        # Until the first frame: what launching cost, apart from what came after.
        early = [x for x in samples if start and res.get('first_present') and (x['epoch'] - start) * 1e3 <= res['first_present'] + 250]
        if early:
            res['to_first_frame'] = dict(cpu_s=round(early[-1]['cpu'], 3), instructions_m=round(early[-1]['instructions'] / 1e6, 1))
    if typed_before is not None:
        # Keys typed before the page could take them are lost; the rest land in the document (saved
        # within 2 s). The first to land is the first of the last `typed` probes, drops coming first.
        res['typed'] = xs(lib) - typed_before
        sent = [q for q in ev['probes'] if 'nowindow' not in q]
        res['probes_sent'] = len(ev['probes'])
        if 0 < res['typed'] <= len(ev['probes']):
            first = ev['probes'][len(ev['probes']) - res['typed']]
            res['first_typed'] = dict(queued=first['queued'], ran=first['ran'])
    m = marks(marks_log, start)
    if m: res.update(m)
    if ev['probes']:
        p0, p1 = ev['probes'][0]['ran'], ev['probes'][-1]['done'] + 100
        res['frame_work'] = frame_work(ev, p0, p1)
        res['handler_ms'] = dict(p50=round(statistics.median(p['done'] - p['ran'] for p in ev['probes']), 2),
                                 max=round(max(p['done'] - p['ran'] for p in ev['probes']), 2))
        # Input to frame: from the event queued (as the user's would be) to the first frame handed to
        # the GPU after it ran; `wait` alone is the main thread busy with something else meanwhile.
        commits = sorted(f['commit'] for f in ev['frames'].values() if 'commit' in f)
        lat, wait = [], [p['ran'] - p['queued'] for p in ev['probes']]
        for p in ev['probes']:
            c = next((c for c in commits if c >= p['ran']), None)
            if c is not None and c - p['done'] < 1000: lat.append(c - p['queued'])
        pct = lambda xs, q: round(sorted(xs)[min(len(xs) - 1, int(len(xs) * q))], 2)
        if lat: res['input_to_frame'] = dict(p50=pct(lat, .5), p95=pct(lat, .95), max=round(max(lat), 2), n=len(lat))
        res['input_wait'] = dict(p50=pct(wait, .5), p95=pct(wait, .95), max=round(max(wait), 2), over_100ms=sum(w > 100 for w in wait), over_250ms=sum(w > 250 for w in wait))
    fp = work / 'footprint.txt'
    if fp.exists() and fp.stat().st_size:
        res['memory'] = footprint_categories(fp.read_text(errors='replace'))
    for f in work.glob('f*.rgb'):
        f.unlink()
    return res


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--app', action='append', required=True, help='label=path/to/bundle.app[@edge|@sliver] (a placement per build, for comparing them)')
    ap.add_argument('--fixtures', type=Path, required=True)
    ap.add_argument('--out', type=Path, required=True)
    ap.add_argument('--runs', type=int, default=5)
    ap.add_argument('--capture', type=int, default=400, help='frames to read back per run (0: timing only)')
    ap.add_argument('--force-capture', type=int, help='frames to read back even in scenarios that read none (to look at them: first/content/last.png)')
    ap.add_argument('--quiet-load', type=float, default=99, help='before each run, wait until the 1-minute load average is below this')
    ap.add_argument('--quiet-wait', type=float, default=600, help='... but no longer than this many seconds')
    ap.add_argument('--idle-seconds', type=float, default=3, help='CPU is averaged over the last seconds of each run')
    ap.add_argument('--pause', type=float, default=1.5, help='seconds between runs')
    ap.add_argument('--park', choices=['edge', 'sliver'], default='sliver', help='sliver (default): past the outer edge, 24 pt showing; edge: the whole window against it')
    ap.add_argument('--profile', type=int, default=0, help='ms of the main thread sampled from exec by qperf, to <run>/profile.txt (profile.py)')
    ap.add_argument('--profile-us', type=int, default=500, help='--profile: µs between samples')
    ap.add_argument('--profile-all', action='store_true', help='--profile: every running thread, not only the main one')
    ap.add_argument('--sample', type=int, default=0, help='seconds of `sample` profile, to <run>/sample.txt')
    ap.add_argument('--sample-at', type=float, default=0, help='start the profile this many seconds after launch')
    ap.add_argument('--seconds', type=float, default=0, help='run each scenario this long instead of its own time')
    ap.add_argument('--footprint', action='store_true', help='save `footprint -p` at the end of each run to <run>/footprint.txt')
    ap.add_argument('--allocs', action='store_true', help='log Metal textures and buffers of 1 MB or more with their stacks (qperf alloc lines)')
    ap.add_argument('--malloc-stacks', action='store_true', help='MallocStackLogging, and `malloc_history -allBySize` at the end to <run>/malloc_history.txt')
    ap.add_argument('--arg', action='append', default=[], help='an extra argument for the app (repeatable), e.g. a -Default value for this process only')
    ap.add_argument('--check', action='store_true', help='launch the first build once on an empty library and print where its window is')
    ap.add_argument('scenarios', nargs='*', choices=sorted(SCENARIOS))
    args = ap.parse_args()
    apps = [a.split('=', 1) for a in args.app]
    args.out.mkdir(parents=True, exist_ok=True)
    tools = dict(dylib=tool(args.out, 'qperf.dylib', 'qperf.m', ['-dynamiclib', '-fobjc-arc', '-framework', 'Cocoa', '-framework', 'Metal', '-framework', 'QuartzCore', '-framework', 'IOSurface']),
                 winguard=tool(args.out, 'winguard', 'winguard.m', ['-fobjc-arc', '-framework', 'Cocoa']),
                 thumbdiff=tool(args.out, 'thumbdiff', 'thumbdiff.c', []))
    usage = Usage()
    results = args.out / 'runs.jsonl'
    scratch = Path(tempfile.mkdtemp(prefix='quiet-perf-'))  # under $TMPDIR: the apps keep their local data in it too
    try:
        if args.check or not args.scenarios:
            label, app = apps[0]
            lib = scratch / 'check' / 'lib'; lib.mkdir(parents=True); prefs(lib, label)
            r = one(args, label, app, 'check', dict(fixture='empty', mode='first', seconds=4, capture=0), lib, args.out / 'check', tools, usage, False)
            print('check', label, 'window server bounds (x y w h):', r.get('bounds'), 'shown at', r.get('window'), 'ms')
            return
        for name in args.scenarios:
            sc = SCENARIOS[name]
            template = args.fixtures / sc['fixture']
            libs = {}
            for label, app in apps:
                if sc['mode'] == 'warm':
                    lib = scratch / f'{name}-{label}' / 'lib'
                    shutil.copytree(template, lib, symlinks=True)
                    prefs(lib, label, sc.get('prefs'))
                    libs[label] = lib
                    # the warm-up only opens the library once: a short run
                    one(args, label, app, name, dict(sc, seconds=min(sc['seconds'], 8), footprint=False, typed=False), lib, args.out / name / label / 'warmup', tools, usage, True)
                    time.sleep(args.pause)
            for i in range(args.runs):
                for label, app in apps:
                    if sc['mode'] == 'first':
                        lib = scratch / f'{name}-{label}-{i}' / 'lib'
                        shutil.copytree(template, lib, symlinks=True)
                        prefs(lib, label, sc.get('prefs'))
                    else:
                        lib = libs[label]
                    run_app = app
                    cached = None
                    if sc.get('cold') == 'evict':
                        # the binary, and the library's biggest files (its index, the largest notes) as its sample
                        big = sorted((f for f in lib.rglob('*') if f.is_file()), key=lambda f: -f.stat().st_size)[:20]
                        cached = evict([Path(app.rsplit('@', 1)[0]) / 'Contents/MacOS/quiet_md', *big])
                    elif sc.get('cold') == 'new':
                        bundle, _, place = app.partition('@')
                        fresh = scratch / f'new-{label}' / Path(bundle).name
                        shutil.rmtree(fresh.parent, ignore_errors=True); fresh.parent.mkdir(parents=True)
                        shutil.copytree(bundle, fresh, symlinks=True)
                        run_app = str(fresh) + (f'@{place}' if place else '')
                    r = one(args, label, run_app, name, sc, lib, args.out / name / label / str(i), tools, usage, i == 0)
                    r['run'] = i
                    if cached is not None: r['evicted'] = cached
                    with results.open('a') as f:
                        f.write(json.dumps(r) + '\n')
                    brief = {k: r.get(k) for k in ('window', 'first_present', 'content', 'meta_written', 'footprint_mib', 'idle_cpu_pct')}
                    print(name, label, i, json.dumps(brief), flush=True)
                    if sc['mode'] == 'first':
                        shutil.rmtree(lib.parent, ignore_errors=True)
                    time.sleep(args.pause)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == '__main__':
    main()
