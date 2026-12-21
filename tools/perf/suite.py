#!/usr/bin/env python3
"""The performance gate (docs/performance/gate.md): launch, idle, memory and frame time of shipped
builds, measured the same way for every version, and compared with a baseline.

    python3 tools/perf/suite.py run --fixtures <dir> --out <dir> --app main=<Quiet.app> [--app 0.2.13=<app>] [--set full|nightly]
    python3 tools/perf/suite.py summary <out>                  # <out>/summary.json and a table: medians per build
    python3 tools/perf/suite.py gate <out> --build main [--baseline tools/perf/baseline.json] [--update]

`run` drives tools/perf/launch/run.py (qperf injected, the window parked past the screen's edge, a
temporary library per build) scenario by scenario, builds alternating run by run, and writes
<out>/runs.jsonl. Bundles are test copies (launch/mkbundle.sh). Windows open: run it on the UI
machine (scripts/remote-ui.sh exec), never on a computer someone is using.
`gate` compares one build's medians with the baseline's, metric by metric, each within its own
tolerance (TOLERANCE), prints what got worse, and exits 1 if anything did. --update writes the
build's medians as the new baseline.
"""
import argparse, json, statistics, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUN = HERE / 'launch' / 'run.py'

# What each set runs: (scenario, runs). nightly is the gate's (about 25 minutes for one build);
# full adds the long idle and more runs, for a baseline.
SETS = {
    'nightly': [('launch-blank', 5), ('launch-library', 5), ('launch-15k', 5), ('typeable-note', 5), ('mermaid-open', 5),
                ('mem-blank', 2), ('mem-library', 2), ('mem-15k', 2), ('mem-photos', 2), ('idle-15k', 1),
                ('type-normal', 3), ('type-long', 3), ('scroll-long', 3), ('drag-long', 3), ('hover-gallery', 3), ('search-15k', 3)],
    'full': [('launch-blank', 7), ('launch-library', 7), ('launch-15k', 7), ('typeable-note', 7), ('mermaid-open', 7),
             ('mem-blank', 3), ('mem-library', 3), ('mem-15k', 3), ('mem-photos', 3), ('idle-library', 1), ('idle-15k', 1),
             ('type-normal', 5), ('type-long', 5), ('scroll-long', 5), ('drag-long', 5), ('hover-gallery', 5), ('search-15k', 5)],
}
FIXTURES = ['blank', 'guides', 'flat-15k', 'photos', 'gallery', 'long', 'normal', 'mermaid']


def metrics(r):
    """The numbers one run gives, flat: `<scenario>.<metric>`."""
    sc, out = r['scenario'], {}
    put = lambda k, v: v is not None and out.__setitem__(f'{sc}.{k}', v)
    if sc.startswith('launch-'):
        for k in ('window', 'shown', 'first_present', 'content'): put(k + '_ms', r.get(k))
        put('instructions_to_first_frame_m', (r.get('to_first_frame') or {}).get('instructions_m'))
        put('cpu_to_first_frame_s', (r.get('to_first_frame') or {}).get('cpu_s'))
        for k, v in (r.get('marks') or {}).items(): put(f'mark.{k}_ms', v)
        for k, v in (r.get('spans') or {}).items(): put(f'span.{k}_ms', v['ms'])
    if sc.startswith('mermaid-'):
        m, ml = r.get('marks') or {}, r.get('marks_last') or {}
        put('first_present_ms', r.get('first_present')); put('content_ms', r.get('content'))
        put('first_landed_ms', m.get('mermaid.landed')); put('last_landed_ms', ml.get('mermaid.landed', m.get('mermaid.landed')))
        put('layout_total_ms', ((r.get('spans') or {}).get('mermaid.layout') or {}).get('ms'))
    if sc.startswith('typeable-'):
        # The first key that landed in the document (run.py `typed`), when its frame reached the display.
        ft = r.get('first_typed')
        hit = ft and next((p for p in r.get('probe_latency') or [] if p['queued'] == ft['queued'] and p['to_glass'] is not None), None)
        put('typeable_ms', round(hit['queued'] + hit['to_glass'], 1) if hit else ft and round(max(ft['ran'], r.get('first_present') or 0), 1))
        put('keys_lost', r['probes_sent'] - r['typed'] if 'typed' in r else None)
        put('first_present_ms', r.get('first_present'))
    if sc.startswith('mem-'):
        for k, v in (r.get('memory') or {}).items():
            if k != 'top': put(f'mem.{k}_mib', v)
        put('footprint_mib', r.get('footprint_mib')); put('peak_mib', r.get('peak_mib'))
    if sc.startswith(('mem-', 'idle-')):
        for k, v in (r.get('idle') or {}).items():
            if k != 'seconds': put(f'idle.{k}', v)
    if sc.startswith(('type-', 'scroll-', 'drag-', 'hover-', 'search-')):
        fw = r.get('frame_work') or {}
        for k in ('p50', 'p95', 'max', 'mean'): put(f'frame.{k}_ms', fw.get(k))
        if fw.get('frames'):
            put('frame.over_8ms_pct', round(100 * fw['over_8ms'] / fw['frames'], 1)); put('frame.over_16ms_pct', round(100 * fw['over_16ms'] / fw['frames'], 1))
            put('frame.count', fw['frames'])
            put('frame.hitch_ms_per_s', fw.get('hitch_ms_per_s')); put('frame.hangs', fw.get('hangs'))
        # Apple's hang, from the input's side too: an input the main thread took more than 250 ms to take up
        put('input_wait.hangs', (r.get('input_wait') or {}).get('over_250ms'))
        put('handler.p50_ms', (r.get('handler_ms') or {}).get('p50'))
        for k in ('p50', 'p95', 'max'):
            put(f'input_to_frame.{k}_ms', (r.get('input_to_frame') or {}).get(k)); put(f'input_wait.{k}_ms', (r.get('input_wait') or {}).get(k))
        s = r.get('scroll') or {}
        if s.get('expected'): put('shown_pct', round(100 * s['presented'] / s['expected'], 1))
        lat = [p['to_glass'] for p in r.get('probe_latency') or [] if p['to_glass'] is not None]
        if lat: put('key_to_glass_p50_ms', round(statistics.median(lat), 1))
    return out


def summarize(out):
    runs = [json.loads(l) for l in (out / 'runs.jsonl').read_text().splitlines() if l.strip()]
    by = {}
    for r in runs:
        for k, v in metrics(r).items():
            by.setdefault(r['build'], {}).setdefault(k, []).append(v)
    summary = {b: {k: dict(median=round(statistics.median(v), 3), min=min(v), max=max(v), n=len(v)) for k, v in sorted(m.items())} for b, m in by.items()}
    (out / 'summary.json').write_text(json.dumps(summary, indent=1, ensure_ascii=False))
    builds = list(summary)
    keys = sorted({k for m in summary.values() for k in m})
    print('| metric | ' + ' | '.join(builds) + ' |'); print('|---|' + '---:|' * len(builds))
    for k in keys:
        print(f'| {k} | ' + ' | '.join(str(summary[b].get(k, {}).get('median', '—')) for b in builds) + ' |')
    return summary


# How much worse than the baseline's median a metric may get before the gate fails: a factor and an
# absolute allowance, both (worse = higher). The run-to-run spread on the UI machine sets them
# (docs/performance/gate.md). Metrics not matched here are reported, not gated.
TOLERANCE = [
    ('.mark.', None), ('.span.', None),           # where launch time goes: reported, the totals are gated
    ('_ms', (1.20, 25)), ('frame.', (1.25, 1.0)), ('_pct', (1.25, 3)),
    ('instructions', (1.10, 20)), ('cpu_to_first_frame_s', (1.15, 0.05)),
    # window drawables come 16 MiB at a time (two or three in the pool, as frames happened to queue)
    ('surface_mib', (1.0, 17)), ('mem.', (1.10, 6)), ('footprint_mib', (1.10, 6)), ('peak_mib', (1.15, 10)),
    ('idle.cpu_pct', (1.5, 0.3)), ('idle.wakeups_per_s', (1.5, 3)), ('idle.instructions_m_per_s', (1.5, 2)),
    ('idle.frames_per_s', (1.0, 0.5)), ('idle.ticks_per_s', (1.0, 1)),
]
LOWER_IS_WORSE = ('shown_pct',)


def tolerance(k):
    for pat, t in TOLERANCE:
        if pat in k: return t
    return None


def gate(out, build, baseline, update):
    summary = json.loads((out / 'summary.json').read_text()) if (out / 'summary.json').exists() else summarize(out)
    mine = summary.get(build) or sys.exit(f'no build {build} in {out}/summary.json')
    if update:
        baseline.write_text(json.dumps({k: v['median'] for k, v in mine.items()}, indent=1, ensure_ascii=False, sort_keys=True) + '\n')
        print(f'baseline {baseline} written from {build}: {len(mine)} metrics'); return 0
    base = json.loads(baseline.read_text())
    worse, better, missing = [], [], []
    for k, b in sorted(base.items()):
        t = tolerance(k)
        if k not in mine:
            if t: missing.append(k)
            continue
        v = mine[k]['median']
        if t is None or b is None: continue
        f, a = t
        if any(x in k for x in LOWER_IS_WORSE):
            bad = v < b / f - a; good = v > b * 1.05 + a
        else:
            bad = v > b * f + a; good = v < b / 1.05 - a
        (worse if bad else better if good else []).append((k, b, v))
    for title, rows in (('worse', worse), ('better', better)):
        if rows:
            print(f'{title} than the baseline:')
            for k, b, v in rows: print(f'  {k}: {b} -> {v}')
    if missing: print('not measured (in the baseline): ' + ', '.join(missing))
    report = dict(build=build, worse=worse, better=better, missing=missing)
    (out / 'gate.json').write_text(json.dumps(report, indent=1, ensure_ascii=False))
    print('gate: ' + ('FAILED, %d worse' % len(worse) if worse or missing else 'passed'))
    return 1 if worse or missing else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest='cmd', required=True)
    r = sub.add_parser('run')
    r.add_argument('--app', action='append', required=True, help='label=path/to/test-copy.app')
    r.add_argument('--fixtures', type=Path, required=True); r.add_argument('--out', type=Path, required=True)
    r.add_argument('--set', choices=sorted(SETS), default='nightly')
    r.add_argument('--only', action='append', default=[], help='just these scenarios (repeatable)')
    r.add_argument('--runs', type=int, default=0, help='runs per scenario instead of the set\'s')
    r.add_argument('--quiet-load', type=float, default=2.0, help='wait (up to 10 min) before each run for a 1-minute load average below this')
    s = sub.add_parser('summary'); s.add_argument('out', type=Path)
    g = sub.add_parser('gate'); g.add_argument('out', type=Path); g.add_argument('--build', required=True)
    g.add_argument('--baseline', type=Path, default=HERE / 'baseline.json'); g.add_argument('--update', action='store_true')
    a = ap.parse_args()
    if a.cmd == 'run':
        subprocess.run([sys.executable, str(HERE / 'launch' / 'fixtures.py'), str(a.fixtures), *FIXTURES], check=True)
        a.out.mkdir(parents=True, exist_ok=True)
        apps = sum((['--app', x] for x in a.app), [])
        failed = []
        for name, n in SETS[a.set]:
            if a.only and name not in a.only: continue
            p = subprocess.run([sys.executable, str(RUN), '--fixtures', str(a.fixtures), '--out', str(a.out), *apps, '--runs', str(a.runs or n),
                                '--quiet-load', str(a.quiet_load), name])
            if p.returncode: failed.append(name)
        summarize(a.out)
        if failed: sys.exit('failed: ' + ', '.join(failed))
    elif a.cmd == 'summary':
        summarize(a.out)
    else:
        sys.exit(gate(a.out, a.build, a.baseline, a.update))


if __name__ == '__main__':
    main()
