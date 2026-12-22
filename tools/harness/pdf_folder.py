"""A PDF in a folder is listed in the sidebar and read over the whole pane, as in Obsidian (#715).

In a scratch library, a folder holding a note and a PDF of 12 pages (each a colour of its own), and a damaged
PDF beside it. Then: the PDF's row opens its first page; the wheel, Page Down, End and Home turn its pages; the damaged one opens as
the attachment it is, with no pages; the files are as they were. Build with --features devtools, then run this file.
Needs Pillow. FDL_BIN selects another build; SHOTS_DIR keeps the screenshots; APPEARANCE=dark takes them dark.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir
from pdf_sample import N, page_of, pdf

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-pdf-folder-")
W, H = 1200, 850
src = work / "source"
(src / "Papers").mkdir(parents=True)
(src / ".quiet").mkdir()
files = {"Papers/Report.pdf": pdf(N), "Damaged.pdf": b"%PDF-1.7\n\xff\xfenothing of it is left"}
for name, data in files.items(): (src / name).write_bytes(data)
(src / "Papers" / "Notes.md").write_text("Beside the PDF.\n")
(src / ".quiet" / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": os.environ.get("APPEARANCE", "light"), "english": True, "seen_version": "9.9.9",
    "auto_update": False, "quick_hotkey": False}))

X, Y = 740, 500
steps = f"""resize {W} {H}
wait 1500
row Papers
wait 800
shot folder
row Report
wait 4000
move {X} {Y}
wait 300
shot first
wheel {X} {Y} 1300
wait 1500
shot wheel
click {X} {Y}
wait 300
key pagedown
wait 1500
shot pagedown
key end
wait 1500
shot end
key home
wait 1500
shot home
row Damaged
wait 4000
shot damaged
"""
script = work / "steps.txt"
# A window behind the others is seldom drawn: the first shot draws it, the second has what loaded for that.
script.write_text("\n".join(f"{l}\nwait 300\n{l}" if l.startswith("shot ") else l for l in steps.splitlines()) + "\n")
out = work / "run"
LIB = out / "lib"
env = dict(os.environ, TMPDIR=str(work))
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(src), str(out)], env=env).returncode == 0, (out / "log").read_text(errors="replace")[-3000:]
if os.environ.get("SHOTS_DIR"):
    Path(os.environ["SHOTS_DIR"]).mkdir(parents=True, exist_ok=True)
    for p in out.glob("*.png"): shutil.copy(p, os.environ["SHOTS_DIR"])


def page_at(shot):
    im = Image.open(out / f"{shot}.png").convert("RGB")
    s = im.width / W
    return page_of(im.getpixel((round(X * s), round(Y * s))))


fails = []
got = {s: page_at(s) for s in ("first", "wheel", "pagedown", "end", "home", "damaged")}
if not (got["first"] == got["home"] == 1 and got["end"] == N and got["damaged"] is None): fails.append(f"the pages under the pointer: {got}")
if not (got["wheel"] or 0) > 1 or not (got["pagedown"] or 0) >= got["wheel"]: fails.append(f"the wheel and Page Down: {got}")
for name, data in files.items():
    if (LIB / name).read_bytes() != data: fails.append(f"{name} was written to")
if "PANIC" in (out / "log").read_text(errors="replace"): fails.append("a panic in the log")
if fails: sys.exit("\n".join(fails))
print("pdf_folder: ok")
