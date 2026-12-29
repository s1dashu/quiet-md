"""A pinned tab keeps its page (社群 2026-12-16), and ⌘-click, a middle click and 在新标签页中打开 open
pages in tabs, in a scratch library.

With preview tabs (#906), a plain click on a locked/pinned tab opens a *preview* tab (`~` in `tabbar`)
beside it; later plain clicks replace that preview tab, and a double click (`drow`, `dclicktext`)
locks a tab so it is no longer replaced. 设置 and 回收站 get tabs of their own.

Alpha is pinned. Then each way a page opens is tried from it, and the tabs are checked after each
(`tabbar`: `^` pinned, `*` in front, `~` preview): a link in the text, an @文档, a sidebar row, a
folder's row, a search result with Enter, in a pinned Markdown page a `[[wiki link]]` and a relative
link: each opens in a new tab beside the pinned one, which keeps its page. ⌘-click on a link and a
middle click on an @文档 leave a new tab behind; a link's right-click menu opens one in front (在新标签页中打开);
⌘Enter in 搜索 does too. A link to a page a tab already shows brings that tab forward.

Build with `--features devtools` (`cargo build --profile quick --features devtools`); FDL_BIN selects
the build (default target/quick/quiet_md).
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
repo = here.parent.parent
work = scratch_dir("quiet-pinned-open-")

lib = work / "src"
(lib / ".quiet").mkdir(parents=True)
(lib / ".quiet" / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False,
}))
page = lambda name, body="": (lib / f"{name}.xml").write_text(f"<title>{name}</title>\n<p>{body or name.upper()}</p>\n")
page("Alpha", 'to <a href="Bravo.xml">bravo link</a> and <cite type="doc" href="Charlie.xml" file-type="docx">Charlie</cite>, '
     '<a href="Delta.xml">delta link</a>, <a href="Golf.xml">golf link</a>, <a href="Bravo.xml">bravo again</a>')
for n in ("Bravo", "Charlie", "Delta", "Golf", "Hotel", "India", "Juliet", "Lima"):
    page(n)
(lib / "Kilo.md").write_text("kilo\n")
(lib / "Notes.md").write_text("See [[Kilo]] and [lima link](Lima.xml).\n")
(lib / "Echo").mkdir()
(lib / "Echo" / "Inside.xml").write_text("<title>Inside</title>\n<p>in</p>\n")

script = os.environ.get("PLACE", "place 1935 -300") + """
resize 1400 850
wait 1500
move 1350 820
row Alpha
wait 700
pin
wait 300
tabbar ^*Alpha
# a link in the text: a new preview tab beside the pinned one
clicktext bravo link
wait 700
tabbar ^Alpha *~Bravo
# a pinned tab keeps its title and width; its pin, where the close button was, unpins it
click 509 24
wait 300
tabbar Alpha *~Bravo
key cmd-1
wait 300
pin
wait 300
key cmd-2
wait 300
tabbar ^Alpha *~Bravo
key cmd-1
wait 400
# an @文档
clicktext @Charlie
wait 700
tabbar ^Alpha *~Charlie ~Bravo
key cmd-1
wait 400
# ⌘-click: a tab behind, Alpha stays in front
mods cmd
clicktext delta link
mods none
wait 700
tabbar ^*Alpha Delta ~Charlie ~Bravo
# a middle click on an @文档 already in a tab: that tab comes forward
mclicktext @Charlie
wait 700
tabbar ^Alpha Delta *~Charlie ~Bravo
key cmd-1
wait 400
# a link to a page a tab shows: that tab
clicktext bravo again
wait 700
tabbar ^Alpha Delta ~Charlie *~Bravo
key cmd-1
wait 400
# the link's menu: 在新标签页中打开
rclicktext golf link
wait 400
shot link-menu
row Open in New Tab
wait 700
tabbar ^Alpha *Golf Delta ~Charlie ~Bravo
key cmd-1
wait 400
# a sidebar row, a folder's row
row Hotel
wait 700
tabbar ^Alpha *~Hotel Golf Delta ~Charlie ~Bravo
key cmd-1
wait 400
row Echo
wait 700
tabbar ^Alpha *~Echo ~Hotel Golf Delta ~Charlie ~Bravo
key cmd-1
wait 400
# 搜索: Enter (preview), then ⌘Enter (normal)
key cmd-j
wait 400
type India
wait 600
key enter
wait 700
tabbar ^Alpha *~India ~Echo ~Hotel Golf Delta ~Charlie ~Bravo
key cmd-1
wait 400
key cmd-j
wait 400
type Juliet
wait 600
key cmd-enter
wait 700
tabbar ^Alpha *Juliet ~India ~Echo ~Hotel Golf Delta ~Charlie ~Bravo
# a pinned Markdown page: its [[wiki link]] and its relative link
row Notes
wait 700
pin
wait 300
tabbar ^Alpha ^*Notes Juliet ~India ~Echo ~Hotel Golf Delta ~Charlie ~Bravo
clicktext Kilo
wait 700
showing Kilo
key cmd-2
wait 400
showing Notes
clicktext lima link
wait 700
showing Lima
key cmd-1
wait 400
showing Alpha
# #906: double clicking a sidebar row locks its tab; 设置 opens a tab of its own
drow Bravo
wait 700
showing Bravo
row Hotel
wait 700
showing Hotel
key cmd-1
wait 400
showing Alpha
key cmd-,
wait 700
shot settings-tab
key escape
wait 700
showing Alpha
shot done
"""
(work / "s.txt").write_text(script)
out = work / "out"
binary = os.environ.get("FDL_BIN") or str(repo / "target" / "quick" / "quiet_md")
r = subprocess.run([sys.executable, str(here / "run.py"), str(work / "s.txt"), str(lib), str(out)],
                   env=dict(os.environ, FDL_BIN=binary, FDL_NOBLINK="1"), timeout=240)
log = (out / "log").read_text(errors="replace") if (out / "log").exists() else ""
tabbars = [l for l in log.splitlines() if "devtools: tabbar" in l or "devtools: showing" in l or "clicktext" in l]
print("\n".join(tabbars))
assert r.returncode == 0, log[-1500:]
print("ok", out)
