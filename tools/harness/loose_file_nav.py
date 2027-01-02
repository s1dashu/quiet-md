"""#1062. A standalone Markdown file keeps its tab, then joins its folder in place.
FDL_BIN selects a devtools build. The 500pt window folds the path into the … menu.
"""
import json
import os
from pathlib import Path
import subprocess
from hlib import scratch_dir

binary = Path(os.environ.get("FDL_BIN") or Path(__file__).resolve().parents[2] / "target/release/quiet_md").resolve()
if b"devtools: cannot read" not in binary.read_bytes():
    raise SystemExit("Build quiet_md with --features devtools")
work = scratch_dir("quiet-loose-nav-")
lib, inbox = work / "library", work / "Inbox"
(lib / ".quiet").mkdir(parents=True)
(lib / ".quiet/preferences.json").write_text(json.dumps(dict(language="en", seen_version="9.9.9",
    quick_hotkey=False, auto_update=False, remote_images=False, new_tab=False)))
(lib / "Alpha.md").write_text("Home.\n")
inbox.mkdir()
(inbox / "Sibling.md").write_text("Sibling.\n")
page = inbox / "Loose.md"
page.write_text("scratchword\n")
steps = work / "steps"
steps.write_text(f"""resize 1280 840
wait 2600
windows 1
tabbar *Loose
row Alpha
wait 500
tabbar Loose *Alpha
key cmd-1
wait 400
row Alpha
wait 500
tabbar Loose *Alpha
key cmd-w
wait 500
tabbar *Loose
key cmd-[
wait 500
showing Alpha
key cmd-]
wait 500
showing Loose
key shift-f6
wait 200
key enter
wait 700
key escape
wait 350
showing Loose
resize 500 760
wait 1200
clickat crumb-more
wait 300
row Inbox
wait 700
key enter
wait 500
listed
wait 950
tabbar *Loose
resize 1280 840
wait 500
clicktext scratchword
type INSERTED
key cmd-s
wait 1000
row Sibling
wait 600
tabbar *Sibling
row Loose
wait 550
pick {page}
key cmd-o
wait 800
windows 1
tabbar *Loose
quit
""")
env = {k: v for k, v in os.environ.items() if not k.startswith(("FDL_", "QUIET_"))}
env.update(QUIET_MD_HOME=str(lib), QUIET_CLOUD_HOME=str(work / "cloud"), QUIET_NO_TELEMETRY="1",
           TMPDIR=str(work), TMP=str(work), TEMP=str(work), FDL_SCRIPT=str(steps), FDL_SHOTS=str(work))
subprocess.run([binary, page], cwd=work, env=env, check=True, timeout=90)
assert (inbox / ".quiet/format.json").is_file()
text = page.read_text()
assert text.count("INSERTED") == 1 and text.replace("INSERTED", "") == "scratchword\n", text
