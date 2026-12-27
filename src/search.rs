//! 搜索 dialog: a white dialog, 540 wide until dragged by its edges, with the input row, 最近浏览 / hit
//! rows and a gray footer. Each row's extra line is its tags, the folders it is
//! in and, faint at the right, when it changed. The design's `Dialog` shell,
//! quiet row fills, monochrome page glyphs.

use crate::l10n::display_title;
use crate::store::Entry;
use crate::design::{Button, ButtonSize};
use crate::theme::{self, Theme};
use crate::ui::{TipExt, TipSide, format_visit, icon, ui_runs, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// How many documents 最近浏览 lists.
mod dialog;
pub(crate) use dialog::{SearchAsk, SearchDialog};

pub(crate) const RECENT: usize = 20;
/// Tags the search shows at most (the most used; while typing, the best matches).
pub(crate) const TAGS_SHOWN: usize = 12;
/// Tags a result's extra line shows; the rest are counted after them.
const ROW_TAGS: usize = 3;
/// Body text kept for a hit's two-line summary.
const SUMMARY_CHARS: usize = 160;
/// The summary joins its blocks with three no-break spaces.
const SUMMARY_SEP: &str = "\u{a0}\u{a0}\u{a0}";
/// What a row's text column leaves of the dialog's width: list padding 6 / 6 (the right one
/// holds the scrollbar), row padding 12 / 8, icon 24 + 10.
pub(crate) const INFO_INSET: f32 = 66.;
/// A hit row without a summary: padding 8 / 8, title 20, extra line 2 + 20.
pub(crate) const ROW_H: f32 = 58.;
/// How many further hits a result lists under its row (#467).
const MORE: usize = 3;
/// A further hit's row: padding 4 / 4, one line of 20.
pub(crate) const MORE_H: f32 = 28.;
/// Body text kept for a further hit's line.
const LINE_CHARS: usize = 120;
/// A phone's results: how many, and each row's height (a title and one line).
pub(crate) const PHONE_ROWS: usize = 200;
pub(crate) const PHONE_ROW_H: f32 = 60.;

/// Normalize `s` for search: drop invisible characters (`is_invisible`), map
/// NBSP to ASCII space, and lowercase unless `case` (#770).
fn fold_text(s: &str, case: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if fdl_core::editor::find::is_invisible(c) || c == '\r' { continue; }
        let c = if c == '\u{a0}' { ' ' } else { c };
        if case { out.push(c); } else { for l in c.to_lowercase() { out.push(l); } }
    }
    out
}

/// Clean a search query: strip invisible characters and `\r`, map NBSP to space,
/// trim whitespace, and lowercase unless `case` (#770).
pub(crate) fn clean_query(s: &str, case: bool) -> String {
    let cleaned = fold_text(s, case);
    cleaned.trim().to_string()
}

/// Fallback substring match when `hay` has invisible chars, NBSP or
/// length-changing case folds (e.g. `İ`), returning exact byte offsets in `hay`.
fn find_normalized(hay: &str, needle: &str, case: bool) -> Option<Range<usize>> {
    let fold = |c: char| if c == '\u{a0}' { ' ' } else if case { c } else { c.to_lowercase().next().unwrap_or(c) };
    let q: Vec<char> = needle.chars().filter(|&c| !fdl_core::editor::find::is_invisible(c) && c != '\r').map(fold).collect();
    if q.is_empty() { return None; }
    let chars: Vec<(usize, char)> = hay.char_indices().filter(|&(_, c)| !fdl_core::editor::find::is_invisible(c)).collect();
    if chars.len() < q.len() { return None; }
    for i in 0..=chars.len() - q.len() {
        if chars[i..i + q.len()].iter().zip(&q).all(|((_, c), k)| fold(*c) == *k) {
            let start = chars[i].0;
            let (last_off, last_ch) = chars[i + q.len() - 1];
            return Some(start..last_off + last_ch.len_utf8());
        }
    }
    None
}

/// Case-insensitive match position in `hay`, in `hay`'s own byte offsets.
pub(crate) fn find_ci(hay: &str, needle_lower: &str) -> Option<Range<usize>> {
    if needle_lower.is_empty() {
        return None;
    }
    find_folded(hay, &fold_text(hay, false), needle_lower)
}

/// [`find_ci`] with `fold_text(hay, false)` already at hand.
fn find_folded(hay: &str, lower: &str, needle_lower: &str) -> Option<Range<usize>> {
    if lower.len() == hay.len() {
        let i = lower.find(needle_lower)?;
        if hay.is_char_boundary(i) && hay.is_char_boundary(i + needle_lower.len()) {
            return Some(i..i + needle_lower.len());
        }
    }
    find_normalized(hay, needle_lower, false)
}

/// The 搜索 toggles at the right of the input row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SearchOptions {
    /// 区分大小写: the query is matched as typed, not lowercased.
    pub case: bool,
    /// 全词匹配: a match may not run on into the letters or digits around it.
    pub word: bool,
    /// 只搜标题: bodies are not searched.
    pub title_only: bool,
    /// 搜索范围 (#744): only the top-level folder in front, not every one in the sidebar.
    pub here: bool,
}

/// A letter, digit or `_` that 全词匹配 won't cut through. CJK ideographs,
/// kana and Hangul are written without spaces, so each stands alone.
fn wordy(c: char) -> bool {
    (c.is_alphanumeric() || c == '_') && !matches!(c as u32, 0x3040..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0x20000..=0x2fa1f | 0x30000..=0x3ffff)
}

/// `m` (a match of `q`) is a whole word of `hay`: a word character at
/// either end of `q` doesn't continue into one outside.
pub(crate) fn whole(hay: &str, m: &Range<usize>, q: &str) -> bool {
    let joins = |inner: Option<char>, outer: Option<char>| inner.is_some_and(wordy) && outer.is_some_and(wordy);
    !joins(q.chars().next(), hay[..m.start].chars().next_back()) && !joins(q.chars().next_back(), hay[m.end..].chars().next())
}

/// The first match of `q` in `hay` at or after `from`, under `o`, in `hay`'s
/// byte offsets. `lower` is `hay.to_lowercase()` (unused with `o.case`); `q`
/// is lowercase unless `o.case`.
fn find_opt(hay: &str, lower: &str, q: &str, o: SearchOptions, mut from: usize) -> Option<Range<usize>> {
    if q.is_empty() {
        return None;
    }
    loop {
        let r = if o.case {
            if hay[from..].contains(|c| fdl_core::editor::find::is_invisible(c) || c == '\u{a0}') {
                find_normalized(&hay[from..], q, true)
            } else {
                hay[from..].find(q).map(|i| i..i + q.len())
            }
        } else if lower.len() == hay.len() && lower.is_char_boundary(from) {
            find_folded(&hay[from..], &lower[from..], q)
        } else {
            find_ci(&hay[from..], q)
        }?;
        let m = from + r.start..from + r.end;
        if !o.word || whole(hay, &m, q) {
            return Some(m);
        }
        from = m.start + hay[m.start..].chars().next().map_or(1, char::len_utf8);
    }
}

/// The query's terms (#467): words set apart by spaces are each to be found,
/// anywhere in the document; text written without them (CJK) is one term.
/// A `key:value` word is not one of them: it narrows by 属性, not by text.
fn terms(q: &str) -> Vec<&str> {
    let mut ts: Vec<&str> = vec![];
    for t in q.split_whitespace() { if tag_term(t).is_none() && prop_filter(t).is_none() && !ts.contains(&t) { ts.push(t) } }
    ts
}

/// A term naming a tag (`tag:读书`, `#读书`): the tag. Such terms filter by the
/// pages' tags (`Entry::tags`) instead of matching words.
fn tag_term(t: &str) -> Option<&str> {
    t.strip_prefix("tag:").or_else(|| t.strip_prefix('#')).map(|g| g.trim_start_matches('#')).filter(|g| !g.is_empty())
}

/// `tags` has `t` (lowercase), or a tag nested under it (`读书/科幻` for `读书`).
/// The tag being typed at the end of `raw` (the field's text): its last word after `#` or
/// `tag:`, maybe empty. None once a space follows it.
pub(crate) fn tag_prefix(raw: &str) -> Option<&str> {
    if raw.ends_with(char::is_whitespace) { return None }
    let last = raw.rsplit(char::is_whitespace).next()?;
    last.strip_prefix("tag:").or_else(|| last.strip_prefix('#'))
}

/// The library's tags, each with how many pages carry it (ones a nested tag `a/b` counts under
/// `a/b` alone), most used first; a tag differing only in case is one.
pub(crate) fn tag_counts<'a>(tags: impl Iterator<Item = &'a [String]>) -> Vec<(String, usize)> {
    let mut by: std::collections::HashMap<String, (String, usize)> = std::collections::HashMap::new();
    for ts in tags { for t in ts { by.entry(t.to_lowercase()).or_insert_with(|| (t.clone(), 0)).1 += 1 } }
    let mut v: Vec<(String, usize)> = by.into_values().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

/// The tags `p` (typed after `#`) completes to: those starting with it, then those holding it.
pub(crate) fn tag_matches(counts: &[(String, usize)], p: &str) -> Vec<(String, usize)> {
    let p = p.to_lowercase();
    let (mut a, mut b) = (vec![], vec![]);
    for (t, n) in counts {
        let l = t.to_lowercase();
        if l == p { continue }
        if l.starts_with(&p) { a.push((t.clone(), *n)) } else if l.contains(&p) { b.push((t.clone(), *n)) }
    }
    a.extend(b);
    a
}

/// `raw` with the tag being typed (`tag_prefix`) replaced by `tag:<t>` and a space.
pub(crate) fn complete_tag(raw: &str, t: &str) -> String {
    let cut = raw.rfind(char::is_whitespace).map_or(0, |i| i + raw[i..].chars().next().map_or(1, char::len_utf8));
    format!("{}tag:{t} ", &raw[..cut])
}

/// One chip of the 标签 line (#592): the tag it searches for, what it reads (the last part of a
/// nested tag under the one being looked through), how many pages carry it or a tag under it, and
/// whether tags are nested under it (it then leads on to them).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TagChip { pub(crate) tag: String, pub(crate) label: String, pub(crate) n: usize, pub(crate) nested: bool }

/// The tags one level under `parent` (`None`: the top level), as chips: `读书/科幻` and `读书/历史/宋`
/// are `科幻` and `历史` under `读书`, each page counted once however many tags it has there; most
/// pages first. A tag differing only in case is one, written as first seen.
pub(crate) fn tag_level<'a>(tags: impl Iterator<Item = &'a [String]>, parent: Option<&str>) -> Vec<TagChip> {
    let parent = parent.map(str::to_lowercase);
    let mut by: std::collections::HashMap<String, TagChip> = std::collections::HashMap::new();
    for ts in tags {
        let mut seen: Vec<String> = vec![];
        for t in ts {
            let rest = match &parent {
                None => t.as_str(),
                Some(p) => match t.get(p.len()..).filter(|_| t.get(..p.len()).is_some_and(|h| h.to_lowercase() == *p)).and_then(|r| r.strip_prefix('/')) { Some(r) => r, None => continue },
            };
            let (label, deeper) = match rest.split_once('/') { Some((a, _)) => (a, true), None => (rest, false) };
            if label.is_empty() { continue }
            let tag = format!("{}{label}", t.get(..t.len() - rest.len()).unwrap_or(""));
            let key = tag.to_lowercase();
            let c = by.entry(key.clone()).or_insert_with(|| TagChip { tag, label: label.to_string(), n: 0, nested: false });
            c.nested |= deeper;
            if !seen.contains(&key) { c.n += 1; seen.push(key) }
        }
    }
    let mut v: Vec<TagChip> = by.into_values().collect();
    v.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
    v
}

/// The tag the search was narrowed to last (`… tag:读书 `, a space after it): the 标签 line shows
/// what is nested under it.
pub(crate) fn last_tag(raw: &str) -> Option<&str> {
    if !raw.ends_with(char::is_whitespace) { return None }
    tag_term(raw.split_whitespace().next_back()?)
}

/// `raw` with its last term (a tag, `last_tag`) made `tag:<t>`; with `t` empty, the term dropped.
pub(crate) fn swap_last_tag(raw: &str, t: &str) -> String {
    let head = raw.trim_end();
    let head = head.rfind(char::is_whitespace).map_or("", |i| &head[..i]).trim_end();
    match (head.is_empty(), t.is_empty()) {
        (true, true) => String::new(),
        (true, false) => format!("tag:{t} "),
        (false, true) => format!("{head} "),
        (false, false) => format!("{head} tag:{t} "),
    }
}

fn has_tag(tags: &[String], t: &str) -> bool {
    tags.iter().any(|g| { let g = g.to_lowercase(); g == t || g.strip_prefix(t).is_some_and(|r| r.starts_with('/')) })
}

thread_local! {
    /// The 属性 names the library's pages use, lowercased and sorted (`SearchCache::sync`).
    /// Those of the search last run (`SearchCache::rows`; the search runs on the main thread).
    static PROP_KEYS: std::cell::RefCell<std::rc::Rc<Vec<String>>> = std::cell::RefCell::new(Default::default());
}

/// `word` as a 属性 filter, if it is one: a name some page in the library uses
/// as a 属性 (whatever its case), a `:`, and a value that is not a URL's
/// `//rest` — `tags:work/a` and `状态:在读` are filters, while `https://a.b`,
/// `10:30` or `TODO:fix` (no page has a `10` or `todo` property) are text as they were.
fn prop_filter(word: &str) -> Option<(&str, &str)> {
    let (key, value) = word.split_once(':')?;
    if key.is_empty() || value.is_empty() || value.starts_with("//") { return None }
    PROP_KEYS.with(|k| k.borrow().binary_search(&key.to_lowercase()).is_ok()).then_some((key, value))
}

/// The 属性 filters of `q`, each key and value lowercased once. A `tag:` word is
/// [`tag_term`]'s, the tag filter, not a property named `tag`.
fn prop_filters(q: &str) -> Vec<(String, String)> {
    q.split_whitespace().filter(|w| tag_term(w).is_none()).filter_map(prop_filter).map(|(key, value)| (key.to_lowercase(), value.to_lowercase())).collect()
}

/// A page's 属性 as [`props_match`] reads them: each key and the texts it
/// holds, lowercased. Parsed once, not on every keystroke (#332).
fn fold_props(src: &str) -> Vec<(String, Vec<String>)> {
    fdl_core::props::parse(src)
        .into_iter()
        .map(|p| (p.key.to_lowercase(), p.value.items().into_iter().chain(std::iter::once(p.value.display())).map(|t| t.to_lowercase()).collect()))
        .collect()
}

/// Whether a page's folded 属性 answer every filter: a key is found whatever
/// the case it was written in, and the value is part of the property's text or
/// of one of a list's items.
fn props_match(fields: &[(String, Vec<String>)], filters: &[(String, String)]) -> bool {
    filters.iter().all(|(key, value)| {
        fields.iter().filter(|(k, _)| k == key).any(|(_, texts)| texts.iter().any(|t| t.contains(value.as_str())))
    })
}

/// [`find_opt`] for whichever term of `q` comes first (the longer at a tie).
fn find_any(hay: &str, lower: &str, q: &str, o: SearchOptions, from: usize) -> Option<Range<usize>> {
    terms(q).into_iter().filter_map(|t| find_opt(hay, lower, t, o, from)).min_by_key(|m| (m.start, std::cmp::Reverse(m.end)))
}

/// Every term of `q` is in `hay`.
fn has_all(hay: &str, lower: &str, q: &str, o: SearchOptions) -> bool {
    let ts = terms(q);
    !ts.is_empty() && ts.into_iter().all(|t| find_opt(hay, lower, t, o, 0).is_some())
}

/// Every match of a term of `q` in `hay`, in order, none overlapping.
pub(crate) fn find_all(hay: &str, q: &str, o: SearchOptions) -> Vec<Range<usize>> {
    let lower = if o.case { String::new() } else { fold_text(hay, false) };
    let mut out = vec![];
    let mut at = 0;
    while let Some(m) = find_any(hay, &lower, q, o, at) {
        at = m.end;
        out.push(m);
    }
    out
}

/// Where a result's further hits are (#467): in `body`, the first hit on
/// each of up to `MORE` lines after the line of its first hit.
fn more_hits(body: &str, lower: &str, q: &str, o: SearchOptions) -> Vec<usize> {
    let mut out = vec![];
    let Some(mut m) = find_any(body, lower, q, o, 0) else { return out };
    while out.len() < MORE {
        let Some(nl) = body[m.end..].find('\n') else { break };
        let Some(next) = find_any(body, lower, q, o, m.end + nl + 1) else { break };
        out.push(next.start);
        m = next;
    }
    out
}

/// A further hit's line: its body line from about 16 characters before the
/// hit at `at`, with the hits in it.
pub(crate) fn hit_line(body: &str, at: usize, q: &str, o: SearchOptions) -> (String, Vec<Range<usize>>) {
    let start = body[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = body[at..].find('\n').map_or(body.len(), |i| at + i);
    let before: Vec<usize> = body[start..at].char_indices().map(|(i, _)| start + i).collect();
    let cut = if before.len() > 16 { before[before.len() - 16] } else { start };
    let mut text = String::from(if cut > start { "…" } else { "" });
    text.extend(body[cut..end].trim_end().chars().take(LINE_CHARS));
    let hits = find_all(&text, q, o);
    (text, hits)
}

/// Where the editor finds the body hit at `at` (#467): its text lowercased,
/// the body line it is on, and how many hits of that text (as the editor
/// finds them, without regard to case) come before it on lines reading the same.
pub(crate) fn hit_anchor(body: &str, at: usize, q: &str, o: SearchOptions) -> Option<(String, String, usize)> {
    let lower = if o.case { String::new() } else { fold_text(body, false) };
    let m = find_any(body, &lower, q, o, at)?;
    let term = body[m.clone()].to_lowercase();
    let start = body[..m.start].rfind('\n').map_or(0, |i| i + 1);
    let end = body[m.start..].find('\n').map_or(body.len(), |i| m.start + i);
    let line = &body[start..end];
    let count = |s: &str| fdl_core::editor::find::find_in(&fdl_core::model::RichText::plain(s), &term).len();
    let nth = body[..start].split('\n').filter(|l| *l == line).map(count).sum::<usize>() + count(&line[..m.start - start]);
    Some((term, line.to_string(), nth))
}

/// Body text from the block holding the first match, with about 16
/// characters of context before it and the following blocks after it.
pub(crate) fn snippet(body: &str, q: &str, o: SearchOptions) -> Option<(String, Vec<Range<usize>>)> {
    if q.is_empty() || o.title_only {
        return None;
    }
    snippet_folded(body, &if o.case { String::new() } else { fold_text(body, false) }, q, o)
}

/// [`snippet`] with `body.to_lowercase()` already at hand.
pub(crate) fn snippet_folded(body: &str, lower: &str, q: &str, o: SearchOptions) -> Option<(String, Vec<Range<usize>>)> {
    let text = snippet_text(body, lower, q, o)?;
    let hits = find_all(&text, q, o);
    Some((text, hits))
}

/// [`snippet_folded`]'s text without the hits; none under 只搜标题.
pub(crate) fn snippet_text(body: &str, lower: &str, q: &str, o: SearchOptions) -> Option<String> {
    if q.is_empty() || o.title_only {
        return None;
    }
    let m = find_any(body, lower, q, o, 0)?;
    let line_start = body[..m.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before: Vec<(usize, char)> = body[line_start..m.start].char_indices().collect();
    let cut = if before.len() > 16 { line_start + before[before.len() - 16].0 } else { line_start };
    let mut text = String::from(if cut > line_start { "…" } else { "" });
    let mut chars = 0;
    for line in body[cut..].lines().map(str::trim_end).filter(|l| !l.trim().is_empty()) {
        if !text.is_empty() && text != "…" {
            text.push_str(SUMMARY_SEP);
        }
        for ch in line.chars() {
            text.push(ch);
            chars += 1;
            if chars >= SUMMARY_CHARS {
                break;
            }
        }
        if chars >= SUMMARY_CHARS {
            break;
        }
    }
    Some(text)
}

/// The summary as two lines at most, ending in "…" when cut. GPUI's own
/// `line_clamp` truncates at twice the width, ignoring wrap leftovers.
pub(crate) fn summary_text(text: String, mut hits: Vec<Range<usize>>, width: f32, window: &Window) -> StyledText {
    let style = summary_style(window);
    let lines = |s: &str| summary_lines(s, &style, &[], width, window);
    let text = if lines(&text) <= 2 {
        text
    } else {
        let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let (mut lo, mut hi) = (0, ends.len());
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if lines(&format!("{}…", &text[..ends[mid]])) <= 2 { lo = mid } else { hi = mid }
        }
        let cut = ends[lo];
        hits.retain(|r| r.end <= cut);
        format!("{}…", &text[..cut])
    };
    let runs = ui_runs(&text, &style, &hits, crate::design::color::foreground());
    StyledText::new(text).with_runs(runs)
}

pub(crate) fn summary_style(window: &Window) -> TextStyle {
    let mut style = window.text_style();
    style.font_family = theme::ui_family().into();
    style.font_size = px(12.).into();
    style.color = Theme::text_caption();
    style
}

/// How many lines `s`, with `hits` in the link colour, wraps to in a summary `width` wide.
pub(crate) fn summary_lines(s: &str, style: &TextStyle, hits: &[Range<usize>], width: f32, window: &Window) -> usize {
    window
        .text_system()
        .shape_text(s.to_string().into(), px(12.), &ui_runs(s, style, hits, crate::design::color::foreground()), Some(px(width)), None)
        .map(|ls| ls.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>())
        .unwrap_or(1)
}

/// Whether `a` is `b` or reads the same (a new allocation of the same text).
pub(crate) fn same(a: &Arc<str>, b: &Arc<str>) -> bool { Arc::ptr_eq(a, b) || a == b }

/// [`same`] for the 属性 a page may not have.
fn same_props(a: &Option<Arc<str>>, b: &Option<Arc<str>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// A library document's title and body, lowercased once (`None` when that
/// changes nothing): lowercasing all of them on every keystroke, several
/// times a frame, made typing in 搜索 lag on big libraries (#332).
pub(crate) struct Folded {
    id: String,
    title: String,
    pub(crate) body: Arc<str>,
    title_l: Option<String>,
    body_l: Option<Box<str>>,
    /// The title in 拼音, where it has Chinese (#563).
    spelling: Option<fdl_core::spell::Spelling>,
    /// Its tags and 属性 aliases (an alias is found as the title is).
    tags: Vec<String>,
    aliases: Vec<String>,
    /// Its 属性 as written, to tell when [`Self::props`] is out of date.
    props_src: Option<Arc<str>>,
    /// Its 属性, folded: parsed once here rather than on every keystroke.
    props: Arc<[(String, Vec<String>)]>,
}

impl Folded {
    fn new(e: &Entry) -> Self {
        let title_l = fold_text(&e.title, false);
        let body_l = fold_text(&e.body, false);
        Folded {
            id: e.id.clone(),
            title: e.title.clone(),
            body: e.body.clone(),
            title_l: (title_l != e.title).then_some(title_l),
            body_l: (*body_l != *e.body).then(|| body_l.into()),
            spelling: fdl_core::spell::spelling(&e.title),
            tags: e.tags.clone(),
            aliases: e.aliases.clone(),
            props_src: e.props.clone(),
            props: e.props.as_deref().map(fold_props).unwrap_or_default().into(),
        }
    }
    fn title_l(&self) -> &str { self.title_l.as_deref().unwrap_or(&self.title) }
    pub(crate) fn body_l(&self) -> &str { self.body_l.as_deref().unwrap_or(&self.body) }
    /// Still describes `e`'s text.
    pub(crate) fn holds(&self, e: &Entry) -> bool {
        self.id == e.id && self.title == e.title && self.tags == e.tags && self.aliases == e.aliases && same(&self.body, &e.body) && same_props(&self.props_src, &e.props)
    }
}

/// The search index: [`Folded`] copies aligned with `Workspace::entries`,
/// checked against them on each use (they are replaced in many places), and
/// the last query's hits with their row heights.
#[derive(Default)]
pub(crate) struct SearchCache {
    pub(crate) docs: Vec<Folded>,
    /// Bumped whenever `docs` changes; older hits are stale.
    generation: u64,
    pub(crate) hits: Option<Hits>,
    /// The toggles in effect.
    pub(crate) options: SearchOptions,
    /// Advances of printable ASCII in the summary font (界面字体), for [`min_width`].
    pub(crate) ascii: Option<(&'static str, [f32; 128])>,
    /// The 属性 names its pages use, lowercased and sorted: handed to `PROP_KEYS` for its queries.
    prop_keys: std::rc::Rc<Vec<String>>,
}

pub(crate) struct Hits {
    generation: u64,
    q: String,
    options: SearchOptions,
    /// Indices into the entries: title hits, then body hits, each in list order.
    pub(crate) rows: Vec<usize>,
    /// What the list shows: each row's entry, then its further hits (#467)
    /// as body offsets ([`more_hits`]).
    pub(crate) items: Vec<(usize, Option<usize>)>,
    /// The entries left out as twins of others (`SharedStore::twins`).
    twins: Vec<bool>,
    /// Each item's height, in the 界面字体 and the text column's width it was measured in.
    pub(crate) heights: Option<(&'static str, f32, Vec<f32>)>,
}

impl SearchCache {
    fn sync(&mut self, entries: &[Entry]) {
        if self.docs.len() == entries.len() && self.docs.iter().zip(entries).all(|(d, e)| d.holds(e)) {
            // Same text in a new allocation: keep the new one so the next check is a pointer compare.
            for (d, e) in self.docs.iter_mut().zip(entries) { d.body = e.body.clone(); d.props_src = e.props.clone(); }
            return;
        }
        let mut old: HashMap<String, Folded> = std::mem::take(&mut self.docs).into_iter().map(|d| (d.id.clone(), d)).collect();
        self.docs = entries
            .iter()
            .map(|e| match old.remove(&e.id) {
                Some(d) if d.holds(e) => Folded { body: e.body.clone(), props_src: e.props.clone(), ..d },
                _ => Folded::new(e),
            })
            .collect();
        let mut keys: Vec<String> = self.docs.iter().flat_map(|d| d.props.iter().map(|(k, _)| k.clone())).collect();
        keys.sort_unstable();
        keys.dedup();
        self.prop_keys = keys.into();
        self.generation += 1;
    }

    /// The hits for `q` (not empty; lowercase unless 区分大小写) among `entries`, but `twins`.
    pub(crate) fn rows(&mut self, entries: &[Entry], q: &str, twins: Vec<bool>) -> &mut Hits {
        self.sync(entries);
        PROP_KEYS.with(|k| *k.borrow_mut() = self.prop_keys.clone());
        let o = self.options;
        if !matches!(&self.hits, Some(h) if h.generation == self.generation && h.q == q && h.options == o && h.twins == twins) {
            // `key:value` words narrow by 属性; `terms` leaves them out of the text.
            let filters = prop_filters(q);
            let plain = SearchOptions { here: false, ..o } == SearchOptions::default();
            let ts = terms(q);
            let tags: Vec<String> = q.split_whitespace().filter_map(tag_term).map(str::to_lowercase).collect();
            let hit = |text: &str, lower: &str, t: &str| if plain { lower.contains(t) } else { find_opt(text, lower, t, o, 0).is_some() };
            let (mut rows, mut body) = (vec![], vec![]);
            let mut in_title = vec![false; ts.len()];
            for (i, d) in self.docs.iter().enumerate() {
                // A folder with a 正文 is found as that document (#357), not twice.
                if entries[i].note.is_some() || twins[i] { continue; }
                // `tag:读书`: only pages with that tag; with nothing else asked, all of them.
                if !tags.iter().all(|t| has_tag(&d.tags, t)) { continue; }
                if !filters.is_empty() && !props_match(&d.props, &filters) { continue; }
                if ts.is_empty() { rows.push(i); continue; }
                // Every term, each in the title or the body (#467).
                // A Chinese title by its 拼音 too, where case doesn't count, from two letters on (one would find most titles) (#563).
                for (k, t) in ts.iter().enumerate() { in_title[k] = hit(&d.title, d.title_l(), t) || !o.case && t.len() > 1 && d.spelling.as_ref().is_some_and(|s| s.finds(t))
                    || d.aliases.iter().any(|a| hit(a, &a.to_lowercase(), t)) }
                if in_title.iter().all(|&b| b) {
                    rows.push(i)
                } else if !o.title_only && ts.iter().zip(&in_title).all(|(t, &b)| b || hit(&d.body, d.body_l(), t)) {
                    body.push(i)
                }
            }
            rows.extend(body);
            let mut items = Vec::with_capacity(rows.len());
            for &i in &rows {
                items.push((i, None));
                if !o.title_only { let d = &self.docs[i]; items.extend(more_hits(&d.body, d.body_l(), q, o).into_iter().map(|at| (i, Some(at)))) }
            }
            self.hits = Some(Hits { generation: self.generation, q: q.into(), options: o, rows, items, twins, heights: None });
        }
        self.hits.as_mut().unwrap()
    }
}

/// A lower bound for the summary width of `s`: ASCII at 90% of its advance
/// (cached in `ascii`), CJK ideographs, kana and Hangul at 80% of the em,
/// the rest 0.
pub(crate) fn min_width(ascii: &mut Option<(&'static str, [f32; 128])>, s: &str, style: &TextStyle, window: &Window) -> f32 {
    let family = theme::ui_family();
    if ascii.as_ref().is_none_or(|(f, _)| *f != family) {
        let ts = window.text_system();
        let font = ts.resolve_font(&style.font());
        *ascii = Some((family, std::array::from_fn(|c| match c as u8 {
            b' '..=b'~' => ts.advance(font, px(12.), c as u8 as char).map(|s| f32::from(s.width)).unwrap_or(0.),
            _ => 0.,
        })));
    }
    let adv = &ascii.as_ref().unwrap().1;
    s.chars()
        .map(|c| match c as u32 {
            c @ 0..128 => adv[c as usize] * 0.9,
            0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7a3 => 12. * 0.8,
            _ => 0.,
        })
        .sum()
}

/// `e` is a result for `q` through its body, not its title alone (see `SearchCache::rows`).
pub(crate) fn body_hit(e: &Entry, q: &str, o: SearchOptions) -> bool {
    !q.is_empty() && !o.title_only && !has_all(&e.title, &if o.case { String::new() } else { e.title.to_lowercase() }, q, o)
}

/// The glyph of a file titled by its name: Markdown, a PDF, code, a 画板; else a page.
pub(crate) fn file_glyph(m: &crate::store::Meta) -> &'static str {
    match m.kind {
        crate::doc_kind::DocKind::Board => "board",
        crate::doc_kind::DocKind::MindMap => "mindmap",
        crate::doc_kind::DocKind::Table => "doc-table",
        _ if m.markdown => "doc-md",
        _ if m.pdf() => "doc-pdf",
        _ if m.code() => "doc-code",
        _ => "doc",
    }
}

/// A folder's icon by its kind: a 图库, a 卡片笔记夹, a folder.
pub(crate) fn folder_glyph(m: &crate::store::Meta) -> &'static str {
    if m.is_gallery() { "folder-image" } else if m.wall { "view-masonry" } else { "folder" }
}

/// A result's icon: the page's emoji, or the page glyph.
pub(crate) fn entry_icon(e: &Entry) -> Div {
    match &e.icon {
        _ if e.meta.named_by_file() => doc_icon_named(file_glyph(&e.meta)),
        // a folder (a top-level one too) has the sidebar's folder glyph, not a page's
        None if (e.meta.folder.is_some() && e.note.is_none()) || crate::shared_store::top_of_row(&e.id).is_some() => doc_icon_named(folder_glyph(&e.meta)),
        Some(em) => div().flex_none().size(px(24.)).mr(px(10.)).flex().items_center().justify_center().text_size(px(20.)).child(em.clone()),
        None => doc_icon(),
    }
}

/// A page without an emoji: the monochrome page glyph (the sidebar's), in
/// a 24 slot.
pub(crate) fn doc_icon() -> Div { doc_icon_named("doc") }

/// A page glyph by name (`doc`, `doc-md` for a Markdown file), in a 24 slot.
pub(crate) fn doc_icon_named(name: &str) -> Div {
    div()
        .flex_none()
        .size(px(24.))
        .mr(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, 18., Theme::icon()))
}

/// A text-glyph toggle of the input row, as 文档内查找's `.*`: a small ghost
/// button, selected while on.
pub(crate) fn option_toggle(id: &'static str, glyph: &'static str, underline: bool, on: bool, tip: &'static str) -> Button {
    Button::ghost(id).sized(ButtonSize::Xs).selected(on).w(px(24.)).font_weight(FontWeight::SEMIBOLD)
        .when(underline, |d| d.underline()).label(glyph).tip_label(tip.into(), TipSide::Below)
}

/// One `·`-separated part of a row's extra line.
fn extra_segment(glyph: Option<&'static str>, text: String) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .children(glyph.map(|g| icon(g, 12., Theme::icon_muted()).mr(px(4.))))
        .child(ui_text(text))
}

/// The document's tags a result row shows: the first `ROW_TAGS` of them (a tag differing only in
/// case is one), and how many it leaves out.
fn row_tags(tags: &[String]) -> (Vec<&str>, usize) {
    let mut all: Vec<&String> = vec![];
    for t in tags { if !all.iter().any(|s| s.to_lowercase() == t.to_lowercase()) { all.push(t) } }
    let rest = all.len().saturating_sub(ROW_TAGS);
    (all.into_iter().take(ROW_TAGS).map(String::as_str).collect(), rest)
}

/// A result's extra line: the document's tags, the folders it is in ("工作 › 招商", `entries::path_line`)
/// and, faint at the right, when it was last changed (else opened). The path, not the times, is what tells two
/// results apart (group report, 2026-12-12: 所有者 and two times took the line).
pub(crate) fn extra_line(e: &Entry, path: String) -> Div {
    // a row with no modified time (a folder never written) says when it was opened, never 1970 (#624)
    let when = if e.meta.modified > 0 { Some(e.meta.modified) } else if e.meta.opened > 0 { Some(e.meta.opened) } else { None };
    let extra = (!path.is_empty()).then(|| extra_segment(Some("folder"), path).flex_shrink_1().min_w_0().overflow_hidden());
    div()
        .mt(px(2.))
        .h(px(20.))
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(12.))
        .line_height(px(20.))
        .text_color(Theme::text_caption())
        // Ahead of the text, which is what gives way when the line runs out of room.
        .children((!e.tags.is_empty()).then(|| {
            let (shown, rest) = row_tags(&e.tags);
            div().flex_none().flex().items_center().gap(px(4.)).mr(px(6.))
                // A long tag is cut rather than pushing the times off the line.
                .children(shown.into_iter().map(|t| crate::design::Badge::chip(format!("#{t}"), crate::editor::props::slot(t)).max_w(px(120.))))
                .children((rest > 0).then(|| div().flex_none().child(format!("+{rest}"))))
        }))
        .children(extra)
        .child(div().flex_1().min_w(px(8.)))
        .children(when.map(|t| div().flex_none().text_color(Theme::text_placeholder()).child(ui_text(format_visit(t)))))
}

/// A result's title (13pt semibold, hits in the link colour), summary and extra line.
pub(crate) fn result_info(e: &Entry, path: String, q: &str, o: SearchOptions, summary: Option<(String, Vec<Range<usize>>)>, width: f32, window: &Window) -> Div {
    let title = display_title(&e.title);
    let title_hits = find_all(&title, q, o);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .text_size(px(13.))
                .line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Theme::text())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(ui_text(title).hits(title_hits, crate::design::color::foreground())),
        )
        .children(summary.map(|(text, hits)| div().text_size(px(12.)).line_height(px(20.)).child(summary_text(text, hits, width, window))))
        .child(extra_line(e, path))
}

#[cfg(test)]
mod tests {
    use super::{SearchCache, SearchOptions, TagChip, body_hit, clean_query, find_all, hit_anchor, hit_line, last_tag, more_hits, snippet, complete_tag, row_tags, swap_last_tag, tag_counts, tag_level, tag_matches, tag_prefix, terms};
    use crate::store::Entry;

    fn entry(id: &str, title: &str, body: &str) -> Entry {
        Entry { id: id.into(), meta: Default::default(), title: title.into(), icon: None, body: body.into(), props: None, reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    /// A page with 属性.
    fn page(id: &str, title: &str, body: &str, props: &str) -> Entry {
        Entry { props: Some(props.into()), ..entry(id, title, body) }
    }

    /// The pre-#332 ranking: lowercase each title, then each body.
    fn reference(entries: &[Entry], q: &str) -> Vec<usize> {
        let mut hits: Vec<(u8, usize)> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                if e.title.to_lowercase().contains(q) { Some((0, i)) } else if e.body.to_lowercase().contains(q) { Some((1, i)) } else { None }
            })
            .collect();
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, i)| i).collect()
    }

    #[test]
    fn chinese_titles_are_found_by_pinyin() {
        let entries = vec![entry("a", "读书笔记", ""), entry("b", "Notes", "dsbj"), entry("c", "笔记 2026", "")];
        let mut cache = SearchCache::default();
        let rows = |cache: &mut SearchCache, q: &str| cache.rows(&entries, q, vec![false; 3]).rows.clone();
        assert_eq!(rows(&mut cache, "dsbj"), [0, 1]);
        assert_eq!(rows(&mut cache, "biji"), [0, 2]);
        assert_eq!(rows(&mut cache, "bj 2026"), [2]);
        // one letter: as written only
        assert_eq!(rows(&mut cache, "d"), [1]);
    }

    #[test]
    fn hits_rank_titles_first_in_list_order() {
        let entries = vec![
            entry("a", "Notes", "the Apple pie"),
            entry("b", "APPLE harvest", ""),
            entry("c", "Ärger", "ÄPFEL und apple"),
            entry("d", "plain", "nothing"),
            entry("e", "Apple again", "apple"),
            entry("f", "苹果", "Apple 苹果"),
        ];
        let mut cache = SearchCache::default();
        for q in ["apple", "äp", "ä", "苹果", "e", "zzz"] {
            assert_eq!(cache.rows(&entries, q, vec![false; entries.len()]).rows, reference(&entries, q), "{q}");
        }
        assert_eq!(cache.rows(&entries, "apple", vec![false; entries.len()]).rows, [1, 4, 0, 2, 5]);
        // A twin through a nested top-level folder is left out, and found again once it is not one.
        let twins = vec![false, false, false, false, true, false];
        assert_eq!(cache.rows(&entries, "apple", twins).rows, [1, 0, 2, 5]);
        assert_eq!(cache.rows(&entries, "apple", vec![false; entries.len()]).rows, [1, 4, 0, 2, 5]);
    }

    /// `tag:读书` and `#读书` keep the pages with that tag (or one nested under
    /// it); a page is found by its 属性 aliases as by its title.
    #[test]
    fn tags_complete() {
        let counts = tag_counts([vec!["读书".to_string(), "科幻".into()], vec!["读书/笔记".into(), "Read".into()], vec!["读书".into(), "read".into()]].iter().map(|v| v.as_slice()));
        assert_eq!(counts.iter().find(|(t, _)| t == "读书").unwrap().1, 2);
        assert_eq!(counts.last().unwrap().1, 1);
        assert_eq!(counts.iter().find(|(t, _)| t.eq_ignore_ascii_case("read")).unwrap().1, 2);
        assert_eq!(tag_prefix("科幻 #读"), Some("读"));
        assert_eq!(tag_prefix("tag:"), Some(""));
        assert_eq!(tag_prefix("#读 "), None);
        assert_eq!(tag_prefix("读"), None);
        assert_eq!(tag_matches(&counts, "读").iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["读书", "读书/笔记"]);
        assert_eq!(tag_matches(&counts, "笔记")[0].0, "读书/笔记");
        assert_eq!(complete_tag("小说 #读", "读书"), "小说 tag:读书 ");
        assert_eq!(complete_tag("tag:科", "科幻"), "tag:科幻 ");
    }

    /// A result row lists the document's tags: the first few, and how many it leaves out; a tag
    /// differing only in case is one.
    #[test]
    fn rows_list_their_tags() {
        let all = |ts: &[&str]| ts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(row_tags(&all(&[])), (vec![], 0));
        assert_eq!(row_tags(&all(&["life/work", "life"])), (vec!["life/work", "life"], 0));
        assert_eq!(row_tags(&all(&["Life", "life", "LIFE"])), (vec!["Life"], 0));
        assert_eq!(row_tags(&all(&["a", "b", "c", "d", "e"])), (vec!["a", "b", "c"], 2));
    }

    /// Nested tags show a level at a time (#592): the top level counts a page under each of its
    /// tags' first parts once, a level under one names its own parts, and the path goes back up.
    #[test]
    fn nested_tags_show_by_level() {
        let pages = [vec!["读书/科幻".to_string(), "读书/历史/宋".into()], vec!["读书".into(), "工作".into()], vec!["读书/科幻/三体".into()], vec!["工作/周报".into()]];
        let top = tag_level(pages.iter().map(|v| v.as_slice()), None);
        let row = |c: &TagChip| (c.tag.clone(), c.label.clone(), c.n, c.nested);
        assert_eq!(top.iter().map(row).collect::<Vec<_>>(), [("读书".into(), "读书".into(), 3, true), ("工作".into(), "工作".into(), 2, true)]);
        let under = tag_level(pages.iter().map(|v| v.as_slice()), Some("读书"));
        assert_eq!(under.iter().map(row).collect::<Vec<_>>(), [("读书/科幻".into(), "科幻".into(), 2, true), ("读书/历史".into(), "历史".into(), 1, true)]);
        assert_eq!(tag_level(pages.iter().map(|v| v.as_slice()), Some("读书/科幻"))[0].tag, "读书/科幻/三体");
        assert!(tag_level(pages.iter().map(|v| v.as_slice()), Some("读")).is_empty());
        // a tag differing only in case is one
        let cased = [vec!["Read/SF".to_string()], vec!["read/sf".into()]];
        assert_eq!(tag_level(cased.iter().map(|v| v.as_slice()), Some("READ")).iter().map(row).collect::<Vec<_>>(), [("Read/SF".into(), "SF".into(), 2, false)]);
        assert_eq!(last_tag("小说 tag:读书 "), Some("读书"));
        assert_eq!(last_tag("tag:读书"), None);
        assert_eq!(last_tag("读书 "), None);
        assert_eq!(swap_last_tag("小说 tag:读书 ", "读书/科幻"), "小说 tag:读书/科幻 ");
        assert_eq!(swap_last_tag("#读书/科幻 ", "读书"), "tag:读书 ");
        assert_eq!(swap_last_tag("小说 tag:读书 ", ""), "小说 ");
        assert_eq!(swap_last_tag("tag:读书 ", ""), "");
    }

    #[test]
    fn tags_filter_and_aliases_find() {
        let mut entries = vec![entry("a", "三体", "科幻小说"), entry("b", "笔记", "读书 心得"), entry("c", "其他", "读书")];
        entries[0].tags = vec!["读书/科幻".into()];
        entries[1].tags = vec!["读书".into()];
        entries[0].aliases = vec!["Three Body".into()];
        let mut cache = SearchCache::default();
        let none = vec![false; 3];
        assert_eq!(cache.rows(&entries, "tag:读书", none.clone()).rows, [0, 1]);
        assert_eq!(cache.rows(&entries, "#读书/科幻", none.clone()).rows, [0]);
        assert_eq!(cache.rows(&entries, "#读书 心得", none.clone()).rows, [1]);
        assert_eq!(cache.rows(&entries, "three", none.clone()).rows, [0]);
        assert_eq!(cache.rows(&entries, "tag:无", none).rows, Vec::<usize>::new());
    }

    #[test]
    fn hits_follow_library_changes() {
        let mut entries = vec![entry("a", "One", "alpha"), entry("b", "Two", "beta")];
        let mut cache = SearchCache::default();
        assert_eq!(cache.rows(&entries, "beta", vec![false; entries.len()]).rows, [1]);
        cache.rows(&entries, "beta", vec![false; entries.len()]).heights = Some(("", 474., vec![58.]));
        let generation = cache.generation;
        // The same text in new allocations (a fresh `Store::list`) keeps the hits.
        let fresh: Vec<Entry> = entries.iter().map(|e| entry(&e.id, &e.title, e.body.as_ref())).collect();
        assert!(cache.rows(&fresh, "beta", vec![false; fresh.len()]).heights.is_some());
        assert_eq!(cache.generation, generation);
        // An edited body, a renamed title, an added and a removed document each drop them.
        entries[0].body = "alpha beta".into();
        assert_eq!(cache.rows(&entries, "beta", vec![false; entries.len()]).rows, [0, 1]);
        assert!(cache.rows(&entries, "beta", vec![false; entries.len()]).heights.is_none());
        entries[1].title = "Beta".into();
        assert_eq!(cache.rows(&entries, "beta", vec![false; entries.len()]).rows, [1, 0]);
        entries.insert(0, entry("c", "Gamma", "BETA"));
        assert_eq!(cache.rows(&entries, "beta", vec![false; entries.len()]).rows, [2, 0, 1]);
        entries.remove(2);
        assert_eq!(cache.rows(&entries, "beta", vec![false; entries.len()]).rows, [0, 1]);
        assert_eq!(cache.rows(&entries, "gamma", vec![false; entries.len()]).rows, [0]);
        // Reordered (sorted by modification) entries map to their new places.
        entries.reverse();
        assert_eq!(cache.rows(&entries, "gamma", vec![false; entries.len()]).rows, [1]);
        assert_eq!(cache.rows(&[], "gamma", vec![]).rows, Vec::<usize>::new());
    }

    #[test]
    fn body_hits_open_at_the_hit() {
        // `rows` puts a document whose title holds the query with the title hits.
        assert!(!body_hit(&entry("a", "APPLE harvest", "apple"), "apple", SearchOptions::default()));
        assert!(body_hit(&entry("b", "Notes", "the Apple pie"), "apple", SearchOptions::default()));
        assert!(!body_hit(&entry("c", "Notes", "x"), "", SearchOptions::default()));
    }

    #[test]
    fn snippet_context() {
        let d = SearchOptions::default();
        let (s, r) = snippet("first line\nsome long prefix text before the Needle here\nnext", "needle", d).unwrap();
        assert_eq!(&s[r[0].clone()], "Needle");
        assert!(s.starts_with('…'));
        assert!(s.ends_with("\u{a0}\u{a0}\u{a0}next"));
        let (s, r) = snippet("中文内容测试内容", "内容", d).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(&s[r[1].clone()], "内容");
        assert!(snippet("abc", "x", d).is_none());
    }

    const CASE: SearchOptions = SearchOptions { case: true, word: false, title_only: false, here: false };
    const WORD: SearchOptions = SearchOptions { case: false, word: true, title_only: false, here: false };
    const TITLE: SearchOptions = SearchOptions { case: false, word: false, title_only: true, here: false };

    #[test]
    fn match_case_and_whole_word() {
        let all = |hay: &str, q: &str, o| find_all(hay, q, o).into_iter().map(|r| hay[r].to_string()).collect::<Vec<_>>();
        assert_eq!(all("Apple apple APPLE", "apple", SearchOptions::default()), ["Apple", "apple", "APPLE"]);
        assert_eq!(all("Apple apple APPLE", "Apple", CASE), ["Apple"]);
        // Whole words: not inside pineapple / apples / apple_pie; punctuation and CJK end a word.
        assert_eq!(all("pineapple apples apple_pie (apple) 吃apple了 Apple.", "apple", WORD), ["apple", "apple", "Apple"]);
        let both = SearchOptions { case: true, word: true, title_only: false, here: false };
        assert_eq!(all("Apple apple Apples", "Apple", both), ["Apple"]);
        // A query ending in punctuation only needs the word side bounded.
        assert_eq!(all("a.b a.bc xa.b", "a.b", WORD), ["a.b"]);
        // CJK has no word breaks: a CJK query still matches inside CJK text.
        assert_eq!(all("中文内容测试内容", "内容", WORD), ["内容", "内容"]);
        // Folding that changes the byte length (İ) keeps offsets on `hay` and still matches case-insensitively.
        assert_eq!(all("İstanbul istanbul", "istanbul", WORD), ["İstanbul", "istanbul"]);
    }

    #[test]
    fn chinese_and_invisible_chars_match() {
        let line = "超越自己，成为更好的人。";
        let all = |hay: &str, q: &str, o| find_all(hay, q, o).into_iter().map(|r| hay[r].to_string()).collect::<Vec<_>>();
        for o in [SearchOptions::default(), CASE, WORD, SearchOptions { case: true, word: true, ..Default::default() }] {
            assert_eq!(all(line, "成为更好的人", o), ["成为更好的人"]);
        }
        // Invisible characters and NBSP in the document or pasted query do not break matching (#770).
        let zw = "超越自己，成\u{200b}为\u{feff}更好的人。";
        let entries = vec![entry("a", "笔记", zw), entry("b", "Space", "hello\u{a0}world")];
        let mut cache = SearchCache::default();
        assert_eq!(cache.rows(&entries, &clean_query("\u{feff}成为\u{200b}更好的人\r", false), vec![false; 2]).rows, [0]);
        assert_eq!(cache.rows(&entries, &clean_query("hello world", false), vec![false; 2]).rows, [1]);
        let (s, hits) = snippet(zw, &clean_query("成为更好的人", false), SearchOptions::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(&s[hits[0].clone()], "成\u{200b}为\u{feff}更好的人");
        cache.options = CASE;
        assert_eq!(cache.rows(&entries, &clean_query("成为更好的人", true), vec![false; 2]).rows, [0]);
        assert_eq!(cache.rows(&entries, &clean_query("hello world", true), vec![false; 2]).rows, [1]);
    }

    #[test]
    fn options_filter_and_rank_hits() {
        let entries = vec![
            entry("a", "Rust notes", "trust the borrow checker"),
            entry("b", "Plans", "learn rust this year"),
            entry("c", "rusty tools", "RUST"),
            entry("d", "Other", "Rust"),
        ];
        let mut cache = SearchCache::default();
        assert_eq!(cache.rows(&entries, "rust", vec![false; entries.len()]).rows, [0, 2, 1, 3]);
        cache.options = WORD;
        assert_eq!(cache.rows(&entries, "rust", vec![false; entries.len()]).rows, [0, 1, 2, 3]);
        cache.options = CASE;
        assert_eq!(cache.rows(&entries, "Rust", vec![false; entries.len()]).rows, [0, 3]);
        assert_eq!(cache.rows(&entries, "rust", vec![false; entries.len()]).rows, [2, 0, 1]);
        cache.options = TITLE;
        assert_eq!(cache.rows(&entries, "rust", vec![false; entries.len()]).rows, [0, 2]);
        assert!(snippet("learn rust", "rust", TITLE).is_none());
        cache.options = SearchOptions { case: true, word: true, title_only: true, here: false };
        assert_eq!(cache.rows(&entries, "Rust", vec![false; entries.len()]).rows, [0]);
        // Switching back gives the plain hits again, not a stale cache.
        cache.options = SearchOptions::default();
        assert_eq!(cache.rows(&entries, "rust", vec![false; entries.len()]).rows, [0, 2, 1, 3]);
    }

    /// Words set apart are each to be found, in the title or the body, not
    /// side by side; CJK written without spaces is still one term (#467).
    #[test]
    fn every_term_is_found_somewhere() {
        let entries = vec![
            entry("a", "Rust notes", "the borrow checker"),
            entry("b", "Plans", "learn rust, then write notes"),
            entry("c", "rust", "nothing else"),
            entry("d", "笔记", "搜索功能的说明"),
            entry("e", "Notes and Rust", ""),
        ];
        let mut cache = SearchCache::default();
        let rows = |cache: &mut SearchCache, q: &str| cache.rows(&entries, q, vec![false; entries.len()]).rows.clone();
        // Both in the title ranks first; one in the title and one in the body still counts.
        assert_eq!(rows(&mut cache, "rust notes"), [0, 4, 1]);
        assert_eq!(rows(&mut cache, "notes  rust notes"), [0, 4, 1]);
        assert_eq!(rows(&mut cache, "rust borrow"), [0]);
        assert_eq!(rows(&mut cache, "rust missing"), Vec::<usize>::new());
        assert_eq!(rows(&mut cache, "搜索功能"), [3]);
        assert_eq!(rows(&mut cache, "笔记 说明"), [3]);
        assert!(body_hit(&entries[0], "rust borrow", SearchOptions::default()));
        assert!(!body_hit(&entries[4], "rust notes", SearchOptions::default()));
        cache.options = TITLE;
        assert_eq!(rows(&mut cache, "rust notes"), [0, 4]);
        // Every term is lit in a summary, the first found leading it.
        let (s, r) = snippet("x\nlearn rust, then write notes", "notes rust", SearchOptions::default()).unwrap();
        assert_eq!(r.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>(), ["rust", "notes"]);
    }

    /// A result lists the hits on later lines, up to three, each line once,
    /// and each opens at its own place (#467).
    #[test]
    fn further_hits_are_listed_and_found_again() {
        let d = SearchOptions::default();
        let body = "an apple here, apple there\nno fruit\nApple pie\npear\nbig apple\napple\napple again";
        let more = more_hits(body, &body.to_lowercase(), "apple", d);
        assert_eq!(more.iter().map(|&at| &body[at..at + 5]).collect::<Vec<_>>(), ["Apple", "apple", "apple"]);
        let (text, hits) = hit_line(body, more[1], "apple", d);
        assert_eq!((text.as_str(), hits.len(), hits[0].clone()), ("big apple", 1, 4..9));
        let long = format!("{}apple", "字".repeat(30));
        let (text, hits) = hit_line(&long, long.find("apple").unwrap(), "apple", d);
        assert!(text.starts_with('…') && text.chars().count() == 22 && hits.len() == 1);
        assert!(more_hits("apple apple", "apple apple", "apple", d).is_empty());
        // Two terms: the next line with either.
        assert_eq!(more_hits("rust\nnone\nnotes", "rust\nnone\nnotes", "notes rust", d), [10]);
        // A hit's place: its line, and the hits before it on lines reading the same.
        let body = "Apple pie\nan apple, apple\nAPPLE PIE\nan apple, apple";
        assert_eq!(hit_anchor(body, 0, "apple", d), Some(("apple".into(), "Apple pie".into(), 0)));
        assert_eq!(hit_anchor(body, 20, "apple", d), Some(("apple".into(), "an apple, apple".into(), 1)));
        assert_eq!(hit_anchor(body, 26, "pie", d), Some(("pie".into(), "APPLE PIE".into(), 0)));
        assert_eq!(hit_anchor(body, 46, "apple", d), Some(("apple".into(), "an apple, apple".into(), 3)));
    }

    /// A `key:value` word narrows by 属性: it is not looked for in the text,
    /// and what is left of the query still is.
    #[test]
    fn key_value_words_filter_by_property() {
        let entries = vec![
            page("a", "周会", "the weekly sync", "tags:\n  - work/team\n  - rust\n状态: 在读\n"),
            page("b", "读书", "a book about rust", "tags:\n  - life\n状态: 在读\n"),
            page("c", "Groceries", "milk", "tags: [life]\n"),
            entry("d", "Plain", "nothing here"),
        ];
        let mut cache = SearchCache::default();
        let rows = |cache: &mut SearchCache, q: &str| cache.rows(&entries, q, vec![false; entries.len()]).rows.clone();
        // A list's item, and the key in the case it was written.
        assert_eq!(rows(&mut cache, "tags:work"), [0]);
        assert_eq!(rows(&mut cache, "TAGS:rust"), [0]);
        // The rest of the query narrows further.
        assert_eq!(rows(&mut cache, "tags:rust weekly"), [0]);
        assert_eq!(rows(&mut cache, "tags:rust milk"), Vec::<usize>::new());
        // Two filters must both hold; a value is part of the text.
        assert_eq!(rows(&mut cache, "状态:在读"), [0, 1]);
        assert_eq!(rows(&mut cache, "状态:在读 tags:life"), [1]);
        // No 属性, no hit; a filter alone is enough of a query.
        assert_eq!(rows(&mut cache, "tags:life"), [1, 2]);
        assert_eq!(rows(&mut cache, "tags:nothing"), Vec::<usize>::new());
        // A key that is not a property narrows to nothing, without looking in the text.
        assert_eq!(rows(&mut cache, "tag:life"), Vec::<usize>::new());
        // A key no page uses is text as it was: a time, a TODO.
        assert_eq!(terms("at 10:30 TODO:fix"), ["at", "10:30", "TODO:fix"]);
        assert_eq!(rows(&mut cache, "10:30"), Vec::<usize>::new());
        // A URL is text as it was, not a property.
        assert_eq!(terms("see https://a.b/x now"), ["see", "https://a.b/x", "now"]);
        assert_eq!(rows(&mut cache, "https://a.b"), Vec::<usize>::new());
    }
}
