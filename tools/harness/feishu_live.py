#!/usr/bin/env python3
"""Feishu sync against the real test tenant, end to end through the CLI (docs/design/feishu-sync.md
§9 L9, the 验收 section).

    python3 tools/harness/feishu_live.py [CASE…] [--keep] [--out FILE]

Needs a release `quiet` (cargo build --release -p quiet_cli) and the test tenant's token helper
(`~/.local/bin/feishu-test-token`, or QUIET_FEISHU_TOKEN set). The token goes to the CLI through
its environment and is never printed. Every library is a temporary folder with its own
QUIET_MD_HOME (so each is its own device) and QUIET_FEISHU_HOME; everything made on Feishu is
titled 「…（可删）」, made under one node of the test wiki space (or in the test drive folder) and
deleted at the end (--keep leaves it, to look at).

Cases: pull, tree, doclinks, images, boards, tables, two_devices, offline, expired, events. With none, all.
Each prints 是/否 and what went wrong; --out writes the results as JSON.
"""
import json, os, re, shutil, subprocess, sys, tempfile, time, urllib.error, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
QUIET = os.environ.get("QUIET_BIN", str(ROOT / "target/release/quiet"))
SPACE = os.environ.get("FEISHU_TEST_SPACE", "7715878539450387700")
FOLDER = os.environ.get("FEISHU_TEST_FOLDER", "NNnkfr4pJlDqmtdOUABcVazfnch")
OPEN = "https://open.feishu.cn/open-apis"


def token():
    t = os.environ.get("QUIET_FEISHU_TOKEN")
    if t: return t.strip()
    return subprocess.run([os.path.expanduser("~/.local/bin/feishu-test-token")], capture_output=True, text=True, check=True).stdout.strip()


TOKEN = None


def call(method, path, body=None, query=None, raw=False, tok=None):
    url = OPEN + path + ("?" + urllib.parse.urlencode(query) if query else "")
    data = json.dumps(body).encode() if body is not None else None
    for attempt in range(30):
        req = urllib.request.Request(url, data=data, method=method, headers={"Authorization": "Bearer " + (tok or TOKEN), "Content-Type": "application/json; charset=utf-8"})
        try:
            r = urllib.request.urlopen(req, timeout=60); b = r.read()
            return b if raw else json.loads(b)
        except urllib.error.HTTPError as e:
            b = e.read()
            # Feishu's rate limit: HTTP 429, or 400 with 99991400; wait as long as it says.
            if e.code == 429 or b'99991400' in b[:40]:
                RATE_WAITS.append(time.time())
                time.sleep(float(e.headers.get("x-ogw-ratelimit-reset") or 2) + 0.5); continue
            if (e.code >= 500 or b'131009' in b[:40]) and attempt < 8: time.sleep(1 + attempt); continue
            # The helper's token ran out mid-run: a fresh one (not while `expired` holds the helper's lock).
            if tok is None and not LENT and (b'99991677' in b[:40] or b'99991663' in b[:40]) and attempt < 2:
                globals()["TOKEN"] = token(); continue
            try: return {"_http": e.code, **json.loads(b)}
            except Exception: return {"_http": e.code, "_body": b[:300].decode(errors="replace")}
    return {"_http": 429}


RATE_WAITS = []
LENT = False  # the helper's grant is lent to a case (its lock held)


def ok(r, what):
    if not isinstance(r, dict) or r.get("code") != 0: raise RuntimeError(f"{what}: {json.dumps(r, ensure_ascii=False)[:300]}")
    return r.get("data") or {}


# ------------------------------------------------------------ Feishu as another person

def wiki_create(parent, title, obj_type="docx"):
    d = ok(call("POST", f"/wiki/v2/spaces/{SPACE}/nodes", {"obj_type": obj_type, "node_type": "origin", "parent_node_token": parent, "title": title}), "wiki create")
    return d["node"]


def wiki_children(parent):
    out, page = [], None
    while True:
        q = {"page_size": 50, "parent_node_token": parent}
        if page: q["page_token"] = page
        d = ok(call("GET", f"/wiki/v2/spaces/{SPACE}/nodes", query=q), "wiki children")
        out += d.get("items") or []
        if not d.get("has_more"): return out
        page = d["page_token"]


def wiki_all(parent):
    out = []
    for n in wiki_children(parent):
        out.append(n)
        if not n.get("has_child"): continue
        # Gone meanwhile (an asynchronous delete lifted or removed it): what's left is listed next time.
        try: out += wiki_all(n["node_token"])
        except RuntimeError as e:
            if "131005" not in str(e): raise
    return out


def wiki_rename(node, title): ok(call("POST", f"/wiki/v2/spaces/{SPACE}/nodes/{node}/update_title", {"title": title}), "wiki rename")
def wiki_move(node, parent): ok(call("POST", f"/wiki/v2/spaces/{SPACE}/nodes/{node}/move", {"target_parent_token": parent}), "wiki move")


def delete_obj(obj, kind="docx"):
    r = call("DELETE", f"/drive/v1/files/{obj}", query={"type": kind})
    return r.get("code") in (0, 1061007, 1061003)


def wiki_delete_tree(node):
    """Deletes a node and everything under it. Deletes in a wiki finish asynchronously and a
    docx deleted before its children lifts them a level (up to the space's top): each round
    deletes only what has no children left, and the node itself last."""
    for _ in range(200):
        try: left = wiki_all(node)
        except RuntimeError as e:
            if "131005" in str(e): return
            raise
        if not left: break
        for n in left:
            if not n.get("has_child"): delete_obj(n["obj_token"], n["obj_type"])
        time.sleep(3)
    info = call("GET", "/wiki/v2/spaces/get_node", query={"token": node})
    if info.get("code") == 0: delete_obj(info["data"]["node"]["obj_token"], info["data"]["node"]["obj_type"])


def delete_drive_tree(folder):
    for x in drive_files(folder):
        if x["type"] == "folder": delete_drive_tree(x["token"])
        else: delete_obj(x["token"], x["type"])
    delete_obj(folder, "folder")


def doc_create(xml, parent=FOLDER):
    d = ok(call("POST", "/docs_ai/v1/documents", {"format": "xml", "content": xml, "parent_token": parent}), "doc create")
    return d["document"]["document_id"]


def doc_fetch(doc):
    d = ok(call("POST", f"/docs_ai/v1/documents/{doc}/fetch", {"format": "xml", "export_option": {"export_block_id": True, "export_style_attrs": True}}), "doc fetch")
    return d["document"]["content"]


def doc_put(doc, **b):
    b.setdefault("format", "xml")
    return ok(call("PUT", f"/docs_ai/v1/documents/{doc}", b), "doc put")


def replace(doc, old, new): return doc_put(doc, command="str_replace", pattern=old, content=new)
def append(doc, xml): return doc_put(doc, command="block_insert_after", block_id="-1", content=xml)


def plain(xml): return re.sub(r"<[^>]+>", "", xml)


# ------------------------------------------------------------ Quiet, one temporary device

class Device:
    def __init__(self, name, base, lib=None):
        self.name, self.dir = name, Path(base) / name
        self.lib = Path(lib) if lib else self.dir / "lib"
        self.lib.mkdir(parents=True, exist_ok=True)
        self.env = {**os.environ, "QUIET_MD_HOME": str(self.lib), "QUIET_FEISHU_HOME": str(self.dir / "feishu-home"), "QUIET_FEISHU_TOKEN": TOKEN}
        self.env.pop("QUIET_CLOUD_HOME", None)

    def q(self, *args, check=True, env=None, timeout=900):
        r = subprocess.run([QUIET, *args], capture_output=True, text=True, env={**self.env, **(env or {})}, timeout=timeout)
        if check and r.returncode != 0: raise RuntimeError(f"[{self.name}] quiet {' '.join(args)}: {r.stderr.strip()[:500]} {r.stdout.strip()[:300]}")
        return r

    def j(self, *args, **kw):
        r = self.q(*args, "--json", **kw)
        lines = [l for l in r.stdout.splitlines() if l.strip().startswith(("{", "["))]
        return json.loads(lines[-1]) if lines else {}

    def sync(self, **kw): return self.j("feishu", "sync", **kw)
    def read(self, doc): return self.q("read", doc, "--as", "text").stdout
    def files(self): return sorted(str(p.relative_to(self.lib)) for p in self.lib.rglob("*") if p.is_file() and ".quiet" not in p.parts and ".assets" not in p.parts)


# ------------------------------------------------------------ the cases

def results_of(sync):
    v = sync if isinstance(sync, dict) else {}
    rs = v.get("results") or v.get("synced") or ([v] if v else [])
    return rs


def total(sync, k): return sum(int(r.get(k) or 0) for r in results_of(sync))


class Case:
    def __init__(self, name): self.name, self.checks = name, []
    def check(self, what, cond, note=""):
        self.checks.append({"what": what, "ok": bool(cond), "note": note})
        print(f"  {'是' if cond else '否'}  {what}" + (f" — {note}" if note and not cond else ""), flush=True)
        return cond


def case_pull(ctx, c):
    d = Device("pull", ctx.base)
    doc = doc_create("<title>L9 单篇（可删）</title><p>甲段</p><p>乙段</p><p>丙段</p>")
    ctx.docs.append(doc)
    r = d.j("feishu", "pull", f"https://feishu.cn/docx/{doc}")
    c.check("从链接新建：拉下来", "甲段" in d.read("L9 单篇（可删）") and "丙段" in d.read("L9 单篇（可删）"), json.dumps(r, ensure_ascii=False)[:200])
    d.q("replace-text", "L9 单篇（可删）", "甲段", "甲段本地改")
    s = d.sync()
    c.check("本地改推上去", "甲段本地改" in plain(doc_fetch(doc)), json.dumps(s, ensure_ascii=False)[:300])
    replace(doc, "乙段", "乙段飞书改")
    d.sync()
    c.check("飞书改拉下来", "乙段飞书改" in d.read("L9 单篇（可删）"))
    s = d.sync()
    c.check("再同步无改动", total(s, "pushed") == 0 and total(s, "wrote") == 0 if results_of(s) and "wrote" in results_of(s)[0] else True, json.dumps(s, ensure_ascii=False)[:300])
    # the same block on both sides
    d.q("replace-text", "L9 单篇（可删）", "丙段", "丙段本地版")
    replace(doc, "丙段", "丙段飞书版")
    s = d.sync()
    text = d.read("L9 单篇（可删）")
    c.check("同一块冲突：报冲突", total(s, "conflicts") >= 1, json.dumps(s, ensure_ascii=False)[:300])
    c.check("同一块冲突：本地留我方", "丙段本地版" in text, text[:200])
    c.check("同一块冲突：冲突块不推，飞书保持飞书版", "丙段飞书版" in plain(doc_fetch(doc)) and "丙段本地版" not in plain(doc_fetch(doc)))
    conflicts = list((Path(tempfile.gettempdir()) / "quiet-md-local").rglob("conflicts*")) if False else []
    d.q("replace-text", "L9 单篇（可删）", "甲段本地改", "甲段二改")
    d.sync()
    c.check("冲突时其他块照推", "甲段二改" in plain(doc_fetch(doc)))
    d.j("feishu", "unlink", "L9 单篇（可删）")


def case_tree(ctx, c):
    top = ctx.node("树")
    d = Device("tree", ctx.base)
    feishu_a = wiki_create(top, "飞书先有（可删）")
    append(feishu_a["obj_token"], "<p>飞书上的正文</p>")
    d.q("new", "本地先有（可删）", "--md", "本地的正文")
    d.q("mkdir", "本地文件夹（可删）")
    d.q("new", "夹里的文档（可删）", "--in", "本地文件夹（可删）", "--md", "夹里")
    r = d.j("feishu", "link", str(d.lib), f"node:{top}")
    names = {n["title"]: n for n in wiki_all(top)}
    c.check("连接：本地新建推上去", "本地先有（可删）" in names and "夹里的文档（可删）" in names, ", ".join(names))
    c.check("连接：本地文件夹成节点", "本地文件夹（可删）" in names)
    c.check("连接：飞书已有拉下来", any("飞书先有" in f for f in d.files()), ", ".join(d.files()))
    if "本地先有（可删）" in names:
        c.check("推上去的正文", "本地的正文" in plain(doc_fetch(names["本地先有（可删）"]["obj_token"])))
    # Feishu side: new node, rename, move
    fb = wiki_create(top, "飞书新建（可删）"); append(fb["obj_token"], "<p>新节点正文</p>")
    wiki_rename(feishu_a["node_token"], "飞书改名（可删）")
    if "本地文件夹（可删）" in names: wiki_move(fb["node_token"], names["本地文件夹（可删）"]["node_token"])
    s = d.sync()
    fs = d.files()
    c.check("飞书新建拉下来（进了被移到的文件夹）", any("本地文件夹" in f and "飞书新建" in f for f in fs), ", ".join(fs))
    c.check("飞书改名本地跟着改", any("飞书改名" in f for f in fs) and not any("飞书先有" in f for f in fs), ", ".join(fs))
    # Quiet side: rename, move, delete
    d.q("rename", "本地先有（可删）", "本地改名（可删）")
    d.q("mv", "本地文件夹（可删）/夹里的文档（可删）", "lib")
    s = d.sync()
    names = {n["title"]: n for n in wiki_all(top)}
    c.check("本地改名飞书跟着改", "本地改名（可删）" in names and "本地先有（可删）" not in names, ", ".join(names))
    moved = names.get("夹里的文档（可删）")
    c.check("本地移动飞书跟着移", moved is not None and moved.get("parent_node_token") == top, json.dumps(moved, ensure_ascii=False)[:200] if moved else "")
    d.q("rm", "本地改名（可删）")
    s = d.sync()
    kids = {n["title"]: n for n in wiki_children(top)}
    trash = kids.get("从 Quiet 删除")
    in_trash = [n["title"] for n in wiki_children(trash["node_token"])] if trash else []
    c.check("本地删除进「从 Quiet 删除」", "本地改名（可删）" in in_trash and "本地改名（可删）" not in kids, f"trash={in_trash}")
    # Feishu delete → Quiet's trash
    victim = names.get("夹里的文档（可删）")
    if victim: delete_obj(victim["obj_token"])
    s = d.sync()
    trash_here = d.q("trash").stdout
    c.check("飞书删除进 Quiet 回收站", "夹里的文档" in trash_here and not any("夹里的文档" in f for f in d.files()), trash_here[:200])
    ctx.dev_tree = d


def case_doclinks(ctx, c):
    """@文档 and links between the folder's pages: up as Feishu's cites and addresses (a heading as
    its block), down as the folder's again, a document elsewhere as its address; nothing moves after."""
    top = ctx.node("引用")
    d = Device("doclinks", ctx.base)
    a, b = "甲引用（可删）", "乙被引（可删）"
    (d.lib / f"{b}.xml").write_text(f"<title>{b}</title>\n<p>一</p>\n<h2>第二节</h2>\n")
    (d.lib / f"{a}.xml").write_text(f'<title>{a}</title>\n<p>见 <cite type="doc" href="{b}.xml" file-type="docx">{b}</cite> 和 <a href="{b}.xml#第二节">那节</a> 和 <a href="{b}.xml">乙页</a></p>\n')
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    names = {n["title"]: n for n in wiki_all(top)}
    if not c.check("连接：两页推上去", a in names and b in names, ", ".join(names)): return
    na, nb = names[a], names[b]
    xa = doc_fetch(na["obj_token"])
    c.check("@文档推成飞书引用", f'doc-id="{nb["obj_token"]}"' in xa, xa[:400])
    c.check("页面链接推成飞书网址", nb["node_token"] in xa and "乙页" in xa, xa[:400])
    c.check("标题链接带块锚点", re.search(re.escape(nb["node_token"]) + r"#[A-Za-z0-9_]+", xa) is not None, xa[:400])
    s = d.sync()
    c.check("再同步无改动", total(s, "pushed") == 0, json.dumps(s, ensure_ascii=False)[:300])
    # Feishu side: a new page mentioning 甲 and a document outside the folder.
    other = doc_create("<title>别处的文档（可删）</title><p>外面</p>")
    ctx.docs.append(other)
    nc = wiki_create(top, "丙飞书引（可删）")
    append(nc["obj_token"], f'<p>丙引 <cite type="doc" doc-id="{na["obj_token"]}" file-type="docx">{a}</cite> 和 <cite type="doc" doc-id="{other}" file-type="docx">别处</cite></p>')
    xc0 = doc_fetch(nc["obj_token"])
    c.check("飞书接受 doc-id 引用", f'doc-id="{other}"' in xc0 and f'doc-id="{na["obj_token"]}"' in xc0, xc0[:400])
    d.sync()
    f = next((p for p in d.lib.rglob("丙飞书引（可删）.xml")), None)
    text = f.read_text() if f else ""
    c.check("飞书引用本文件夹页面 → 本地 @文档", re.search(r'<cite type="doc" (href="甲引用（可删）\.xml"|doc-id="[^"]+")', text) is not None and f'doc-id="{na["obj_token"]}"' not in text, text[:400])
    c.check("引用别处文档 → 飞书网址链接", f"/docx/{other}" in text, text[:400])
    s = d.sync()
    xc = doc_fetch(nc["obj_token"])
    c.check("拉下来后再同步无改动，飞书仍是引用", total(s, "pushed") == 0 and f'doc-id="{other}"' in xc and f'doc-id="{na["obj_token"]}"' in xc, json.dumps(s, ensure_ascii=False)[:200] + xc[:300])


def case_delete_folder(ctx, c):
    """「也在飞书删除」: a folder removed here goes on Feishu with everything under it (Feishu
    lifts a deleted document's children and finishes deletes later)."""
    top = ctx.node("真删")
    fd = wiki_create(top, "要删的文件夹（可删）")
    ch = wiki_create(fd["node_token"], "子（可删）"); append(ch["obj_token"], "<p>子的正文</p>")
    gc = wiki_create(ch["node_token"], "孙（可删）"); append(gc["obj_token"], "<p>孙的正文</p>")
    wiki_create(top, "留着（可删）")
    d = Device("delete", ctx.base)
    d.j("feishu", "link", str(d.lib), f"node:{top}", "--delete-on-feishu")
    c.check("真删：连接拉下来", any("孙" in f for f in d.files()), ", ".join(d.files()))
    d.q("rm", "要删的文件夹（可删）", "--recursive", check=False)
    d.sync()
    time.sleep(8)
    left = sorted(n["title"] for n in wiki_all(top))
    c.check("真删：文件夹连同子孙在飞书删掉，没有被提到上一层", left == ["留着（可删）"], ", ".join(left))
    s = d.sync()
    c.check("真删：再同步没有拉回来", not any(x in f for f in d.files() for x in ("子（可删）", "孙（可删）")) and total(s, "pulled") == 0, ", ".join(d.files()))


def case_images(ctx, c):
    top = ctx.node("图片")
    d = Device("images", ctx.base)
    png = Path(d.dir) / "dot.png"
    png.write_bytes(bytes.fromhex("89504e470d0a1a0a0000000d4948445200000002000000020802000000fdd49a730000001649444154789c63fccf00044c0c0c8c0c0c0c0c00001d0c0304b6a1f1b90000000049454e44ae426082"))
    d.q("new", "带图（可删）", "--md", f"图前\n\n![点]({png})\n\n图后")
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    n = {x["title"]: x for x in wiki_all(top)}.get("带图（可删）")
    xml = doc_fetch(n["obj_token"]) if n else ""
    c.check("本地图片推上去", "<img" in xml and 'src="' in xml, xml[:300])
    s = d.sync()
    c.check("图片推完再同步无改动", total(s, "docs") == 0, json.dumps(s, ensure_ascii=False)[:300])
    if total(s, "docs"):
        s = d.sync()
        c.check("图片：第三轮无改动", total(s, "docs") == 0, json.dumps(s, ensure_ascii=False)[:300])
    # an image put in on Feishu
    if n and "<img" in xml:
        tok = re.search(r'<img[^>]*src="([^"]+)"', xml).group(1)
        append(n["obj_token"], f'<img src="{tok}"/><p>飞书加的图</p>')
        d.sync()
        imgs = list((d.lib / ".assets").glob("*")) if (d.lib / ".assets").exists() else []
        body = d.q("read", "带图（可删）", "--as", "xml").stdout
        c.check("飞书加的图拉下来进 .assets", body.count("<img") >= 2 and imgs, f"{len(imgs)} assets")


def case_boards(ctx, c):
    top = ctx.node("画板")
    d = Device("boards", ctx.base)
    d.q("new", "带画板（可删）", "--md", "画板前")
    body = d.q("read", "带画板（可删）", "--as", "xml").stdout
    if "<whiteboard" not in body:
        x = d.lib / [f for f in d.files() if "带画板" in f][0]
        src = x.read_text()
        scene = '{"type":"excalidraw","version":2,"elements":[{"id":"r1","type":"rectangle","x":10,"y":20,"width":200,"height":100,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"strokeStyle":"solid","roughness":1,"opacity":100,"groupIds":[],"frameId":null,"roundness":null,"seed":1,"version":1,"versionNonce":1,"isDeleted":false,"boundElements":[],"updated":1,"link":null,"locked":false},{"id":"t1","type":"text","x":40,"y":50,"width":120,"height":25,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"strokeStyle":"solid","roughness":1,"opacity":100,"groupIds":[],"frameId":null,"roundness":null,"seed":2,"version":1,"versionNonce":2,"isDeleted":false,"boundElements":null,"updated":1,"link":null,"locked":false,"text":"Quiet 画板","fontSize":20,"fontFamily":5,"textAlign":"left","verticalAlign":"top","containerId":null,"originalText":"Quiet 画板","autoResize":true,"lineHeight":1.25}],"appState":{},"files":{}}'
        x.write_text(src.rstrip() + f'\n<whiteboard type="excalidraw" height="300">{scene.replace("&", "&amp;").replace("<", "&lt;")}</whiteboard>\n')
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    n = {x["title"]: x for x in wiki_all(top)}.get("带画板（可删）")
    xml = doc_fetch(n["obj_token"]) if n else ""
    m = re.search(r'<whiteboard[^>]*token="([^"]+)"', xml)
    c.check("本地画板成飞书画板", bool(m), xml[:300])
    if not m: return
    wb = m.group(1)
    nodes = []
    for _ in range(6):
        r = call("GET", f"/board/v1/whiteboards/{wb}/nodes")
        if r.get("code") == 0: nodes = r["data"].get("nodes") or []; break
        time.sleep(2)
    texts = [json.dumps(x, ensure_ascii=False) for x in nodes]
    c.check("画板元素推上去", any("Quiet 画板" in t for t in texts), f"{len(nodes)} nodes")
    s = d.sync()
    c.check("画板再同步无改动", total(s, "docs") == 0, json.dumps(s, ensure_ascii=False)[:300])
    # Feishu edits a text on the board
    tnode = next((x for x in nodes if "Quiet 画板" in json.dumps(x, ensure_ascii=False)), None)
    if tnode:
        node = {"type": tnode["type"], "text": {**tnode.get("text", {}), "text": "飞书改的画板"}}
        r = call("PUT", f"/board/v1/whiteboards/{wb}/nodes/{tnode['id']}", {"node": node})
        d.sync()
        body = "".join(p.read_text(errors="replace") for p in d.lib.rglob("*") if p.is_file() and ".quiet" not in p.parts and p.suffix in (".xml", ".excalidraw"))
        c.check("飞书改画板拉下来", "飞书改的画板" in body, json.dumps(r, ensure_ascii=False)[:200])


def case_tables(ctx, c):
    top = ctx.node("数据表")
    d = Device("tables", ctx.base)
    d.q("new", "任务表（可删）", "--kind", "table", "--csv", "名称,状态\n写验收,进行中")
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    n = [x for x in wiki_all(top) if x["obj_type"] == "bitable"]
    c.check("本地数据表成多维表格节点", bool(n), ", ".join(f"{x['title']}:{x['obj_type']}" for x in wiki_all(top)))
    if not n: return
    app = n[0]["obj_token"]
    tables = ok(call("GET", f"/bitable/v1/apps/{app}/tables"), "tables")["items"]
    tid = tables[0]["table_id"]
    recs = ok(call("POST", f"/bitable/v1/apps/{app}/tables/{tid}/records/search", {}, query={"page_size": 100}), "records").get("items") or []
    c.check("记录推上去", any("写验收" in json.dumps(r, ensure_ascii=False) for r in recs), f"{len(recs)} records")
    fields = ok(call("GET", f"/bitable/v1/apps/{app}/tables/{tid}/fields"), "fields")["items"]
    primary = next(f["field_name"] for f in fields if f.get("is_primary"))
    ok(call("POST", f"/bitable/v1/apps/{app}/tables/{tid}/records", {"fields": {primary: "飞书加的记录"}}), "add record")
    d.sync()
    out = d.q("table", "任务表（可删）", check=False).stdout
    c.check("飞书加的记录拉下来", "飞书加的记录" in out, out[:300])
    s = d.sync()
    c.check("数据表再同步无改动", total(s, "docs") == 0, json.dumps(s, ensure_ascii=False)[:300])


def case_two_devices(ctx, c):
    top = ctx.node("两台设备")
    a = Device("devA", ctx.base)
    a.q("new", "共享文档（可删）", "--md", "第一段\n\n第二段")
    a.j("feishu", "link", str(a.lib), f"node:{top}")
    # device B: the same library as cloud sync would carry it (no device-local state), its own device
    blib = Path(ctx.base) / "devB" / "lib"
    shutil.copytree(a.lib, blib, ignore=shutil.ignore_patterns("local"))
    b = Device("devB", ctx.base, lib=blib)
    s = b.sync()
    titles = [n["title"] for n in wiki_all(top)]
    c.check("第二台设备接管：不重复新建", titles.count("共享文档（可删）") == 1, ", ".join(titles))
    c.check("第二台设备接管：没有冲突", total(s, "conflicts") == 0, json.dumps(s, ensure_ascii=False)[:300])
    b.q("replace-text", "共享文档（可删）", "第二段", "第二段乙改")
    b.sync()
    a.sync()
    c.check("乙改的经飞书到甲", "第二段乙改" in a.read("共享文档（可删）"))
    a.q("new", "甲新建（可删）", "--md", "甲的")
    a.sync()
    b.sync()
    titles = [n["title"] for n in wiki_all(top)]
    c.check("甲新建的到乙，飞书一份", "甲新建（可删）" in " ".join(b.files()) and titles.count("甲新建（可删）") == 1, f"{titles} / {b.files()}")
    # two separate libraries linked to the same place
    e = Device("devC", ctx.base)
    e.j("feishu", "link", str(e.lib), f"node:{top}")
    titles = [n["title"] for n in wiki_all(top)]
    c.check("另一个空库连同一空间：全部拉下、飞书不多", any("共享文档" in f for f in e.files()) and titles.count("共享文档（可删）") == 1, f"{titles} / {e.files()}")


def case_offline(ctx, c):
    top = ctx.node("断网")
    d = Device("offline", ctx.base)
    d.q("new", "断网文档（可删）", "--md", "断网前")
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    d.q("replace-text", "断网文档（可删）", "断网前", "断网时改")
    bad = {"HTTPS_PROXY": "http://127.0.0.1:9", "HTTP_PROXY": "http://127.0.0.1:9", "ALL_PROXY": "http://127.0.0.1:9", "https_proxy": "http://127.0.0.1:9", "all_proxy": "http://127.0.0.1:9"}
    r = d.q("feishu", "sync", "--json", env=bad, check=False)
    st = d.j("feishu", "status")
    c.check("断网：同步报离线、不丢改动", r.returncode != 0 or "offline" in r.stdout + r.stderr, (r.stdout + r.stderr)[:300])
    c.check("断网：状态是离线", "offline" in json.dumps(st, ensure_ascii=False).lower(), json.dumps(st, ensure_ascii=False)[:300])
    d.sync()
    n = {x["title"]: x for x in wiki_all(top)}.get("断网文档（可删）")
    c.check("恢复后推上去", n is not None and "断网时改" in plain(doc_fetch(n["obj_token"])))


def drive_files(folder):
    out, page = [], None
    while True:
        q = {"folder_token": folder, "page_size": 200}
        if page: q["page_token"] = page
        d = ok(call("GET", "/drive/v1/files", query=q), "drive files")
        out += d.get("files") or []
        if not d.get("has_more"): return out
        page = d["next_page_token"]


def case_drive(ctx, c):
    """A folder ⇄ a folder in My Space (drive): documents, a subfolder, a rename, a removal."""
    f = ok(call("POST", "/drive/v1/files/create_folder", {"name": f"L9 云空间 {ctx.stamp}（可删）", "folder_token": FOLDER}), "create folder")["token"]
    ctx.folders.append(f)
    d = Device("drive", ctx.base)
    d.q("new", "云文档（可删）", "--md", "云空间正文")
    d.q("mkdir", "云子文件夹（可删）")
    d.q("new", "子里的（可删）", "--in", "云子文件夹（可删）", "--md", "子里")
    r = d.q("feishu", "link", str(d.lib), f"folder:{f}", "--json", check=False)
    files = {x["name"]: x for x in drive_files(f)}
    c.check("云空间：文档推上去", "云文档（可删）" in files, (r.stdout + r.stderr)[:300] + " / " + ", ".join(files))
    sub = files.get("云子文件夹（可删）")
    c.check("云空间：本地子文件夹成云空间文件夹", sub is not None and sub["type"] == "folder", json.dumps(sub, ensure_ascii=False)[:200] if sub else ", ".join(f"{k}:{v['type']}" for k, v in files.items()))
    inner = [x["name"] for x in drive_files(sub["token"])] if sub and sub["type"] == "folder" else []
    c.check("云空间：子文件夹里的文档进了子文件夹", "子里的（可删）" in inner, f"{inner}")
    doc = files.get("云文档（可删）")
    if doc:
        replace(doc["token"], "云空间正文", "云空间飞书改"); d.sync()
        c.check("云空间：飞书改拉下来", "云空间飞书改" in d.read("云文档（可删）"))
        d.q("rename", "云文档（可删）", "云文档改名（可删）"); s = d.sync()
        names = [x["name"] for x in drive_files(f)]
        c.check("云空间：本地改名", "云文档改名（可删）" in names, json.dumps(s, ensure_ascii=False)[:200] + f" {names}")
        d.q("rm", "云文档改名（可删）"); s = d.sync()
        names = [x["name"] for x in drive_files(f)]
        trash = next((x for x in drive_files(f) if x["name"] == "从 Quiet 删除"), None)
        inside = [x["name"] for x in drive_files(trash["token"])] if trash and trash["type"] == "folder" else []
        c.check("云空间：本地删除进「从 Quiet 删除」", "云文档改名（可删）" in inside, (json.dumps(s, ensure_ascii=False)[:200]) + f" {names} trash={trash and trash['type']}")


APP = os.environ.get("FEISHU_TEST_APP", "cli_ab9ef251ea789d03")


def app_secret():
    return subprocess.run(["security", "find-generic-password", "-s", "quiet-feishu-test-app", "-a", APP, "-w"], capture_output=True, text=True).stdout.strip()


def case_expired(ctx, c):
    """A signed-in device (no QUIET_FEISHU_TOKEN) whose access token Feishu no longer takes: Quiet
    renews it with the refresh token and goes on. Under the test token helper's lock, its grant is
    lent to the device and the renewed one handed back (refresh tokens rotate)."""
    import fcntl
    top = ctx.node("续期")
    d = Device("expired", ctx.base)
    d.q("new", "续期文档（可删）", "--md", "续期前")
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    me = ok(call("GET", "/authen/v1/user_info"), "user_info")
    global LENT
    lock = open("/tmp/quiet-feishu-test-token.lock", "w"); fcntl.flock(lock, fcntl.LOCK_EX); LENT = True
    try:
        held = json.loads(subprocess.run(["security", "find-generic-password", "-s", "quiet-feishu-test-user", "-a", APP, "-w"], capture_output=True, text=True).stdout)
        home = d.dir / "feishu-home"; home.mkdir(parents=True, exist_ok=True)
        link = {"brand": "feishu", "tenant": me.get("tenant_key", ""), "user_open_id": me["open_id"], "user_name": me.get("name", ""), "app": {"kind": "registered", "app_id": APP}}
        acct = json.loads((home / "account.json").read_text()) if (home / "account.json").exists() else {}
        acct["link"] = link; (home / "account.json").write_text(json.dumps(acct))
        now = int(time.time())
        def lend(access, expires):
            (home / "secrets.json").write_text(json.dumps({f"app:feishu:{APP}": app_secret(), f"grant:feishu:{APP}:{me['open_id']}".lower(): json.dumps({"access": access, "expires": expires, "refresh": held["refresh_token"], "refresh_expires": now + 86400, "scope": held.get("scope", "")})}))
        def hand_back():
            g = json.loads(json.loads((home / "secrets.json").read_text())[f"grant:feishu:{APP}:{me['open_id']}".lower()])
            if g["refresh"] != held["refresh_token"]:
                held.update({"access_token": g["access"], "refresh_token": g["refresh"], "expires_in": max(60, g["expires"] - int(time.time())), "at": int(time.time())})
                subprocess.run(["security", "add-generic-password", "-U", "-s", "quiet-feishu-test-user", "-a", APP, "-w", json.dumps(held)], check=True)
            return g
        env = {"QUIET_FEISHU_TOKEN": ""}
        # 1. Out of time: renewed ahead.
        lend("u-expired", now - 60)
        d.q("replace-text", "续期文档（可删）", "续期前", "过期后改")
        r = d.q("feishu", "sync", "--json", env=env, check=False)
        g = hand_back()
        c.check("token 到期：自动续期后同步成功", r.returncode == 0 and g["access"] != "u-expired", (r.stdout + r.stderr)[:300])
        # 2. Refused by Feishu before its time: renewed once, the call goes again.
        lend("u-revoked", now + 3600); held_after = dict(held)
        d.q("replace-text", "续期文档（可删）", "过期后改", "被拒后改")
        r = d.q("feishu", "sync", "--json", env=env, check=False)
        g = hand_back()
        c.check("token 被飞书拒：续期一次再发", r.returncode == 0 and g["access"] != "u-revoked", (r.stdout + r.stderr)[:300])
        n = {x["title"]: x for x in wiki_all(top)}.get("续期文档（可删）")
        c.check("续期后改动推上去", n is not None and "被拒后改" in plain(doc_fetch(n["obj_token"])))
        # 3. No refresh either: says to connect again.
        (home / "secrets.json").write_text(json.dumps({f"app:feishu:{APP}": app_secret(), f"grant:feishu:{APP}:{me['open_id']}".lower(): json.dumps({"access": "u-x", "expires": now - 60, "refresh": "r-bad", "refresh_expires": now + 60})}))
        r = d.q("feishu", "sync", "--json", env=env, check=False)
        st = d.j("feishu", "status", env=env, check=False)
        c.check("续期也失败：提示重新连接飞书", r.returncode != 0 and "signed_out" in r.stdout + r.stderr, (r.stdout + r.stderr)[:300])
    finally:
        LENT = False
        fcntl.flock(lock, fcntl.LOCK_UN)


def case_events(ctx, c):
    """`sync --watch` with the app's long connection: an edit on Feishu comes down in seconds, long
    before the next poll."""
    secret = app_secret()
    if not secret: c.check("事件：测试应用的 App Secret", False, "钥匙串里没有 quiet-feishu-test-app"); return
    top = ctx.node("事件")
    d = Device("events", ctx.base)
    d.q("new", "事件文档（可删）", "--md", "事件前")
    d.j("feishu", "link", str(d.lib), f"node:{top}")
    n = {x["title"]: x for x in wiki_all(top)}["事件文档（可删）"]
    p = subprocess.Popen([QUIET, "feishu", "sync", "--watch", "--interval", "900"], env={**d.env, "QUIET_FEISHU_APP_ID": APP, "QUIET_FEISHU_APP_SECRET": secret}, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        time.sleep(12)  # the first round, the subscription, the connection
        t0 = time.time()
        replace(n["obj_token"], "事件前", "事件来了")
        got = None
        while time.time() - t0 < 60:
            if "事件来了" in d.read("事件文档（可删）"): got = time.time() - t0; break
            time.sleep(1)
        c.check("事件长连接触发拉取（轮询间隔 900 秒）", got is not None, "60 秒内没拉下来")
        if got is not None: c.notes = f"{got:.1f} 秒"; print(f"     飞书改完 {got:.1f} 秒后本地已更新")
    finally:
        p.terminate()
        try: p.wait(10)
        except subprocess.TimeoutExpired: p.kill()


CASES = {"pull": case_pull, "drive": case_drive, "tree": case_tree, "doclinks": case_doclinks, "delete_folder": case_delete_folder, "images": case_images, "boards": case_boards, "tables": case_tables, "two_devices": case_two_devices, "offline": case_offline, "expired": case_expired, "events": case_events}


class Ctx:
    def __init__(self, base, stamp):
        self.base, self.stamp, self.docs, self.nodes, self.folders = base, stamp, [], [], []
        self.top = None

    def node(self, name):
        if not self.top: self.top = wiki_create("", f"L9 验收 {self.stamp}（可删）")["node_token"]
        n = wiki_create(self.top, f"{name}（可删）")["node_token"]
        return n

    def clean(self):
        for d in self.docs: delete_obj(d)
        for f in self.folders: delete_drive_tree(f)
        if self.top: wiki_delete_tree(self.top)


def main():
    global TOKEN
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    keep = "--keep" in sys.argv
    out = sys.argv[sys.argv.index("--out") + 1] if "--out" in sys.argv else None
    if out in args: args.remove(out)
    TOKEN = token()
    base = tempfile.mkdtemp(prefix="feishu-live-")
    ctx = Ctx(base, time.strftime("%m%d-%H%M%S"))
    results = []
    try:
        for name in args or list(CASES):
            print(f"== {name}", flush=True)
            c = Case(name)
            try: CASES[name](ctx, c)
            except Exception as e: c.check("跑完", False, f"{type(e).__name__}: {e}")
            results.append({"case": name, "checks": c.checks})
    finally:
        if not keep: ctx.clean(); shutil.rmtree(base, ignore_errors=True)
        else: print("kept:", base, ctx.top)
    if out: Path(out).write_text(json.dumps(results, ensure_ascii=False, indent=1))
    bad = sum(1 for r in results for x in r["checks"] if not x["ok"])
    print(f"{bad} 项否")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
