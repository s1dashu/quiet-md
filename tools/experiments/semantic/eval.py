#!/usr/bin/env python3
"""Gemini Embedding 2 experiment: semantic search vs Quiet's keyword search (quiet find) and a BM25 baseline.
Setup (docs/design/semantic-search-gemini-2026-12-10.md): lib/ next to this script = a copy of
marketing/assets/mock-users/han-meimei/vault plus /Library/User Pictures/*/*.heic as JPEGs in lib/.assets;
then QUIET_MD_HOME=lib QUIET_SEMANTIC_DIR=<dir> quiet index --semantic, and: eval.py <quiet binary> <dir>."""
import json, math, os, re, subprocess, sys, time
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
LIB = HERE / "lib"
Q = sys.argv[1]  # quiet binary
env = dict(os.environ, QUIET_MD_HOME=str(LIB), QUIET_SEMANTIC_DIR=sys.argv[2] if len(sys.argv) > 2 else str(HERE / "vec2"))
A = str(LIB / ".attachments") + "/"
S = str(LIB / ".assets") + "/"

# (id, category, query, expected substrings of a doc path or picture file name, kind)
QUERIES = [
    ("P1", "paraphrase", "how blood circulates, proven by counting what the ventricle pumps out", ["Harvey"], None),
    ("P2", "paraphrase", "gene shuffling that lets the body make almost unlimited antibodies", ["V(D)J"], None),
    ("P3", "paraphrase", "an epidemic traced to one contaminated street water pump", ["Snow"], None),
    ("P4", "paraphrase", "did a Dutch painter trace his interiors with a lens projection", ["Vermeer"], None),
    ("P5", "paraphrase", "genes that keep the body's 24-hour sleep and wake rhythm", ["Circadian"], None),
    ("P6", "paraphrase", "how the kidney makes concentrated urine", ["Nephron"], None),
    ("P7", "paraphrase", "first public operation on a patient who had been put to sleep", ["Ether Day"], None),
    ("P8", "paraphrase", "reclining wax women whose organs can be lifted out", ["Anatomical Venus", "La Specola"], None),
    ("P9", "paraphrase", "equations for the nerve impulse from sodium and potassium currents", ["Hodgkin"], None),
    ("P10", "paraphrase", "protecting people with material from cows before modern vaccines", ["Smallpox"], None),
    ("C1", "cross-language", "血液循环是怎么被发现的", ["Harvey"], None),
    ("C2", "cross-language", "天花疫苗的历史", ["Smallpox"], None),
    ("C3", "cross-language", "敦煌壁画里的药师佛", ["Dunhuang Cave 220"], None),
    ("C4", "cross-language", "唐朝长安城的坊和市", ["Tang Chang"], None),
    ("C5", "cross-language", "群青颜料从阿富汗的矿里来", ["Ultramarine"], None),
    ("C6", "cross-language", "生物钟的分子机制", ["Circadian"], None),
    ("C7", "cross-language", "视网膜其实是大脑的一部分", ["Retina"], None),
    ("C8", "cross-language", "中医经络和明代针灸图", ["Huangdi Neijing"], None),
    ("C9", "cross-language", "文艺复兴时期大学里的解剖剧场", ["Padua"], None),
    ("C10", "cross-language", "哥伦布之前朝鲜人画的世界地图", ["Kangnido"], None),
    ("I1", "text→image", "a guitar", [S + "guitar.jpg"], "image"),
    ("I2", "text→image", "a red rose", [S + "red-rose.jpg"], "image"),
    ("I3", "text→image", "hand-drawn city map with deaths clustered around a water pump", [A + "snow-broad-street-redrawn-map.png", A + "snow-walking-distance-notebook.png"], "image"),
    ("I4", "text→image", "glass jars of blue pigment powder", [A + "pigments-reference-jars-photo.png"], "image"),
    ("I5", "text→image", "watercolour of cheek cells seen through a microscope", [A + "microscope-cheek-cells-watercolour-page.png"], "image"),
    ("I6", "text→image", "cross-section drawing of a steep oval wooden anatomy theatre", [A + "padua-theatre-section-plate.png", A + "padua-sightlines-study.png"], "image"),
    ("I7", "text→image", "desert cliff face full of cave openings", [A + "mogao-cliff-facade.png"], "image"),
    ("I8", "text→image", "企鹅", [S + "penguin.jpg"], "image"),
    ("I9", "text→image", "一张手绘的眼球结构示意图", [A + "haytham-eye-diagram-study-sheet.png", A + "ibn-al-haytham-eye-diagram-study.png"], "image"),
    ("I10", "text→image", "lightning bolt", [S + "lightning.jpg"], "image"),
    ("X1", "image→image", A + "ultramarine-lapis-route-map.png", [A + n for n in ["prussian-blue-trade-route-map.png", "silk-road-materia-medica-route-map.png", "merian-suriname-journey-map.png", "kangnido-framauro-sources-route-map.png"]], "image"),
    ("X2", "image→image", A + "microscope-onion-epidermis-page.png", [A + "microscope-cheek-cells-watercolour-page.png", A + "microscope-blood-smear-ink-page.png"], "image"),
    ("X3", "image→image", S + "soccer.jpg", [S + n for n in ["basketball.jpg", "baseball.jpg", "football.jpg", "tennis.jpg", "8ball.jpg", "golf.jpg", "bowling.jpg", "hockey.jpg"]], "image"),
    ("X4", "image→image", A + "ecorche-torso-sepia-wash-page.png", [A + n for n in ["ecorche-lower-leg-red-chalk-sheet.png", "ecorche-upper-limb-sketchbook-page.png", "fabrica-muscle-man-study-sheet.png"]], "image"),
    ("H1", "hard", "the meeting where my advisor pushed back on my argument", ["Supervision Log"], None),
    ("H2", "hard", "a blue colour discovered by accident in Berlin", ["Prussian Blue"], None),
    ("H3", "hard", "我去年在佛罗伦萨看了什么", ["La Specola"], None),
    ("H4", "hard", "why does exercise make muscles take more oxygen from blood", ["Haemoglobin"], None),
    ("H5", "hard-image", "bronze statue used for teaching acupuncture points", [A + "neijing-bronze-figure-museum-case.png"], "image"),
    ("H6", "hard-image", "curve of oxygen saturation against partial pressure", [A + "oxygen-dissociation-curve-plate.png"], "image"),
    ("H7", "hard-image", "照片：古代市场里的一个摊位", [A + "changan-west-market-stall-photo.png"], "image"),
    ("H8", "hard-image", "ink drawing of swirling blood behind a heart valve", [A + "leonardo-sinus-vortex-study-sheet.png", A + "leonardo-valve-flow-diagram.png"], "image"),
]


def run(args, extra=None):
    e = dict(env, **(extra or {}))
    out = subprocess.run([Q, *args, "--format", "json"], env=e, capture_output=True, text=True)
    try: return json.loads(out.stdout)
    except Exception: return {"error": out.stderr.strip()[:300]}


def rank_of(names, want):
    for i, n in enumerate(names):
        if any(w in n for w in want): return i + 1
    return None


# BM25 over the documents' Markdown (word tokens; CJK as single characters).
docs = {str(p.relative_to(LIB)): p.read_text() for p in LIB.rglob("*.md")}
def toks(s): return re.findall(r"[a-z0-9]+|[一-鿿]", s.lower())
STOP = set("a an the of and or to in on with for by how what did does do that is was who which from before after one its it as be been had has have their this are".split())
tf = {d: Counter(toks(t)) for d, t in docs.items()}
dl = {d: sum(c.values()) for d, c in tf.items()}
avg = sum(dl.values()) / len(dl)
df = Counter(w for c in tf.values() for w in c)
def bm25(q, k=10):
    ws = [w for w in toks(q) if w not in STOP]
    sc = {}
    for d, c in tf.items():
        s = 0
        for w in ws:
            if w not in c: continue
            idf = math.log(1 + (len(docs) - df[w] + .5) / (df[w] + .5))
            s += idf * c[w] * 2.2 / (c[w] + 1.2 * (.25 + .75 * dl[d] / avg))
        if s > 0: sc[d] = s
    return sorted(sc, key=lambda d: -sc[d])[:k]


rows = []
for qid, cat, q, want, kind in QUERIES:
    r = {"id": qid, "cat": cat, "query": q if not q.startswith("/") else Path(q).name}
    for mode, extra in (("sem", None), ("plain", {"QUIET_SEMANTIC_PLAIN": "1"})):
        if cat == "image→image" and mode == "plain": continue
        args = ["search", "--semantic", "--limit", "11"] + (["--like", q] if cat == "image→image" else [q]) + (["--kind", kind] if kind else [])
        t = time.time(); res = run(args, extra); wall = time.time() - t
        hits = [h for h in res.get("results", []) if h.get("file") != q][:10]
        names = [h.get("file") if kind == "image" else h.get("path") for h in hits]
        r[mode] = rank_of(names, want); r[mode + "_ms"] = res.get("embed_ms"); r[mode + "_wall"] = round(wall, 2)
        if mode == "sem": r["top"] = [(h["score"], h["kind"], Path(h.get("file") or h["path"]).name, h.get("text", "")[:70]) for h in hits[:3]]
    if cat == "image→image":
        r["kw"] = r["bm25"] = "n/a"
    else:
        res = run(["find", q, "--limit", "10"])
        if kind == "image":
            # Generous to keywords: the document that shows the picture counts.
            shows = [d for d, t in docs.items() if any(Path(w).name in t for w in want)]
            kw_names = [x["path"] for x in res.get("results", [])]
            r["kw"] = rank_of(kw_names, [Path(s).stem for s in shows]) if shows else None
            r["bm25"] = rank_of(bm25(q), [Path(s).stem for s in shows]) if shows else None
        else:
            r["kw"] = rank_of([x["path"] for x in res.get("results", [])], want)
            r["bm25"] = rank_of(bm25(q), want)
    rows.append(r)
    print(json.dumps(r, ensure_ascii=False), flush=True)

json.dump(rows, open(HERE / "eval-rows.json", "w"), ensure_ascii=False, indent=1)
def rate(cat, key, n):
    rs = [r for r in rows if r["cat"] == cat and r.get(key) != "n/a" and key in r]
    if not rs: return "n/a"
    return f"{sum(1 for r in rs if isinstance(r[key], int) and r[key] <= n)}/{len(rs)}"
print("\ncategory        | semantic @1 | @5 | no-prefix @1 | @5 | quiet find @5 | BM25 @1 | @5")
for c in ["paraphrase", "cross-language", "text→image", "image→image", "hard", "hard-image"]:
    print(f"{c:15} | {rate(c,'sem',1):>5} | {rate(c,'sem',5):>5} | {rate(c,'plain',1):>5} | {rate(c,'plain',5):>5} | {rate(c,'kw',5):>5} | {rate(c,'bm25',1):>5} | {rate(c,'bm25',5):>5}")
ms = sorted(r["sem_ms"] for r in rows if r.get("sem_ms"))
print("query embed ms: median", ms[len(ms)//2], "p90", ms[int(len(ms)*.9)], "max", ms[-1])
