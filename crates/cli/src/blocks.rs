//! Blocks as the CLI names them. A ref is a block's position, 1-based and
//! dotted through children (`#3.1`: the first child of the third block),
//! with a fingerprint of the block's kind and text (`#3.1~k7f2`). A ref
//! checks itself: the block at that position must still have that
//! fingerprint, else the one block in the document that has it is taken
//! (it moved), else the ref is stale. So a ref read before someone else
//! edited the document still finds its block or fails; it never edits
//! another one. Inside one `quiet run` a block also has an id (`b17`) that
//! stays put however the document is edited. Blocks in table cells have no
//! refs: `blocks` lists them with their table's ref and their cell.

use fdl_core::api::doc::model::{Block, BlockId, BlockKind, Document, InlineDocLink, InlineKind, Marks, RichText};
use serde_json::{Value, json};

use crate::fail::{R, fail};

pub use fdl_core::api::doc::block_ref::{Item, fingerprint, items, kind_name, pin, pin_of, text_of};

pub fn id_of(id: BlockId) -> String { format!("b{}", id.0) }

pub fn path_of(doc: &Document, id: BlockId) -> Option<Vec<usize>> {
    items(doc).into_iter().find(|it| it.block.id == id).map(|it| it.path)
}

pub fn find(doc: &Document, id: BlockId) -> Option<&Block> {
    items(doc).into_iter().find(|it| it.block.id == id).map(|it| it.block)
}

/// What `set --kind` and `setKind` turn a text block into.
pub fn parse_kind(s: &str) -> Option<BlockKind> {
    Some(match s {
        "text" | "p" => BlockKind::Text,
        "bullet" => BlockKind::Bullet,
        "ordered" => BlockKind::Ordered { seq: None },
        "todo" => BlockKind::Todo { done: false },
        "quote" => BlockKind::Quote,
        "code" => BlockKind::Code { lang: String::new(), caption: None, wrap: false, show_code: false, raw: false, lines: true },
        h if h.len() == 2 && h.starts_with('h') => match h[1..].parse::<u8>() { Ok(l @ 1..=9) => BlockKind::Heading { level: l, seq_auto: false }, _ => return None },
        _ => return None,
    })
}

/// `[[target]]` links (a Markdown file's links to other pages): target and the line.
pub fn wiki_links(doc: &Document) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for it in items(doc) {
        for (_, m) in it.block.text.spans() {
            if let Some(w) = m.link.as_deref().and_then(|l| l.strip_prefix("quiet-wiki:")) {
                let target = w.split('|').next().unwrap_or(w).split('#').next().unwrap_or(w).trim().to_string();
                if !out.iter().any(|(t, _)| t == &target) { out.push((target, text_of(it.block))); }
            }
        }
    }
    out
}

pub fn heading_level(b: &Block) -> Option<u8> { if let BlockKind::Heading { level, .. } = b.kind { Some(level) } else { None } }

pub fn block_json(it: &Item) -> Value {
    let b = it.block;
    let mut v = json!({ "ref": pin(it), "id": id_of(b.id), "kind": kind_name(&b.kind), "depth": it.path.len() - 1, "text": text_of(b) });
    match &b.kind {
        BlockKind::Heading { level, seq_auto } => { v["level"] = json!(level); v["seq_auto"] = json!(seq_auto); }
        BlockKind::Todo { done } => { v["done"] = json!(done); }
        BlockKind::Code { lang, .. } if !lang.is_empty() => { v["lang"] = json!(lang); }
        BlockKind::Image { src, .. } => { v["src"] = json!(src); }
        BlockKind::DataTable(t) => { v["src"] = json!(t.src); }
        // columns (from 1) whose 自动换行 is off
        BlockKind::Table(t) if !t.nowrap.is_empty() => { v["nowrap"] = json!((0..t.ncols()).filter(|&c| t.nowrap(c)).map(|c| c + 1).collect::<Vec<_>>()); }
        _ => {}
    }
    if !b.children.is_empty() { v["children"] = json!(b.children.len()); }
    v
}

/// The blocks in the cells of table `it`, children too, row by row: (block, depth, row, column).
pub fn cell_blocks<'a>(it: &Item<'a>) -> Vec<(&'a Block, usize, usize, usize)> {
    fn walk<'a>(list: &'a [Block], depth: usize, r: usize, c: usize, out: &mut Vec<(&'a Block, usize, usize, usize)>) {
        for b in list { out.push((b, depth, r, c)); walk(&b.children, depth + 1, r, c, out); }
    }
    let mut out = vec![];
    let BlockKind::Table(t) = &it.block.kind else { return out };
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate().filter(|(_, c)| !c.is_covered()) { walk(&cell.blocks, it.path.len(), r, c, &mut out); }
    }
    out
}

/// A block in a cell of `table`: no ref or id of its own, its table's ref and its cell (from 1) instead.
pub fn cell_json(table: &Item, b: &Block, depth: usize, r: usize, c: usize) -> Value {
    let mut v = json!({ "kind": kind_name(&b.kind), "depth": depth, "text": text_of(b), "table": pin(table), "row": r + 1, "col": c + 1 });
    if let BlockKind::Todo { done } = b.kind { v["done"] = json!(done); }
    if !b.children.is_empty() { v["children"] = json!(b.children.len()); }
    v
}

/// The block an anchor names: `b17` (this run's id), `#3.1~k7f2` / `#3.1`
/// / `3.1` (a position, checked against its fingerprint when it has one),
/// or a heading's text, with or without its Markdown `##` (exact, any level; else the one heading
/// containing it). Several headings of that text, or none: an error listing refs to pick from.
pub fn resolve(doc: &Document, anchor: &str) -> R<BlockId> {
    let a = anchor.trim();
    let all = items(doc);
    if let Some(n) = a.strip_prefix('b').and_then(|n| n.parse::<u64>().ok()) {
        return all.iter().find(|it| it.block.id.0 == n).map(|it| it.block.id)
            .ok_or_else(|| fail("stale_ref", format!("block {a} is not in this document (ids last only for one `quiet run`)")).hint("look the block up again with blocks() or outline()"));
    }
    let bare = a.trim_start_matches('#');
    let (at, fp) = match bare.split_once('~') { Some((p, f)) => (p, Some(f)), None => (bare, None) };
    if !at.is_empty() && at.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        let path: Vec<usize> = at.split('.').map(|p| p.parse::<usize>().unwrap_or(0)).collect();
        if path.contains(&0) { return Err(fail("bad_ref", format!("{a}: refs count from 1")).hint("#1 is the first block")); }
        let path: Vec<usize> = path.iter().map(|i| i - 1).collect();
        let here = all.iter().find(|it| it.path == path);
        let Some(fp) = fp else {
            let heads: Vec<&Item> = all.iter().filter(|it| heading_level(it.block).is_some()).collect();
            return here.map(|it| it.block.id)
                .ok_or_else(|| fail("stale_ref", format!("no block at {a} ({} top-level blocks)", doc.blocks.len())).hint(format!("the document may have changed; run `quiet outline` for current refs. {}", near_headings(&heads, ""))));
        };
        if let Some(it) = here.filter(|it| fingerprint(it.block) == fp) { return Ok(it.block.id); }
        // It moved: the one block with that fingerprint.
        let same: Vec<&Item> = all.iter().filter(|it| fingerprint(it.block) == fp).collect();
        if same.len() == 1 { return Ok(same[0].block.id); }
        let stale = fail("stale_ref", match (same.len(), here) {
            (0, Some(it)) => format!("the block at #{at} is no longer the one you read (now: {} {:?})", kind_name(&it.block.kind), clip(&text_of(it.block), 60)),
            (0, None) => format!("no block at #{at} any more, and none like the one you read"),
            (n, _) => format!("{n} blocks match {a}, none at #{at}"),
        });
        return Err(stale.hint("the document changed since you read it: run `quiet outline` or `quiet blocks` again for current refs"));
    }
    // A heading by its text, `## 标题` / `#标题` as written in Markdown or as the text alone, any level.
    let bare = bare.trim();
    let heads: Vec<&Item> = all.iter().filter(|it| heading_level(it.block).is_some()).collect();
    let listed = |hits: &[&Item]| hits.iter().map(|it| format!("{} {}", pin(it), clip(&text_of(it.block), 40))).collect::<Vec<_>>().join("; ");
    let exact: Vec<&Item> = heads.iter().copied().filter(|it| text_of(it.block).trim() == bare).collect();
    match exact.len() {
        1 => return Ok(exact[0].block.id),
        0 => {}
        n => return Err(fail("ambiguous_ref", format!("{n} headings read {bare:?}: {}", listed(&exact))).hint("use one of the refs")),
    }
    let low = bare.to_lowercase();
    let hits: Vec<&Item> = heads.iter().copied().filter(|it| !low.is_empty() && text_of(it.block).to_lowercase().contains(&low)).collect();
    match hits.len() {
        1 => Ok(hits[0].block.id),
        0 => Err(fail("bad_ref", format!("no block or heading matches {a:?}")).hint(near_headings(&heads, bare))),
        _ => Err(fail("ambiguous_ref", format!("{} headings contain {bare:?}: {}", hits.len(), listed(&hits))).hint("use one of the refs")),
    }
}

/// The headings most like `q` with their refs, for a ref that names none.
pub fn near_headings(heads: &[&Item], q: &str) -> String {
    if heads.is_empty() { return "the document has no headings; use a ref like #3 or #2.1 from `quiet outline`".into(); }
    let mut scored: Vec<(usize, usize, &Item)> = heads.iter().enumerate().map(|(n, it)| (common(&text_of(it.block), q), n, *it)).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let list = scored.iter().take(5).map(|(_, _, it)| format!("{} {}", pin(it), clip(&text_of(it.block), 40))).collect::<Vec<_>>().join("; ");
    format!("closest headings: {list} (a ref like #3~k7f2 from `quiet outline`, or a heading's exact text)")
}

/// How alike two texts are: the length of their longest common run of characters (any case).
pub fn common(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    if a.is_empty() || b.is_empty() { return 0; }
    let (mut prev, mut best) = (vec![0usize; b.len() + 1], 0);
    for x in &a {
        let mut cur = vec![0usize; b.len() + 1];
        for (j, y) in b.iter().enumerate() { if x == y { cur[j + 1] = prev[j] + 1; best = best.max(cur[j + 1]); } }
        prev = cur;
    }
    best
}

pub fn clip(s: &str, n: usize) -> String { let s = s.replace('\n', " "); if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s } }

/// A heading with the blocks after it up to the next heading at its level
/// or above, among its siblings; any other block alone.
pub fn section(doc: &Document, id: BlockId) -> Vec<BlockId> {
    match path_of(doc, id) { Some(path) => section_at(doc, &path).iter().map(|b| b.id).collect(), None => vec![id] }
}

/// The block at `path` and, when it is a heading, the siblings after it up to the next heading of
/// its level or above: a section as blocks, found without walking the document again.
pub fn section_at<'a>(doc: &'a Document, path: &[usize]) -> &'a [Block] {
    let mut list = &doc.blocks;
    for &i in &path[..path.len() - 1] { list = &list[i].children; }
    let i = path[path.len() - 1];
    let Some(level) = heading_level(&list[i]) else { return &list[i..=i] };
    let end = list[i + 1..].iter().position(|b| heading_level(b).is_some_and(|l| l <= level)).map_or(list.len(), |n| i + 1 + n);
    &list[i..end]
}

/// Markdown read in as blocks (blank lines separate paragraphs, as in a file).
pub fn from_markdown(md: &str) -> Vec<Block> {
    let off = fdl_core::api::convert::paste::Off { file: true, ..Default::default() };
    fdl_core::api::convert::paste::markdown_to_blocks(md, off)
}

/// Markdown has no separate file-card syntax. Only restore a card for the very same
/// link in the original cell; never infer an attachment from an arbitrary pasted URL.
pub fn keep_cell_files(old: &Block, new: &mut Block, root: &std::path::Path) {
    let (BlockKind::Table(before), BlockKind::Table(after)) = (&old.kind, &mut new.kind) else { return };
    for (row, dest) in before.rows.iter().zip(&mut after.rows) {
        for (cell, target) in row.iter().zip(dest) {
            // Markdown carries the source and caption, but not the crop or original path spelling.
            let mut pictures = cell.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Image { .. }));
            for b in &mut target.blocks {
                if !matches!(b.kind, BlockKind::Image { .. }) { continue }
                let Some(old) = pictures.next() else { break };
                let rendered = |item: &Block| fdl_core::api::convert::markdown::clipboard(None, std::slice::from_ref(item), root, None);
                if rendered(old) == rendered(b) {
                    b.kind = old.kind.clone();
                    b.align = old.align;
                }
            }
            let mut cards: Vec<_> = cell.blocks.iter().filter_map(|b| {
                let BlockKind::File(f) = &b.kind else { return None };
                if f.src.is_empty() { return None }
                let md = fdl_core::api::convert::markdown::clipboard(None, std::slice::from_ref(b), root, None);
                Some((inline_text(md.trim_end(), false), b.kind.clone()))
            }).collect();
            if cards.is_empty() { continue }
            let mut out = vec![];
            for b in std::mem::take(&mut target.blocks) {
                if b.kind != BlockKind::Text { out.push(b); continue }
                let (mut start, mut at) = (0, 0);
                for line in b.text.text.split('\n') {
                    let end = at + line.len();
                    if let Some(i) = cards.iter().position(|(text, _)| text.text == line && *text == b.text.slice(at..end)) {
                        let mut push = |kind, text| { let mut part = Block::new(kind, text); part.align = b.align; out.push(part); };
                        if start < at { push(BlockKind::Text, b.text.slice(start..at - 1)); }
                        push(cards.remove(i).1, RichText::default());
                        start = end + 1;
                    }
                    at = end + 1;
                }
                if start == 0 { out.push(b); }
                else if start <= b.text.text.len() {
                    let mut tail = b;
                    tail.text = tail.text.slice(start..tail.text.text.len());
                    out.push(tail);
                }
            }
            target.blocks = out;
        }
    }
}

/// One line of Markdown as rich text (inline styles and links).
pub fn inline_text(s: &str, code: bool) -> RichText { if code { RichText::plain(s) } else { fdl_core::api::convert::paste::md_inline(s) } }

/// Every block, cells of tables included, for `f` to change.
pub fn each_block(list: &mut [Block], f: &mut dyn FnMut(&mut Block)) {
    for b in list {
        f(b);
        if let BlockKind::Table(t) = &mut b.kind { for cell in t.rows.iter_mut().flatten() { each_block(&mut cell.blocks, f); } }
        each_block(&mut b.children, f);
    }
}

fn mention(id: String, title: String) -> Marks {
    Marks { inline: Some(fdl_core::api::convert::docxml::to_inline(InlineKind::DocLink(InlineDocLink { id, title }))), ..Default::default() }
}

/// `[[target]]` (which Markdown reads as a `quiet-wiki:` link) and links to
/// files in the library as mentions of those documents; `find` names the
/// document a target is (id, title). Wiki targets it does not know are
/// returned; other links stay links.
pub fn link_mentions(list: &mut [Block], convert: bool, find: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<String> {
    let mut missing = vec![];
    each_block(list, &mut |b| {
        if matches!(b.kind, BlockKind::Code { .. }) || !b.text.runs.iter().any(|r| r.marks.link.is_some()) { return; }
        let mut out = RichText::default();
        let mut last: Option<&str> = None;
        for (r, m) in b.text.spans() {
            let seg = &b.text.text[r];
            let target = m.link.as_deref().and_then(|l| match l.strip_prefix("quiet-wiki:") {
                Some(w) => Some((w.split('|').next().unwrap_or(w).trim().to_string(), true)),
                None if !l.contains("://") && !l.starts_with(['#', '?']) && !l.starts_with("mailto:") => Some((fdl_core::api::util::paths::percent_decode(l.trim_start_matches("./")), false)),
                None => None,
            });
            let Some((t, wiki)) = target else { last = None; out.push(seg, m.clone()); continue };
            match find(&t) {
                // Only checked: kept as the link it is.
                Some(_) if !convert => out.push(seg, m.clone()),
                // One mention for a link however its text is styled.
                Some(_) if last == m.link.as_deref() => {}
                Some((id, title)) => out.push("\u{fffc}", mention(id, title)),
                None => { if wiki && !missing.contains(&t) { missing.push(t); } out.push(seg, m.clone()); }
            }
            last = m.link.as_deref();
        }
        b.text = out;
    });
    missing
}

/// Mentions as numbered placeholders, `name` saying what each points at
/// (None: its title); `wiki_back` turns the Markdown written from them into
/// `[[name]]`, so what is read out can be written back with its links (and
/// the Markdown writer escapes nothing in the names).
pub fn mentions_as_wiki(list: &mut [Block], name: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut names = vec![];
    each_block(list, &mut |b| {
        if !b.text.text.contains('\u{fffc}') { return; }
        let mut out = RichText::default();
        for (r, m) in b.text.spans() {
            match m.inline.as_ref().and_then(|i| i.doc_link()) {
                Some(l) => for _ in b.text.text[r].chars() {
                    out.push(&format!("\u{e000}{}\u{e001}", names.len()), Marks::default());
                    names.push(name(&l.id).unwrap_or_else(|| l.title.clone()));
                },
                None => out.push(&b.text.text[r], m.clone()),
            }
        }
        b.text = out;
    });
    names
}

pub fn wiki_back(md: &str, names: &[String]) -> String {
    if names.is_empty() { return md.to_string(); }
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(a) = rest.find('\u{e000}') {
        out.push_str(&rest[..a]);
        let after = &rest[a + '\u{e000}'.len_utf8()..];
        match after.find('\u{e001}').and_then(|e| after[..e].parse::<usize>().ok().map(|k| (k, e))) {
            Some((k, e)) if k < names.len() => { out.push_str(&format!("[[{}]]", names[k])); rest = &after[e + '\u{e001}'.len_utf8()..]; }
            _ => { out.push('\u{e000}'); rest = after; }
        }
    }
    out.push_str(rest);
    out
}
