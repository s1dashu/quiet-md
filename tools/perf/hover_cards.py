"""Hovering folder cards, measured: tools/harness/examples/hover-cards.txt on the library it needs, one run per binary.

usage: python3 tools/perf/hover_cards.py <quiet_md> [<quiet_md>...]   (built with --features devtools)
The script hovers two album cards of gen_gallery.py's Gallery/ in the 15,000-note vault (docs/PERFORMANCE.md,
"Folder pages"); on any other library it stops at `row Gallery` (exit 3). The vault is made once, in
$TMPDIR/perf/hover-vault (QUIET_PERF_VAULT for another), and copied fresh for each run by run.py.
For each binary, the frames drawn from the first move onto a card on (FDL_FRAMES), as docs/PERFORMANCE.md's
hover table has them: draw P50, P90, P99 and worst, the draws over 8.3 ms (a 120 Hz frame), and the median of
the instructions retired a frame (minstr, which unlike the time doesn't move with the core or the load).
Exits 1 if a run failed. On the remote Mac: scripts/remote-ui.sh exec --put tools/perf -- sh -c
'cd $REPO && python3 tools/perf/hover_cards.py $BIN'.
"""
import os, re, subprocess, sys, tempfile
here = os.path.dirname(os.path.abspath(__file__))
repo = os.path.dirname(os.path.dirname(here))
bins = sys.argv[1:]
if not bins: sys.exit(__doc__)
vault = os.environ.get('QUIET_PERF_VAULT') or os.path.join(tempfile.gettempdir(), 'perf', 'hover-vault')
if not os.path.isdir(os.path.join(vault, 'Gallery')):
    print(f'making the vault in {vault} (a few minutes, once)', flush=True)
    subprocess.run([sys.executable, os.path.join(here, 'gen_library.py'), '--vault', '15000', vault], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([sys.executable, os.path.join(here, 'gen_gallery.py'), vault], check=True, stdout=subprocess.DEVNULL)
FRAME = re.compile(rb'devtools: frame-time [\d.]+ draw ([\d.]+) gap [\d.]+ minstr ([\d.]+)')
def pct(xs, p): return xs[min(len(xs) - 1, int(len(xs) * p))] if xs else float('nan')
failed = 0
for i, b in enumerate(bins):
    work = tempfile.mkdtemp(prefix=f'quiet-hover-{i}-')
    env = dict(os.environ, FDL_BIN=os.path.abspath(b), FDL_FRAMES='1')
    r = subprocess.run([sys.executable, os.path.join(repo, 'tools', 'harness', 'run.py'), os.path.join(repo, 'tools', 'harness', 'examples', 'hover-cards.txt'), vault, work], env=env)
    lp = os.path.join(work, 'log'); log = open(lp, 'rb').read() if os.path.exists(lp) else b''
    if r.returncode:
        failed += 1
        why = [l for l in log.splitlines() if l.startswith(b'devtools: ') and b'frame' not in l and b'draw' not in l][-1:]
        print(f'{b}: failed ({b"".join(why).decode(errors="replace") or "see " + work + "/log"})'); continue
    # From the first move onto a card to the end.
    start = log.find(b'devtools: moveat')
    frames = [(float(d), float(m)) for d, m in FRAME.findall(log[start:])] if start >= 0 else []
    draws = sorted(d for d, _ in frames); instr = sorted(m for _, m in frames)
    over = sum(1 for d in draws if d > 8.3)
    print(f'{b}: {len(frames)} frames, draw ms P50 {pct(draws, .5):.2f} P90 {pct(draws, .9):.2f} P99 {pct(draws, .99):.2f} max {max(draws or [0]):.2f}, '
          f'{over} over 8.3 ms, M instructions P50 {pct(instr, .5):.1f}')
    subprocess.run(['rm', '-rf', os.path.join(work, 'lib')])
sys.exit(1 if failed else 0)
