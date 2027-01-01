"""`[[…]]` typed (WeChat group report, 2026-12-31), in a scratch library, read back from the files.

In a Markdown page: `[[Other]]` typed whole is a link and written as it is, `[[` with a page picked by
Enter writes its name, `[[Trip#` picks a heading, a name no page has makes one beside this page, and an
end of the brackets left by → makes the link too, where 自动配对 put them in (the script runs with it on and off). In a Quiet document a page
picked, or named by hand, is a mention. A click on a link to no page asks, then makes it.

Build with `--features devtools`; FDL_BIN selects the build (default target/quick/quiet_md).
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

if len(sys.argv) < 2:
    runs = [subprocess.Popen([sys.executable, __file__, pair]) for pair in ("pair", "plain")]
    sys.exit(max(r.wait() for r in runs))
pair = sys.argv[1] == "pair"

here = Path(__file__).resolve().parent
repo = here.parent.parent
work = scratch_dir("quiet-wiki-typing-")
lib = work / "src"
(lib / ".quiet").mkdir(parents=True)
(lib / ".quiet" / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False, "auto_pair": pair,
}))
(lib / "Other.md").write_text("other\n")
(lib / "Trip.xml").write_text("<title>Trip</title>\n<h1>Bags</h1>\n<p>x</p>\n<h1>Tickets</h1>\n<p>y</p>\n")
for n in ("Typed", "Picked", "Heading", "New", "Left", "Wide"):
    (lib / f"{n}.md").write_text("start\n")
(lib / "Dead.md").write_text("see [[Nowhere]] now\n")
for n in ("Doc", "Hand"):
    (lib / f"{n}.xml").write_text(f"<title>{n}</title>\n<p>start</p>\n")

def edit(row, *steps):
    return "\n".join([f"row {row}", "wait 500", "clicktext start", "wait 150", "key cmd-down", "wait 100", *steps, "wait 300", "key cmd-s", "wait 500"])

typed = lambda s: "\n".join(f"type {c}" for c in s)
script = "\n".join([
    "resize 1400 850", "wait 1500",
    edit("Typed", "type  ", typed("[[Other]]"), typed("!")),
    edit("Picked", "type  ", typed("[[Oth"), "wait 200", "key enter", typed("!")),
    edit("Heading", "type  ", typed("[[Trip#Ti"), "wait 200", "key enter", typed("!")),
    edit("New", "type  ", typed("[[Fresh"), "wait 200", "key enter", "wait 500", typed("!")),
    edit("Left", "type  ", typed("[[Other"), "key escape", "key right", "key right", typed("!")),
    edit("Wide", "type  ", typed("【【Oth"), "wait 200", "key enter", typed("!")),
    edit("Doc", "type  ", typed("[[Tri"), "wait 200", "key enter", typed("!")),
    edit("Hand", "type  ", typed("[[Trip]]"), typed("!")),
    "row Dead", "wait 500", "clicktext Nowhere", "wait 900", "key enter", "wait 900",
    "quit",
]) + "\n"
(work / "script.txt").write_text(script)
run = subprocess.run([sys.executable, str(here / "run.py"), str(work / "script.txt"), str(lib), str(work / "out")],
                     env={"FDL_BIN": str(repo / "target/quick/quiet_md"), **os.environ}, capture_output=True, text=True)
out = work / "out" / "lib"
read = lambda n: (out / n).read_text() if (out / n).exists() else None
want = {
    "Typed.md": "start [[Other]]!\n", "Picked.md": "start [[Other]]!\n", "Heading.md": "start [[Trip#Tickets]]!\n",
    "New.md": "start [[Fresh]]!\n", "Left.md": "start [[Other]]!\n", "Wide.md": "start [[Other]]!\n",
}
if not pair: del want["Left.md"]
bad = [f"{n}: {read(n)!r}, not {w!r}" for n, w in want.items() if read(n) != w]
for n in ("Fresh.md", "Nowhere.md"):
    if read(n) is None: bad.append(f"{n} was not made")
for n in ("Doc.xml", "Hand.xml"):
    if 'type="doc"' not in (read(n) or "") or "[[" in read(n) or "quiet-wiki" in read(n): bad.append(f"{n}: {read(n)!r}")
print("\n".join(bad) or f"ok ({sys.argv[1]})")
if bad or run.returncode: print(run.stdout[-1500:], run.stderr[-1500:], work)
sys.exit(bool(bad) or run.returncode)
