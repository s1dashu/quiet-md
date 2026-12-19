"""An embedding app's rows in the sidebar (`sidebar_tree::host_rows`, agent-im's 与我共享).

devtools' `hostrows <title>|<row>|…` sets the section as a host does; a click on a row logs
`devtools: host open <id>`. Each run ends asking for a row that is not there, so it exits with
code 3 and the sidebar's rows in its log.

  shown    the heading after the folders, its rows under it; a click hands the row to the host
  folded   the heading folds the rows away, as 置顶's does
  removed  the section taken away (bare `hostrows`): heading and rows gone

Build with --features devtools, then run this file; only scratch libraries are used.
"""
from pathlib import Path
import json
import re
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-host-rows-")
PREFS = json.dumps({"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})
SET = "hostrows Shared with me|Plan|Notes\nwait 500\n"


def library(root):
    (root / ".quiet").mkdir(parents=True)
    (root / ".quiet" / "preferences.json").write_text(PREFS)
    (root / "Project").mkdir()
    (root / "Project" / "Alpha.xml").write_text("<title>Alpha</title>\n<p>alpha</p>\n")
    (root / "Loose.xml").write_text("<title>Loose</title>\n<p>loose</p>\n")
    return root


def run(name, steps):
    out = work / name
    (work / f"{name}.txt").write_text("resize 1100 800\nwait 1500\n" + steps + "row __rows__\n")
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(library(work / f"src-{name}")), str(out)], capture_output=True)
    log = (out / "log").read_text(errors="replace")
    seen = re.search(r'titled "__rows__"; shown: (\[.*\])', log)
    assert seen, f"{name}: the run stopped early: {log[-600:]}"
    return [r for r in json.loads(seen.group(1)) if r != "Settings"], log


def shown():
    rows, log = run("shown", SET + "shot shown\nrow Notes\nwait 300\n")
    at = rows.index("Shared with me")
    assert rows[at:] == ["Shared with me", "Plan", "Notes"], f"the host's rows after the folders: {rows}"
    assert "Loose" in rows[:at], rows
    assert "devtools: host open notes" in log, "a click on a row goes to the host"


def folded():
    rows, _ = run("folded", SET + "row Shared with me\nwait 500\nshot folded\n")
    assert "Shared with me" in rows and "Plan" not in rows and "Notes" not in rows, rows


def removed():
    rows, _ = run("removed", SET + "hostrows\nwait 500\n")
    assert "Shared with me" not in rows and "Plan" not in rows, rows


CASES = {"shown": shown, "folded": folded, "removed": removed}

if __name__ == "__main__":
    failed = []
    for name in sys.argv[1:] or CASES:
        try:
            CASES[name]()
            print(f"ok   {name}")
        except AssertionError as e:
            failed.append(name)
            print(f"FAIL {name}: {e}")
    print(f"shots and logs: {work}")
    sys.exit(1 if failed else 0)
