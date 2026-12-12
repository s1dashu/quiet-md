"""The sidebar's tree opens all the way down by itself (the maintainer's call, 2026-12-12): a folder,
a folder in it and a page with pages under it show what they hold the first time they are seen,
and a fold made by hand is kept across a relaunch (`Settings::sidebar_folded`). A folder of more
than 200 (`app::OPEN_AT_MOST`) stays folded.

Library: Work/(Plan, Sub/Deep) and Big/ (201 notes). Run 1: Deep shows, Big's notes don't; Work
folded by a click on its name; quit. Run 2 on the library as left: Work is still folded (Plan not
shown). Build with --release --features devtools, then run this file; QUIET_KEEP_TEST_DIRS=1 keeps
the screenshots. `PLACE="x y"` puts the window there first.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-sidebar-open-")
PLACE = os.environ.get("PLACE", "1935 -300")


def library(root):
    (root / ".quiet").mkdir(parents=True)
    (root / ".quiet" / "preferences.json").write_text(json.dumps({"english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    (root / "Work" / "Sub").mkdir(parents=True)
    (root / "Work" / "Plan.md").write_text("# Plan\n")
    (root / "Work" / "Sub" / "Deep.md").write_text("# Deep\n")
    (root / "Big").mkdir()
    for i in range(201): (root / "Big" / f"Note {i:03}.md").write_text(f"# Note {i:03}\n")
    return root


def run(name, lib, steps):
    (work / f"{name}.txt").write_text(f"place {PLACE}\nresize 1100 800\nwait 2500\n" + steps)
    r = subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(lib), str(work / name)],
                       env=dict(os.environ, FDL_NOBLINK="1"), timeout=180, capture_output=True, text=True)
    return r.returncode, (work / name / "log").read_text(errors="replace") if (work / name / "log").exists() else ""


code, log = run("first", library(work / "src"), "shot open\nhoverrow Deep\nwait 300\nrow Work\nwait 800\nshot folded\n")
assert code == 0, f"Deep not shown: the tree did not open\n{log[-800:]}"
folded = json.loads((work / "first" / "lib" / ".quiet" / "settings.json").read_text()).get("sidebar_folded", [])
assert len(folded) == 1, f"one fold kept, got {folded}"
missing = lambda log, title: f'no sidebar row or menu item titled "{title}"' in log
code, log = run("big", work / "src", "hoverrow Note 000\n")
assert missing(log, "Note 000"), "Big (201 notes) opened by itself"
code, log = run("again", work / "first" / "lib", "shot again\nhoverrow Plan\n")
assert missing(log, "Plan"), "Work opened again after a relaunch"
code, log = run("again2", work / "first" / "lib", "hoverrow Big\n")
assert code == 0, f"the library's own rows went missing\n{log[-800:]}"
print("ok", work)
