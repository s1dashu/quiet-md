"""Paste, edit and reload a diagram. Run with FDL_BIN and SHOTS_DIR, optionally RECORD=1."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from PIL import Image, ImageChops

out = Path(os.environ["SHOTS_DIR"]).resolve()
chart = "mindmap\n  root((Quiet))" + "".join(f"\n    Topic{i}" for i in range(1, 7))
suffix = "x" * 24 + "y" * 12
key = "ctrl" if sys.platform == "win32" else "cmd"


def run(name, source, steps, expected, markdown=False):
    folder = out / name
    folder.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        library = root / "test-notes"
        (library / ".quiet").mkdir(parents=True)
        (library / ".quiet/preferences.json").write_text(json.dumps(dict(
            language="en", seen_version="9.9.9", auto_update=False, quick_hotkey=False, appearance=os.getenv("LOOK", "light"))))
        doc = library / ("Repeat.md" if markdown else "Repeat.xml")
        if markdown:
            doc.write_text(f"# Repeat\n\n```mermaid\n{source}\n```\n")
        else:
            doc.write_text('<title>Repeat</title>' + (f'<pre lang="mermaid"><code>{source}</code></pre>' if source else '<p></p>'))
        clip = root / "clip"
        clip.write_text(f"```mermaid\n{chart}\n```")
        script = root / "steps"
        record = os.getenv("RECORD") and name == "paste"
        script.write_text("resize 1250 850\nwait 1800\nrow Repeat\nwait 1600\nmove 35 700\n"
                          + (f"record {folder}/edit.mp4\nwait 400\n" if record else "")
                          + steps.replace("CLIP", str(clip)).replace("cmd-", key + "-")
                          + ("record stop\nwait 400\n" if record else "") + "quit\n")
        env = dict(PATH=os.environ["PATH"], HOME=tmp, QUIET_MD_HOME=str(library), QUIET_CLOUD_HOME=str(root / "cloud"),
                   QUIET_NO_TELEMETRY="1", FDL_SCRIPT=str(script), FDL_SHOTS=str(folder), FDL_NOBLINK="1",
                   QUIET_PERF_MARKS=str(folder / "marks"))
        with (folder / "log").open("w") as log:
            subprocess.run([os.environ["FDL_BIN"]], env=env, cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=100)
        saved = doc.read_text()
        (folder / ("saved" + doc.suffix)).write_text(saved)
        assert expected in saved, saved[-400:]
        if markdown:
            assert f"```mermaid\n{expected}\n```" in saved, saved
        else:
            assert "```" not in saved, saved
    return (folder / "log").read_text()


def preview(path):
    log = (path.parent / "log").read_text()
    x, y, w, h = map(float, re.search(r'bounds "diagram-preview" ([.\d]+) ([.\d]+) ([.\d]+) ([.\d]+)', log).groups())
    with Image.open(path) as shot:
        scale = shot.width / 1250
        im = shot.crop(tuple(round(v * scale) for v in (x+5, y+5, x+w-5, y+h-5))).convert("RGB")
    r, g, b = im.split()
    assert ImageChops.subtract(b, g).getextrema()[1] >= 20, path
    assert ImageChops.subtract(r, b).getextrema()[1] >= 20, path
    return im


open_editor = """move 735 220
wait 300
anchor diagram-edit
move 35 700
wait 600
bounds diagram-source
bounds diagram-preview
"""
if __name__ == "__main__":
    pasted = run("paste", "", """click 500 186
clip text CLIP
key cmd-v
wait 1250
bounds diagram-source
bounds diagram-block
shot pasted
type Next paragraph
wait 500
shot continued
dclick 735 226
wait 700
bounds diagram-source
bounds diagram-preview
shot editor
type  revised
wait 750
shot edited
anchor diagram-zoom-in
wait 600
shot zoom
anchor diagram-zoom-out
wait 450
key escape
wait 750
bounds diagram-source
shot closed
""", chart + " revised")
    assert "Next paragraph" in (out / "paste/saved.xml").read_text()
    assert ["none" in l for l in pasted.splitlines() if 'bounds "diagram-source"' in l] == [True, False, True]
    assert preview(out / "paste/editor.png") != preview(out / "paste/edited.png")
    # At 2x the blue root remains in the viewport, with twice its original diameter.
    def root_width(im):
        _, g, b = im.crop((0, im.height//2-1, im.width, im.height//2+1)).split()
        x0, _, x1, _ = ImageChops.subtract(b, g).point(lambda v: 255 if v > 42 else 0).getbbox()
        return x1 - x0
    normal = root_width(preview(out / "paste/edited.png"))
    enlarged = root_width(preview(out / "paste/zoom.png"))
    assert normal > 0 and abs(enlarged / normal - 2) < .05, (normal, enlarged)
    run("live", chart, open_editor + "bench 24 type x\nwait 1000\nshot burst\n" + "type y\nwait 80\n" * 12
        + "wait 950\nshot final\nanchor diagram-done\nwait 550\nshot closed\n", chart + suffix)
    run("fresh", chart + suffix, open_editor + "wait 950\nshot final\nkey escape\nwait 600\n", chart + suffix)
    final = preview(out / "live/final.png")
    assert final != preview(out / "live/burst.png")
    assert final == preview(out / "fresh/final.png")
    long = chart + "".join(f"\n    Topic{i}" for i in range(7, 121))
    log = run("long", long, open_editor + """type  edited
wait 1000
bounds diagram-picture
shot long
key cmd-a
type flowchart TD
key enter
type A --> B[[[oops
wait 1100
bounds diagram-error
shot error
key cmd-a
type flowchart LR
key enter
type A --> B
wait 950
bounds diagram-error
shot repaired
resize 640 780
wait 800
bounds diagram-source
bounds diagram-preview
shot narrow
click 5 320
wait 550
bounds diagram-source
shot closed
""", "flowchart LR")
    assert ["none" in l for l in log.splitlines() if 'bounds "diagram-error"' in l] == [False, True]
    assert 'bounds "diagram-source" none' in log

    def box(name):
        hit = re.search(fr'bounds "{name}" ([.\d]+) ([.\d]+) ([.\d]+) ([.\d]+)', log)
        assert hit, log[-1000:]
        return tuple(map(float, hit.groups()))

    x, y, w, h = box("diagram-preview")
    left, top, width, height = box("diagram-picture")
    assert x < left and y < top and left+width < x+w and top+height < y+h
    assert height > width * 4 and height > h * .8
    log = run("markdown", chart, """anchor diagram-block
wait 350
bounds diagram-source
key enter
wait 500
bounds diagram-source
type  temporary
wait 350
key cmd-z
wait 350
type  saved
wait 500
key cmd-enter
wait 700
bounds diagram-source
shot saved
""", chart + " saved", markdown=True)
    assert ["none" in l for l in log.splitlines() if 'bounds "diagram-source"' in l] == [True, False, True]
