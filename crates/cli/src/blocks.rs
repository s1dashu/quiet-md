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

use fdl_core::api::doc::model::{Block, BlockId, BlockKind, Document, InlineDocLink, InlineKind, Marks, RichText, Table, TableCell};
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
/// `alt`: for a Markdown file, which keeps a picture's alt text.
pub fn from_markdown(md: &str, alt: bool) -> Vec<Block> {
    let off = fdl_core::api::convert::paste::Off { file: true, alt, ..Default::default() };
    fdl_core::api::convert::paste::markdown_to_blocks(md, off)
}

// Markdown can omit entire blocks. Compare the replacement after attachment
// recovery, including content nested in cells, before mutating the editor.
pub fn replacement_losses(old: &[&Block], new: &[Block]) -> Vec<&'static str> {
    use std::collections::BTreeMap;
    type Counts = BTreeMap<&'static str, usize>;
    fn visit(b: &Block, cell: bool, counts: &mut Counts) {
        let mut add = |kind| *counts.entry(kind).or_default() += 1;
        if b.bg.is_some() || b.text.runs.iter().any(|r| r.marks.text_color.is_some() || r.marks.bg_color.is_some()) { add("colors"); }
        use fdl_core::api::doc::model::Align;
        if b.align == Align::Justify || (!cell && b.align != Align::Left && !matches!(b.kind, BlockKind::Image { .. })) { add("align"); }
        for r in &b.text.runs {
            match r.marks.inline.as_ref().map(|o| &o.kind) {
                Some(InlineKind::Reminder(_)) => add("reminder"),
                Some(InlineKind::Button(_)) => add("button"),
                Some(InlineKind::Other { .. }) => add("inline_object"),
                _ => {}
            }
        }
        match &b.kind {
            BlockKind::Board(_) => add("board"),
            BlockKind::Countdown(_) => add("countdown"),
            BlockKind::SubPageList => add("sub_pages"),
            BlockKind::DataTable(_) => add("data_table"),
            BlockKind::Html(_) => add("html"),
            BlockKind::Grid | BlockKind::Column { .. } => add("columns"),
            BlockKind::Raw { .. } => add("raw"),
            BlockKind::Embed { .. } => add("embed"),
            BlockKind::Table(t) => {
                for c in t.rows.iter().flatten() {
                    if c.colspan > 1 || c.rowspan > 1 { *counts.entry("merged_cells").or_default() += 1; }
                    if c.bg.is_some() || c.valign.is_some() { *counts.entry("cell_format").or_default() += 1; }
                    for child in &c.blocks { visit(child, true, counts); }
                }
            }
            BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Callout { .. } | BlockKind::Quote | BlockKind::Todo { .. } if cell => add("cell_structure"),
            _ => {}
        }
        for child in &b.children { visit(child, cell, counts); }
    }
    let (mut before, mut after) = (Counts::new(), Counts::new());
    for b in old { visit(b, false, &mut before); }
    if before.is_empty() { return vec![] }
    for b in new { visit(b, false, &mut after); }
    before.into_iter().filter_map(|(k, n)| (after.get(k).copied().unwrap_or(0) < n).then_some(k)).collect()
}

/// Only links emitted by the replaced range can become attachments. Match the
/// rendered label and marks, including the URL, so edits to surrounding prose
/// and added paragraphs don't break the match. Consume each occurrence once.
pub fn keep_files(old: &[&Block], new: &mut [Block], root: &std::path::Path) -> bool {
    fn collect_tables<'a>(b: &'a Block, out: &mut Vec<&'a Table>) {
        if let BlockKind::Table(t) = &b.kind { out.push(t); }
        for child in &b.children { collect_tables(child, out); }
    }
    fn collect_tables_mut<'a>(b: &'a mut Block, out: &mut Vec<&'a mut Table>) {
        if let BlockKind::Table(t) = &mut b.kind { out.push(t); }
        for child in &mut b.children { collect_tables_mut(child, out); }
    }
    let (mut before, mut tables) = (vec![], vec![]);
    for b in old { collect_tables(b, &mut before); }
    for b in &mut *new { collect_tables_mut(b, &mut tables); }
    keep_cell_files(&before, &mut tables, root);
    keep_text_files(old, new, root);
    keep_moved_files(old, new, root)
}

// After exact matches, a link can have moved between a cell and prose
// or acquired formatting. Require the same destination AND visible name,
// and never promote an ordinary link or an extra copy of an attachment.
fn keep_moved_files(old: &[&Block], new: &mut [Block], root: &std::path::Path) -> bool {
    use fdl_core::api::doc::model::FileBlock;
    use std::collections::HashMap;
    type Key = (String, String);
    type Index = HashMap<Key, Vec<Option<FileBlock>>>;
    fn collect(b: &Block, root: &std::path::Path, out: &mut Index) {
        let mut file = |f: &FileBlock| {
            let card = Block::new(BlockKind::File(f.clone()), RichText::default());
            let t = inline_text(render_attachment(&card, root).trim_end(), false);
            if let [run] = t.runs.as_slice() && let Some(url) = &run.marks.link {
                out.entry((url.clone(), t.text)).or_default().push(Some(f.clone()));
            }
        };
        if let BlockKind::File(f) = &b.kind { file(f); }
        for run in &b.text.runs {
            if let Some(f) = run.marks.inline.as_ref().and_then(|o| o.file()) { file(f); }
        }
        for (r, m) in b.text.spans() {
            if let Some(url) = &m.link { out.entry((url.clone(), b.text.text[r].into())).or_default().push(None); }
        }
        if let BlockKind::Table(t) = &b.kind {
            for child in t.rows.iter().flatten().flat_map(|cell| &cell.blocks) { collect(child, root, out); }
        }
        for child in &b.children { collect(child, root, out); }
    }
    fn restore(b: &mut Block, files: &HashMap<Key, FileBlock>) {
        let mut edits = vec![];
        for (r, m) in b.text.spans() {
            let Some(url) = &m.link else { continue };
            let Some(f) = files.get(&(url.clone(), b.text.text[r.clone()].into())) else { continue };
            let mut marks = m.clone();
            marks.link = None;
            marks.inline = Some(fdl_core::api::convert::docxml::to_inline(InlineKind::File(f.clone())));
            let mut t = RichText::default();
            t.push("\u{fffc}", marks);
            edits.push((r, t));
        }
        for (r, t) in edits.into_iter().rev() { b.text.replace(r, &t); }
        if let BlockKind::Table(t) = &mut b.kind {
            for child in t.rows.iter_mut().flatten().flat_map(|cell| &mut cell.blocks) { restore(child, files); }
        }
        for child in &mut b.children { restore(child, files); }
    }
    let mut before = Index::new();
    for b in old { collect(b, root, &mut before); }
    if !before.values().flatten().any(Option::is_some) { return false }
    let mut after = Index::new();
    for b in new.iter() { collect(b, root, &mut after); }
    let mut files = HashMap::new();
    // A removed destination is an edit. A file becoming a plain link
    // to the same destination needs confirmation, even after a rename.
    fn totals(index: &Index) -> HashMap<String, (usize, usize)> {
        let mut counts = HashMap::new();
        for ((url, _), entries) in index {
            let (files, links) = counts.entry(url.clone()).or_insert((0, 0));
            for entry in entries {
                if entry.is_some() { *files += 1 } else { *links += 1 }
            }
        }
        counts
    }
    let original_counts = totals(&before);
    for (key, mut originals) in before {
        let Some(current) = after.get(&key) else { continue };
        if current.len() != originals.len() || !current.contains(&None) || originals.contains(&None) { continue }
        for kept in current.iter().flatten() {
            if let Some(i) = originals.iter().position(|o| o.as_ref() == Some(kept)) { originals.swap_remove(i); }
        }
        if let Some(Some(f)) = originals.first() && originals.iter().all(|o| o.as_ref() == Some(f)) {
            files.insert(key, f.clone());
        }
    }
    if !files.is_empty() {
        after.clear();
        for b in new {
            restore(b, &files);
            collect(b, root, &mut after);
        }
    }
    totals(&after).into_iter().any(|(url, (files, links))| {
        original_counts.get(&url).is_some_and(|&(f, l)| files < f && links > l)
    })
}

fn keep_text_files(old: &[&Block], new: &mut [Block], root: &std::path::Path) {
    use std::collections::{HashMap, VecDeque};
    enum Original { Card(Box<BlockKind>), Inline(RichText), Link }
    // The same file can be both a card and part of a sentence. Deleting one
    // must not consume the other occurrence.
    type Links = HashMap<(String, Marks, bool), VecDeque<Original>>;
    fn standalone(b: &Block, len: usize) -> bool {
        b.kind == BlockKind::Text && len == b.text.len() && b.children.is_empty()
    }
    fn collect(b: &Block, root: &std::path::Path, links: &mut Links) {
        let remember = |links: &mut Links, block: &Block, whole: bool, original| {
            let md = fdl_core::api::convert::markdown::clipboard(None, std::slice::from_ref(block), root, None);
            let text = inline_text(md.trim_end(), false);
            if let [run] = text.runs.as_slice() && run.marks.link.is_some() {
                links.entry((text.text, run.marks.clone(), whole)).or_default().push_back(original);
            }
        };
        if let BlockKind::File(f) = &b.kind && !f.src.is_empty() {
            remember(links, b, true, Original::Card(Box::new(b.kind.clone())));
        }
        for (r, m) in b.text.spans() {
            if let Some(InlineKind::File(f)) = m.inline.as_ref().map(|o| &o.kind) && !f.src.is_empty() {
                let whole = standalone(b, r.len());
                let part = Block::new(BlockKind::Text, b.text.slice(r));
                remember(links, &part, whole, Original::Inline(part.text.clone()));
            } else if m.link.is_some() {
                let whole = standalone(b, r.len());
                links.entry((b.text.text[r].to_owned(), m.clone(), whole)).or_default().push_back(Original::Link);
            }
        }
        for child in &b.children { collect(child, root, links); }
    }
    fn restore(b: &mut Block, links: &mut Links) {
        let mut edits = vec![];
        for (r, m) in b.text.spans() {
            if m.link.is_none() { continue }
            let key = (b.text.text[r.clone()].to_owned(), m.clone(), standalone(b, r.len()));
            match links.get_mut(&key).and_then(VecDeque::pop_front) {
                Some(Original::Card(kind)) => {
                    b.kind = *kind;
                    edits.push((r, RichText::default()));
                }
                Some(Original::Inline(text)) => edits.push((r, text)),
                _ => {}
            }
        }
        for (r, text) in edits.into_iter().rev() { b.text.replace(r, &text); }
        for child in &mut b.children { restore(child, links); }
    }
    let mut links = Links::new();
    for b in old { collect(b, root, &mut links); }
    if !links.is_empty() { for b in new { restore(b, &mut links); } }
}

// Map destination positions back to the source. A unique label can move. Keep a
// positional match for edits in place, but never reuse a source after a move.
fn positions<T: Eq + std::hash::Hash>(old: Vec<T>, new: Vec<T>) -> Vec<Option<usize>> {
    let mut result = unique_positions(&old, &new);
    fill_positions(old.len(), &mut result);
    result
}

fn unique_positions<T: Eq + std::hash::Hash>(old: &[T], new: &[T]) -> Vec<Option<usize>> {
    fn index<T: Eq + std::hash::Hash>(keys: &[T]) -> std::collections::HashMap<&T, Option<usize>> {
        let mut by_key = std::collections::HashMap::new();
        for (i, key) in keys.iter().enumerate() { by_key.entry(key).and_modify(|n| *n = None).or_insert(Some(i)); }
        by_key
    }
    let (before, after) = (index(old), index(new));
    new.iter().map(|k| after[k].and_then(|_| before.get(k).copied().flatten())).collect()
}

fn fill_positions(len: usize, result: &mut [Option<usize>]) {
    if len == result.len() {
        let mut used = vec![false; len];
        for &i in result.iter().flatten() { used[i] = true; }
        for (i, slot) in result.iter_mut().enumerate() {
            if slot.is_none() && !used[i] { *slot = Some(i); }
        }
    }
}

// Markdown writes each cell in reading order, including the contents of
// quotes, callouts and nested tables. Keep the flat case allocation-free.
fn cell_content(cell: &TableCell) -> impl Iterator<Item = &Block> {
    let mut top = cell.blocks.iter();
    let mut stack = vec![];
    std::iter::from_fn(move || {
        let b = stack.pop().or_else(|| top.next())?;
        stack.extend(b.children.iter().rev());
        if let BlockKind::Table(t) = &b.kind {
            stack.extend(t.rows.iter().flatten().rev().flat_map(|c| c.blocks.iter().rev()));
        }
        Some(b)
    })
}

fn cell_label(cell: &TableCell) -> String {
    cell.blocks.iter().map(|b| if inline_file(b) {
        b.text.spans().map(|(r, m)| m.inline.as_ref().and_then(|o| o.file()).map_or(&b.text.text[r], |f| f.name.as_str())).collect::<String>()
    } else { match &b.kind {
        BlockKind::File(f) => f.name.as_str(),
        BlockKind::Image { caption, .. } => caption.as_deref().unwrap_or(""),
        _ => b.text.text.as_str(),
    }.to_owned() }).collect::<Vec<_>>().join("\n")
}

fn headers(t: &Table) -> Vec<String> { t.rows.first().into_iter().flatten().map(cell_label).collect() }

// Rows within a column and columns within a table can move together. For
// repeated headers, use the unordered links only when unique on both sides.
fn by_headers<T: Eq + std::hash::Hash>(old: Vec<T>, new: Vec<T>, links: impl Fn(bool, usize) -> Vec<String>) -> Vec<Option<usize>> {
    let mut order = unique_positions(&old, &new);
    if order.iter().any(Option::is_none) {
        let keys = |original, i| {
            let mut paths = links(original, i);
            paths.sort_unstable();
            paths
        };
        let used: std::collections::HashSet<_> = order.iter().flatten().copied().collect();
        let a: Vec<_> = (0..old.len()).map(|i| if used.contains(&i) { vec![] } else { keys(true, i) }).collect();
        let b: Vec<_> = order.iter().enumerate().map(|(i, src)| if src.is_some() { vec![] } else { keys(false, i) }).collect();
        for ((slot, paths), source) in order.iter_mut().zip(&b).zip(unique_positions(&a, &b)) {
            if !paths.is_empty() { *slot = source; }
        }
    }
    fill_positions(old.len(), &mut order);
    order
}

fn column_positions(before: &Table, after: &Table, root: &std::path::Path) -> Vec<Option<usize>> {
    by_headers(headers(before), headers(after), |original, col| {
        let t = if original { before } else { after };
        t.rows.iter().filter_map(|row| row.get(col)).flat_map(|cell| attachment_keys(cell, root)).collect()
    })
}

/// A section may have gained paragraphs before a table. Match tables, then
/// columns by header and rows by the visible text of their shared columns.
/// A label only identifies a candidate: the link or picture itself must match.
fn inline_file(b: &Block) -> bool {
    b.text.runs.iter().any(|r| matches!(r.marks.inline.as_ref().map(|o| &o.kind), Some(InlineKind::File(_))))
}

fn keep_cell_files(old: &[&Table], new: &mut [&mut Table], root: &std::path::Path) {
    if !old.iter().flat_map(|t| t.rows.iter().flatten()).flat_map(cell_content)
        .any(|b| inline_file(b) || matches!(b.kind, BlockKind::Image { .. } | BlockKind::File(_))) { return }
    let tables = by_headers(old.iter().map(|t| headers(t)).collect(), new.iter().map(|t| headers(t)).collect(), |original, i| {
        let t = if original { old[i] } else { &*new[i] };
        t.rows.iter().flatten().flat_map(|cell| attachment_keys(cell, root)).collect()
    });
    for (source, after) in tables.into_iter().zip(new) {
        let Some(before) = source.map(|i| old[i]) else { continue };
        let cols = column_positions(before, after, root);
        let labels = |t: &Table, original: bool| t.rows.iter().map(|row| cols.iter().enumerate().filter_map(|(j, from)| {
            let i = (*from)?;
            row.get(if original { i } else { j }).map(cell_label)
        }).collect::<Vec<_>>()).collect::<Vec<_>>();
        // One cell may move while the rest of its row and column stay put.
        // Only follow a nonempty set of links unique on both sides of this table.
        let mut original = vec![];
        let old: Vec<_> = before.rows.iter().map(|row| row.iter().map(|cell| {
            let mut keys = vec![];
            for block in cell_content(cell) {
                let links = block_keys(block, root);
                original.extend(std::iter::repeat_n((cell, block), links.len()));
                keys.extend(links);
            }
            keys
        }).collect::<Vec<_>>()).collect();
        let new: Vec<_> = after.rows.iter().map(|row| row.iter()
            .map(|cell| attachment_keys(cell, root)).collect::<Vec<_>>()).collect();
        let sources: Vec<_> = before.rows.iter().flatten().collect();
        let old_keys: Vec<_> = old.iter().flatten().collect();
        let new_keys: Vec<_> = new.iter().flatten().collect();
        let moved = unique_positions(&old_keys, &new_keys);
        // A cell can split across rows, or receive files from several other
        // cells. Only follow individual links unique on both sides. Count
        // ordinary links too, so a duplicate can't inherit a file card.
        let from: Vec<_> = old_keys.iter().flat_map(|keys| keys.iter()).collect();
        let to: Vec<_> = new_keys.iter().flat_map(|keys| keys.iter()).collect();
        let mut individual = unique_positions(&from, &to).into_iter();
        let mut cells = moved.into_iter().zip(new_keys);
        let prev = labels(before, true);
        let next = labels(after, false);
        // A row may move and change its prose in the same edit. Match unique
        // attachment paths before labels, then pair any remaining edits in place.
        let a: Vec<_> = old.iter().map(|row| cols.iter().flatten().filter_map(|&i| row.get(i)).collect::<Vec<_>>()).collect();
        let b: Vec<_> = new.iter().map(|row| cols.iter().zip(row).filter_map(|(c, k)| c.map(|_| k)).collect::<Vec<_>>()).collect();
        let mut order = unique_positions(&a, &b);
        for (slot, row) in order.iter_mut().zip(&b) {
            if row.iter().all(|k| k.is_empty()) { *slot = None; }
        }
        let used: std::collections::HashSet<_> = order.iter().flatten().copied().collect();
        for (slot, candidate) in order.iter_mut().zip(unique_positions(&prev, &next)) {
            if slot.is_none() { *slot = candidate.filter(|i| !used.contains(i)); }
        }
        fill_positions(prev.len(), &mut order);
        for (r, dest) in order.into_iter().zip(&mut after.rows) {
            let row = r.and_then(|i| before.rows.get(i));
            for (j, target) in dest.iter_mut().enumerate() {
                let aligned = || cols.get(j).copied().flatten().and_then(|i| row?.get(i));
                let Some((index, keys)) = cells.next() else { continue };
                if keys.is_empty() { continue }
                let cell = index.map(|i| sources[i]).or_else(aligned);
                let mut items: Vec<_> = cell.into_iter().flat_map(cell_content).collect();
                for i in individual.by_ref().take(keys.len()).flatten() {
                    let (source, block) = original[i];
                    if cell.is_none_or(|c| !std::ptr::eq(c, source)) { items.push(block); }
                }
                if !items.is_empty() {
                    if items.iter().any(|b| inline_file(b)) {
                        keep_text_files(&items, &mut target.blocks, root);
                    }
                    keep_attachments(&items, target, root);
                    if let Some(cell) = cell { keep_wrappers(cell, target); }
                }
            }
        }
    }
}

// A plain edit beside a file need not flatten the surrounding quote.
// Rebuild only when every leaf still has a counterpart of the same kind.
fn keep_wrappers(cell: &TableCell, target: &mut TableCell) {
    if !cell.blocks.iter().any(|b| !b.children.is_empty()) { return }
    let mut blocks: Vec<_> = cell.blocks.iter().map(Block::fresh_ids).collect();
    let mut leaves = target.blocks.iter();
    let mut fits = true;
    each_block(&mut blocks, &mut |b| {
        if !fits { return }
        if !b.children.is_empty() {
            fits = b.text.is_empty() && matches!(b.kind, BlockKind::Quote | BlockKind::Callout { .. });
            return
        }
        let Some(next) = leaves.next() else { fits = false; return };
        fits = next.children.is_empty() && b.kind == next.kind
            && matches!(b.kind, BlockKind::Text | BlockKind::File(_) | BlockKind::Image { .. });
        if fits { b.text = next.text.clone(); }
    });
    if fits && leaves.next().is_none() { target.blocks = blocks; }
}

fn attachment_keys(cell: &TableCell, root: &std::path::Path) -> Vec<String> {
    cell_content(cell).flat_map(|b| block_keys(b, root)).collect()
}

fn block_keys(b: &Block, root: &std::path::Path) -> Vec<String> {
    let parsed;
    let text = match &b.kind {
        BlockKind::Image { .. } => return vec![render_attachment(b, root)],
        BlockKind::File(_) => { parsed = inline_text(render_attachment(b, root).trim_end(), false); &parsed }
        _ if inline_file(b) => { parsed = inline_text(render_attachment(b, root).trim_end(), false); &parsed }
        _ => &b.text,
    };
    text.runs.iter().filter_map(|r| r.marks.link.clone()).collect()
}

fn render_attachment(b: &Block, root: &std::path::Path) -> String {
    fdl_core::api::convert::markdown::clipboard(None, std::slice::from_ref(b), root, None)
}

fn keep_attachments(items: &[&Block], target: &mut TableCell, root: &std::path::Path) {
    let rendered = |item: &Block| render_attachment(item, root);
    let pictures: Vec<_> = items.iter().copied().filter(|b| matches!(b.kind, BlockKind::Image { .. })).collect();
    if !pictures.is_empty() {
        let mut dest: Vec<_> = target.blocks.iter_mut().filter(|b| matches!(b.kind, BlockKind::Image { .. })).collect();
        let old: Vec<_> = pictures.iter().map(|b| rendered(b)).collect();
        let new: Vec<_> = dest.iter().map(|b| rendered(b)).collect();
        for (i, (at, b)) in positions(old.iter().collect(), new.iter().collect()).into_iter().zip(&mut dest).enumerate() {
            if let Some(j) = at && old[j] == new[i] {
                b.kind = pictures[j].kind.clone();
                b.align = pictures[j].align;
            }
        }
    }
    if !items.iter().any(|b| matches!(b.kind, BlockKind::File(_))) { return }
    // A normal link on its own line can look exactly like a file card in
    // Markdown. Consume both in source order, including lines within a paragraph.
    let mut cards = vec![];
    for b in items {
        match &b.kind {
            BlockKind::File(f) if !f.src.is_empty() => {
                cards.push((inline_text(rendered(b).trim_end(), false), Some(b.kind.clone())));
            }
            BlockKind::Text if b.text.runs.iter().any(|r| r.marks.link.is_some()) => {
                let mut at = 0;
                for line in b.text.text.split('\n') {
                    let end = at + line.len();
                    let text = b.text.slice(at..end);
                    if text.runs.iter().any(|r| r.marks.link.is_some()) { cards.push((text, None)); }
                    at = end + 1;
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    for b in std::mem::take(&mut target.blocks) {
        if b.kind != BlockKind::Text { out.push(b); continue }
        let (mut start, mut at) = (0, 0);
        for line in b.text.text.split('\n') {
            let end = at + line.len();
            if let Some(i) = cards.iter().position(|(text, _)| text.text == line && *text == b.text.slice(at..end))
                && let Some(kind) = cards.remove(i).1 {
                let mut push = |kind, text| { let mut part = Block::new(kind, text); part.align = b.align; out.push(part); };
                if start < at { push(BlockKind::Text, b.text.slice(start..at - 1)); }
                push(kind, RichText::default());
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
