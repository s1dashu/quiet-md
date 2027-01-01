#!/usr/bin/env python3
"""Writes assets/releases/<version>.md, the notes 设置 › 更新日志 shows (compiled in), from a
release's dist/notes-<version>.md: its 中文 and English halves, with the release date (today
unless given) and the library layout this version writes (store::FORMAT, read from the source).
Run on the release branch before building the packages, then commit the file there and on main.

Each point (a line starting "- **…**", other than a catch-all 其他 / Also) needs, on the line under it,
the one line the update card shows for it, in both halves; with its heading it should fit the
sidebar's default width (about 20 characters in Chinese, 38 letters in English), longer is cut:
  - **粘贴**：从网页版 DeepSeek 等 AI 复制内容粘贴时，不再多出空行；……
    <!-- card: 复制 AI 的回答不再多出空行 -->
Write the points most felt first (new features, the fixes most asked for): the card shows the first six.

usage: scripts/release-notes.py <version> [dist/notes-<version>.md] [--date yyyy-mm-dd]
"""
import argparse, datetime, pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument('version')
parser.add_argument('notes', nargs='?', type=pathlib.Path)
parser.add_argument('--date', default=datetime.date.today().isoformat())
args = parser.parse_args()
version = args.version
notes = args.notes or root / 'dist' / f'notes-{version}.md'
date = args.date
text = notes.read_text(encoding='utf-8')
half = lambda head: re.search(rf'^## {head}\n(.*?)(?=^## |\Z)', text, re.S | re.M)
zh, en = half('中文'), half('English')
if not zh or not en: sys.exit(f'{notes}: needs a "## 中文" and an "## English" section')
missing, long = [], []
for name, h in (('中文', zh), ('English', en)):
    lines = h.group(1).splitlines()
    for i, line in enumerate(lines):
        m = re.match(r'- \*\*(.+?)\*\*', line)
        if not m or m.group(1).rstrip(':：') in ('其他', '其它', 'Also', 'Other', 'Others'): continue
        card = re.match(r'\s+<!--\s*card:\s*(.+?)\s*-->\s*$', lines[i + 1]) if i + 1 < len(lines) else None
        if not card: missing.append(f'{name}: {m.group(1)}')
        elif (sum(1 if ord(c) > 0x2e80 else 0.55 for c in m.group(1) + card.group(1)) > 21) if name == '中文' else len(m.group(1) + card.group(1)) > 40: long.append(f'{name}: {m.group(1)}：{card.group(1)}')
if missing: sys.exit(f'{notes}: these points have no "<!-- card: … -->" line under them (the update card shows it):\n  ' + '\n  '.join(missing))
for l in long: print(f'note: a long card line, cut with an ellipsis in a narrow sidebar: {l}', file=sys.stderr)
fmt = re.search(r'pub const FORMAT: u32 = (\d+);', (root / 'crates/core/src/library_paths.rs').read_text(encoding='utf-8')).group(1)
out = root / 'assets' / 'releases' / f'{version}.md'
out.write_text(f'---\nversion: {version}\ndate: {date}\nformat: {fmt}\n---\n\n## 中文\n\n{zh.group(1).strip()}\n\n## English\n\n{en.group(1).strip()}\n', encoding='utf-8')
print(f'{out.relative_to(root)}: {len(re.findall(r"^- ", zh.group(1), re.M))} points, format {fmt}, {date}')
