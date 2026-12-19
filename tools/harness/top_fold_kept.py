"""A top-level folder's heading comes back as it was left: unfolded when the window closed with it
unfolded (its page open or another), folded when folded.

Each case: a first run on a new library does its steps and quits; a second run on that run's
library reads the sidebar's rows (the last step asks for a row that is not there, so the run ends
with exit code 3 and the rows in its log). Build with --features devtools, then run this file;
only scratch libraries are used.
"""
from pathlib import Path
import json
import re
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-top-fold-")
PREFS = json.dumps({"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})


def library(root):
    (root / ".quiet").mkdir(parents=True)
    (root / ".quiet" / "preferences.json").write_text(PREFS)
    (root / "Project").mkdir()
    (root / "Project" / "Alpha.xml").write_text("<title>Alpha</title>\n<p>alpha</p>\n")
    (root / "Loose.xml").write_text("<title>Loose</title>\n<p>loose</p>\n")
    return root


def run(name, src, steps, out=None):
    out = out or work / name
    (work / f"{name}.txt").write_text("resize 1100 800\nwait 1500\n" + steps + "wait 300\n")
    code = subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(src), str(out)], capture_output=True).returncode
    log = (out / "log").read_text(errors="replace")
    return code, log, out / "lib"


def rows_after(name, lib):
    # reopened where it was: a top-level folder's row is keyed by its place on disk, and run.py copies the
    # library it is given into its work folder, so the first run's library is set aside and copied back
    import shutil
    saved = work / f"{name}-saved"
    shutil.copytree(lib, saved)
    code, log, _ = run(name, saved, "row __rows__\n", out=lib.parent)
    seen = re.search(r'titled "__rows__"; shown: (\[.*\])', log)
    assert seen, f"no rows read back: {log[-600:]}"
    return [r for r in json.loads(seen.group(1)) if r != "Settings"]


def case(name, steps, want):
    code, log, lib = run(name, library(work / f"src-{name}"), steps)
    assert code == 0, f"{name}: the first run failed: {log[-600:]}"
    tree = json.loads((lib / ".quiet" / "settings.json").read_text()).get("sidebar_tree")
    rows = rows_after(f"{name}-again", lib)
    assert sorted(rows) == sorted(want), f"{name}: reopened with {rows}, wanted {want} (in any order); saved tree {tree}"
    print(f"ok   {name}")


# opened on lib's page (its heading unfolded), Project's page opened from its row
case("unfolded", "row Project\nwait 800\n", ["lib", "Project", "Alpha", "Loose"])
# lib's page left open, nothing clicked
case("untouched", "", ["lib", "Project", "Loose"])
# lib's heading clicked on its own page: folded
case("folded", "row lib\nwait 600\n", ["lib"])
print(f"top-level folders come back as they were left ({work})")
