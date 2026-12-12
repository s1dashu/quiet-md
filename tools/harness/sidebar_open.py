"""A first launch shows the guides' folders open (the maintainer's call, 2026-12-12: more to see on
the first look), and nothing else opens by itself: a library with folders in it opens with them
folded, as before.

Run 1: an empty library, seeded as a first launch is (`FDL_SEED`): a guide inside a guides' folder
shows in the sidebar. Run 2: a library of its own (Work/Plan, Work/Sub/Deep): neither Plan nor
Deep shows. Build with --release --features devtools, then run this file; QUIET_KEEP_TEST_DIRS=1
keeps the screenshots. `PLACE="x y"` puts the window there first.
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
PREFS = json.dumps({"english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})


def run(name, lib, steps, env={}):
    (work / f"{name}.txt").write_text(f"place {PLACE}\nresize 1100 800\nwait 3000\nshot {name}\n" + steps)
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(lib), str(work / name)],
                   env=dict(os.environ, FDL_NOBLINK="1", **env), timeout=180, capture_output=True, text=True)
    return (work / name / "log").read_text(errors="replace") if (work / name / "log").exists() else ""


shown = lambda log: next((l for l in log.splitlines() if "shown: [" in l), "")
missing = lambda log, title: f'no sidebar row or menu item titled "{title}"' in log

# 1: the guides seeded: a guide inside a guides' folder is listed ("Everyday use" holds "Organize and
# find your notes"; 日常使用, 整理与查找笔记). Truly empty, preferences too: anything in `.quiet/` is a library.
empty = work / "empty"
empty.mkdir()
log = run("first", empty, "hoverrow Nothing here\n", {"FDL_SEED": "1"})
assert any(t in shown(log) for t in ['"Organize and find your notes"', '"整理与查找笔记"']), f"the guides' folders stayed folded\n{shown(log)}\n{log[-600:]}"
print("first launch:", shown(log))

# 2: a library of its own: nothing opens by itself
own = work / "own"
(own / ".quiet").mkdir(parents=True)
(own / ".quiet" / "preferences.json").write_text(PREFS)
(own / "Work" / "Sub").mkdir(parents=True)
(own / "Work" / "Plan.md").write_text("# Plan\n")
(own / "Work" / "Sub" / "Deep.md").write_text("# Deep\n")
(own / "Notes.md").write_text("# Notes\n")
log = run("own", own, "hoverrow Plan\nhoverrow Nothing here\n")
assert missing(log, "Plan"), f"Work opened by itself\n{shown(log)}"
print("own library:", shown(log))
print("ok", work)
