"""The tab strip on the header's line (user report, 2026-12-15): with the sidebar closed and the strip
in the window's top-left corner (two tabs, or 向右分屏), the sidebar's button and the tabs stand level
with the traffic lights, which stay where a one-tab page's header has them: every mark in the top
row (lights, sidebar button, tabs, breadcrumb) on the header's middle, 24pt, in all four states
(sidebar closed or open, one pane or split). The sidebar's button stands right after the traffic
lights, in the same place with the sidebar open and closed (the user, 2026-12-21).

Each case (light, dark) runs in a temporary library (Alpha, Bravo). It takes `winshot`s, the
window as the system composes it, lights included: closed with one tab, two tabs, split right,
then the sidebar open again; and measures each mark's vertical middle in the top-left corner.
macOS; build with --release --features devtools. QUIET_KEEP_TEST_DIRS=1 keeps the shots;
`PLACE="x y"` puts the window there first. `THREE=1`: in three columns (显示 › 窗口布局), where with
the sidebar closed the column of notes takes the corner (the lights, 展开侧栏, its folder): closed and
open only.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-strip-line-")
PLACE = os.environ.get("PLACE", "1935 -300")
THREE = os.environ.get("THREE") == "1"


def library(src, look):
    (src / "docs").mkdir(parents=True)
    ids = [f"aaaaaaaa-0000-0000-0000-{i:012d}" for i in (1, 2)]
    (src / "index.json").write_text(json.dumps({d: {"created": i, "modified": i, "opened": i} for i, d in enumerate(ids, 1)}))
    (src / "preferences.json").write_text(json.dumps({"theme": "craft", "appearance": look, "english": True, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False, "remote_images": False} | ({"three_pane": True} if THREE else {})))
    for d, t in zip(ids, ("Alpha", "Bravo")): (src / "docs" / (d + ".xml")).write_text(f"<title>{t}</title>\n<p>BODY {t.upper()}</p>\n")
    return src


def middle(img, x0, x1, scale):
    """The vertical middle (points) of what differs from the window's top row, between x0 and x1 (points)."""
    px, ys = img.load(), []
    for y in range(2, 40 * scale):
        for x in range(x0 * scale, x1 * scale):
            if sum(abs(a - b) for a, b in zip(px[x, y], px[x, 4])) > 40: ys.append(y)
    return (min(ys) + max(ys)) / 2 / scale


def centre_x(img, x0, x1, scale):
    """The horizontal middle (points) of what differs from the window's top row, between x0 and x1 (points), 14–34pt down."""
    px, xs = img.load(), []
    for y in range(14 * scale, 34 * scale):
        for x in range(x0 * scale, x1 * scale):
            if sum(abs(a - b) for a, b in zip(px[x, y], px[x, 4])) > 40: xs.append(x)
    return (min(xs) + max(xs)) / 2 / scale


def run(look):
    out = work / look
    away = "move 990 630\nwait 500"
    steps = [f"place {PLACE}", "resize 1000 640", "wait 1500", "row lib", "wait 600", "row Alpha", "wait 600",
             "key cmd-\\", "wait 800", away, "winshot single",
             "key cmd-\\", "wait 600", "key cmd-t", "wait 400", "row Bravo", "wait 600", "key cmd-\\", "wait 800", away, "winshot tabs",
             "rclick 200 18", "wait 500", "row Split Right", "wait 800", away, "winshot split",
             "key cmd-\\", "wait 800", away, "winshot open", "quit"]
    if THREE: steps = steps[:5] + ["click 400 80", "wait 600", "key cmd-\\", "wait 800", away, "winshot single", "key cmd-\\", "wait 800", away, "winshot open", "quit"]
    (work / f"{look}.txt").write_text("\n".join(steps) + "\n")
    r = subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{look}.txt"), str(library(work / f"src-{look}", look)), str(out)],
                       env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
    log = (out / "log").read_text(errors="replace") if (out / "log").exists() else ""
    assert r.returncode == 0, log[-800:]
    # every mark in the top row on the header's middle (HEADER_H / 2 = 24), the traffic lights fixed there
    marks = {"single": {"sidebar button": (97, 116), "breadcrumb": (142, 165)},
             "tabs": {"sidebar button": (97, 116), "tab": (142, 165)},
             "split": {"sidebar button": (97, 116), "tab": (142, 165)},
             "open": {"sidebar button": (97, 116), "tab": (300, 318)}}
    # three columns: the column's folder after the button, then (open) the column's header
    if THREE: marks = {"single": {"sidebar button": (97, 116), "folder": (130, 150)}, "open": {"sidebar button": (97, 116), "folder": (300, 318)}}
    for s, where in marks.items():
        img = Image.open(out / f"{s}.png").convert("RGB")
        scale = round(img.size[0] / 1000)
        got = {"traffic lights": middle(img, 21, 35, scale)} | {k: middle(img, a, b, scale) for k, (a, b) in where.items()}
        print(f"{look} {s}: " + ", ".join(f"{k} {v}" for k, v in got.items()))
        for k, v in got.items(): assert abs(v - 24) <= 1, f"{look} {s}: the {k}'s middle is at {v}, not 24"
    # the sidebar's button where it was with the sidebar closed
    xs = {s: centre_x(Image.open(out / f"{s}.png").convert("RGB"), 92, 124, round(Image.open(out / f"{s}.png").size[0] / 1000)) for s in ("single", "open")}
    print(f"{look}: sidebar button's middle {xs}")
    assert abs(xs["single"] - xs["open"]) <= 0.5, f"{look}: the sidebar's button moved as the sidebar opened: {xs}"
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"


for look in ("light", "dark"): run(look)
print("ok")
