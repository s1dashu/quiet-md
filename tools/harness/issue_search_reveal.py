"""#839 #955: search from the document, reveal a result in a closed folder and search again."""
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile

out = Path(os.environ['SHOTS_DIR']).resolve()
out.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    src = Path(tmp)/'source'
    (src/'.quiet').mkdir(parents=True)
    (src/'.quiet/preferences.json').write_text(json.dumps(dict(language='zh', appearance='light', seen_version='9.9.9', quick_hotkey=False, auto_update=False)))
    (src/'资料/归档').mkdir(parents=True)
    (src/'资料/同级.md').write_text('资料目录\n')
    (src/'资料/归档/项目回顾.md').write_text('项目回顾\n')
    (src/'资料/归档/项目进度.md').write_text('本周任务\n')
    (src/'阅读.md').write_text('阅读普通正文\n')
    choose = 'rclick 487 215\nwait 550\nrow 在右侧打开' if os.environ.get('SEARCH_SIDE') else 'key enter'
    steps = Path(tmp)/'steps'
    steps.write_text(f"""resize 1250 900
wait 1600
row 阅读
wait 800
click 560 183
key cmd-j
wait 450
type 项目进度
wait 850
shot search
{choose}
wait 1200
shot revealed
showing 项目进度
hoverrow 项目进度
hoverrow 项目回顾
hoverrow 同级
clicktext 本周任务
key cmd-j
wait 450
key cmd-a
type 阅读
wait 800
key enter
wait 1200
shot again
showing 阅读
""")
    subprocess.run([sys.executable, Path(__file__).with_name('run.py'), steps, src, out], check=True)
    log = (out/'log').read_text(errors='replace')
    for title in ('项目进度', '阅读'):
        assert f'devtools: showing "{title}"' in log, log[-600:]
    for title in ('项目进度', '项目回顾', '同级'):
        assert f'devtools: hoverrow "{title}" at ' in log, log[-1000:]
    assert 'devtools: unknown step' not in log and 'devtools: bad keystroke' not in log
    for f in src.rglob('*.md'):
        assert (out/'lib'/f.relative_to(src)).read_bytes() == f.read_bytes()
