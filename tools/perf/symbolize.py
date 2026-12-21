#!/usr/bin/env python3
"""Names for a `sample` report of a stripped Quiet build, from its dSYM (macOS).

    python3 tools/perf/symbolize.py <sample.txt> <quiet_md.dSYM> > named.txt
    python3 tools/perf/symbolize.py <sample.txt> <quiet_md.dSYM> --top 40 [--thread main]

A dist build has no symbol table (Cargo.toml, profile.dist); `sample` then writes its frames as
`???  (in quiet_md)  load address 0x… + 0x…`. This puts the function names (atos, from the dSYM
release.sh keeps beside the package) in their place. --top: the main thread's (or every thread's)
functions by samples on top of the stack (self) and anywhere in it (total), named, nested calls
of one function counted once.
"""
import argparse, collections, re, subprocess, sys

FRAME = re.compile(r'\?\?\?  \(in quiet_md\)  load address (0x[0-9a-f]+) \+ (0x[0-9a-f]+)  \[(0x[0-9a-f]+)\]')


def names(dsym, load, addrs):
    dwarf = dsym if not dsym.endswith('.dSYM') else f'{dsym}/Contents/Resources/DWARF/quiet_md'
    p = subprocess.run(['atos', '-o', dwarf, '-l', load, *addrs], capture_output=True, text=True)
    if p.returncode: sys.exit(f'atos failed on {dwarf}: {p.stderr.strip()[:300]}')
    out = p.stdout.splitlines()
    clean = lambda n: re.sub(r'::h[0-9a-f]{16}', '', re.sub(r' \(in quiet_md\)', '', n))
    return {a: clean(n) for a, n in zip(addrs, out)}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('sample'); ap.add_argument('dsym')
    ap.add_argument('--top', type=int, default=0); ap.add_argument('--thread', default='main', help="'main' or 'all'")
    a = ap.parse_args()
    text = open(a.sample, errors='replace').read()
    found = FRAME.findall(text)
    if not found:
        sys.stdout.write(text); return
    load = found[0][0]
    addrs = sorted({f[2] for f in found})
    named = {}
    for i in range(0, len(addrs), 2000):
        named.update(names(a.dsym, load, addrs[i:i + 2000]))
    text = FRAME.sub(lambda m: named.get(m.group(3), m.group(0)) + '  (quiet_md)', text)
    if not a.top:
        sys.stdout.write(text); return
    # The call graph: `+ ` / `| ` / `! ` / `: ` indentation marks depth; a line's count is its subtree's.
    graph = text.split('Call graph:', 1)[1].split('Total number in stack', 1)[0]
    self_n, total_n = collections.Counter(), collections.Counter()
    stack, in_thread = [], False
    line_re = re.compile(r'^(\s*[+|!: ]*)(\d+) (.+?)(?:\s+\[0x[0-9a-f,]+\])?$')
    rows = []
    for line in graph.splitlines():
        m = line_re.match(line)
        if not m: continue
        depth, n, what = len(m.group(1)), int(m.group(2)), m.group(3).strip()
        if depth <= 4:  # a thread
            in_thread = a.thread == 'all' or 'main-thread' in what
            stack = []; rows.append(None); continue
        if not in_thread: continue
        what = re.sub(r'\s+\+ \d+$', '', re.sub(r'  \(in [^)]+\)', '', what))
        while stack and stack[-1][0] >= depth: stack.pop()
        stack.append((depth, what, n))
        rows.append((depth, what, n))
    # self = a node's count less its children's
    for i, r in enumerate(rows):
        if not r: continue
        d, what, n = r
        kids = 0
        for r2 in rows[i + 1:]:
            if not r2 or r2[0] <= d: break
            if r2[0] == min(x[0] for x in rows[i + 1:i + 2] if x) : kids += r2[2]
        self_n[what] += n - kids
    # total: each function once per path
    path = []
    for r in rows:
        if not r: path = []; continue
        d, what, n = r
        while path and path[-1][0] >= d: path.pop()
        if what not in {p[1] for p in path}: total_n[what] += n if not any(p[1] == what for p in path) else 0
        path.append((d, what))
    whole = max((r[2] for r in rows if r), default=1)
    print(f'samples on the {a.thread} thread: {whole}\n\nself\ttotal\tfunction')
    for what, n in self_n.most_common(a.top):
        print(f'{n}\t{total_n[what]}\t{what[:160]}')


if __name__ == '__main__':
    main()
