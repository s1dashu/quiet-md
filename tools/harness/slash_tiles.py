"""The tiled "/" menu (experiment, 编辑 › 「/」菜单平铺, 2026-12-10), in a scratch library.

With the setting on, "/" on an empty line lays every block out in columns by family (`menus::TILES`),
each with its Markdown or shortcut in grey; off, it is the list it always was. Shots of both, light and
dark (`tiles-<look>.png`, `list-<look>.png`), and of the tiles' fallbacks: a letter typed after "/" gives
the filtered list (`filtered.png`), a window too narrow for three columns the list (`narrow.png`).
Keys: ↓ ↓ in the first column (一级 to 三级标题), → to the next column's same row (任务), Enter
inserts it.

Build with --features devtools (FDL_BIN selects the build). SHOTS_DIR keeps the screenshots.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-slash-tiles-"))
W, H = 1300, 850
PREFS = {"english": False, "language": "zh", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}


def run(name, steps, look="light", tiles=True, w=W):
    source = work / f"src-{name}"
    (source / ".quiet").mkdir(parents=True)
    (source / ".quiet" / "preferences.json").write_text(json.dumps(dict(PREFS, appearance=look, slash_tiles=tiles)))
    (source / "Start.xml").write_text("<title>Start</title>\n<p>first line</p>\n")
    script = work / f"{name}.txt"
    script.write_text(f"resize {w} {H}\nwait 300\nmove {w - 10} {H - 10}\nwait 3000\nrow Start\nwait 800\n"
                      f"click {w // 2} 186\nkey end\nkey enter\ntype /\nwait 400\n" + steps + "quit\n")
    out = work / name
    r = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)], env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
    assert r.returncode == 0, f"the run failed; see {out / 'log'}"
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    return out


shots = []
for look in ("light", "dark"):
    shots.append(run(f"tiles-{look}", f"shot tiles-{look}\nkey escape\n", look) / f"tiles-{look}.png")
    shots.append(run(f"list-{look}", f"shot list-{look}\nkey escape\n", look, tiles=False) / f"list-{look}.png")
shots.append(run("filtered", "type ta\nwait 300\nshot filtered\nkey escape\n") / "filtered.png")
shots.append(run("narrow", "shot narrow\nkey escape\n", w=760) / "narrow.png")
out = run("keys", "key down\nkey down\nkey right\nwait 200\nshot keys\nkey enter\nwait 1500\n")
xml = (out / "lib" / "Start.xml").read_text()
assert "<checkbox" in xml and "<p>/" not in xml, f"↓ ↓ → Enter should insert 任务: {xml!r}; see {out}"
if os.environ.get("SHOTS_DIR"):
    d = Path(os.environ["SHOTS_DIR"])
    d.mkdir(parents=True, exist_ok=True)
    for s in shots + [out / "keys.png"]:
        shutil.copy(s, d / s.name)
print(f"slash tiles: shots taken, ↓ ↓ → Enter inserts 任务 ({work})")
