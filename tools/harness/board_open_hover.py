"""A board opened under a resting pointer (#688, 0.2.8 on macOS 26: Quiet quit as a board opened).
The pointer over a shape asks for the move cursor, and AppKit's own one, the private
`+[NSCursor _moveCursor]`, answers `respondsToSelector:` and then throws "unrecognized selector"
inside `resetCursorRects`, which no Rust frame can catch: the app aborted. GPUI now draws its own
(vendor patch 0125).

A library of the guides plus one board each of a shape covering the view, a frame, a sticky note,
a big text, a locked shape, a freehand line, a single arrow and nothing; the guides' "Plan a trip"
brings an image. Each board is opened, the pointer put on the canvas, and with each of the
selection, hand and eraser tools the run logs the pointer the window asks for there and has the
platform make its cursor for every style (`native-cursors`: a cursor the system throws on ends the
run there). Then the pointer rests on the canvas while back and forward (the mouse's side buttons)
open the boards again under it. A scripted window is never the key one, so AppKit's own cursor
update doesn't run here; `native-cursors` makes the same cursors it would.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
"""
import copy
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-board-hover-")
lib = work / "source"
shutil.copytree(here.parent.parent / "shared-mock" / "library", lib)
(lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
boards = lib / "Boards"
trip = json.loads((boards / "Plan a trip.excalidraw").read_text())
first = lambda t: next(e for e in trip["elements"] if e["type"] == t)
n = [0]


def el(t, **kw):
    n[0] += 1
    e = copy.deepcopy(first("rectangle"))
    e.update(id=f"hover{n[0]}", type=t, boundElements=None, frameId=None, index=f"a{n[0]}")
    e.update(kw)
    return e


# Big enough to be under the pointer wherever the view lands (inside a frame is the canvas: only
# its edge and name move it).
BIG = dict(x=-3000, y=-3000, width=6000, height=6000)
BOARDS = {
    "Hover shape": [el("rectangle", **BIG)],
    "Hover frame": [el("frame", name="Everything", roughness=0, backgroundColor="transparent", roundness=None, **BIG)],
    "Hover sticky": [{**el("stickynote", **BIG), **{k: v for k, v in first("stickynote").items() if k not in ("id", "x", "y", "width", "height", "frameId", "boundElements", "index")}, "frameId": None, "boundElements": None}],
    "Hover text": [{**copy.deepcopy(first("text")), "id": "hovertext", "x": -400, "y": -300, "fontSize": 400, "width": 3000, "height": 500, "text": "Quiet", "originalText": "Quiet", "containerId": None}],
    "Hover locked": [el("rectangle", locked=True, **BIG)],
    "Hover ink": [el("freedraw", x=-600, y=-400, width=1200, height=800, backgroundColor="transparent", strokeWidth=40,
                     points=[[i * 12.0, (i * 37 % 800) * 1.0] for i in range(100)], pressures=[], simulatePressure=True, lastCommittedPoint=None)],
    "Hover arrow": [el("arrow", x=-2000, y=0, width=4000, height=0, backgroundColor="transparent", points=[[0, 0], [4000, 0]],
                       startBinding=None, endBinding=None, startArrowhead=None, endArrowhead="arrow", lastCommittedPoint=None, elbowed=False)],
    "Hover nothing": [],
}
for name, els in BOARDS.items():
    (boards / f"{name}.excalidraw").write_text(json.dumps({**{k: v for k, v in trip.items() if k != "files"}, "elements": els, "files": {}}))

ORDER = ["Plan a trip", *BOARDS]
X, Y = 420, 380  # on the canvas, from the board's top-left
probe = f"move {X} {Y}\nwait 250\npointer {X} {Y}\nnative-cursors\n"
steps = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow Boards\nwait 800\n"
for i, name in enumerate(ORDER):
    steps += f"row {name}\nwait 300\n" + ("origin board\n" if i == 0 else "") + f"move {X} {Y}\nwait 400\n"
    steps += probe + "key h\n" + probe + "key e\n" + probe + "key v\n"
for _ in ORDER[1:]:
    steps += f"move {X} {Y}\nnav back\nwait 300\nnative-cursors\n"
for _ in ORDER[1:]:
    steps += f"move {X} {Y}\nnav forward\nwait 300\nnative-cursors\n"
steps += "quit\n"
(work / "script.txt").write_text(steps)
out = work / "run"
r = subprocess.run([sys.executable, str(here / "run.py"), str(work / "script.txt"), str(lib), str(out)], timeout=300)
log = (out / "log").read_text(errors="replace")
got = re.findall(r"devtools: pointer \S+ \S+ (\S+)", log)
made = len(re.findall(r"devtools: native-cursors ok", log))
bad = []


def check(what, ok):
    print(f"{'ok  ' if ok else 'FAIL'} {what}")
    if not ok: bad.append(what)


check(f"the run ended by itself (exit {r.returncode})", r.returncode == 0)
want_made = 3 * len(ORDER) + 2 * (len(ORDER) - 1)
check(f"the platform made every cursor each time ({made} of {want_made})", made == want_made)
check(f"a pointer at each probe ({len(got)} of {3 * len(ORDER)})", len(got) == 3 * len(ORDER))
seen = dict(zip(ORDER, zip(got[0::3], got[1::3], got[2::3])))
for name, (v, h, e) in seen.items():
    print(f"     {name}: select {v}, hand {h}, eraser {e}")
for name in ("Hover shape", "Hover sticky", "Hover text", "Hover ink"):
    check(f"{name}: the move pointer over it", seen.get(name, ("",))[0] == "Move")
check("Hover locked: no move pointer over a locked shape", seen.get("Hover locked", ("Move",))[0] != "Move")
check("the hand tool's open hand and the eraser's none on every board", all(h == "OpenHand" and e == "None" for _, h, e in seen.values()))
sys.exit(1 if bad else 0)
