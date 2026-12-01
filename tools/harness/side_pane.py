"""在右侧打开 shows a second document beside the page, read-only (a scratch library).

From the sidebar row's 「…」: the page's own document is refused there, another one opens in a
pane beside the page (the page keeps its 480 and the pane its 320 least widths). Typing in the
pane goes nowhere, and E (as 开始编辑 would) moves its document to the page, the page's taking
its place in the pane. The pane's document deleted, the pane goes with it; the page keeps its
own. A folder page keeps the pane beside it, that walking the folders does not take it
away. Build with --release --features devtools. FDL_BIN selects another build.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-side-pane-"))
ids = ["aaaaaaaa-0000-0000-0000-000000000001", "aaaaaaaa-0000-0000-0000-000000000002", "aaaaaaaa-0000-0000-0000-000000000003"]
source = work / "source"
(source / "docs").mkdir(parents=True)
(source / "index.json").write_text(json.dumps({i: {"created": 1, "modified": 1, "opened": 1 + n} for n, i in enumerate(ids)}))
(source / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False,
}))
for i, title in zip(ids, ["Alpha", "Beta", "Gamma"]):
    # The old layout migrates to files named by title (Alpha.xml …), which is what a
    # mention's href is written against.
    body = ('<p>See <cite type="doc" href="Gamma.xml" file-type="docx">the Gamma notes</cite></p>\n'
            '<p>and <cite type="doc" href="Alpha.xml" file-type="docx">the Alpha document in full</cite></p>\n') if title == "Beta" else ""
    (source / "docs" / (i + ".xml")).write_text(f"<title>{title}</title>\n{body}<p>{title} body</p>\n")

steps = """resize 1200 760
wait 1500
move 600 380
row Alpha
wait 600
# the page's own document is refused in the pane
rrow Alpha
wait 400
row Open to the right
wait 600
beside none
click 600 380
wait 300
# Beta beside the page
rrow Beta
wait 400
row Open to the right
wait 800
beside Beta
split
shot side-open
# a mention in the pane to a third document opens it in the pane: clicks really land on
# the pane's links, and its links are followed inside the pane
click 960 190
wait 500
showing Alpha
beside Gamma
shot side-gamma
# back to Beta: a mention there to the page's own document (Alpha) is refused by the pane
# and opens on the page — the page is still Alpha and the pane still Beta
rrow Beta
wait 400
row Open to the right
wait 800
beside Beta
click 955 225
wait 500
showing Alpha
beside Beta
shot side-cite
# typing in the pane goes nowhere (the pane keeps focus from the mention click); E moves
# Beta to the page, Alpha takes its place there
type zzz
# a folder page keeps the pane beside it: walking the folders does not take it away
row lib
wait 800
beside Beta
split
shot side-folder
row Alpha
wait 800
showing Alpha
beside Beta
# E moves Beta to the page, Alpha takes its place there
click 600 380
wait 300
key e
wait 600
showing Beta
beside Alpha
shot side-swapped
# the pane's document deleted: the pane goes with it, the page keeps its own
rrow Alpha
wait 400
row Delete
wait 400
key enter
wait 1500
beside none
showing Beta
split
quit
"""
script = work / "steps.txt"
script.write_text(steps)
run = work / "run"
print(f"Artifacts: {work}", flush=True)
subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(run)],
               env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=180)
log = (run / "log").read_text(errors="replace")
besides = [m.group(1) for m in re.finditer(r"devtools: beside \"?([^\"\n]*)\"?", log)]
splits = [m.group(1) for m in re.finditer(r"devtools: split (.+)", log)]
assert besides == ["none", "Beta", "Gamma", "Beta", "Beta", "Beta", "Beta", "Alpha", "none"], f"beside: {besides}; see {run / 'log'}"
assert len(splits) == 3 and splits[2] == "none", f"splits: {splits}; see {run / 'log'}"
for n, both in enumerate(splits[:2]):
    page, pane = (float(w) for w in both.split())
    assert page >= 480. and pane >= 320., f"split {n}: {page} / {pane} leaves a least width behind"
page, pane = (float(w) for w in splits[0].split())

left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
assert str(run / "lib") not in left and str(script) not in left, f"still running: {left}"
print(f"ok: beside {besides}, split {page:.0f} + {pane:.0f}")
