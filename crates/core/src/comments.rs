//! 评论 (docs/design/comments.md): discussion threads kept beside a
//! document's text, as Feishu keeps them. The text carries only anchors —
//! `Marks::comments` on the words a thread is about, `Block::comments` on a
//! block without such words (an image, a code block, a board …) — so they move
//! with every edit, drag and undo; a thread whose anchor is gone stays, shown
//! as 原文已删除 with the words it was about.
//!
//! Also here: anchors as text quotes (`Quote`, W3C Web Annotation's
//! TextQuoteSelector), for what cannot hold marks — a Markdown file's sidecar
//! (`comment_sidecar`) and the three-way merge, which takes anchors off, merges
//! the text and puts them back — and the three-way merge of threads.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::model::{Reply, Thread};
use crate::model::{Block, BlockId, BlockKind, Document};

/// A name to sign comments with when none is set: the account's (`USER`, `USERNAME`).
/// A reply's 回应 by emoji, in the order each was first given: who gave it.
pub fn reactions_of(r: &Reply) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    for (e, w) in &r.reactions {
        match out.iter_mut().find(|(x, _)| x == e) { Some((_, ws)) => ws.push(w.clone()), None => out.push((e.clone(), vec![w.clone()])) }
    }
    out
}

/// A 回应 as DocxXML and the CLI take it: one emoji (a grapheme, up to 16 bytes), no markup.
pub fn valid_reaction(e: &str) -> bool { !e.is_empty() && e.len() <= 16 && !e.contains(|c: char| c.is_ascii() || c.is_whitespace()) }

pub fn system_author() -> String {
    ["USER", "USERNAME", "LOGNAME"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.trim().is_empty()).unwrap_or_else(|| "我".to_string())
}

/// Whether `id` is one `new_id` could have made (what a file says is checked
/// before it goes in an attribute or a mark).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Unix ms as `2026-12-06T09:00:00.000Z`.
pub fn iso(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, ms % 1000)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `iso` read back; also a bare number of ms. None for anything else.
pub fn parse_iso(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<u64>() { return Some(n) }
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' { return None }
    let num = |r: Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 { return None }
    let rest = &s[19..];
    let (frac, zone) = match rest.strip_prefix('.') {
        Some(r) => { let n = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len()); (&r[..n], &r[n..]) }
        None => ("", rest),
    };
    let ms = if frac.is_empty() { 0 } else { format!("{frac:0<3}")[..3].parse::<i64>().ok()? };
    let off = match zone {
        "Z" | "" => 0,
        z if z.len() == 6 && (z.starts_with('+') || z.starts_with('-')) => {
            let v = z[1..3].parse::<i64>().ok()? * 3600 + z[4..6].parse::<i64>().ok()? * 60;
            if z.starts_with('-') { -v } else { v }
        }
        _ => return None,
    };
    let t = crate::time::days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + sec - off;
    u64::try_from(t * 1000 + ms).ok()
}

/// Blocks a comment anchors as a whole (`Block::comments`): those without
/// text a mark could go on. A code block's text takes no marks.
pub fn whole_block(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { .. } | BlockKind::Image { .. } | BlockKind::File(_) | BlockKind::Board(_) | BlockKind::MindMap(_)
        | BlockKind::DataTable(_) | BlockKind::Table(_) | BlockKind::Divider | BlockKind::Html(_) | BlockKind::Countdown(_))
}

/// After a block changed kind: anchors `ids` (what it had, as marks or on the
/// whole block) go where the new kind keeps them — its text's marks when it
/// takes them and has text, else the whole block.
pub fn refit(b: &mut Block, ids: &[String]) {
    if ids.is_empty() { return }
    let n = b.text.len();
    if marks_text(&b.kind) && n > 0 {
        b.comments.clear();
        b.text.update_marks(0..n, |m| ids.iter().for_each(|id| add_id(&mut m.comments, id)));
    } else {
        if b.text.runs.iter().any(|r| !r.marks.comments.is_empty()) { b.text.update_marks(0..n, |m| m.comments.clear()) }
        ids.iter().for_each(|id| add_id(&mut b.comments, id));
    }
}

/// The ids anchored on `b` itself, as marks or on the whole block.
pub fn ids_on(b: &Block) -> Vec<String> {
    let mut v = b.comments.clone();
    for r in &b.text.runs { r.marks.comments.iter().for_each(|id| add_id(&mut v, id)) }
    v
}

/// Blocks whose text takes comment marks.
pub fn marks_text(kind: &BlockKind) -> bool { kind.has_text() && !matches!(kind, BlockKind::Code { .. }) }

/// Puts `id` in a sorted id list.
pub fn add_id(ids: &mut Vec<String>, id: &str) {
    if let Err(i) = ids.binary_search_by(|x| x.as_str().cmp(id)) { ids.insert(i, id.to_string()) }
}

/// Where a thread is anchored: a range of one block's text, or (`range` None)
/// the whole block.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub id: String,
    pub block: BlockId,
    pub range: Option<Range<usize>>,
}

/// Every anchor in the document, in document order (a thread over two blocks
/// has a span in each).
pub fn spans(doc: &Document) -> Vec<Span> { spans_of(&mut |f| doc.for_each_block(f)) }

/// `spans` of the blocks `each` visits.
pub fn spans_of(each: &mut dyn FnMut(&mut dyn FnMut(&Block))) -> Vec<Span> {
    let mut out = vec![];
    each(&mut |b| {
        for id in &b.comments { out.push(Span { id: id.clone(), block: b.id, range: None }) }
        let mut open: Vec<(String, Range<usize>)> = vec![];
        for (r, m) in b.text.spans() {
            // Close what this run doesn't continue, extend what it does.
            for (id, range) in std::mem::take(&mut open) {
                if m.comments.contains(&id) { open.push((id, range.start..r.end)) } else { out.push(Span { id, block: b.id, range: Some(range) }) }
            }
            for id in &m.comments {
                if !open.iter().any(|(o, _)| o == id) { open.push((id.clone(), r.clone())) }
            }
        }
        out.extend(open.into_iter().map(|(id, range)| Span { id, block: b.id, range: Some(range) }));
    });
    out
}

/// Ids of the threads that have an anchor in the text.
pub fn anchored(doc: &Document) -> HashSet<String> {
    let mut out = HashSet::new();
    doc.for_each_block(|b| {
        out.extend(b.comments.iter().cloned());
        for r in &b.text.runs { out.extend(r.marks.comments.iter().cloned()) }
    });
    out
}

/// The words each anchored thread covers now, its blocks' parts joined by a
/// newline; a whole block reads as its text or what it is.
pub fn anchor_texts(doc: &Document) -> HashMap<String, String> {
    let by_block: HashMap<BlockId, &Block> = all_blocks(doc).into_iter().map(|b| (b.id, b)).collect();
    let mut out: HashMap<String, String> = HashMap::new();
    for s in spans(doc) {
        let Some(b) = by_block.get(&s.block) else { continue };
        let part = match &s.range {
            Some(r) => b.text.slice(r.clone()).plain_text(),
            None => block_label(b),
        };
        let e = out.entry(s.id).or_default();
        if !e.is_empty() { e.push('\n') }
        e.push_str(&part);
    }
    out
}

/// Every block in document order, table cells included (`for_each_block`, as a list).
pub fn all_blocks(doc: &Document) -> Vec<&Block> {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>) {
        for b in blocks {
            out.push(b);
            walk(&b.children, out);
            if let BlockKind::Table(t) = &b.kind { t.rows.iter().flatten().for_each(|c| walk(&c.blocks, out)) }
        }
    }
    let mut out = vec![];
    walk(&doc.blocks, &mut out);
    out
}

/// What a whole-block anchor reads as: a code block's first line, an image's
/// caption or file name, else the kind.
pub fn block_label(b: &Block) -> String {
    let short = |s: &str| s.lines().next().unwrap_or("").chars().take(80).collect::<String>();
    match &b.kind {
        BlockKind::Code { .. } => short(&b.text.text),
        BlockKind::Image { caption, src, .. } => caption.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| file_name(src)),
        BlockKind::File(f) => f.name.clone(),
        BlockKind::Board(_) => "画板".into(),
        BlockKind::MindMap(_) => "思维导图".into(),
        BlockKind::DataTable(_) => "数据表".into(),
        BlockKind::Table(_) => "表格".into(),
        BlockKind::Divider => "分割线".into(),
        BlockKind::Html(_) => "HTML".into(),
        BlockKind::Countdown(_) => "倒计时".into(),
        _ => short(&b.text.plain_text()),
    }
}

fn file_name(src: &str) -> String { src.rsplit(['/', '\\']).next().unwrap_or(src).to_string() }

/// Sets each anchored thread's `quote` to what its anchor covers now.
pub fn refresh_quotes(doc: &mut Document) {
    if doc.comments.is_empty() { return }
    let texts = anchor_texts(doc);
    for t in &mut doc.comments {
        if let Some(q) = texts.get(&t.id) && !q.is_empty() && *q != t.quote { t.quote = q.clone() }
    }
}

/// Takes the anchors of the threads `drop` says off the text.
pub fn strip(doc: &mut Document, drop: impl Fn(&str) -> bool) {
    doc.for_each_block_mut(|b| strip_block(b, &drop));
    // a block's marked words merged into the title (a selection from the title typed over) carry their ids
    if doc.title.runs.iter().any(|r| r.marks.comments.iter().any(|id| drop(id))) {
        let n = doc.title.len();
        doc.title.update_marks(0..n, |m| m.comments.retain(|id| !drop(id)));
    }
}

/// `strip` for one block and what it holds.
pub fn strip_blocks(blocks: &mut [Block], drop: &dyn Fn(&str) -> bool) {
    for b in blocks {
        strip_block(b, drop);
        strip_blocks(&mut b.children, drop);
        if let BlockKind::Table(t) = &mut b.kind {
            t.rows.iter_mut().flatten().for_each(|c| strip_blocks(&mut c.blocks, drop));
        }
    }
}

fn strip_block(b: &mut Block, drop: &dyn Fn(&str) -> bool) {
    b.comments.retain(|id| !drop(id));
    if b.text.runs.iter().any(|r| r.marks.comments.iter().any(|id| drop(id))) {
        let n = b.text.len();
        b.text.update_marks(0..n, |m| m.comments.retain(|id| !drop(id)));
    }
}

/// Threads in `doc` with an anchor neither in the text nor meant to have
/// none: 原文已删除.
pub fn detached(doc: &Document) -> HashSet<String> {
    let a = anchored(doc);
    doc.comments.iter().filter(|t| !t.whole && !a.contains(&t.id)).map(|t| t.id.clone()).collect()
}

// ------------------------------------------------------------ text quotes

/// An anchor as words instead of marks: `exact` with up to `CONTEXT`
/// characters either side, and the index of the block it began in, to choose
/// between repeats. A whole-block anchor (`whole_block`) is the block's
/// fingerprint (`fingerprint`) and its index among all blocks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub exact: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    #[serde(default)]
    pub block: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_block: bool,
}

const CONTEXT: usize = 32;

/// The text of the blocks that take marks, joined by newlines, and where each
/// block's text is in it.
struct Flat {
    text: String,
    units: Vec<(BlockId, usize)>,
}

impl Flat {
    fn of(doc: &Document) -> Flat {
        let mut f = Flat { text: String::new(), units: vec![] };
        doc.for_each_block(|b| {
            if !marks_text(&b.kind) { return }
            if !f.units.is_empty() { f.text.push('\n') }
            f.units.push((b.id, f.text.len()));
            f.text.push_str(&b.text.text);
        });
        f
    }
    fn unit_at(&self, at: usize) -> usize { self.units.partition_point(|u| u.1 <= at).saturating_sub(1) }
    /// The blocks' parts of `range`, skipping the newlines between them.
    fn parts(&self, doc_lens: &HashMap<BlockId, usize>, range: Range<usize>) -> Vec<(BlockId, Range<usize>)> {
        let mut out = vec![];
        for &(id, start) in &self.units {
            let len = doc_lens.get(&id).copied().unwrap_or(0);
            let (s, e) = (range.start.max(start), range.end.min(start + len));
            if s < e { out.push((id, s - start..e - start)) }
        }
        out
    }
}

fn tail_chars(s: &str, n: usize) -> &str {
    let k = s.char_indices().rev().nth(n.saturating_sub(1)).map_or(0, |(i, _)| i);
    if n == 0 { "" } else { &s[k..] }
}
fn head_chars(s: &str, n: usize) -> &str { &s[..s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)] }

/// A block's fingerprint for a whole-block anchor: its kind and content.
fn fingerprint(b: &Block) -> String {
    let kind = match &b.kind {
        BlockKind::Code { .. } => "code",
        BlockKind::Image { .. } => "image",
        BlockKind::File(_) => "file",
        BlockKind::Board(_) => "board",
        BlockKind::MindMap(_) => "mindmap",
        BlockKind::DataTable(_) => "datatable",
        BlockKind::Table(_) => "table",
        BlockKind::Divider => "divider",
        BlockKind::Html(_) => "html",
        BlockKind::Countdown(_) => "countdown",
        _ => "block",
    };
    let body = match &b.kind {
        BlockKind::Image { src, .. } => file_name(src),
        BlockKind::File(f) => f.name.clone(),
        BlockKind::DataTable(t) => file_name(&t.src),
        _ => head_chars(&b.text.text, 200).to_string(),
    };
    format!("{kind}:{body}")
}

/// Every anchored thread's anchor as a quote (its first whole block, or the
/// stretch from its first marked character to its last).
pub fn extract(doc: &Document) -> Vec<(String, Quote)> {
    let flat = Flat::of(doc);
    let unit_of: HashMap<BlockId, usize> = flat.units.iter().enumerate().map(|(i, u)| (u.0, i)).collect();
    let mut ranges: Vec<(String, Range<usize>)> = vec![];
    let mut wholes: Vec<(String, Quote)> = vec![];
    let mut index = 0usize;
    doc.for_each_block(|b| {
        for id in &b.comments {
            if !wholes.iter().any(|(w, _)| w == id) {
                wholes.push((id.clone(), Quote { exact: fingerprint(b), block: index, whole_block: true, ..Default::default() }));
            }
        }
        index += 1;
    });
    for s in spans(doc) {
        let (Some(r), Some(&u)) = (s.range, unit_of.get(&s.block)) else { continue };
        let base = flat.units[u].1;
        let r = base + r.start..base + r.end;
        match ranges.iter_mut().find(|(id, _)| *id == s.id) {
            Some((_, have)) => *have = have.start.min(r.start)..have.end.max(r.end),
            None => ranges.push((s.id, r)),
        }
    }
    let mut out = wholes;
    for (id, r) in ranges {
        if out.iter().any(|(w, _)| *w == id) { continue }
        out.push((id, Quote {
            exact: flat.text[r.clone()].to_string(),
            prefix: tail_chars(&flat.text[..r.start], CONTEXT).to_string(),
            suffix: head_chars(&flat.text[r.end..], CONTEXT).to_string(),
            block: flat.unit_at(r.start),
            whole_block: false,
        }));
    }
    out
}

/// Characters `a` and `b` share at their ends (`back`) or starts.
fn common(a: &str, b: &str, back: bool) -> usize {
    if back { a.chars().rev().zip(b.chars().rev()).take_while(|(x, y)| x == y).count() } else { a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count() }
}

/// Puts each quote back as marks where its words are now: the occurrence whose
/// surroundings match best, nearest its old block. Quotes whose words are gone
/// are left out (their threads show as 原文已删除). Returns the ids anchored.
pub fn apply(doc: &mut Document, quotes: &[(String, Quote)]) -> HashSet<String> {
    let mut done = HashSet::new();
    if quotes.is_empty() { return done }
    let flat = Flat::of(doc);
    let mut lens: HashMap<BlockId, usize> = HashMap::new();
    let mut blocks: Vec<(BlockId, String)> = vec![];
    doc.for_each_block(|b| {
        lens.insert(b.id, b.text.len());
        blocks.push((b.id, if whole_block(&b.kind) { fingerprint(b) } else { String::new() }));
    });
    let mut marks: Vec<(BlockId, Option<Range<usize>>, String)> = vec![];
    for (id, q) in quotes {
        if q.exact.is_empty() || !valid_id(id) { continue }
        if q.whole_block {
            let best = blocks.iter().enumerate().filter(|(_, (_, fp))| *fp == q.exact).min_by_key(|(i, _)| i.abs_diff(q.block));
            if let Some((_, (b, _))) = best { marks.push((*b, None, id.clone())); done.insert(id.clone()); }
            continue;
        }
        let mut best: Option<(i64, usize)> = None;
        for (at, _) in flat.text.match_indices(q.exact.as_str()) {
            let before = common(&flat.text[..at], &q.prefix, true) as i64;
            let after = common(&flat.text[at + q.exact.len()..], &q.suffix, false) as i64;
            let score = (before + after) * 1000 - flat.unit_at(at).abs_diff(q.block) as i64;
            if best.is_none_or(|(s, _)| score > s) { best = Some((score, at)) }
        }
        let Some((_, at)) = best else { continue };
        for (b, r) in flat.parts(&lens, at..at + q.exact.len()) { marks.push((b, Some(r), id.clone())) }
        done.insert(id.clone());
    }
    doc.for_each_block_mut(|b| {
        for (bid, r, id) in &marks {
            if *bid != b.id { continue }
            match r {
                None => add_id(&mut b.comments, id),
                Some(r) => b.text.update_marks(r.clone(), |m| add_id(&mut m.comments, id)),
            }
        }
    });
    done
}

// ------------------------------------------------------------ merging

/// Three-way merge of two versions of a document's threads (sync.md 3.2):
/// what one side added stays; a thread one side deleted goes unless the other
/// changed it; replies merge by id the same way; where both changed one field
/// differently, ours wins, except an edited reply, whose later edit wins.
pub fn merge3(base: &[Thread], ours: &[Thread], theirs: &[Thread]) -> Vec<Thread> {
    let find = |v: &[Thread], id: &str| v.iter().find(|t| t.id == id).cloned();
    let mut ids: Vec<&str> = ours.iter().map(|t| t.id.as_str()).collect();
    for t in theirs { if !ids.contains(&t.id.as_str()) { ids.push(&t.id) } }
    let mut out = vec![];
    for id in ids {
        let (b, o, t) = (find(base, id), find(ours, id), find(theirs, id));
        let kept = match (b, o, t) {
            (b, Some(o), None) => if b.as_ref() == Some(&o) { None } else { Some(o) },
            (b, None, Some(t)) => if b.as_ref() == Some(&t) { None } else { Some(t) },
            (b, Some(o), Some(t)) => Some(merge_thread(b.as_ref(), o, t)),
            (_, None, None) => None,
        };
        out.extend(kept);
    }
    out.sort_by_key(Thread::at);
    out
}

/// Three-way merge of a set kept in order: what either side added, less what either took away.
fn merge_set<T: PartialEq + Clone>(base: &[T], ours: &[T], theirs: &[T]) -> Vec<T> {
    let mut out: Vec<T> = ours.iter().filter(|x| !base.contains(x) || theirs.contains(x)).cloned().collect();
    for x in theirs { if !base.contains(x) && !out.contains(x) { out.push(x.clone()) } }
    out
}

fn pick<T: PartialEq + Clone>(b: Option<&T>, o: &T, t: &T) -> T {
    if Some(o) == b { t.clone() } else { o.clone() }
}

fn merge_thread(b: Option<&Thread>, o: Thread, t: Thread) -> Thread {
    let replies = {
        let br: &[Reply] = b.map_or(&[], |b| &b.replies);
        let find = |v: &[Reply], id: &str| v.iter().find(|r| r.id == id).cloned();
        let mut ids: Vec<&str> = o.replies.iter().map(|r| r.id.as_str()).collect();
        for r in &t.replies { if !ids.contains(&r.id.as_str()) { ids.push(&r.id) } }
        let mut out: Vec<Reply> = ids.into_iter().filter_map(|id| match (find(br, id), find(&o.replies, id), find(&t.replies, id)) {
            (b, Some(o), None) => (b.as_ref() != Some(&o)).then_some(o),
            (b, None, Some(t)) => (b.as_ref() != Some(&t)).then_some(t),
            (b, Some(o), Some(t)) => {
                let reactions = merge_set(b.as_ref().map_or(&[][..], |b| &b.reactions), &o.reactions, &t.reactions);
                let mut r = if b.as_ref() == Some(&o) { t } else if b.as_ref() == Some(&t) || o.edited >= t.edited { o } else { t };
                r.reactions = reactions;
                Some(r)
            }
            (_, None, None) => None,
        }).collect();
        out.sort_by_key(|r| r.at);
        out
    };
    Thread {
        quote: pick(b.map(|b| &b.quote), &o.quote, &t.quote),
        whole: o.whole,
        solved: pick(b.map(|b| &b.solved), &o.solved, &t.solved),
        replies,
        id: o.id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Solved, new_id};
    use crate::model::{Marks, RichText};

    fn para(s: &str) -> Block { Block::text(s) }

    fn mark(doc: &mut Document, block: usize, r: Range<usize>, id: &str) {
        doc.blocks[block].text.update_marks(r, |m| add_id(&mut m.comments, id));
    }

    #[test]
    fn iso_round_trips() {
        for ms in [0, 1_765_000_000_123, 951_782_400_000, 4_102_444_799_999] {
            assert_eq!(parse_iso(&iso(ms)), Some(ms), "{}", iso(ms));
        }
        assert_eq!(iso(1_765_015_200_000), "2025-12-06T10:00:00.000Z");
        assert_eq!(parse_iso("2025-12-06T18:00:00+08:00"), Some(1_765_015_200_000));
        assert_eq!(parse_iso("nope"), None);
    }

    #[test]
    fn ids_are_distinct_and_valid() {
        let a = new_id('c');
        assert_eq!(a.len(), 13);
        assert!(valid_id(&a) && a != new_id('c'));
        assert!(!valid_id("a b") && !valid_id(""));
    }

    #[test]
    fn spans_follow_marks_across_runs_and_blocks() {
        let mut doc = Document { blocks: vec![para("hello world"), para("second line")], ..Default::default() };
        mark(&mut doc, 0, 6..11, "c1");
        doc.blocks[0].text.update_marks(8..11, |m| m.bold = true);
        mark(&mut doc, 1, 0..6, "c1");
        mark(&mut doc, 1, 3..6, "c2");
        let s = spans(&doc);
        assert_eq!(s.iter().filter(|s| s.id == "c1").map(|s| s.range.clone().unwrap()).collect::<Vec<_>>(), [6..11, 0..6]);
        assert_eq!(anchor_texts(&doc)["c1"], "world\nsecond");
        assert_eq!(anchor_texts(&doc)["c2"], "ond");
    }

    #[test]
    fn quotes_find_their_words_again() {
        let mut doc = Document { blocks: vec![para("the cat sat on the mat"), para("the cat ran")], ..Default::default() };
        mark(&mut doc, 1, 4..7, "c1");
        mark(&mut doc, 0, 0..3, "c2");
        let q = extract(&doc);
        let mut plain = doc.clone();
        strip(&mut plain, |_| true);
        assert!(anchored(&plain).is_empty());
        // Text added before moves nothing but offsets.
        plain.blocks.insert(0, para("a new first line with the cat"));
        let got = apply(&mut plain, &q);
        assert_eq!(got.len(), 2);
        let t = anchor_texts(&plain);
        assert_eq!((t["c1"].as_str(), t["c2"].as_str()), ("cat", "the"));
        let s = spans(&plain);
        let c1 = s.iter().find(|s| s.id == "c1").unwrap();
        assert_eq!((c1.block, c1.range.clone()), (plain.blocks[2].id, Some(4..7)), "the cat that ran, not the first one");
        // Words gone: no anchor.
        let mut gone = Document { blocks: vec![para("nothing here")], ..Default::default() };
        assert!(apply(&mut gone, &q).is_empty());
    }

    #[test]
    fn strip_and_refresh() {
        let mut doc = Document { blocks: vec![para("abc def")], ..Default::default() };
        doc.comments.push(Thread::new("abc".into(), false, "me", RichText::plain("x")));
        let id = doc.comments[0].id.clone();
        mark(&mut doc, 0, 0..3, &id);
        doc.blocks[0].text.replace(1..2, &RichText { text: "ZZ".into(), runs: vec![crate::model::Run { len: 2, marks: Marks { comments: vec![id.clone()], ..Default::default() } }] });
        refresh_quotes(&mut doc);
        assert_eq!(doc.comments[0].quote, "aZZc");
        strip(&mut doc, |i| i == id);
        assert_eq!(doc.blocks[0].text.runs.len(), 1);
        assert_eq!(detached(&doc).len(), 1);
    }

    fn th(id: &str, replies: &[(&str, u64)]) -> Thread {
        Thread { id: id.into(), quote: "q".into(), whole: false, solved: None,
            replies: replies.iter().map(|(r, at)| Reply { id: (*r).into(), author: "a".into(), at: *at, edited: None, text: RichText::plain(*r), reactions: vec![] }).collect() }
    }

    #[test]
    fn reactions_merge_as_sets() {
        let mut b = th("c1", &[("r1", 1)]);
        b.replies[0].reactions = vec![("👍".into(), "a".into())];
        let (mut o, mut t) = (b.clone(), b.clone());
        o.replies[0].toggle_reaction("b", "🎉");
        t.replies[0].toggle_reaction("a", "👍");
        t.replies[0].toggle_reaction("c", "👍");
        let m = merge3(&[b], &[o], &[t]);
        assert_eq!(m[0].replies[0].reactions, vec![("🎉".to_string(), "b".to_string()), ("👍".into(), "c".into())]);
        assert_eq!(reactions_of(&m[0].replies[0]), vec![("🎉".to_string(), vec!["b".to_string()]), ("👍".into(), vec!["c".into()])]);
    }

    #[test]
    fn threads_merge_three_ways() {
        let base = vec![th("c1", &[("r1", 1)]), th("c2", &[("r2", 2)])];
        let mut ours = base.clone();
        ours[0].replies.push(th("x", &[("r3", 3)]).replies.remove(0));
        ours.push(th("c3", &[("r5", 5)]));
        let mut theirs = base.clone();
        theirs[0].replies.push(th("x", &[("r4", 4)]).replies.remove(0));
        theirs[0].solved = Some(Solved { by: "b".into(), at: 9 });
        theirs.remove(1); // deleted c2, which ours left alone
        let m = merge3(&base, &ours, &theirs);
        assert_eq!(m.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["c1", "c3"]);
        assert_eq!(m[0].replies.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r1", "r3", "r4"]);
        assert!(m[0].solved.is_some());
        // Deleted on one side, replied to on the other: kept.
        let mut replied = base.clone();
        replied[1].replies.push(th("x", &[("r6", 6)]).replies.remove(0));
        assert_eq!(merge3(&base, &replied, &theirs).len(), 2);
    }
}
