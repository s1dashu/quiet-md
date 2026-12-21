#!/usr/bin/env python3
"""The main thread's start-up, from qperf's sampler (run.py --profile MS): where each phase went.

    python3 tools/perf/launch/profile.py <run dir> <quiet_md.dSYM> [--top 25] [--from MS --to MS] [--tree MIN]

<run dir> is one run's folder (profile.txt, marks.log, qperf.log). Without --from/--to the samples
are split at the launch marks (exec→main, main→launch, launch→started, started→render.first,
render.first→first commit, then the rest) and each phase prints its samples' functions: total
(anywhere on the stack, once per sample) and self (on top). Times are ms since exec, as run.py's.
--tree MIN: the phase's call tree instead, nodes with at least MIN samples.
"""
import argparse, collections, re, subprocess, sys
from pathlib import Path


def load(run, thread='main'):
    """samples of `thread` (main, a thread's name, or all) as (ms, [pc…]), innermost first"""
    lines = (run / 'profile.txt').read_text(errors='replace').splitlines()
    img, samples, names, threads = None, [], {}, {}
    v2 = lines and lines[0].endswith(' 2')
    for l in lines:
        p = l.split(' ')
        if p[0] == 'img': img = (p[1:-1], int(p[-1], 16))
        elif p[0] == 'thread': threads[int(p[1], 16)] = ' '.join(p[2:])
        elif p[0] == 's' and not v2: samples.append((float(p[1]), [int(x, 16) for x in p[2:]]))
        elif p[0] == 's':
            name = threads.get(int(p[2], 16), '-')
            if thread == 'all' or name == thread: samples.append((float(p[1]), [int(x, 16) for x in p[3:]]))
        elif p[0] == 'a' and p[3] != '?': names[int(p[1], 16)] = f'{p[3]} ({p[2]})'
        elif p[0] == 'a': names.setdefault(int(p[1], 16), None)
    return img, samples, names


def symbolize(dsym, load_addr, addrs, names):
    dwarf = dsym if not dsym.endswith('.dSYM') else f'{dsym}/Contents/Resources/DWARF/quiet_md'
    todo = sorted(a for a in addrs if names.get(a) is None)
    for i in range(0, len(todo), 3000):
        chunk = todo[i:i + 3000]
        # a return address points after the call: ask for the call itself
        p = subprocess.run(['atos', '-o', dwarf, '-l', hex(load_addr), *[hex(a - 1) for a in chunk]], capture_output=True, text=True)
        if p.returncode: sys.exit(f'atos failed: {p.stderr.strip()[:300]}')
        for a, n in zip(chunk, p.stdout.splitlines()):
            n = re.sub(r'::h[0-9a-f]{16}', '', re.sub(r' \(in quiet_md\)', '', n))
            names[a] = demangle(n)
    return names


def demangle(n):
    # v0 names atos leaves mangled: keep the last few path segments readable
    if not n.startswith('_R'): return n
    try:
        p = subprocess.run(['rustfilt'], input=n, capture_output=True, text=True)
        if p.returncode == 0 and p.stdout.strip(): return p.stdout.strip()
    except FileNotFoundError: pass
    return n


def short(n, width=150):
    n = re.sub(r'<[^<>]*>', '<…>', n)  # one level of generics
    n = re.sub(r'\[[0-9a-f]{16}\]', '', n)
    return n[:width]


def marks(run):
    m = {}
    q = (run / 'qperf.log').read_text(errors='replace') if (run / 'qperf.log').exists() else ''
    start = re.search(r'qperf start epoch=([\d.]+)', q)
    epoch = float(start.group(1)) * 1e3 if start else None
    for l in (run / 'marks.log').read_text(errors='replace').splitlines() if (run / 'marks.log').exists() else []:
        r = re.match(r'mark (\S+) epoch=([\d.]+)', l)
        if r and epoch and r.group(1) not in m: m[r.group(1)] = float(r.group(2)) - epoch
    c = re.search(r'qperf commit n=1 t=([\d.]+)', q)
    if c: m['commit'] = float(c.group(1))
    return m


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('run'); ap.add_argument('dsym')
    ap.add_argument('--thread', default='main', help="main, a thread's name (opening…), or all (with QPERF_PROFILE_ALL)")
    ap.add_argument('--top', type=int, default=25); ap.add_argument('--tree', type=int, default=0)
    ap.add_argument('--from', dest='frm', type=float); ap.add_argument('--to', type=float)
    a = ap.parse_args()
    run = Path(a.run)
    img, samples, names = load(run, a.thread)
    if not samples: sys.exit('no samples')
    if img: names = symbolize(a.dsym, img[1], {x for _, st in samples for x in st}, names)
    every = sorted({t for t, _ in samples}); step = (every[-1] - every[0]) / max(1, len(every) - 1)
    print(f'{len(samples)} samples, one every {step:.2f} ms, {samples[0][0]:.0f}–{samples[-1][0]:.0f} ms since exec')
    if a.frm is not None or a.to is not None:
        phases = [(f'{a.frm or 0:.0f}–{a.to or 1e9:.0f} ms', a.frm or 0, a.to or 1e9)]
    else:
        m = marks(run)
        cuts = [('exec→main', 0, m.get('main')), ('main→launch (GPUI, AppKit)', m.get('main'), m.get('launch')),
                ('launch→started (init_app, start)', m.get('launch'), m.get('started')),
                ('started→render.first (window, workspace)', m.get('started'), m.get('render.first')),
                ('render.first→first commit (first frame)', m.get('render.first'), m.get('commit')),
                ('after the first commit', m.get('commit'), 1e9)]
        phases = [(n, x, y) for n, x, y in cuts if x is not None and y is not None]
        print('marks:', ', '.join(f'{k} {v:.0f}' for k, v in sorted(m.items(), key=lambda kv: kv[1])))
    name = lambda x: names.get(x) or hex(x)
    for title, t0, t1 in phases:
        ss = [st for t, st in samples if t0 <= t < t1]
        if not ss: continue
        print(f'\n## {title}: {t0:.0f}–{min(t1, samples[-1][0]):.0f} ms, {len(ss)} samples ≈ {len(ss) * step:.0f} ms on the main thread')
        if a.tree:
            tree = {}
            for st in ss:
                node = tree
                for f in reversed(st):
                    k = short(name(f), 120)
                    n = node.setdefault(k, [0, {}]); n[0] += 1; node = n[1]
            def show(node, d):
                for k, (n, kids) in sorted(node.items(), key=lambda kv: -kv[1][0]):
                    if n < a.tree: continue
                    print(f'{"  " * d}{n * step:6.1f} ms  {k}')
                    show(kids, d + 1)
            show(tree, 0)
            continue
        total, top = collections.Counter(), collections.Counter()
        for st in ss:
            top[short(name(st[0]))] += 1
            for k in {short(name(f)) for f in st}: total[k] += 1
        print(' total ms   self ms  function')
        for k, n in total.most_common(a.top):
            print(f'{n * step:8.1f}  {top[k] * step:8.1f}  {k}')


if __name__ == '__main__':
    main()
