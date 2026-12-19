//! 搜索 over a library's pages, as the desktop's dialog does it (src/search.rs), for every client:
//! a query's terms (each found in the title, its 拼音 or an alias, or the body), its `tag:读书` /
//! `#读书` and `key:value` (属性) filters, 区分大小写 / 全词匹配 / 只搜标题, titles ranked first; a
//! result's summary and its further hits on later lines (#467), each with where the page shows it;
//! the 标签 line's tags a level at a time (#592) and the `#…` completion. What a window draws (row
//! heights, the summary's two lines) stays with the window.

use crate::editor::core::{Core, TITLE};
use crate::editor::find::find_in;
use crate::model::BlockId;
use crate::store::Entry;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// Body text kept for a hit's two-line summary.
pub const SUMMARY_CHARS: usize = 160;
/// The summary joins its blocks with three no-break spaces.
pub const SUMMARY_SEP: &str = "\u{a0}\u{a0}\u{a0}";
/// How many further hits a result lists under its row (#467).
pub const MORE: usize = 3;
/// Body text kept for a further hit's line.
pub const LINE_CHARS: usize = 120;
/// Tags the search shows at most (the most used; while typing, the best matches).
pub const TAGS_SHOWN: usize = 12;

/// Case-insensitive match position in `hay`, in `hay`'s own byte offsets.
pub fn find_ci(hay: &str, needle_lower: &str) -> Option<Range<usize>> {
    if needle_lower.is_empty() {
        return None;
    }
    find_folded(hay, &hay.to_lowercase(), needle_lower)
}

/// [`find_ci`] with `hay.to_lowercase()` already at hand.
fn find_folded(hay: &str, lower: &str, needle_lower: &str) -> Option<Range<usize>> {
    if lower.len() == hay.len() {
        let i = lower.find(needle_lower)?;
        (hay.is_char_boundary(i) && hay.is_char_boundary(i + needle_lower.len())).then(|| i..i + needle_lower.len())
    } else {
        let i = hay.find(needle_lower)?;
        Some(i..i + needle_lower.len())
    }
}

/// The 搜索 toggles at the right of the input row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SearchOptions {
    /// 区分大小写: the query is matched as typed, not lowercased.
    pub case: bool,
    /// 全词匹配: a match may not run on into the letters or digits around it.
    pub word: bool,
    /// 只搜标题: bodies are not searched.
    pub title_only: bool,
    /// 搜索范围 (#744): only the top-level folder in front, not every one in the sidebar (the
    /// client's to apply: it knows which is in front).
    pub here: bool,
}

/// A letter, digit or `_` that 全词匹配 won't cut through. CJK ideographs,
/// kana and Hangul are written without spaces, so each stands alone.
fn wordy(c: char) -> bool {
    (c.is_alphanumeric() || c == '_') && !matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0x20000..=0x2fa1f)
}

/// `m` (a match of `q`) is a whole word of `hay`: a word character at
/// either end of `q` doesn't continue into one outside.
fn whole(hay: &str, m: &Range<usize>, q: &str) -> bool {
    let joins = |inner: Option<char>, outer: Option<char>| inner.is_some_and(wordy) && outer.is_some_and(wordy);
    !joins(q.chars().next(), hay[..m.start].chars().next_back()) && !joins(q.chars().next_back(), hay[m.end..].chars().next())
}

/// The first match of `q` in `hay` at or after `from`, under `o`, in `hay`'s
/// byte offsets. `lower` is `hay.to_lowercase()` (unused with `o.case`); `q`
/// is lowercase unless `o.case`.
pub fn find_opt(hay: &str, lower: &str, q: &str, o: SearchOptions, mut from: usize) -> Option<Range<usize>> {
    if q.is_empty() {
        return None;
    }
    loop {
        let r = if o.case {
            hay[from..].find(q).map(|i| i..i + q.len())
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
pub fn terms(q: &str) -> Vec<&str> {
    let mut ts: Vec<&str> = vec![];
    for t in q.split_whitespace() { if tag_term(t).is_none() && prop_filter(t).is_none() && !ts.contains(&t) { ts.push(t) } }
    ts
}

/// A term naming a tag (`tag:读书`, `#读书`): the tag. Such terms filter by the
/// pages' tags (`Entry::tags`) instead of matching words.
pub fn tag_term(t: &str) -> Option<&str> {
    t.strip_prefix("tag:").or_else(|| t.strip_prefix('#')).map(|g| g.trim_start_matches('#')).filter(|g| !g.is_empty())
}

/// The tag being typed at the end of `raw` (the field's text): its last word after `#` or
/// `tag:`, maybe empty. None once a space follows it.
pub fn tag_prefix(raw: &str) -> Option<&str> {
    if raw.ends_with(char::is_whitespace) { return None }
    let last = raw.rsplit(char::is_whitespace).next()?;
    last.strip_prefix("tag:").or_else(|| last.strip_prefix('#'))
}

/// The library's tags, each with how many pages carry it (ones a nested tag `a/b` counts under
/// `a/b` alone), most used first; a tag differing only in case is one.
pub fn tag_counts<'a>(tags: impl Iterator<Item = &'a [String]>) -> Vec<(String, usize)> {
    let mut by: HashMap<String, (String, usize)> = HashMap::new();
    for ts in tags { for t in ts { by.entry(t.to_lowercase()).or_insert_with(|| (t.clone(), 0)).1 += 1 } }
    let mut v: Vec<(String, usize)> = by.into_values().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

/// The tags `p` (typed after `#`) completes to: those starting with it, then those holding it.
pub fn tag_matches(counts: &[(String, usize)], p: &str) -> Vec<(String, usize)> {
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
pub fn complete_tag(raw: &str, t: &str) -> String {
    let cut = raw.rfind(char::is_whitespace).map_or(0, |i| i + raw[i..].chars().next().map_or(1, char::len_utf8));
    format!("{}tag:{t} ", &raw[..cut])
}

/// One chip of the 标签 line (#592): the tag it searches for, what it reads (the last part of a
/// nested tag under the one being looked through), how many pages carry it or a tag under it, and
/// whether tags are nested under it (it then leads on to them).
#[derive(Clone, Debug, PartialEq)]
pub struct TagChip { pub tag: String, pub label: String, pub n: usize, pub nested: bool }

/// The tags one level under `parent` (`None`: the top level), as chips: `读书/科幻` and `读书/历史/宋`
/// are `科幻` and `历史` under `读书`, each page counted once however many tags it has there; most
/// pages first. A tag differing only in case is one, written as first seen.
pub fn tag_level<'a>(tags: impl Iterator<Item = &'a [String]>, parent: Option<&str>) -> Vec<TagChip> {
    let parent = parent.map(str::to_lowercase);
    let mut by: HashMap<String, TagChip> = HashMap::new();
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
pub fn last_tag(raw: &str) -> Option<&str> {
    if !raw.ends_with(char::is_whitespace) { return None }
    tag_term(raw.split_whitespace().next_back()?)
}

/// `raw` with its last term (a tag, `last_tag`) made `tag:<t>`; with `t` empty, the term dropped.
pub fn swap_last_tag(raw: &str, t: &str) -> String {
    let head = raw.trim_end();
    let head = head.rfind(char::is_whitespace).map_or("", |i| &head[..i]).trim_end();
    match (head.is_empty(), t.is_empty()) {
        (true, true) => String::new(),
        (true, false) => format!("tag:{t} "),
        (false, true) => format!("{head} "),
        (false, false) => format!("{head} tag:{t} "),
    }
}

/// The 标签 line for the field's text `raw` (the window's `search_tags`): the tag it is nested under
/// and its chips — with nothing typed the top level; narrowed to a tag with tags under it, those;
/// while a `#…` or `tag:…` is typed, those it completes to. At most `TAGS_SHOWN`; None for no line.
pub fn tag_line<'a>(pages: impl Iterator<Item = &'a [String]> + Clone, raw: &str) -> Option<(Option<String>, Vec<TagChip>)> {
    let (under, list): (Option<String>, Vec<TagChip>) = if raw.trim().is_empty() {
        (None, tag_level(pages, None))
    } else if let Some(t) = last_tag(raw) {
        let list = tag_level(pages, Some(t));
        if list.is_empty() { return None }
        // as the tag is written in the pages, not as typed
        let shown = list[0].tag.get(..t.len()).unwrap_or(t).to_string();
        (Some(shown), list)
    } else {
        let list = tag_matches(&tag_counts(pages), tag_prefix(raw)?).into_iter().map(|(t, n)| TagChip { label: t.clone(), tag: t, n, nested: false }).collect();
        (None, list)
    };
    let list: Vec<TagChip> = list.into_iter().take(TAGS_SHOWN).collect();
    (!list.is_empty()).then_some((under, list))
}

/// A chip picked (the window's `search_pick_chip` / `search_take_tag`): the field's next text.
pub fn pick_tag(raw: &str, t: &str) -> String {
    if last_tag(raw).is_some() && tag_prefix(raw).is_none() { return swap_last_tag(raw, t) }
    if tag_prefix(raw).is_some() { complete_tag(raw, t) } else if raw.trim().is_empty() { format!("tag:{t} ") } else { format!("{} tag:{t} ", raw.trim_end()) }
}

/// `tags` has `t` (lowercase), or a tag nested under it (`读书/科幻` for `读书`).
pub fn has_tag(tags: &[String], t: &str) -> bool {
    tags.iter().any(|g| { let g = g.to_lowercase(); g == t || g.strip_prefix(t).is_some_and(|r| r.starts_with('/')) })
}

thread_local! {
    /// The 属性 names the library's pages use, lowercased and sorted (`Index::sync`, or
    /// `set_prop_keys` for several libraries searched together).
    static PROP_KEYS: std::cell::RefCell<std::rc::Rc<Vec<String>>> = std::cell::RefCell::new(Default::default());
}

/// The 属性 names that make a `key:value` word a filter (lowercase, sorted), for the searches
/// that follow on this thread.
pub fn set_prop_keys(keys: std::rc::Rc<Vec<String>>) { PROP_KEYS.with(|k| *k.borrow_mut() = keys) }

/// `word` as a 属性 filter, if it is one: a name some page in the library uses
/// as a 属性 (whatever its case), a `:`, and a value that is not a URL's
/// `//rest` — `tags:work/a` and `状态:在读` are filters, while `https://a.b`,
/// `10:30` or `TODO:fix` (no page has a `10` or `todo` property) are text as they were.
pub fn prop_filter(word: &str) -> Option<(&str, &str)> {
    let (key, value) = word.split_once(':')?;
    if key.is_empty() || value.is_empty() || value.starts_with("//") { return None }
    PROP_KEYS.with(|k| k.borrow().binary_search(&key.to_lowercase()).is_ok()).then_some((key, value))
}

/// The 属性 filters of `q`, each key and value lowercased once. A `tag:` word is
/// [`tag_term`]'s, the tag filter, not a property named `tag`.
pub fn prop_filters(q: &str) -> Vec<(String, String)> {
    q.split_whitespace().filter(|w| tag_term(w).is_none()).filter_map(prop_filter).map(|(key, value)| (key.to_lowercase(), value.to_lowercase())).collect()
}

/// A page's 属性 as [`props_match`] reads them: each key and the texts it
/// holds, lowercased. Parsed once, not on every keystroke (#332).
pub fn fold_props(src: &str) -> Vec<(String, Vec<String>)> {
    crate::props::parse(src)
        .into_iter()
        .map(|p| (p.key.to_lowercase(), p.value.items().into_iter().chain(std::iter::once(p.value.display())).map(|t| t.to_lowercase()).collect()))
        .collect()
}

/// Whether a page's folded 属性 answer every filter: a key is found whatever
/// the case it was written in, and the value is part of the property's text or
/// of one of a list's items.
pub fn props_match(fields: &[(String, Vec<String>)], filters: &[(String, String)]) -> bool {
    filters.iter().all(|(key, value)| {
        fields.iter().filter(|(k, _)| k == key).any(|(_, texts)| texts.iter().any(|t| t.contains(value.as_str())))
    })
}

/// [`find_opt`] for whichever term of `q` comes first (the longer at a tie).
pub fn find_any(hay: &str, lower: &str, q: &str, o: SearchOptions, from: usize) -> Option<Range<usize>> {
    terms(q).into_iter().filter_map(|t| find_opt(hay, lower, t, o, from)).min_by_key(|m| (m.start, std::cmp::Reverse(m.end)))
}

/// Every term of `q` is in `hay`.
pub fn has_all(hay: &str, lower: &str, q: &str, o: SearchOptions) -> bool {
    let ts = terms(q);
    !ts.is_empty() && ts.into_iter().all(|t| find_opt(hay, lower, t, o, 0).is_some())
}

/// Every match of a term of `q` in `hay`, in order, none overlapping.
pub fn find_all(hay: &str, q: &str, o: SearchOptions) -> Vec<Range<usize>> {
    let lower = if o.case { String::new() } else { hay.to_lowercase() };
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
pub fn more_hits(body: &str, lower: &str, q: &str, o: SearchOptions) -> Vec<usize> {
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
pub fn hit_line(body: &str, at: usize, q: &str, o: SearchOptions) -> (String, Vec<Range<usize>>) {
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
pub fn hit_anchor(body: &str, at: usize, q: &str, o: SearchOptions) -> Option<(String, String, usize)> {
    let lower = if o.case { String::new() } else { body.to_lowercase() };
    let m = find_any(body, &lower, q, o, at)?;
    let term = body[m.clone()].to_lowercase();
    let start = body[..m.start].rfind('\n').map_or(0, |i| i + 1);
    let end = body[m.start..].find('\n').map_or(body.len(), |i| m.start + i);
    let line = &body[start..end];
    let count = |s: &str| find_in(&crate::model::RichText::plain(s), &term).len();
    let nth = body[..start].split('\n').filter(|l| *l == line).map(count).sum::<usize>() + count(&line[..m.start - start]);
    Some((term, line.to_string(), nth))
}

/// Body text from the block holding the first match, with about 16
/// characters of context before it and the following blocks after it.
pub fn snippet(body: &str, q: &str, o: SearchOptions) -> Option<(String, Vec<Range<usize>>)> {
    if q.is_empty() || o.title_only {
        return None;
    }
    snippet_folded(body, &if o.case { String::new() } else { body.to_lowercase() }, q, o)
}

/// [`snippet`] with `body.to_lowercase()` already at hand.
pub fn snippet_folded(body: &str, lower: &str, q: &str, o: SearchOptions) -> Option<(String, Vec<Range<usize>>)> {
    let text = snippet_text(body, lower, q, o)?;
    let hits = find_all(&text, q, o);
    Some((text, hits))
}

/// [`snippet_folded`]'s text without the hits; none under 只搜标题.
pub fn snippet_text(body: &str, lower: &str, q: &str, o: SearchOptions) -> Option<String> {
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

/// `e` is a result for `q` through its body, not its title alone (see `Index::rows`): it opens at
/// its first body hit.
pub fn body_hit(e: &Entry, q: &str, o: SearchOptions) -> bool {
    !q.is_empty() && !o.title_only && !has_all(&e.title, &if o.case { String::new() } else { e.title.to_lowercase() }, q, o)
}

/// The first hit of `q` in the page's body (its blocks below the title), as the editor finds it.
pub fn first_body_hit(core: &Core, q: &str) -> Option<(BlockId, Range<usize>)> {
    core.units().iter().filter(|u| u.text && u.id != TITLE).find_map(|u| Some((u.id, find_in(core.text_of(u.id)?, q).into_iter().next()?)))
}

/// A 搜索 hit further down a page (#467): the `nth` hit of `q` on the lines
/// below the title reading `line` (a line of the page's text, whole); the
/// first body hit when there is no such (the line is folded away, or holds
/// an inline object the search text spells out).
pub fn body_hit_on(core: &Core, q: &str, line: &str, nth: usize) -> Option<(BlockId, Range<usize>)> {
    let mut n = nth;
    for u in core.units().iter().filter(|u| u.text && u.id != TITLE) {
        let Some(t) = core.text_of(u.id) else { continue };
        for (p, _) in t.text.match_indices(line) {
            let e = p + line.len();
            if (p > 0 && t.text.as_bytes()[p - 1] != b'\n') || (e < t.text.len() && t.text.as_bytes()[e] != b'\n') { continue }
            for r in find_in(t, q).into_iter().filter(|r| r.start >= p && r.end <= e) {
                if n == 0 { return Some((u.id, r)) }
                n -= 1;
            }
        }
    }
    first_body_hit(core, q)
}

/// Whether `a` is `b` or reads the same (a new allocation of the same text).
fn same(a: &Arc<str>, b: &Arc<str>) -> bool { Arc::ptr_eq(a, b) || a == b }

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
pub struct Folded {
    id: String,
    title: String,
    pub body: Arc<str>,
    title_l: Option<String>,
    body_l: Option<Box<str>>,
    /// The title in 拼音, where it has Chinese (#563).
    spelling: Option<crate::spell::Spelling>,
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
        let title_l = e.title.to_lowercase();
        let body_l = e.body.to_lowercase();
        Folded {
            id: e.id.clone(),
            title: e.title.clone(),
            body: e.body.clone(),
            title_l: (title_l != e.title).then_some(title_l),
            body_l: (*body_l != *e.body).then(|| body_l.into()),
            spelling: crate::spell::spelling(&e.title),
            tags: e.tags.clone(),
            aliases: e.aliases.clone(),
            props_src: e.props.clone(),
            props: e.props.as_deref().map(fold_props).unwrap_or_default().into(),
        }
    }
    fn title_l(&self) -> &str { self.title_l.as_deref().unwrap_or(&self.title) }
    pub fn body_l(&self) -> &str { self.body_l.as_deref().unwrap_or(&self.body) }
    /// Still describes `e`'s text.
    pub fn holds(&self, e: &Entry) -> bool {
        self.id == e.id && self.title == e.title && self.tags == e.tags && self.aliases == e.aliases && same(&self.body, &e.body) && same_props(&self.props_src, &e.props)
    }
}

/// The search's hits for one query.
pub struct Hits {
    generation: u64,
    q: String,
    options: SearchOptions,
    twins: Vec<bool>,
    /// The 属性 names that made `key:value` words filters for it.
    keys: std::rc::Rc<Vec<String>>,
    /// Indices into the entries: title hits, then body hits, each in list order.
    pub rows: Vec<usize>,
    /// What the list shows: each row's entry, then its further hits (#467)
    /// as body offsets ([`more_hits`]).
    pub items: Vec<(usize, Option<usize>)>,
}

/// The search index: [`Folded`] copies aligned with the entries searched, checked against them
/// on each use, and the last query's hits.
#[derive(Default)]
pub struct Index {
    pub docs: Vec<Folded>,
    /// Bumped whenever `docs` changes; older hits are stale.
    pub generation: u64,
    hits: Option<Hits>,
    /// The 属性 names its pages use, lowercased and sorted: handed to `PROP_KEYS` for its queries.
    pub prop_keys: std::rc::Rc<Vec<String>>,
}

impl Index {
    pub fn sync(&mut self, entries: &[Entry]) {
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

    /// The hits for `q` (not empty; lowercase unless 区分大小写) among `entries`, but `twins`, under
    /// `o`. `keys`: the 属性 names that make `key:value` a filter, when they are not this index's own
    /// (several libraries searched as one).
    pub fn rows(&mut self, entries: &[Entry], q: &str, o: SearchOptions, twins: Vec<bool>, keys: Option<std::rc::Rc<Vec<String>>>) -> &mut Hits {
        self.sync(entries);
        let keys = keys.unwrap_or_else(|| self.prop_keys.clone());
        set_prop_keys(keys.clone());
        if !matches!(&self.hits, Some(h) if h.generation == self.generation && h.q == q && h.options == o && h.twins == twins && h.keys == keys) {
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
                if entries[i].note.is_some() || twins.get(i).copied().unwrap_or(false) { continue; }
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
            self.hits = Some(Hits { generation: self.generation, q: q.into(), options: o, rows, items, twins, keys });
        }
        self.hits.as_mut().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, title: &str, body: &str) -> Entry {
        Entry { id: id.into(), meta: Default::default(), title: title.into(), icon: None, body: body.into(), props: None, reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    /// A page with 属性.
    fn page(id: &str, title: &str, body: &str, props: &str) -> Entry {
        Entry { props: Some(props.into()), ..entry(id, title, body) }
    }

    fn rows(index: &mut Index, entries: &[Entry], q: &str, o: SearchOptions) -> Vec<usize> { index.rows(entries, q, o, vec![], None).rows.clone() }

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

    const D: SearchOptions = SearchOptions { case: false, word: false, title_only: false, here: false };
    const CASE: SearchOptions = SearchOptions { case: true, word: false, title_only: false, here: false };
    const WORD: SearchOptions = SearchOptions { case: false, word: true, title_only: false, here: false };
    const TITLE: SearchOptions = SearchOptions { case: false, word: false, title_only: true, here: false };

    #[test]
    fn chinese_titles_are_found_by_pinyin() {
        let entries = vec![entry("a", "读书笔记", ""), entry("b", "Notes", "dsbj"), entry("c", "笔记 2026", "")];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "dsbj", D), [0, 1]);
        assert_eq!(rows(&mut index, &entries, "biji", D), [0, 2]);
        assert_eq!(rows(&mut index, &entries, "bj 2026", D), [2]);
        // one letter: as written only
        assert_eq!(rows(&mut index, &entries, "d", D), [1]);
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
        let mut index = Index::default();
        for q in ["apple", "äp", "ä", "苹果", "e", "zzz"] {
            assert_eq!(rows(&mut index, &entries, q, D), reference(&entries, q), "{q}");
        }
        assert_eq!(rows(&mut index, &entries, "apple", D), [1, 4, 0, 2, 5]);
        // A twin through a nested top-level folder is left out, and found again once it is not one.
        let twins = vec![false, false, false, false, true, false];
        assert_eq!(index.rows(&entries, "apple", D, twins, None).rows, [1, 0, 2, 5]);
        assert_eq!(rows(&mut index, &entries, "apple", D), [1, 4, 0, 2, 5]);
    }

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
        // the line over the results, and a chip picked
        let line = |raw: &str| tag_line(pages.iter().map(|v| v.as_slice()), raw).map(|(u, l)| (u, l.into_iter().map(|c| c.tag).collect::<Vec<_>>()));
        assert_eq!(line(""), Some((None, vec!["读书".into(), "工作".into()])));
        assert_eq!(line("tag:读书 "), Some((Some("读书".into()), vec!["读书/科幻".into(), "读书/历史".into()])));
        assert_eq!(line("#周"), Some((None, vec!["工作/周报".into()])));
        assert_eq!(line("tag:工作/周报 "), None);
        assert_eq!(pick_tag("", "读书"), "tag:读书 ");
        assert_eq!(pick_tag("小说", "读书"), "小说 tag:读书 ");
        assert_eq!(pick_tag("小说 #读", "读书"), "小说 tag:读书 ");
        assert_eq!(pick_tag("tag:读书 ", "读书/科幻"), "tag:读书/科幻 ");
    }

    #[test]
    fn tags_filter_and_aliases_find() {
        let mut entries = vec![entry("a", "三体", "科幻小说"), entry("b", "笔记", "读书 心得"), entry("c", "其他", "读书")];
        entries[0].tags = vec!["读书/科幻".into()];
        entries[1].tags = vec!["读书".into()];
        entries[0].aliases = vec!["Three Body".into()];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "tag:读书", D), [0, 1]);
        assert_eq!(rows(&mut index, &entries, "#读书/科幻", D), [0]);
        assert_eq!(rows(&mut index, &entries, "#读书 心得", D), [1]);
        assert_eq!(rows(&mut index, &entries, "three", D), [0]);
        assert_eq!(rows(&mut index, &entries, "tag:无", D), Vec::<usize>::new());
    }

    #[test]
    fn hits_follow_library_changes() {
        let mut entries = vec![entry("a", "One", "alpha"), entry("b", "Two", "beta")];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "beta", D), [1]);
        let generation = index.generation;
        // The same text in new allocations (a fresh `Store::list`) keeps the index.
        let fresh: Vec<Entry> = entries.iter().map(|e| entry(&e.id, &e.title, e.body.as_ref())).collect();
        assert_eq!(rows(&mut index, &fresh, "beta", D), [1]);
        assert_eq!(index.generation, generation);
        // An edited body, a renamed title, an added and a removed document each count.
        entries[0].body = "alpha beta".into();
        assert_eq!(rows(&mut index, &entries, "beta", D), [0, 1]);
        entries[1].title = "Beta".into();
        assert_eq!(rows(&mut index, &entries, "beta", D), [1, 0]);
        entries.insert(0, entry("c", "Gamma", "BETA"));
        assert_eq!(rows(&mut index, &entries, "beta", D), [2, 0, 1]);
        entries.remove(2);
        assert_eq!(rows(&mut index, &entries, "beta", D), [0, 1]);
        assert_eq!(rows(&mut index, &entries, "gamma", D), [0]);
        entries.reverse();
        assert_eq!(rows(&mut index, &entries, "gamma", D), [1]);
        assert_eq!(rows(&mut index, &[], "gamma", D), Vec::<usize>::new());
    }

    #[test]
    fn body_hits_open_at_the_hit() {
        assert!(!body_hit(&entry("a", "APPLE harvest", "apple"), "apple", D));
        assert!(body_hit(&entry("b", "Notes", "the Apple pie"), "apple", D));
        assert!(!body_hit(&entry("c", "Notes", "x"), "", D));
    }

    #[test]
    fn snippet_context() {
        let (s, r) = snippet("first line\nsome long prefix text before the Needle here\nnext", "needle", D).unwrap();
        assert_eq!(&s[r[0].clone()], "Needle");
        assert!(s.starts_with('…'));
        assert!(s.ends_with("\u{a0}\u{a0}\u{a0}next"));
        let (s, r) = snippet("中文内容测试内容", "内容", D).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(&s[r[1].clone()], "内容");
        assert!(snippet("abc", "x", D).is_none());
    }

    #[test]
    fn match_case_and_whole_word() {
        let all = |hay: &str, q: &str, o| find_all(hay, q, o).into_iter().map(|r| hay[r].to_string()).collect::<Vec<_>>();
        assert_eq!(all("Apple apple APPLE", "apple", D), ["Apple", "apple", "APPLE"]);
        assert_eq!(all("Apple apple APPLE", "Apple", CASE), ["Apple"]);
        assert_eq!(all("pineapple apples apple_pie (apple) 吃apple了 Apple.", "apple", WORD), ["apple", "apple", "Apple"]);
        let both = SearchOptions { case: true, word: true, title_only: false, here: false };
        assert_eq!(all("Apple apple Apples", "Apple", both), ["Apple"]);
        assert_eq!(all("a.b a.bc xa.b", "a.b", WORD), ["a.b"]);
        assert_eq!(all("中文内容测试内容", "内容", WORD), ["内容", "内容"]);
        assert_eq!(all("İstanbul istanbul", "istanbul", WORD).len(), 1);
    }

    #[test]
    fn options_filter_and_rank_hits() {
        let entries = vec![
            entry("a", "Rust notes", "trust the borrow checker"),
            entry("b", "Plans", "learn rust this year"),
            entry("c", "rusty tools", "RUST"),
            entry("d", "Other", "Rust"),
        ];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "rust", D), [0, 2, 1, 3]);
        assert_eq!(rows(&mut index, &entries, "rust", WORD), [0, 1, 2, 3]);
        assert_eq!(rows(&mut index, &entries, "Rust", CASE), [0, 3]);
        assert_eq!(rows(&mut index, &entries, "rust", CASE), [2, 0, 1]);
        assert_eq!(rows(&mut index, &entries, "rust", TITLE), [0, 2]);
        assert!(snippet("learn rust", "rust", TITLE).is_none());
        assert_eq!(rows(&mut index, &entries, "Rust", SearchOptions { case: true, word: true, title_only: true, here: false }), [0]);
        assert_eq!(rows(&mut index, &entries, "rust", D), [0, 2, 1, 3]);
    }

    #[test]
    fn every_term_is_found_somewhere() {
        let entries = vec![
            entry("a", "Rust notes", "the borrow checker"),
            entry("b", "Plans", "learn rust, then write notes"),
            entry("c", "rust", "nothing else"),
            entry("d", "笔记", "搜索功能的说明"),
            entry("e", "Notes and Rust", ""),
        ];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "rust notes", D), [0, 4, 1]);
        assert_eq!(rows(&mut index, &entries, "notes  rust notes", D), [0, 4, 1]);
        assert_eq!(rows(&mut index, &entries, "rust borrow", D), [0]);
        assert_eq!(rows(&mut index, &entries, "rust missing", D), Vec::<usize>::new());
        assert_eq!(rows(&mut index, &entries, "搜索功能", D), [3]);
        assert_eq!(rows(&mut index, &entries, "笔记 说明", D), [3]);
        assert!(body_hit(&entries[0], "rust borrow", D));
        assert!(!body_hit(&entries[4], "rust notes", D));
        assert_eq!(rows(&mut index, &entries, "rust notes", TITLE), [0, 4]);
        let (s, r) = snippet("x\nlearn rust, then write notes", "notes rust", D).unwrap();
        assert_eq!(r.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>(), ["rust", "notes"]);
    }

    /// A result lists the hits on later lines, up to three, each line once,
    /// and each opens at its own place (#467).
    #[test]
    fn further_hits_are_listed_and_found_again() {
        let body = "an apple here, apple there\nno fruit\nApple pie\npear\nbig apple\napple\napple again";
        let more = more_hits(body, &body.to_lowercase(), "apple", D);
        assert_eq!(more.iter().map(|&at| &body[at..at + 5]).collect::<Vec<_>>(), ["Apple", "apple", "apple"]);
        let (text, hits) = hit_line(body, more[1], "apple", D);
        assert_eq!((text.as_str(), hits.len(), hits[0].clone()), ("big apple", 1, 4..9));
        let long = format!("{}apple", "字".repeat(30));
        let (text, hits) = hit_line(&long, long.find("apple").unwrap(), "apple", D);
        assert!(text.starts_with('…') && text.chars().count() == 22 && hits.len() == 1);
        assert!(more_hits("apple apple", "apple apple", "apple", D).is_empty());
        assert_eq!(more_hits("rust\nnone\nnotes", "rust\nnone\nnotes", "notes rust", D), [10]);
        let body = "Apple pie\nan apple, apple\nAPPLE PIE\nan apple, apple";
        assert_eq!(hit_anchor(body, 0, "apple", D), Some(("apple".into(), "Apple pie".into(), 0)));
        assert_eq!(hit_anchor(body, 20, "apple", D), Some(("apple".into(), "an apple, apple".into(), 1)));
        assert_eq!(hit_anchor(body, 26, "pie", D), Some(("pie".into(), "APPLE PIE".into(), 0)));
        assert_eq!(hit_anchor(body, 46, "apple", D), Some(("apple".into(), "an apple, apple".into(), 3)));
    }

    /// The editor finds a further hit again by its line and how many come before it.
    #[test]
    fn body_hit_on_finds_the_line() {
        let doc = crate::docxml::parse("<title>T</title>\n<p>one apple</p>\n<p>an apple, apple pie</p>\n<p>apple</p>\n<p>an apple, apple pie</p>\n<pre lang=\"plaintext\"><code>x\napple\ny</code></pre>\n").unwrap();
        let core = Core::new(doc);
        let at = |line: &str, nth: usize| body_hit_on(&core, "apple", line, nth).map(|(id, r)| (core.text_of(id).unwrap().text.clone(), r.start));
        assert_eq!(at("an apple, apple pie", 1), Some(("an apple, apple pie".into(), 10)));
        assert_eq!(at("an apple, apple pie", 2), Some(("an apple, apple pie".into(), 3)));
        assert_eq!(at("apple", 0), Some(("apple".into(), 0)));
        assert_eq!(at("apple", 1), Some(("x\napple\ny".into(), 2)));
        assert_eq!(at("gone", 0), Some(("one apple".into(), 4)));
    }

    #[test]
    fn key_value_words_filter_by_property() {
        let entries = vec![
            page("a", "周会", "the weekly sync", "tags:\n  - work/team\n  - rust\n状态: 在读\n"),
            page("b", "读书", "a book about rust", "tags:\n  - life\n状态: 在读\n"),
            page("c", "Groceries", "milk", "tags: [life]\n"),
            entry("d", "Plain", "nothing here"),
        ];
        let mut index = Index::default();
        assert_eq!(rows(&mut index, &entries, "tags:work", D), [0]);
        assert_eq!(rows(&mut index, &entries, "TAGS:rust", D), [0]);
        assert_eq!(rows(&mut index, &entries, "tags:rust weekly", D), [0]);
        assert_eq!(rows(&mut index, &entries, "tags:rust milk", D), Vec::<usize>::new());
        assert_eq!(rows(&mut index, &entries, "状态:在读", D), [0, 1]);
        assert_eq!(rows(&mut index, &entries, "状态:在读 tags:life", D), [1]);
        assert_eq!(rows(&mut index, &entries, "tags:life", D), [1, 2]);
        assert_eq!(rows(&mut index, &entries, "tags:nothing", D), Vec::<usize>::new());
        assert_eq!(rows(&mut index, &entries, "tag:life", D), Vec::<usize>::new());
        assert_eq!(terms("at 10:30 TODO:fix"), ["at", "10:30", "TODO:fix"]);
        assert_eq!(rows(&mut index, &entries, "10:30", D), Vec::<usize>::new());
        assert_eq!(terms("see https://a.b/x now"), ["see", "https://a.b/x", "now"]);
        assert_eq!(rows(&mut index, &entries, "https://a.b", D), Vec::<usize>::new());
        // another library's keys, for several searched as one
        let keys: std::rc::Rc<Vec<String>> = vec!["owner".to_string()].into();
        assert_eq!(rows(&mut index, &entries, "tags:work", D), [0]);
        assert_eq!(index.rows(&entries, "tags:work", D, vec![], Some(keys)).rows, Vec::<usize>::new(), "tags is text here: no page holds the words");
        assert_eq!(rows(&mut index, &entries, "tags:work", D), [0], "its own keys again");
    }
}
