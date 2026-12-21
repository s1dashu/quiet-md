#!/usr/bin/env python3
"""Library templates for the perf harness (README.md). All content is synthetic and
deterministic; the runner copies a template per version and run, never opening it in place.

    python3 tools/perf/launch/fixtures.py <dir> [name ...]

empty       an empty folder: the first launch puts the bundled guides in it
notes-1k    1,000 Markdown notes in nested folders (gen_library.py --vault 1000)
notes-10k   10,000 Markdown notes in nested folders (gen_library.py --vault 10000)
md-500      a usual library: 500 Markdown notes in three levels of folders, most a page or two, a tenth
            long (10-60 KB), 24 photo-sized pictures that 40 of them show (launch-md500)
flat-10k    one folder of 10,000 short notes: the folder page and sidebar list test
blank       a library with nothing in it (the harness's preferences make it a library already: no guides)
guides      the bundled guides (shared-mock/library), as a new user has them
photos      8 notes with a 4032x3024 photo each (gen_photo_library.py): the memory test
gallery     24 albums of photo notes and 30 loose ones at the top (gen_gallery.py): Home is their cards, for hovering
mermaid     Diagrams.md: five Mermaid diagrams, 10 to 200 nodes
long        Long.md, 3 MB of ordinary notes (as md-100mb): typing, scrolling, dragging the scrollbar
normal      one 3,000-word Markdown note (Normal.md) with headings, lists and a table
flat-15k    the 15,000 notes of gen_library.py --vault 15000 in one folder Notes/, with the vault's
            attachments/ (docs/MEMORY.md, large libraries): the memory test
md-50mb     the first 50 MB of md-100mb (same generator and seed)
md-100mb    one 100 MB Markdown file (Big.md) of ordinary notes: headings, paragraphs,
            lists, quotes, code and small tables, a third of it Chinese
"""
import os, random, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
WORDS = ("the and of to in that it with as for was on are be this by from at or have an they which one you were all we "
         "when there can more if no out so said what up its about into than them only other new some could time these two may "
         "first then do any like my now over such our man me even most made after also did many before must through back years "
         "where much your way well down should because each just those people how too little state good very make world still "
         "own see men work long get here between both life being under never day same another know while last might us great "
         "old year off come since against go came right used take three light water city river mountain garden house field "
         "morning evening silence letter window table paper story reason answer question number system program question").split()
CJK = "我们团队产品设计研发用户编辑器数据层搜索结果排序规则离线状态保存逻辑块级菜单交互评论提及通知节奏权限模型边界模板中心分类方式图片上传压缩参数"


def sentence(R, lo=6, hi=22):
    w = [R.choice(WORDS) for _ in range(R.randint(lo, hi))]
    return " ".join(w).capitalize() + R.choice(".....;?!")


def cjk(R, lo, hi):
    return "".join(R.choice(CJK) for _ in range(R.randint(lo, hi))) + "。"


def paragraph(R, zh):
    if zh:
        return "".join(cjk(R, 12, 40) for _ in range(R.randint(2, 6)))
    return " ".join(sentence(R) for _ in range(R.randint(2, 6)))


def block(R, i):
    """One ordinary Markdown block, as in everyday notes."""
    zh = R.random() < 0.33
    r = R.random()
    if i % 40 == 0:
        return f"# {sentence(R, 2, 5).rstrip('.;?!')} {i // 40}"
    if r < 0.08:
        return f"## {sentence(R, 2, 6).rstrip('.;?!')}"
    if r < 0.18:
        return "\n".join(f"- {sentence(R, 3, 12)}" for _ in range(R.randint(2, 6)))
    if r < 0.24:
        return "\n".join(f"{k + 1}. {sentence(R, 3, 12)}" for k in range(R.randint(2, 5)))
    if r < 0.27:
        return "\n".join(f"- [{' x'[R.random() < .4]}] {sentence(R, 3, 9)}" for _ in range(R.randint(2, 5)))
    if r < 0.30:
        return "> " + paragraph(R, zh)
    if r < 0.32:
        body = "\n".join(f"    let v{k} = compute({k}, {R.randint(1, 99)});" for k in range(R.randint(3, 10)))
        return "```rust\nfn example() {\n" + body + "\n}\n```"
    if r < 0.33:
        rows = [f"| {R.choice(WORDS)} | {R.randint(1, 999)} | {sentence(R, 2, 5)} |" for _ in range(R.randint(3, 8))]
        return "| Name | Count | Note |\n| --- | ---: | --- |\n" + "\n".join(rows)
    return paragraph(R, zh)


def markdown(path, size, seed):
    R = random.Random(seed)
    n, i = 0, 0
    with open(path, "w") as f:
        while n < size:
            b = block(R, i) + "\n\n"
            f.write(b)
            n += len(b.encode())
            i += 1


def flat(out, n):
    d = os.path.join(out, "All notes")
    os.makedirs(d, exist_ok=True)
    R = random.Random(10000)
    for i in range(n):
        with open(os.path.join(d, f"Note {i + 1:05d}.md"), "w") as f:
            f.write(f"# Note {i + 1:05d}\n\n{paragraph(R, R.random() < .3)}\n")


def png(path, w, h, seed):
    """A w×h RGB PNG of soft noise over a gradient: about what a screenshot or a photo weighs."""
    import struct, zlib
    R = random.Random(seed)
    rows = bytearray()
    a, b = [R.randrange(256) for _ in range(3)], [R.randrange(256) for _ in range(3)]
    for y in range(h):
        rows.append(0)
        line = bytes((a[c] * (h - y) + b[c] * y) // h for c in range(3)) * w
        noise = R.randbytes(w * 3)
        rows += bytes((p + (n & 31)) & 255 for p, n in zip(line, noise))
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d) & 0xffffffff)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b""))


def md500(out):
    R = random.Random(500)
    tops = ["Work", "Projects", "Personal", "Reading", "Journal", "工作笔记", "学习"]
    folders = [""]
    for t in tops:
        folders.append(t)
        for s in R.sample(["2024", "2025", "Ideas", "Meetings", "Drafts", "Archive", "读书", "周报", "Clients"], R.randint(2, 4)):
            folders.append(f"{t}/{s}")
            if R.random() < 0.3: folders.append(f"{t}/{s}/{R.choice(['Q1', 'Q2', 'Old', '素材'])}")
    for f in folders: os.makedirs(os.path.join(out, f), exist_ok=True)
    os.makedirs(os.path.join(out, "assets"))
    pics = [f"assets/{'IMG' if k % 2 else 'Screenshot'}-{k:02d}.png" for k in range(24)]
    for k, p in enumerate(pics): png(os.path.join(out, p), R.choice([800, 1200, 1600]), R.choice([600, 900]), k)
    shown = set(R.sample(range(500), 40))
    for i in range(500):
        folder = R.choice(folders)
        size = R.randint(10_000, 60_000) if R.random() < 0.1 else int(R.lognormvariate(7.4, 0.8))  # a median of about 1.6 KB
        title = (sentence(R, 1, 4).rstrip(".;?!") if R.random() < 0.7 else cjk(R, 3, 10).rstrip("。")) + f" {i}"
        body, n, k = [f"# {title}"], 0, 1
        while n < size:
            b = block(R, k); body.append(b); n += len(b.encode()); k += 1
        if i in shown:
            rel = os.path.relpath(os.path.join(out, R.choice(pics)), os.path.join(out, folder))
            body.insert(R.randint(1, len(body)), f"![]({rel})")
        with open(os.path.join(out, folder, title.replace("/", " ") + ".md"), "w") as f:
            f.write("\n\n".join(body) + "\n")


def make(root, name):
    final = os.path.join(root, name)
    if os.path.exists(final):
        print(f"{final} exists, kept")
        return
    # Made beside it and renamed when complete: a fixture that failed half-way is never kept.
    out = final + ".part"
    import shutil
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    if name in ("notes-1k", "notes-10k"):
        subprocess.run([sys.executable, os.path.join(HERE, "..", "gen_library.py"), "--vault", name == "notes-1k" and "1000" or "10000", out], check=True)
    elif name == "flat-10k":
        flat(out, 10000)
    elif name == "md-500":
        md500(out)
    elif name == "normal":
        markdown(os.path.join(out, "Normal.md"), 20_000, 3000)
    elif name == "flat-15k":
        import glob, shutil, tempfile
        with tempfile.TemporaryDirectory() as t:
            subprocess.run([sys.executable, os.path.join(HERE, "..", "gen_library.py"), "--vault", "15000", t], check=True)
            os.makedirs(os.path.join(out, "Notes"))
            for f in glob.glob(os.path.join(t, "**", "*.md"), recursive=True):
                shutil.copy2(f, os.path.join(out, "Notes", os.path.basename(f)))
            if os.path.isdir(os.path.join(t, "attachments")):
                shutil.copytree(os.path.join(t, "attachments"), os.path.join(out, "attachments"))
    elif name == "md-50mb":
        markdown(os.path.join(out, "Big.md"), 50 * 1024 * 1024, 100)
    elif name == "md-100mb":
        markdown(os.path.join(out, "Big.md"), 100 * 1024 * 1024, 100)
    elif name == "guides":
        # The bundled guides as a library (shared-mock/library): what a new user has after the first launch.
        import shutil
        os.rmdir(out)
        shutil.copytree(os.path.join(HERE, "..", "..", "..", "shared-mock", "library"), out)
    elif name == "photos":
        # Home full of phone photos (docs/MEMORY.md): 8 notes, each with its own 4032x3024 photo.
        subprocess.run([sys.executable, os.path.join(HERE, "..", "gen_photo_library.py"), out], check=True)
    elif name == "gallery":
        # A library of folders of photo notes (gen_gallery.py): Home is folder cards with photos, for hovering.
        subprocess.run([sys.executable, os.path.join(HERE, "..", "gen_gallery.py"), out], check=True)
        # its albums at the top: Home is their cards
        for n in os.listdir(os.path.join(out, "Gallery")): os.rename(os.path.join(out, "Gallery", n), os.path.join(out, n))
        os.rmdir(os.path.join(out, "Gallery"))
    elif name == "long":
        # A long Markdown note (Long.md, 3 MB: about a million characters, a third of them Chinese) to open
        # on the command line, type into, scroll and drag the scrollbar of.
        markdown(os.path.join(out, "Long.md"), 3 * 1024 * 1024, 7)
    elif name == "mermaid":
        # Diagrams.md: Mermaid flowcharts of 10, 50 and 200 nodes and sequences of 10 and 60 messages, the
        # same as src/mermaid.rs's `timings` test draws.
        def flow(n):
            s = "flowchart TD\n"
            for i in range(n):
                label = f"步骤 {i} 检查数据" if i % 3 == 0 else f"Step {i}: process"
                s += f'  n{i}["{label}"]\n'
                if i % 5: s += f"  n{i - 1} --> n{i}\n"
                elif i: s += f"  n{i // 2} -.-> n{i}\n"
            return s
        seq = lambda n: "sequenceDiagram\n" + "".join(f"  P{i % 5}->>P{(i * 3 + 1) % 5}: message {i} 消息\n" for i in range(n))
        with open(os.path.join(out, "Diagrams.md"), "w") as f:
            f.write("# Diagrams\n\n")
            for title, src in (("10 nodes", flow(10)), ("10 messages", seq(10)), ("50 nodes", flow(50)), ("60 messages", seq(60)), ("200 nodes", flow(200))):
                f.write(f"## {title}\n\n```mermaid\n{src}```\n\n")
    elif name not in ("empty", "blank"):
        sys.exit(f"unknown fixture {name}")
    os.rename(out, final)
    print(f"made {final}")


ALL = ["empty", "blank", "guides", "md-500", "photos", "gallery", "long", "mermaid", "notes-1k", "notes-10k", "flat-10k", "flat-15k", "normal", "md-50mb", "md-100mb"]
if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    for name in sys.argv[2:] or ALL:
        make(sys.argv[1], name)
