"""A folder pinned (用户群「晚茶与夏」, 2026-12-12): its right-click menu has 添加到“置顶” as a page's
does, 置顶 then lists it with a folder's icon, and a click on that row opens the folder's page.

Each case (light, dark) runs in a temporary library: Work (Plan, Draft) and Notes. The steps:
right-click Work (shot `menu`), Pin (shot `pinned`), open Notes, then click Work's row in 置顶
(shot `opened`: Work's page). Build with --release --features devtools, then run this file;
QUIET_KEEP_TEST_DIRS=1 keeps the screenshots. `PLACE="x y"` puts the window there first.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-pin-folder-")
PLACE = os.environ.get("PLACE", "1935 -300")


def library(root, look):
    (root / ".quiet").mkdir(parents=True)
    (root / ".quiet" / "preferences.json").write_text(json.dumps({"appearance": look, "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    (root / "Work").mkdir()
    (root / "Work" / "Plan.md").write_text("# Plan\n")
    (root / "Work" / "Draft.md").write_text("# Draft\n")
    (root / "Notes.md").write_text("# Notes\n")
    return root


def run(look):
    out = work / look
    script = f"place {PLACE}\nresize 1100 700\nwait 2500\nrrow Work\nwait 500\nshot menu\nrow Pin\nwait 800\nshot pinned\nrow Notes\nwait 800\nrow Work\nwait 1200\nshot opened\n"
    (work / f"{look}.txt").write_text(script)
    r = subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{look}.txt"), str(library(work / f"src-{look}", look)), str(out)],
                       env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
    log = (out / "log").read_text(errors="replace") if (out / "log").exists() else ""
    assert r.returncode == 0, log[-800:]
    for s in ["menu", "pinned", "opened"]: print(f"{look} {s}: {out / (s + '.png')}")


for case in sys.argv[1:] or ["light", "dark"]:
    run(case)
print("ok", work)
