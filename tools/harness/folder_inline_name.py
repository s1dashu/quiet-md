"""A new folder is named in the breadcrumb. A grid folder is renamed on its cover."""
import json
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

work = scratch_dir("quiet-folder-inline-name-")
src = work / "src"
(src / ".quiet").mkdir(parents=True)
(src / ".quiet/preferences.json").write_text(json.dumps(dict(language="en", english=True, seen_version="9.9.9", quick_hotkey=False, auto_update=False, sidebar_closed=True, start_folder=True)))
(src / "Project").mkdir()
(src / "Project/Alpha.md").write_text("Body")
script = work / "steps.txt"
script.write_text(r"""resize 1300 850
wait 1500
shot grid
rclick 180 180
wait 350
row Rename
wait 400
type Cancelled
key escape
wait 400
rclick 180 180
wait 350
row Rename
wait 400
shot card
type Replaced
wait 150
anchor rename-card
key enter
wait 1800
shot saved
anchor create-folder
wait 350
row Folder
wait 650
shot crumb
type Named
wait 150
anchor rename-crumb
key enter
wait 1800
shot named
anchor create-folder
wait 350
row Card Folder
wait 650
shot card-folder-crumb
type Ideas
wait 300
shot editing-ideas
anchor rename-crumb
wait 250
key cmd-a
type FinalIdeas
key enter
wait 4500
shot card-folder-named
""")
out = work / "out"
print(work, flush=True)
subprocess.run([sys.executable, str(Path(__file__).with_name("run.py")), str(script), str(src), str(out)], check=True, timeout=90)
lib = out / "lib"
assert not (lib / "Cancelled").exists()
assert (lib / "Named").is_dir()
assert (lib / "Replaced/Alpha.md").read_text() == "Body"
assert (lib / "Named/FinalIdeas").is_dir()
