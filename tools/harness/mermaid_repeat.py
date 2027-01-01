"""Measure actual background layouts when identical blocks share a page and the pane resizes."""
import html
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

chart = "mindmap\n  root((Quiet))\n    Write\n      Notes\n    Draw\n      Charts"
out = Path(os.environ['SHOTS_DIR']).resolve()
out.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    lib = root/'library'
    (lib/'.quiet').mkdir(parents=True)
    (lib/'.quiet/preferences.json').write_text(json.dumps(dict(seen_version='9.9.9', auto_update=False, quick_hotkey=False, appearance='light')))
    (lib/'Repeat.xml').write_text('<title>Repeat</title>\n'+f'<pre lang="mermaid"><code>{html.escape(chart)}</code></pre>\n'*5)
    steps = root/'steps'
    widths = [1300, 1120, 940, 820, 710, 620, 820, 1300]
    steps.write_text('wait 1700\nrow Repeat\nwait 1300\n'+''.join(f'resize {w} 1600\nwait 650\nshot frame{i}\n' for i,w in enumerate(widths))+'quit\n')
    marks = out/'marks'
    assert not marks.exists()
    env = dict(PATH=os.environ['PATH'], HOME=tmp, QUIET_MD_HOME=str(lib), QUIET_CLOUD_HOME=str(root/'cloud'),
               QUIET_NO_TELEMETRY='1', FDL_SCRIPT=str(steps), FDL_SHOTS=str(out), FDL_NOBLINK='1', QUIET_PERF_MARKS=str(marks))
    with (out/'log').open('w') as log:
        subprocess.run([os.environ['FDL_BIN']], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=75)
    text = marks.read_text()
    spans = [float(t) for t in re.findall(r'span mermaid.layout .*?ms=([\d.]+)',text)]
    assert spans and text.count('mark mermaid.landed ') == len(spans), text[-1200:]
    print(dict(layouts=len(spans), total_ms=round(sum(spans),2), worst_ms=max(spans)))
    if not os.environ.get('BASELINE'):
        assert len(spans) == 1, spans
