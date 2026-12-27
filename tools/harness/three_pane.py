"""Switch layouts and read across two volumes with a single tab."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix="quiet-three-pane-") as tmp:
    root = Path(tmp)
    book = root / "book"
    (book / ".quiet").mkdir(parents=True)
    (book / ".quiet" / "preferences.json").write_text(json.dumps({
        "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False,
    }))
    (book / ".quiet" / "settings.json").write_text(json.dumps({"home_sort": "title", "home_sort_dir": "asc"}))
    for volume, chapter in [("A", "One"), ("B", "Two")]:
        (book / volume).mkdir()
        (book / volume / f"{chapter}.md").write_text(f"# {chapter}\n\nOpening of {chapter}.\n")
    script = root / "read.txt"
    script.write_text(r"""resize 1200 800
wait 2000
key cmd-shift-\
wait 500
row lib
wait 500
key up
wait 500
tabbar *One
key down
wait 500
tabbar *Two
key up
wait 500
tabbar *One
key cmd-shift-\
wait 500
tabbar *One
""")
    out = root / "out"
    result = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(book), str(out)], timeout=120)
    log = (out / "log").read_text(errors="replace")
    assert result.returncode == 0 and log.count("devtools: tabbar *") == 4, log[-1500:]
    print("three-pane navigation passed")
