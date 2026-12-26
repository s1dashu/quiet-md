"""How changing a PDF feels, measured: each scenario is played with a hand's own pointer moves, every
frame drawn is recorded, and a program looks for what a person would call bad.

usage: python3 tools/harness/pdf_feel/feel.py [scenario ...]    (all of them when none is named)
  FEEL_OUT  where the runs, their videos and pictures land (default: a temporary directory)
  --look    looks again at runs already there, playing nothing
  FEEL_JOBS how many run at once (default 2: it is the user's own computer)
Build with --profile quick --features devtools first (FDL_BIN: another build). Needs numpy, Pillow, ffmpeg.

The page is `page.pdf`: everything on it that is moved has a colour nothing else on the screen has, so
each frame says where it is. Found in every scenario:
  gone    what was there is not, for some frames, and comes back
  jump    it is away from where the pointer has taken it (or from where it ends) by over 3 points
  late    the first frame that shows a change comes over 100 ms after the hand did it
  blink   the frame, handles or bar around it go and come back (not while the button is held)
  stray   something that nobody touched changed and changed back
  twice   what a click or a release changed changes again, by itself, to something else (scenes with `once`)
  nothing it did not change at all (scenes with `once`)
"""
import json, os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import numpy as np
from PIL import Image

here = Path(__file__).resolve().parent
repo = here.parents[2]
sys.path.insert(0, str(here))
OUT = Path(os.environ.get('FEEL_OUT') or tempfile.mkdtemp(prefix='quiet-pdf-feel-'))
BIN = os.environ.get('FDL_BIN') or str(repo / 'target/quick/quiet_md')
Z = 2  # frames are read at half their pixels: one a point

def near(f, c, by=60):
    return (np.abs(f.astype(np.int16) - np.array(c, np.int16)).max(2) <= by)
def hue(f, c):
    """Pixels of ink `c` on white however thin: what is taken from the white is in proportion."""
    a = 255 - f.astype(np.int16); w = 255 - np.array(c, np.int16)
    k = (a * w).sum(2) / (w * w).sum()
    return (np.abs(a - k[..., None] * w).max(2) < 26) & (k > 0.3)
def thin(m, r=2, near=14):
    """Words, not the swatch in the bar over them that has their colour."""
    def grown(a, n):
        for ax in (0, 1):
            c = np.cumsum(np.pad(a.astype(np.int32), [(n + 1, n) if x == ax else (0, 0) for x in (0, 1)]), ax)
            a = np.take(c, np.arange(2 * n + 1, c.shape[ax]), ax) - np.take(c, np.arange(0, c.shape[ax] - 2 * n - 1), ax)
        return a
    return m & (grown(grown(m, r) == (2 * r + 1) ** 2, near) == 0)
INK = {
    'pic': lambda f: near(f, (255, 0, 255), 30) | near(f, (178, 0, 178), 20) | near(f, (127, 0, 127), 20),
    'new': lambda f: near(f, (120, 40, 255), 30) | near(f, (84, 28, 178), 20) | near(f, (60, 20, 127), 20),
    # on the tint of what is picked as well
    'green': lambda f: thin(f[..., 1].astype(np.int16) - f[..., ::2].max(2) > 50),
    'orange': lambda f: hue(f, (200, 120, 0)),
    'red': lambda f: hue(f, (0xe5, 0x48, 0x4d)) & (f[..., 0] > 180),
    'yellow': lambda f: near(f, (255, 236, 139), 40),
    'blue': lambda f: near(f, (0, 0x90, 0xff), 40),
}

def library(to, pdf='page.pdf', dark=False):
    (to / '.quiet').mkdir(parents=True); (to / 'r').mkdir()
    shutil.copy(here / pdf, to / 'r/doc.pdf')
    (to / '.quiet/preferences.json').write_text(json.dumps(dict(english=False, language='zh', appearance='dark' if dark else 'light', seen_version='9.9.9', auto_update=False, quick_hotkey=False, spellcheck=False)))

def play(name, sc):
    work = OUT / name
    shutil.rmtree(work, ignore_errors=True); work.mkdir(parents=True)
    library(work / 'src', sc.get('pdf', 'page.pdf'), sc.get('dark', False))
    script = work / 'script.txt'
    script.write_text('wait 2200\n' + sc['before'].strip() + '\nrecord %s\nwait 200\n' % (work / 'v.mkv') + sc['do'].strip() + '\nwait 200\nrecord stop\nquit\n')
    r = subprocess.run(['nice', '-n', '10', sys.executable, str(here.parent / 'run.py'), str(script), str(work / 'src'), str(work)], capture_output=True, text=True, timeout=180,
                       env=dict(os.environ, FDL_BIN=BIN, FDL_RECORD_EVERY='1', FDL_NOBLINK='1'))
    if r.returncode: raise SystemExit(f'{name}: {r.stdout}{r.stderr}')
    return work

def frames(work):
    times = [float(x) for x in open(work / 'v.mkv.times')]
    p = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=width,height', '-of', 'json', str(work / 'v.mkv')]))['streams'][0]
    w, h = p['width'] // Z, p['height'] // Z
    d = subprocess.Popen(['ffmpeg', '-v', 'error', '-i', str(work / 'v.mkv'), '-vf', f'scale={w}:{h}:flags=area', '-fps_mode', 'passthrough', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE)
    out = []
    while len(b := d.stdout.read(w * h * 3)) == w * h * 3: out.append(np.frombuffer(b, np.uint8).reshape(h, w, 3))
    return times[:len(out)], out

def pointer(work):
    return [(float(a), float(b), float(c), d.strip()) for a, b, c, d in (l.split(' ', 3) for l in open(work / 'v.mkv.cursor'))]

def box(m, least=12):
    n = int(m.sum())
    if n < least: return None, n
    # not a stray pixel's: the outermost row and column with two
    ys, xs = np.nonzero(m.sum(1) >= 2)[0], np.nonzero(m.sum(0) >= 2)[0]
    return ((int(xs[0]), int(ys[0]), int(xs[-1]) + 1, int(ys[-1]) + 1), n) if len(xs) and len(ys) else (None, n)

def runs(bad):
    out, i = [], 0
    while i < len(bad):
        if bad[i]:
            j = i
            while j + 1 < len(bad) and bad[j + 1]: j += 1
            out.append((i, j)); i = j + 1
        else: i += 1
    return out

def look(name, sc, work):
    t, fr = frames(work)
    ptr = pointer(work)
    found = []
    if t[-1] < ptr[-1][0] + 0.05: found.append(('short', 'the recording', t[-1], f'stops before the hand does, {ptr[-1][0]:.2f}s: play it again', (len(fr) - 1,)))
    # the parts of a gesture: from each `down` to its `up`
    holds, down = [], None
    for p in ptr:
        if p[3] == 'down': down = p
        elif p[3] == 'up' and down: holds.append((down[0], p[0], down, p)); down = None
    held = lambda x: any(a <= x <= b for a, b, *_ in holds)
    same = [False] + [np.array_equal(fr[i], fr[i - 1]) for i in range(1, len(fr))]
    tracks = {}
    for key in sc['watch']:
        tr, last = [], None
        for i, f in enumerate(fr):
            if not same[i]: last = box(INK[key](f))
            tr.append(last)
        tracks[key] = tr
        have = [b is not None for b, _ in tr]
        if key != 'blue':
            for a, b in runs([not h for h in have]):
                if a and any(have[:a]) and b + 1 < len(tr): found.append(('gone', key, t[a], f'{(t[b + 1] - t[a]) * 1000:.0f} ms', (a - 1, a, b + 1)))
            # under the hand, and after it lets go
            if sc.get('drag') == key and holds:
                for a, b, d, u in holds:
                    if abs(u[1] - d[1]) + abs(u[2] - d[2]) < 6: continue
                    i0 = max(i for i in range(len(t)) if t[i] <= a)
                    if not tr[i0][0]: continue
                    # from the first frame after the press: the bar over it, gone by then, may have had its colour
                    i0 = next((i for i in range(i0 + 1, len(t)) if not same[i] and tr[i][0]), i0)
                    d = min(ptr, key=lambda p: abs(p[0] - max(t[i0] - 0.016, a)))
                    o = tr[i0][0]; worst = (0, 0)
                    for i in range(i0, len(t)):
                        if t[i] > b + 0.02 or tr[i][0] is None or same[i]: continue
                        # where the pointer was over the last 40 ms: a frame shows a moment ago
                        pts = [p for p in ptr if t[i] - 0.05 <= p[0] <= t[i] + 0.02 and a <= p[0] <= b]
                        if not pts: continue
                        c = tr[i][0]
                        e = min(max(abs((c[0] - o[0]) - (p[1] - d[1])), abs((c[1] - o[1]) - (p[2] - d[2]))) for p in pts)
                        if e > worst[0]: worst = (e, i)
                    if worst[0] > 6: found.append(('jump', key, t[worst[1]], f'{worst[0]:.0f} pt from the pointer', (i0, worst[1])))
                    end = tr[-1][0] if (u is holds[-1][3]) else None
                    after = [i for i in range(len(t)) if t[i] > b]
                    if end and after:
                        off = [tr[i][0] is not None and max(abs(p - q) for p, q in zip(tr[i][0], end)) > 3 for i in after]
                        for p, q in runs(off): found.append(('jump', key, t[after[p]], f'{(t[min(after[q] + 1, len(t) - 1)] - t[after[p]]) * 1000:.0f} ms away from where it ends', (max(after[p] - 1, 0), after[p], min(after[q] + 1, len(t) - 1))))
            # how much of it there is: half of it missing is a flicker too
            ns = np.array([n for _, n in tr], float)
            if sc.get('drag') == key:
                for i in range(2, len(ns) - 2):
                    if have[i] and ns[i] < 0.7 * min(ns[max(0, i - 6):i].max(), ns[i + 1:i + 7].max()) and not any(k == 'thin' and w == key and abs(t[i] - x) < 0.3 for k, w, x, *_ in found):
                        found.append(('thin', key, t[i], f'{ns[i]:.0f} of {ns[max(0, i - 6):i].max():.0f} pixels', (i - 1, i, i + 1)))
        else:
            ns = [n for _, n in tr]
            top = max(ns) if ns else 0
            for a, b in runs([n < 0.25 * top for n in ns]):
                if a and b + 1 < len(ns) and max(ns[:a]) > 0.4 * top and not held(t[a]) and t[b + 1] - t[a] < 2: found.append(('blink', 'frame', t[a], f'{(t[b + 1] - t[a]) * 1000:.0f} ms', (a - 1, a, b + 1)))
    # anything that changes and changes back while no button is held
    small = [f[::2, ::2].astype(np.int16) for f in fr]
    seen = -1.
    for i in range(1, len(fr)):
        if sc.get('stray', True) is False or same[i] or t[i] < seen or any(a - 0.02 <= t[i] <= b + 0.03 for a, b, *_ in holds): continue
        d = np.abs(small[i] - small[i - 1]).max(2) > 40
        if d.sum() < 40: continue
        for j in range(i + 1, len(fr)):
            if t[j] - t[i] > 0.3 or any(t[i] < b and a < t[j] for a, b, *_ in holds): break
            back = d & (np.abs(small[j] - small[i - 1]).max(2) < 12)
            if back.sum() > max(40, 0.15 * d.sum()):
                ys, xs = np.nonzero(back)
                found.append(('stray', f'({xs.min() * 2},{ys.min() * 2})–({xs.max() * 2},{ys.max() * 2})', t[i], f'{(t[j] - t[i]) * 1000:.0f} ms, {back.sum() * 4} px', (i - 1, i, j))); seen = t[j]; break
    # one change, not one and then another: the first look at it is the last
    if sc.get('once') and ptr:
        done = max(p[0] for p in ptr if p[3] in ('click', 'up'))
        first = next((i for i in range(1, len(fr)) if t[i] > done and not same[i] and (np.abs(small[i] - small[i - 1]).max(2) > 12).sum() > 30), None)
        x0, y0, x1, y1 = (v // Z for v in sc['once'])
        if not any((np.abs(f[y0:y1, x0:x1].astype(np.int16) - fr[0][y0:y1, x0:x1]).max(2) > 12).sum() > 20 for f in fr[-1:]): found.append(('nothing', 'page', done, 'the click did nothing there: is it still where it was?', (0, len(fr) - 1)))
        for i in range((first or len(fr)) + 1, len(fr)):
            if same[i]: continue
            d = np.abs(fr[i][y0:y1, x0:x1].astype(np.int16) - fr[i - 1][y0:y1, x0:x1]).max(2) > 12
            if d.sum() > 20: found.append(('twice', 'page', t[i], f'{(t[i] - t[first]) * 1000:.0f} ms later, {d.sum()} px, by up to {np.abs(fr[i][y0:y1, x0:x1].astype(np.int16) - fr[i - 1][y0:y1, x0:x1]).max()}', (first, i - 1, i)))
    # how soon anything answers
    acts = [p for p in ptr if p[3] in ('click', 'up', 'down')] if sc.get('late', True) else []
    for p in acts:
        nxt = next((i for i in range(1, len(fr)) if t[i] > p[0] and not same[i] and (np.abs(small[i] - small[i - 1]).max(2) > 24).sum() > 30), None)
        if p[3] != 'down' and nxt and t[nxt] - p[0] > 0.12: found.append(('late', p[3], p[0], f'{(t[nxt] - p[0]) * 1000:.0f} ms', (nxt - 1, nxt)))
    gaps = [b - a for a, b in zip(t, t[1:])]
    sheet(name, work, t, fr, found)
    strip(work, t, fr, same)
    return found, dict(frames=len(t), ms=round(float(np.median(gaps)) * 1000), slow=round(max(gaps) * 1000)), tracks, t

def strip(work, t, fr, same):
    """What happened, in six pictures: `ok` says nothing of a scenario that did nothing."""
    from PIL import ImageDraw
    new = [i for i in range(1, len(fr)) if not same[i]] or [0]
    ix = [0] + [new[round(k * (len(new) - 1) / 4)] for k in range(5)]
    m = Image.new('RGB', (6 * 324, 296), 'white')
    for k, i in enumerate(ix):
        m.paste(Image.fromarray(fr[i][50:780, 380:1180]).resize((320, 292)), (k * 324, 0))
        ImageDraw.Draw(m).text((k * 324 + 4, 2), f'{t[i]:.2f}s', fill='red')
    m.save(work / 'strip.png')

def sheet(name, work, t, fr, found):
    from PIL import ImageDraw
    rows = []
    for kind, what, at, how, ix in found[:8]:
        ix = [min(max(i, 0), len(fr) - 1) for i in ix][:3]
        cut = [Image.fromarray(fr[i][50:780, 380:1180]).resize((400, 365)) for i in ix]
        row = Image.new('RGB', (1220, 385), 'white')
        for k, (c, i) in enumerate(zip(cut, ix)): row.paste(c, (k * 405, 18)); ImageDraw.Draw(row).text((k * 405 + 4, 3), f'{t[i]:.3f}s', fill='black')
        ImageDraw.Draw(row).text((70, 3), f'{kind} {what} {how}'.encode('ascii', 'replace').decode(), fill='red')
        rows.append(row)
    if rows:
        m = Image.new('RGB', (1220, 390 * len(rows)), 'gray')
        for i, r in enumerate(rows): m.paste(r, (0, i * 390))
        m.save(work / 'found.png')

def main():
    from scenes import SCENES
    again = '--look' in sys.argv; sys.argv = [a for a in sys.argv if a != '--look']
    names = sys.argv[1:] or list(SCENES)
    names = [n for a in names for n in SCENES if n == a or (a.endswith('*') and n.startswith(a[:-1]))]
    def one(n):
        w = OUT / n if again else play(n, SCENES[n])
        return n, *look(n, SCENES[n], w)
    bad = 0
    with ThreadPoolExecutor(int(os.environ.get('FEEL_JOBS', 2))) as ex:
        for n, found, pace, *_ in ex.map(one, names):
            bad += len(found)
            print(f"{'ok ' if not found else 'BAD'} {n:28} {pace['frames']} frames, {pace['ms']} ms apart, slowest {pace['slow']}")
            for k, w, at, how, _ in found: print(f'      {k:6} {w:10} at {at:.2f}s  {how}')
    print(f'{bad} found; {OUT}')
    sys.exit(bool(bad))

if __name__ == '__main__': main()
