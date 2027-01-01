"""Run with FDL_BIN pointing at a devtools build. --before tolerates the old clipping.
--record captures the fixed-size transitions with ffmpeg. --prepare only builds the fixture.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from PIL import Image, ImageChops, ImageDraw

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--before", action="store_true")
parser.add_argument("--prepare", action="store_true")
parser.add_argument("--record", action="store_true")
args = parser.parse_args()
parent = os.environ.get("SHOTS_DIR")
if parent:
    Path(parent).mkdir(parents=True, exist_ok=True)
out = Path(tempfile.mkdtemp(prefix="pane-before-" if args.before else "pane-after-", dir=parent)).resolve()
print(out, flush=True)
book = out / "source"
(book / ".quiet").mkdir(parents=True)
(book / ".quiet/preferences.json").write_text(json.dumps(dict(
    language="en", appearance="light", seen_version="9.9.9", motion="high", three_pane=False,
    auto_update=False, quick_hotkey=False, usage_stats=False, crash_reports=False, remote_images=False)))
(book / ".quiet/settings.json").write_text(json.dumps(dict(sidebar_width=280, notes_width=280, home_sort="title", home_sort_dir="asc")))
photos = book / "Photos"
photos.mkdir()
for i in range(18):
    h = (360, 480, 600)[i % 3]
    im = Image.new("RGB", (480, h), (205 + i * 2, 35 + i * 4, 145))
    draw = ImageDraw.Draw(im)
    for j in range(i + 1):
        x = 45 + (j % 6) * 68
        y = 65 + (j // 6) * 80
        draw.ellipse((x, y, x + 44, y + 44), fill="white")
    im.save(photos / f"{i:02}.png")

maps = ["mindmap\n  root((Atlas))\n    Northern coast\n      Lighthouse station\n    Southern coast\n      Harbour market",
        "mindmap\n  root((Garden))\n    Spring\n      Daffodils\n    Autumn\n      Maples\n    Winter\n      Snow",
        "flowchart LR\n  A[Morning] --> B[Afternoon] --> C[Evening]"]
chapters = book / "Chapters"
chapters.mkdir()
(chapters / "Atlas.xml").write_text("<title>Atlas</title><p>Coast and garden</p>" +
    "".join(f'<pre lang="mermaid"><code>{src}</code></pre>' for src in maps))
for i in range(14):
    (chapters / f"Journal {i:02}.md").write_text(f"# Journal {i:02}\n\nA walk to the harbour.\n")

modifier = "cmd" if sys.platform == "darwin" else "ctrl"
layout = f"key {modifier}-shift-\\"
toggle = f"key {modifier}-\\"
steps = ["resize 1300 860", "wait 1800", "listed", "row Photos", "move 30 600", "wait 1300", "showing Photos", "shot two"]
def start(name):
    if args.record:
        steps.extend([f"record {out}/{name}.mp4", "wait 250"])

def stop():
    if args.record:
        steps.extend(["wait 250", "record stop", "wait 450"])

start("gallery")
steps.extend([layout, "wait 900", "shot three", "frame"])
stop()
steps.extend(["resize 980 800", "wait 850", "shot narrow", "resize 1300 860", "wait 450",
              "row Chapters", "wait 1200", "showing Atlas", "wait 1000", "shot maps-return", layout, "wait 500", "shot maps-two",
              layout, "wait 1000", "shot maps-three", "frame"])
start("slide")
steps.extend([toggle, "wait 500", "shot closed", "frame", toggle, "wait 550", "shot opened", "frame",
              toggle, "wait 70", toggle, "wait 600", "shot reversed"])
stop()
start("maps")
steps.extend(["down 560 400", "wait 60"])
for x in [600, 640, 680, 720, 620, 520, 700, 720]:
    steps.extend([f"dragto {x} 400", "wait 55"])
steps.extend(["up 720 400", "move 30 600", "wait 900", "shot maps-dragged"])
stop()
for w in [980, 1440, 1020, 1300, 980]:
    steps.extend([f"resize {w} 800", "wait 90"])
steps.extend(["wait 1200", "showing Atlas", "shot maps-narrow", "resize 1440 860", "wait 1200",
              "shot maps-wide", "frame"])
script = out / "steps.txt"
script.write_text("\n".join(steps) + "\n")
if args.prepare:
    sys.exit(0)
env = dict(os.environ, FDL_ANIMATE="1", FDL_FRAMES="1", FDL_NOBLINK="1", FDL_LIB_NAME="lib")
for name in ["QUIET_MD_FOLDERS", "FDL_KEEP_OPEN", "FDL_RECORD_START", "FDL_SEED"]:
    env.pop(name, None)
subprocess.run([sys.executable, Path(__file__).with_name("run.py"), script, book, out], env=env, check=True)

# The outer edge of the pink tiles should be 24 pt from the window edge, at any scale.
for name, width in [("two", 1300), ("three", 1300), ("narrow", 980)]:
    with Image.open(out / f"{name}.png") as shot:
        im = shot.convert("RGB").resize((width, round(width * shot.height / shot.width)))
    def pink(x):
        return sum(r > 165 and g < 135 and b > 100 for r, g, b in
                   (im.getpixel((x, y)) for y in range(140, im.height - 30, 4))) >= 10
    right = next(x for x in reversed(range(width // 2, width)) if pink(x))
    margin = width - 1 - right
    print(name, "right margin", margin)
    if name == "two" or not args.before:
        assert 21 <= margin <= 31, (name, margin)
assert json.loads((out / "lib/.quiet/preferences.json").read_text())["three_pane"]
assert "sidebar false" in (out / "log").read_text(errors="replace")
if args.record:
    for name in ("gallery", "slide", "maps"):
        assert (out / f"{name}.mp4").stat().st_size > 1000

# Atlas has a round blue root with orange and green branches on opposite sides.
# Check the actual pixels so a blank preview or an indented outline fails too.
def check_atlas(path):
    with Image.open(path) as shot:
        r, g, b = shot.crop((int(shot.width * .38), int(shot.height * .2), shot.width, shot.height)).convert("RGB").split()

    def color(a, b, threshold):
        return ImageChops.subtract(a, b).point(lambda v: 255 if v >= threshold else 0)

    def first(mask):
        rows = mask.getprojection()[1]
        assert any(rows), path
        top = rows.index(1)
        end = next(i for i in range(top, len(rows)) if not any(rows[i:i+3]))
        x0, _, x1, _ = mask.crop((0, top, mask.width, end)).getbbox()
        return x0, top, x1, end

    left = first(color(r, b, 18))
    root = first(color(b, g, 16))
    right = first(ImageChops.darker(color(g, b, 10), color(g, r, 18)))
    mid = (root[1] + root[3]) / 2
    diameter = root[3] - root[1]
    assert abs(root[2] - root[0] - diameter) <= 3, (path, root)
    assert left[1] < mid < left[3] and right[1] < mid < right[3], (path, left, root, right)
    assert left[0] < root[0] < root[2] < right[2], (path, left, root, right)
    assert 8 < (right[2] - left[0]) / diameter < 9.2, (path, left, root, right)


if not args.before:
    for name in ("maps-return", "maps-two", "maps-three", "closed", "opened", "reversed", "maps-dragged", "maps-narrow", "maps-wide"):
        check_atlas(out / f"{name}.png")
