//! Words already on a page, changed: PdfCraft finds and rewrites whole paragraphs in one style, and
//! loses spaces and line breaks doing it, so this is Quiet's own.
//!
//! The change is found (old words against new), and only the lines from there on are set again, until
//! one starts where a line of the old paragraph did: the rest are moved, or left alone when they needn't
//! be. A glyph that stays keeps its code, font and distance to the next; what is new is written in the
//! font of what is next to it when that has the letters, else in a face of the system's
//! (typeface.rs). Every glyph is drawn from the operator its neighbour was, so its colour, cut and
//! transparency are those in force there; the pen is then put back where it was for what follows.

use crate::edit::Color;
use crate::geometry::Geometry;
use crate::sheet::{self, aff, doc_dict, linear, paragraphs, Align, Item, Para, Path, Sheet, State};
use crate::text::{cjk, hangul};
use crate::typeface::{Face, Kit, Want};
use crate::{Error, Rect};
use kurbo::{Affine, Point, Vec2};
use pdfcraft_content::{num, serialize_ops, string, Op, Pieces};
use pdfcraft_cos::{Dict, Document, Object, Stream};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// How words are to look; `None` leaves what they have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Type { pub size: Option<f32>, pub color: Option<Color>, pub bold: Option<bool>, pub italic: Option<bool>, /// A family of the system's.
    pub family: Option<String>, pub align: Option<Align>, /// Baseline to baseline, in ems.
    pub lead: Option<f32> }

/// A paragraph on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paragraph { pub text: String, pub rect: Rect, pub size: f32, pub lead: f32, pub color: Color, pub bold: bool, pub italic: bool, pub serif: bool, pub mono: bool, pub family: String, pub align: Align,
    /// How far right its lines may go.
    pub room: f32,
    /// How far in its first line starts.
    pub indent: f32,
    /// When it is painted, against the pictures' `z`: what is over what.
    pub z: usize }

const PRE: &[u8] = b"q\n%Quiet\n";

pub(crate) fn page_of(doc: &Document, page: usize) -> Result<pdfcraft_model::Page, Error> { pdfcraft_model::page_at(doc, page).ok_or(Error::NoPage(page)) }

pub(crate) fn words(doc: &Document, page: usize, g: &Geometry) -> Result<Vec<Paragraph>, Error> {
    let sheets = sheet::read(doc, &page_of(doc, page)?, g)?;
    Ok(paragraphs(&sheets, g).iter().map(|p| {
        let s = &sheets[p.sheet];
        let first = p.cells.iter().find_map(|c| c.glyph).map(|i| &s.shows[&s.glyphs[i].op].state);
        let font = first.and_then(|f| f.font.clone());
        // inside a form: when the form is
        let z = match s.path.first() {
            None => p.cells.iter().filter_map(|c| c.glyph).map(|i| s.glyphs[i].op).max().unwrap_or(0),
            Some(name) => sheets.iter().find(|s| s.path.is_empty()).and_then(|s| s.ops.iter().position(|o| o.is("Do") && o.name(0) == Some(name))).unwrap_or(0),
        };
        Paragraph {
            z, text: p.text(), rect: sheet::shown(p.rect), size: p.em as f32, lead: (p.lead / p.em) as f32, color: first.map_or([0.; 3], |f| sheet::color(doc, &s.resources, &f.fill)),
            bold: font.as_ref().is_some_and(|f| f.bold), italic: font.as_ref().is_some_and(|f| f.italic), serif: font.as_ref().is_some_and(|f| f.serif), mono: font.as_ref().is_some_and(|f| f.mono),
            family: font.map(|f| f.family.clone()).unwrap_or_default(), align: p.align, room: p.room as f32, indent: (p.rows[0].x0 - p.left) as f32,
        }
    }).collect())
}

/// A letter of the new words: one that stays, or one to be written like the glyph `like`.
struct New { text: String, keep: Option<usize>, like: usize, hard: bool, draw: Draw, /// Its width alone.
    w: f64 }

#[derive(Clone, PartialEq)]
enum Draw { /// In the page's font, by its code.
    Own(Vec<u8>), /// In a face of the system's.
    Face(usize, char), /// Nothing: a space its font has none for.
    Gap }

/// Which characters of `new` stay from `old`: for each its place there.
fn kept(old: &[char], new: &[char]) -> Vec<Option<usize>> {
    let a = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let b = old[a..].iter().rev().zip(new[a..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut out = vec![None; new.len()];
    for (i, o) in out.iter_mut().enumerate().take(a) { *o = Some(i) }
    for k in 0..b { out[new.len() - 1 - k] = Some(old.len() - 1 - k) }
    let (o, n) = (&old[a..old.len() - b], &new[a..new.len() - b]);
    // The longest common part of the middle, unless it is too long to look for.
    if o.is_empty() || n.is_empty() || o.len() * n.len() > 4_000_000 { return out }
    let w = n.len() + 1;
    let mut t = vec![0u16; (o.len() + 1) * w];
    for i in (0..o.len()).rev() { for j in (0..n.len()).rev() { t[i * w + j] = if o[i] == n[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) } } }
    let (mut i, mut j) = (0, 0);
    while i < o.len() && j < n.len() {
        if o[i] == n[j] { out[a + j] = Some(a + i); i += 1; j += 1 } else if t[(i + 1) * w + j] >= t[i * w + j + 1] { i += 1 } else { j += 1 }
    }
    out
}

const NOT_FIRST: &str = "，。、；：？！）》」』】〕〉”’…—～·％%,.;:?!)]}»";
const NOT_LAST: &str = "（《「『【〔〈“‘([{«$¥￥";

fn may_break(a: &str, b: &str) -> bool {
    let (Some(x), Some(y)) = (a.chars().last(), b.chars().next()) else { return false };
    if x == ' ' { return y != ' ' }
    if y == ' ' || NOT_FIRST.contains(y) || NOT_LAST.contains(x) { return false }
    let han = |c: char| cjk(c) && !hangul(c);
    han(x) || han(y) || (matches!(x, '-' | '–' | '/') && y.is_alphabetic())
}

/// One line being set: from where to where, and whether the words end it themselves.
struct Set { from: usize, to: usize, hard: bool }

/// The line starting at `i` in `width`.
fn line(new: &[New], step: &dyn Fn(usize) -> f64, i: usize, width: f64) -> Set {
    let (mut x, mut last) = (0., None);
    for j in i..new.len() {
        if new[j].hard { return Set { from: i, to: j, hard: true } }
        let blank = new[j].text == " ";
        if !blank && j > i && x + new[j].w > width + 0.01 { return Set { from: i, to: last.unwrap_or(j), hard: false } }
        if new.get(j + 1).is_some_and(|n| !n.hard && may_break(&new[j].text, &n.text)) { last = Some(j + 1) }
        x += step(j);
    }
    Set { from: i, to: new.len(), hard: true }
}

/// Where each of a line's letters goes (blanks at its end left out).
fn place(new: &[New], step: &dyn Fn(usize) -> f64, s: &Set, x0: f64, width: f64, align: Align, em: f64) -> Vec<(usize, f64)> {
    let end = (s.from..s.to).rev().find(|i| new[*i].text != " ").map_or(s.from, |i| i + 1);
    let (mut out, mut x) = (vec![], x0);
    for i in s.from..end { out.push((i, x)); x += if i + 1 < end { step(i) } else { new[i].w } }
    let free = width - (x - x0);
    let shift = match align { Align::Center => free / 2., Align::Right => free, _ => 0. };
    for o in &mut out { o.1 += shift }
    if align == Align::Justify && !s.hard && free > 0. {
        let mut gaps: Vec<usize> = (1..out.len()).filter(|k| new[out[k - 1].0].text == " " && new[out[*k].0].text != " ").collect();
        if gaps.len() < 3 || free / gaps.len() as f64 > em * 1.2 { gaps = (1..out.len()).filter(|k| may_break(&new[out[k - 1].0].text, &new[out[*k].0].text) || cjk(new[out[k - 1].0].text.chars().last().unwrap_or(' '))).collect() }
        if !gaps.is_empty() && free / gaps.len() as f64 <= em * 1.2 {
            let (each, mut n) = (free / gaps.len() as f64, 0);
            for (k, o) in out.iter_mut().enumerate() { if gaps.get(n) == Some(&k) { n += 1 } o.1 += each * n as f64 }
        }
    }
    out
}

/// Scripts whose letters change with their neighbours: not set here.
fn joined(c: char) -> bool { matches!(c as u32, 0x0590..=0x08FF | 0x0900..=0x0DFF | 0x0E80..=0x109F | 0x1780..=0x17FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF) }

fn clean(text: &str) -> Vec<char> { text.replace("\r\n", "\n").chars().map(|c| match c { '\r' | '\u{2028}' | '\u{2029}' => '\n', '\t' | '\u{a0}' => ' ', c => c }).filter(|c| *c == '\n' || !c.is_control()).collect() }

/// `rewrite`, and what is below in the same column moved down when the words need more lines than
/// they had: unless a line, a box or a picture is in the way, or the page ends.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reword(doc: &mut Document, page: usize, g: &Geometry, at: usize, was: &str, text: &str, set: &Type, to: Option<Rect>, pictures: &[Rect]) -> Result<(), Error> {
    let look = |doc: &Document| -> Result<(Vec<Para>, Vec<(kurbo::Rect, bool)>), Error> { let s = sheet::read(doc, &page_of(doc, page)?, g)?; let p = paragraphs(&s, g); Ok((p, s.into_iter().flat_map(|s| s.shapes).map(|s| (s.rect, s.loose)).collect())) };
    let (all, shapes) = look(doc)?;
    let me = all.get(at).filter(|p| p.text() == was).map(|_| at).or_else(|| all.iter().position(|p| p.text() == was)).ok_or(Error::Nothing)?;
    let old = all[me].rect;
    let mut done = doc.clone();
    let end = rewrite(&mut done, page, g, me, was, text, set, to)?;
    if to.is_some() || end <= old.y1 + 1. { *doc = done; return Ok(()) }
    let column = |r: &kurbo::Rect| r.x0 < old.x1 - 2. && r.x1 > old.x0 + 2.;
    let mut below: Vec<&Para> = all.iter().enumerate().filter(|(i, p)| *i != me && column(&p.rect) && p.rect.y0 > old.y1 - all[me].em * 0.5).map(|(_, p)| p).collect();
    below.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0));
    // A wide gap gives way down to a line's, or if that isn't enough to a third of one; a narrow one
    // stays as it is.
    let room = |least: f64| {
        let (mut was_end, mut now_end, mut moves) = (old.y1, end, vec![]);
        for p in &below {
            let gap = (p.rect.y0 - was_end).min(p.em * least).max(0.);
            let by = now_end + gap - p.rect.y0;
            if by < 0.5 { break }
            moves.push((*p, by));
            (was_end, now_end) = (was_end.max(p.rect.y1), p.rect.y1 + by);
        }
        let last = moves.last().map_or(end, |(p, by)| p.rect.y1 + by);
        let crossed = |r: &kurbo::Rect| column(r) && r.y1 > old.y1 - 1. && r.y0 < last && !(r.y0 < old.y0 && r.y1 > last);
        (!(last > g.size.1 - 14. || shapes.iter().any(|(r, loose)| crossed(r) && !(*loose && moves.iter().any(|(p, _)| with(p, r))) && !(*loose && with(&all[me], r))) || pictures.iter().any(|r| crossed(&kurbo::Rect::new(r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64))))).then_some(moves)
    };
    let Some(moves) = room(1.).or_else(|| room(0.35)) else { *doc = done; return Ok(()) };
    let moves: Vec<(usize, f64)> = moves.iter().filter_map(|(p, by)| Some((all.iter().position(|q| std::ptr::eq(q, *p))?, *by))).collect();
    move_down(doc, page, g, &moves)?;
    let (all, _) = look(doc)?;
    let me = all.iter().position(|p| p.text() == was && (p.rect.y0 - old.y0).abs() < 1. && (p.rect.x0 - old.x0).abs() < 1.).ok_or(Error::Nothing)?;
    rewrite(doc, page, g, me, was, text, set, to).map(|_| ())
}

/// Whether a shape is the paragraph's own: a ground behind a few of its words, a line under them.
pub(crate) fn with(p: &Para, r: &kurbo::Rect) -> bool { p.rect.inflate(4., 4.).contains_rect(*r) }

/// Paragraphs, by their places, each so much further down.
fn move_down(doc: &mut Document, page: usize, g: &Geometry, moves: &[(usize, f64)]) -> Result<(), Error> {
    let sheets = sheet::read(doc, &page_of(doc, page)?, g)?;
    let all = paragraphs(&sheets, g);
    for (n, s) in sheets.iter().enumerate() {
        let (mut gone, mut letters) = (HashSet::new(), vec![]);
        for (p, by) in moves.iter().map(|(i, by)| (&all[*i], *by)).filter(|(p, _)| p.sheet == n) {
            for i in p.cells.iter().filter_map(|c| c.glyph).chain(p.rows.iter().flat_map(|r| r.tail.iter().copied())) {
                let gl = &s.glyphs[i];
                for t in std::iter::once(i).chain(gl.twins.iter().copied()) {
                    let gl = &s.glyphs[t];
                    gone.insert(t);
                    letters.push(Letter { like: t, draw: Draw::Own(gl.code.clone()), x: gl.raw.origin.x, y: gl.raw.origin.y + by });
                }
            }
        }
        if gone.is_empty() { continue }
        let slid: Vec<(usize, Vec2)> = s.shapes.iter().enumerate().filter(|(_, h)| h.loose).filter_map(|(i, h)| Some((i, Vec2::new(0., moves.iter().find(|(p, _)| all[*p].sheet == n && with(&all[*p], &h.rect))?.1)))).collect();
        let data = draw(s, &gone, &letters, &slid, &Look { k: 1., color: None, bold: false, italic: false, own: None }, &[], &[])?;
        put_back(doc, &page_of(doc, page)?, &s.path, data, &[])?;
    }
    Ok(())
}

/// Changes paragraph `at` of the page, whose words must be `was`: to `text`, with the looks in `set`,
/// in the box `to` (its corner and its width; what it needs goes below). Gives back where it ends.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rewrite(doc: &mut Document, page: usize, g: &Geometry, at: usize, was: &str, text: &str, set: &Type, to: Option<Rect>) -> Result<f64, Error> {
    let p = page_of(doc, page)?;
    let sheets = sheet::read(doc, &p, g)?;
    let all = paragraphs(&sheets, g);
    // The page may have been read again since it was picked.
    let para = all.get(at).filter(|p| p.text() == was).or_else(|| all.iter().find(|p| p.text() == was)).ok_or(Error::Nothing)?;
    let s = &sheets[para.sheet];
    let (old, chars) = (para.cells.iter().enumerate().flat_map(|(i, c)| c.text.chars().map(move |ch| (i, ch))).collect::<Vec<_>>(), clean(text));
    if chars.len() > 100_000 { return Err(Error::TooComplex) }
    let changed = chars.iter().collect::<String>() != was;
    if (changed || set.family.is_some()) && (chars.iter().any(|c| joined(*c)) || was.chars().any(joined)) { return Err(Error::Refused("letters of this script change with their neighbours".into())) }

    let mut kit = Kit::default();
    let new = letters(s, para, &old, &chars, set, &mut kit)?;
    let k = set.size.map_or(1., |v| v.clamp(1., 1000.) as f64 / para.em);
    let restyled = set.color.is_some() || set.bold == Some(true) || set.italic == Some(true) || set.family.is_some() || k != 1.;
    let (mut dx, mut dy, mut right) = (0., 0., para.right);
    let mut again = k != 1. || set.family.is_some() || set.align.is_some() || set.lead.is_some();
    if let Some(r) = to {
        (dx, dy) = (r.x0 as f64 - para.rect.x0, r.y0 as f64 - para.rect.y0);
        let w = (r.x1 - r.x0) as f64;
        if (w - para.rect.width()).abs() > 0.5 { again = true; right = para.rect.x0 + w.max(para.em) }
    }
    let align = set.align.unwrap_or(para.align);
    // One line grows as far as there is room before it breaks.
    if para.rows.len() == 1 && right == para.right && para.align != Align::Center { right = para.room.max(right) }
    if para.align == Align::Right && para.rows.len() == 1 { right = para.rows[0].x1 }

    // How far on the next letter is.
    let glyph = |i: usize| new[i].keep.and_then(|c| para.cells[c].glyph).map(|g| &s.glyphs[g].raw);
    let space = space_width(para, s) * k;
    let step = |i: usize| -> f64 {
        let n = new.get(i + 1);
        let next = n.and_then(|n| n.keep).filter(|b| new[i].keep.is_some_and(|a| a + 1 == *b && para.cells[a].row == para.cells[*b].row));
        if new[i].text == " " { return if new[i].w > para.em * k * 0.6 && new[i].keep.is_some() { new[i].w } else { space } }
        // The blank after it may be no glyph: its own width then.
        if next.is_some() && let (Some(a), Some(b)) = (glyph(i), glyph(i + 1)) { return (b.origin.x - a.origin.x) * k }
        new[i].w
    };
    let rows = &para.rows;
    let lead = set.lead.map_or(para.lead * k, |l| l.clamp(0.5, 5.) as f64 * para.em * k);
    let top = rows[0].y + para.em * (k - 1.) * 0.8;
    let y = |r: usize| if again { top + r as f64 * lead } else { rows.get(r).map_or_else(|| rows[rows.len() - 1].y + (r + 1 - rows.len()) as f64 * para.lead, |r| r.y) };

    // Lines before the change stay. The one above it too, unless the change is in the first word
    // below: it may have become short enough to go up.
    let first = (0..new.len().max(para.cells.len())).find(|i| new.get(*i).and_then(|n| n.keep) != Some(*i) || *i >= para.cells.len()).unwrap_or(usize::MAX);
    let mut start = 0;
    if !again {
        start = if first == usize::MAX { rows.len() } else { rows.iter().position(|r| r.cells.contains(&first)).unwrap_or(rows.len() - 1) };
        if start > 0 && start < rows.len() {
            let c = &rows[start].cells;
            if !para.cells[c.start..first.clamp(c.start, c.end)].iter().any(|c| c.text == " ") { start -= 1 }
        }
    }
    // From where on everything stays as it was, whole lines of it.
    let mut tail = new.len();
    while tail > 0 && new[tail - 1].keep.is_some_and(|k| k + (new.len() - tail) + 1 == para.cells.len()) { tail -= 1 }

    let mut put: Vec<(usize, f64, f64)> = vec![]; // letter, x, y of its line's baseline
    let mut blanks: Vec<(usize, f64, f64)> = vec![]; // glyphs that aren't words, and how far they move
    let keep_row = |r: usize, down: f64, put: &mut Vec<(usize, f64, f64)>, blanks: &mut Vec<(usize, f64, f64)>| {
        let shift = new.len() as isize - para.cells.len() as isize;
        for c in rows[r].cells.clone() {
            let i = if c < first { c } else { (c as isize + shift) as usize };
            if let Some(gl) = glyph(i) { put.push((i, gl.origin.x + dx, rows[r].y + down)) }
        }
        blanks.extend(rows[r].tail.iter().map(|t| (*t, dx, down)));
    };
    for r in 0..start { keep_row(r, dy, &mut put, &mut blanks) }
    let mut i = if start < rows.len() { rows[start].cells.start } else { new.len() };
    let mut r = start;
    let mut fresh = false;
    while i < new.len() {
        if !again && i >= tail && let Some(o) = new[i].keep.and_then(|o| rows.iter().position(|r| r.cells.start == o)) {
            let down = y(r) - rows[o].y + dy;
            for q in o..rows.len() { keep_row(q, down, &mut put, &mut blanks) }
            break;
        }
        // A line after a break of the writer's starts as the first one does in a centred paragraph, else at the margin.
        let x0 = if r == 0 && !fresh && align != Align::Center && set.align.is_none() { rows[0].x0 } else { para.left.min(if align == para.align { para.left } else { para.rect.x0 }) };
        let (x0, width) = if align == Align::Center && para.rows.len() == 1 && para.right == right { let c = (rows[0].x0 + rows[0].x1) / 2.; let half = (c - 18.).min(g.size.0 - 18. - c).max((rows[0].x1 - rows[0].x0) / 2.); (c - half, half * 2.) } else { (x0, right - x0) };
        let l = line(&new, &step, i, width.max(para.em));
        // A line that comes out as it was keeps every place in it.
        let ends = (l.to..new.len()).find(|j| new[*j].text != " " || new[*j].hard).unwrap_or(new.len());
        if !again && let Some(o) = new[i].keep.and_then(|o| rows.iter().position(|r| r.cells.start == o)) && rows[o].cells.len() == ends - i && (i..ends).all(|j| new[j].keep == Some(rows[o].cells.start + j - i)) {
            let down = y(r) - rows[o].y + dy;
            for (c, j) in rows[o].cells.clone().zip(i..) { if let Some(gl) = para.cells[c].glyph { put.push((j, s.glyphs[gl].raw.origin.x + dx, rows[o].y + down)) } }
            blanks.extend(rows[o].tail.iter().map(|t| (*t, dx, down)));
            (i, r) = (ends, r + 1);
            continue;
        }
        put.extend(place(&new, &step, &l, x0, width, align, para.em * k).into_iter().map(|(i, x)| (i, x + dx, y(r) + dy)));
        i = l.to;
        if l.hard && i < new.len() { i += 1; fresh = true }
        // Blanks the line was broken at.
        else { while i < new.len() && new[i].text == " " && !new[i].hard { i += 1 } }
        r += 1;
    }

    // What stays exactly where it is, as it is, isn't touched.
    let mut stay: HashSet<usize> = HashSet::new();
    let mut runs: Vec<Letter> = vec![];
    for (i, x, y) in &put {
        let n = &new[*i];
        if n.draw == Draw::Gap { continue }
        let own = n.keep.and_then(|c| para.cells[c].glyph);
        let like = &s.glyphs[n.like].raw;
        // A letter raised or lowered from its line stays so.
        let off = like.origin.y - para.rows[row_of(para, s, n.like)].y;
        if let Some(gl) = own.filter(|_| !restyled) && (s.glyphs[gl].raw.origin.x - x).abs() < 0.01 && (like.origin.y - (y + off)).abs() < 0.01 { stay.insert(gl); continue }
        runs.push(Letter { like: n.like, draw: n.draw.clone(), x: *x, y: y + off * k });
    }
    for (t, ddx, ddy) in &blanks {
        if ddx.abs() < 0.01 && ddy.abs() < 0.01 && !restyled { stay.insert(*t); continue }
        let gl = &s.glyphs[*t];
        runs.push(Letter { like: *t, draw: Draw::Own(gl.code.clone()), x: gl.raw.origin.x + ddx, y: gl.raw.origin.y + ddy });
    }
    let mut gone: HashSet<usize> = para.cells.iter().filter_map(|c| c.glyph).chain(para.rows.iter().flat_map(|r| r.tail.iter().copied())).filter(|g| !stay.contains(g)).collect();
    for t in gone.clone() { gone.extend(&s.glyphs[t].twins) }
    let end = put.iter().map(|p| p.2 + para.em * k * 0.2).fold(para.rect.y0, f64::max);
    if gone.is_empty() && runs.is_empty() { return Ok(end) }
    // moved, it is a paragraph of its own wherever it comes to stand
    let own = if para.own == 0 && dx.hypot(dy) > 0.01 { sheet::another() } else { para.own };
    let look = Look { k, color: set.color, bold: set.bold == Some(true) && set.family.is_none(), italic: set.italic == Some(true) && set.family.is_none(), own: Some(own) };
    let faces = kit.write(doc)?;
    let names = names(doc, &s.resources, faces.len());
    // Moved as it is, what is behind its words goes with them.
    let slid: Vec<(usize, Vec2)> = if !changed && !again && (dx, dy) != (0., 0.) { s.shapes.iter().enumerate().filter(|(_, h)| h.loose && with(para, &h.rect)).map(|(i, _)| (i, Vec2::new(dx, dy))).collect() } else { vec![] };
    let data = draw(s, &gone, &runs, &slid, &look, &faces, &names)?;
    let fonts: Vec<(Vec<u8>, Object)> = names.into_iter().zip(faces).map(|(n, f)| (n, f.font)).collect();
    put_back(doc, &p, &s.path, data, &fonts)?;
    Ok(end)
}

/// Which of its paragraph's lines a glyph is on.
fn row_of(p: &Para, s: &Sheet, glyph: usize) -> usize {
    p.cells.iter().find(|c| c.glyph == Some(glyph)).map(|c| c.row).unwrap_or_else(|| { let y = s.glyphs[glyph].raw.origin.y; (0..p.rows.len()).min_by(|a, b| (p.rows[*a].y - y).abs().total_cmp(&(p.rows[*b].y - y).abs())).unwrap_or(0) })
}

/// The paragraph's usual blank: its font's, or where it isn't drawn, the middle one of its last line
/// (the others may be stretched).
fn space_width(p: &Para, s: &Sheet) -> f64 {
    let gap = |rows: std::ops::Range<usize>| {
        let mut all: Vec<f64> = vec![];
        for r in &p.rows[rows] {
            let c = &p.cells[r.cells.clone()];
            for w in c.windows(3) {
                if w[1].text == " " && let (Some(a), Some(b)) = (w[0].glyph, w[2].glyph) { let (a, b) = (&s.glyphs[a].raw, &s.glyphs[b].raw); all.push(b.origin.x - a.origin.x - a.advance) }
            }
        }
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 2).copied().filter(|g| *g > p.em * 0.1 && *g < p.em * 0.6)
    };
    let n = p.rows.len();
    let loose = p.align == Align::Justify;
    let own = p.cells.iter().find_map(|c| c.glyph).and_then(|g| s.shows[&s.glyphs[g].op].state.font.clone()).and_then(|f| { let c = f.metrics.encode(" ")?; Some(f.metrics.width(f.metrics.codes(&c).first()?.0) * p.em) }).filter(|w| *w > p.em * 0.1 && *w < p.em * 0.6);
    if loose { gap(n - 1..n).or(own) } else { gap(0..n).or(own) }.unwrap_or(p.em * 0.28)
}

fn letters(s: &Sheet, para: &Para, old: &[(usize, char)], chars: &[char], set: &Type, kit: &mut Kit) -> Result<Vec<New>, Error> {
    let k = set.size.map_or(1., |v| v.clamp(1., 1000.) as f64 / para.em);
    let from = kept(&old.iter().map(|o| o.1).collect::<Vec<_>>(), chars);
    let mut out: Vec<New> = vec![];
    let near = |i: usize| from[..i].iter().rev().flatten().chain(from[i..].iter().flatten()).find_map(|o| para.cells[old[*o].0].glyph).or_else(|| para.cells.iter().find_map(|c| c.glyph));
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' { out.push(New { text: "\n".into(), keep: None, like: 0, hard: true, draw: Draw::Gap, w: 0. }); i += 1; continue }
        // A glyph stays when every letter it draws does.
        if let Some(cell) = from[i].map(|o| old[o].0) {
            let n = para.cells[cell].text.chars().count();
            let whole = (from[i].unwrap() == 0 || old[from[i].unwrap() - 1].0 != cell) && (0..n).all(|k| from.get(i + k).copied().flatten() == Some(from[i].unwrap() + k));
            if whole && (set.family.is_none() || c == ' ') {
                let glyph = para.cells[cell].glyph;
                let (like, draw, w) = match glyph { Some(g) => (g, Draw::Own(s.glyphs[g].code.clone()), s.glyphs[g].raw.advance * k), None => (near(i).ok_or(Error::Nothing)?, Draw::Gap, para.em * 0.28 * k) };
                out.push(New { text: para.cells[cell].text.clone(), keep: Some(cell), like, hard: false, draw, w });
                i += n;
                continue;
            }
        }
        // Written like what stands before it, as when typing.
        let like = match from[i] { Some(o) => para.cells[old[o].0].glyph.or_else(|| near(i)), None => near(i) }.ok_or(Error::Nothing)?;
        let st = &s.shows[&s.glyphs[like].op].state;
        let f = st.font.as_ref().ok_or(Error::Nothing)?;
        let raw = &s.glyphs[like].raw;
        let across = (st.ctm * s.glyphs[like].tm * Point::new(1., 0.) - st.ctm * s.glyphs[like].tm * Point::ORIGIN).hypot();
        let own = set.family.is_none().then(|| f.metrics.encode(c.encode_utf8(&mut [0; 4]))).flatten().filter(|b| {
            let code = f.metrics.codes(b).first().map_or(0, |c| c.0);
            c == ' ' || (has(s, f, code) && f.metrics.has_outline(code) != Some(false) && !f.metrics.text_is_guess(code))
        });
        let spacing = st.tc * st.tz * across;
        let (draw, w) = match own {
            Some(b) => { let code = f.metrics.codes(&b).first().map_or(0, |c| c.0); (Draw::Own(b), f.metrics.width(code) * (st.size * st.tz).abs() * across + spacing) }
            None if c == ' ' => (Draw::Gap, para.em * 0.28),
            None => {
                let want = Want { family: set.family.clone().unwrap_or_else(|| f.family.clone()), bold: set.bold.unwrap_or(f.bold), italic: set.italic.unwrap_or(f.italic), serif: f.serif, mono: f.mono };
                let (face, w) = kit.face(&want, c).ok_or_else(|| Error::Refused(format!("no font has {c:?}")))?;
                (Draw::Face(face, c), w / 1000. * raw.em * st.tz.abs() + spacing)
            }
        };
        out.push(New { text: c.to_string(), keep: None, like, hard: false, draw, w: w * k });
        i += 1;
    }
    Ok(out)
}

/// Whether a font has a glyph for `code`: a cut-down one's widths and encoding may say so when it hasn't.
fn has(s: &Sheet, f: &std::rc::Rc<sheet::Font>, code: u32) -> bool {
    if !f.metrics.subset || f.metrics.has_outline(code).is_some() { return true }
    if let (Some(g), Some(n)) = (&f.glyphs, u8::try_from(code).ok().and_then(|c| f.names.get(&c))) { return g.contains(n) }
    s.glyphs.iter().any(|g| s.shows[&g.op].state.font.as_ref().is_some_and(|x| std::rc::Rc::ptr_eq(x, f)) && f.metrics.codes(&g.code).first().is_some_and(|c| c.0 == code))
}

/// A glyph to draw: like which, what, and where its origin goes (view space).
struct Letter { like: usize, draw: Draw, x: f64, y: f64 }

struct Look { k: f64, color: Option<Color>, bold: bool, italic: bool, /// `sheet::apart`; `None`: each letter as the one it is like.
    own: Option<i64> }


fn names(doc: &Document, resources: &Dict, n: usize) -> Vec<Vec<u8>> {
    let there = doc_dict(doc, resources, b"Font").unwrap_or_default();
    (0..).map(|i| format!("Quiet{i}").into_bytes()).filter(|n| !there.contains(n)).take(n).collect()
}

fn up(op: &Op) -> Op { let mut o = op.clone(); o.op = o.op.to_ascii_uppercase(); o }
fn rgb(op: &str, c: Color) -> Op { Op::new(op, c.iter().map(|v| num((v.clamp(0., 1.) as f64 * 1000.).round() / 1000.)).collect()) }
fn round(v: f64) -> f64 { (v * 1e5).round() / 1e5 }
pub(crate) fn matrix(op: &str, m: Affine) -> Op { Op::new(op, m.as_coeffs().map(|v| num(round(v))).to_vec()) }

/// The sheet's pieces with the glyphs in `gone` out and `letters` in, and the shapes in `slid` moved.
fn draw(s: &Sheet, gone: &HashSet<usize>, letters: &[Letter], slid: &[(usize, Vec2)], look: &Look, faces: &[Face], names: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, Error> {
    let mut by: BTreeMap<usize, Vec<Vec<&Letter>>> = BTreeMap::new();
    for l in letters {
        let op = s.glyphs[l.like].op;
        let runs = by.entry(op).or_default();
        let face = |l: &Letter| match l.draw { Draw::Face(f, _) => Some(f), _ => None };
        // One stretch: the same font, on the same line, going on to the right.
        match runs.last_mut().filter(|r| { let b = r[r.len() - 1]; face(b) == face(l) && (b.y - l.y).abs() < 0.005 && l.x >= b.x }) { Some(r) => r.push(l), None => runs.push(vec![l]) }
    }
    let touched: std::collections::BTreeSet<usize> = by.keys().copied().chain(gone.iter().map(|g| s.glyphs[*g].op)).collect();
    let mut swap: BTreeMap<usize, Vec<Op>> = BTreeMap::new();
    let mut after: BTreeMap<usize, Vec<Op>> = BTreeMap::new();
    for i in touched {
        let (show, op) = (&s.shows[&i], &s.ops[i]);
        let st = &show.state;
        let unit = st.size * st.tz;
        let mut out = vec![];
        if op.is("\"") { out.push(Op::new("Tw", vec![num(st.tw)])); out.push(Op::new("Tc", vec![num(st.tc)])) }
        if op.is("'") || op.is("\"") { out.push(Op::new("T*", vec![])) }
        // What stays of it, the pen moved over what doesn't.
        let mut parts: Vec<Object> = vec![];
        let (mut bytes, mut skip, mut any) = (vec![], 0., false);
        let flush = |bytes: &mut Vec<u8>, parts: &mut Vec<Object>| if !bytes.is_empty() { parts.push(string(std::mem::take(bytes))) };
        for item in &show.items {
            match item {
                Item::Skip(v) => skip += v,
                Item::Glyph(g) if gone.contains(g) => skip -= if unit == 0. { 0. } else { s.glyphs[*g].advance * 1000. / unit },
                Item::Glyph(g) => {
                    if skip != 0. { flush(&mut bytes, &mut parts); parts.push(num(round(skip))); skip = 0. }
                    bytes.extend(&s.glyphs[*g].code);
                    any = true;
                }
            }
        }
        flush(&mut bytes, &mut parts);
        if skip != 0. { parts.push(num(round(skip))) }
        let runs = by.remove(&i).unwrap_or_default();
        if (runs.is_empty() || any) && !parts.is_empty() { out.push(Op::new("TJ", vec![Object::Array(parts)])) }
        let mut here = false;
        for r in &runs {
            let (ops, bbox) = stretch(s, st, r, look, faces, names)?;
            let ops = sheet::apart(look.own.unwrap_or(s.glyphs[r[0].like].own), ops);
            // Cut away where it now goes: drawn after the cut is over, all it needs set again.
            let cut = st.clips.iter().filter(|(d, c)| *d > 0 && !c.inflate(1., 1.).contains_rect(bbox)).map(|c| c.0).min();
            let mut place = cut.and_then(|d| s.closes.iter().find(|(o, open, _)| *o > i && *open < d)).map(|(o, _, ctm)| (*o, *ctm));
            // Something painted later would cover it: drawn after that.
            let own = |h: &sheet::Shape| h.clips.iter().all(|(_, c)| c.inflate(1., 1.).contains_rect(bbox));
            if let Some(h) = s.shapes.iter().rev().take_while(|h| h.ops.end - 1 > place.map_or(i, |p| p.0)).find(|h| { let r = h.rect.intersect(bbox); r.width() > 0.5 && r.height() > 0.5 && own(h) }) { place = Some((h.ops.end - 1, h.ctm)) }
            match place {
                Some((o, ctm)) => {
                    let v = after.entry(o).or_default();
                    v.extend(alone(st, ctm.inverse() * st.ctm, ops));
                }
                None => { out.extend(ops); here = true }
            }
        }
        if here || (!any && !runs.is_empty()) {
            // The pen back where what follows expects it.
            out.push(matrix("Tm", show.tlm));
            if show.along != 0. && unit != 0. { out.push(Op::new("TJ", vec![Object::Array(vec![num(round(-show.along * 1000. / unit))])])) }
        }
        swap.insert(i, out);
        // Words given for reading aloud or copying no longer say what is there.
        for m in &show.marked {
            let mut o = s.ops[*m].clone();
            if let Some(Object::Dict(d)) = o.operands.get_mut(1) && d.contains(b"ActualText") { d.remove(b"ActualText"); swap.insert(*m, vec![o]); }
        }
    }
    let mut edits: Vec<(std::ops::Range<usize>, Vec<u8>)> = vec![];
    for (i, by) in slid {
        let h = &s.shapes[*i];
        let m = h.ctm.inverse() * Affine::translate(*by) * h.ctm;
        let at = s.ops[h.ops.start].span.start;
        edits.push((at..at, [b"\n".to_vec(), serialize_ops(&[Op::new("q", vec![]), matrix("cm", m)])].concat()));
        after.entry(h.ops.end - 1).or_default().insert(0, Op::new("Q", vec![]));
    }
    for (i, ops) in swap { let mut b = b"\n".to_vec(); b.extend(serialize_ops(&ops)); edits.push((s.ops[i].span.clone(), b)) }
    for (i, ops) in after { let mut b = b"\n".to_vec(); b.extend(serialize_ops(&ops)); let e = s.ops[i].span.end; edits.push((e..e, b)) }
    edits.sort_by_key(|e| (e.0.start, e.0.end));
    Ok(s.pieces.splice(edits))
}

/// `ops` that show words as they would where `st` is in force, wherever they are put; `m` is their matrix there.
pub(crate) fn alone(st: &State, m: Affine, ops: Vec<Op>) -> Vec<Op> {
    let mut v = vec![Op::new("q", vec![]), matrix("cm", m)];
    v.extend(st.gs.iter().chain(&st.fill).chain(&st.stroke).cloned());
    v.push(Op::new("BT", vec![]));
    v.push(Op::new("Tf", vec![Object::Name(st.name.clone()), num(st.size)]));
    for (o, x) in [("Tc", st.tc), ("Tw", st.tw), ("Tz", st.tz * 100.), ("Ts", st.ts), ("Tr", st.tr as f64), ("w", st.lw)] { v.push(Op::new(o, vec![num(x)])) }
    v.extend(ops);
    v.extend([Op::new("ET", vec![]), Op::new("Q", vec![])]);
    v
}

/// A paragraph's letters where they are, by the operators they come from.
pub(crate) fn letters_of<'a>(s: &'a Sheet, p: &Para) -> Result<Vec<(&'a State, Vec<Op>)>, Error> {
    let mut by: BTreeMap<usize, Vec<Vec<Letter>>> = BTreeMap::new();
    for i in p.cells.iter().filter_map(|c| c.glyph).chain(p.rows.iter().flat_map(|r| r.tail.iter().copied())) {
        for t in std::iter::once(i).chain(s.glyphs[i].twins.iter().copied()) {
            let g = &s.glyphs[t];
            let l = Letter { like: t, draw: Draw::Own(g.code.clone()), x: g.raw.origin.x, y: g.raw.origin.y };
            let runs = by.entry(g.op).or_default();
            match runs.last_mut().filter(|r| { let b = &r[r.len() - 1]; (b.y - l.y).abs() < 0.005 && l.x >= b.x }) { Some(r) => r.push(l), None => runs.push(vec![l]) }
        }
    }
    let look = Look { k: 1., color: None, bold: false, italic: false, own: Some(0) };
    by.into_iter().map(|(op, runs)| {
        let st = &s.shows[&op].state;
        let ops = runs.iter().map(|r| Ok(stretch(s, st, &r.iter().collect::<Vec<_>>(), &look, &[], &[])?.0)).collect::<Result<Vec<_>, Error>>()?;
        Ok((st, ops.concat()))
    }).collect()
}

/// Letters on one line in one font, and the box they take.
fn stretch(s: &Sheet, st: &State, r: &[&Letter], look: &Look, faces: &[Face], names: &[Vec<u8>]) -> Result<(Vec<Op>, kurbo::Rect), Error> {
    let g = &s.glyphs[r[0].like];
    let font = st.font.as_ref().ok_or(Error::Nothing)?;
    let mut lin = linear(g.tm);
    if look.italic { lin *= Affine::new([1., 0., 0.21, 1., 0., 0.]) }
    let across = linear(st.ctm) * lin;
    // The box is worked out in view space, the pen moved in text space.
    let one = across * Point::new(1., 0.);
    let one = Vec2::new(one.x, one.y).dot(Vec2::new(1., 0.));
    if one.abs() < 1e-9 || st.ctm.determinant().abs() < 1e-12 { return Err(Error::Refused("these words are drawn flat".into())) }
    let at = st.ctm.inverse() * Point::new(r[0].x, r[0].y) - (lin * Point::new(0., st.ts)).to_vec2();
    let c = lin.as_coeffs();
    let mut out = vec![];
    let mut back = vec![];
    let size = st.size * look.k;
    let face = match r[0].draw { Draw::Face(f, _) => Some(f), _ => None };
    if face.is_some() || look.k != 1. {
        out.push(Op::new("Tf", vec![Object::Name(face.map_or_else(|| st.name.clone(), |f| names[f].clone())), num(round(size))]));
        back.push(Op::new("Tf", vec![Object::Name(st.name.clone()), num(st.size)]));
    }
    let black = |op: &str| vec![Op::new(op, vec![num(0.)])];
    if let Some(c) = look.color { out.push(rgb("rg", c)); back.extend(if st.fill.is_empty() { black("g") } else { st.fill.clone() }) }
    if look.bold {
        match look.color { Some(c) => out.push(rgb("RG", c)), None => out.extend(if st.fill.is_empty() { black("G") } else { st.fill.iter().map(up).collect() }) }
        let em = (linear(g.tm) * Point::new(0., size)).to_vec2().hypot();
        out.push(Op::new("w", vec![num(round(em * 0.03))]));
        out.push(Op::new("Tr", vec![num(2.)]));
        back.push(Op::new("Tr", vec![num(st.tr as f64)]));
        back.push(Op::new("w", vec![num(st.lw)]));
        back.extend(if st.stroke.is_empty() { black("G") } else { st.stroke.clone() });
    }
    out.push(matrix("Tm", Affine::new([c[0], c[1], c[2], c[3], at.x, at.y])));
    let unit = size * st.tz;
    let (mut parts, mut bytes, mut pen): (Vec<Object>, Vec<u8>, f64) = (vec![], vec![], 0.);
    for l in r {
        let want = (l.x - r[0].x) / one;
        let (code, w) = match &l.draw {
            Draw::Own(b) => {
                let (n, len) = font.metrics.codes(b).first().copied().unwrap_or((0, 1));
                (b.clone(), (font.metrics.width(n) * size + st.tc + if n == 32 && len == 1 { st.tw } else { 0. }) * st.tz)
            }
            Draw::Face(f, ch) => { let (code, w) = faces[*f].chars.get(ch).copied().unwrap_or_default(); (code.to_be_bytes().to_vec(), (w / 1000. * size + st.tc) * st.tz) }
            Draw::Gap => continue,
        };
        let adj = (pen - want) * 1000. / unit;
        if adj.abs() > 0.5 {
            if !bytes.is_empty() { parts.push(string(std::mem::take(&mut bytes))) }
            let v = (adj * 100.).round() / 100.;
            parts.push(num(v));
            pen -= v / 1000. * unit;
        }
        bytes.extend(code);
        pen += w;
    }
    if !bytes.is_empty() { parts.push(string(bytes)) }
    out.push(Op::new("TJ", vec![Object::Array(parts)]));
    out.extend(back);
    let em = g.raw.em * look.k;
    let end = r[r.len() - 1];
    Ok((out, kurbo::Rect::new(r[0].x, r[0].y - em * 0.8, end.x + em * 0.5, end.y + em * 0.2)))
}

/// The sheet's new pieces written where they came from, `fonts` among its resources.
fn put_back(doc: &mut Document, p: &pdfcraft_model::Page, path: &Path, data: Vec<Vec<u8>>, fonts: &[(Vec<u8>, Object)]) -> Result<(), Error> {
    let no = |e: pdfcraft_cos::CosError| Error::Refused(e.to_string());
    let mut resources = p.dict.get(b"Resources").and_then(|r| doc.dict(r)).unwrap_or_default();
    if path.is_empty() {
        let all = data.concat();
        let contents = sheet::streams(doc, &p.dict)?.into_iter().zip(data).map(|((entry, was), now)| {
            if was == now { return entry }
            let mut d = match &*doc.resolve(&entry) { Object::Stream(s) => s.dict.clone(), _ => Dict::new() };
            d.remove(b"Length");
            Object::Ref(doc.add(Object::Stream(Stream::flate(d, &now))))
        }).collect::<Vec<_>>();
        with_fonts(doc, &mut resources, fonts, Some(&all));
        return doc.update_dict(p.obj, |d| { d.set(b"Contents".to_vec(), Object::Array(contents)); d.set(b"Resources".to_vec(), Object::Dict(resources)) }).map_err(no);
    }
    // A form may be drawn on other pages too: this page gets one of its own, and so does each form it is in.
    let mut chain = vec![];
    let mut inside = resources.clone();
    for name in path {
        let form = doc_dict(doc, &inside, b"XObject").and_then(|x| x.get(name).map(|o| doc.resolve(o))).ok_or(Error::Nothing)?;
        let Object::Stream(f) = &*form else { return Err(Error::Nothing) };
        let own = f.dict.get(b"Resources").and_then(|r| doc.dict(r)).unwrap_or_else(|| inside.clone());
        chain.push((name.clone(), f.clone(), own.clone()));
        inside = own;
    }
    let mut below: Option<(Vec<u8>, Object)> = None;
    for (n, (name, f, mut own)) in chain.into_iter().enumerate().rev() {
        let mut d = f.dict.clone();
        if n + 1 == path.len() { with_fonts(doc, &mut own, fonts, None) }
        if let Some((k, o)) = below.take() { swap_form(doc, &mut own, &k, o) }
        d.set(b"Resources".to_vec(), Object::Dict(own));
        let new = if n + 1 == path.len() { d.remove(b"Length"); Stream::flate(d, &data.concat()) } else { let mut s = f.clone(); s.dict = d; s };
        below = Some((name, Object::Ref(doc.add(Object::Stream(new)))));
    }
    if let Some((k, o)) = below { swap_form(doc, &mut resources, &k, o) }
    doc.update_dict(p.obj, |d| d.set(b"Resources".to_vec(), Object::Dict(resources))).map_err(no)
}

fn swap_form(doc: &Document, resources: &mut Dict, name: &[u8], form: Object) {
    let mut x = doc_dict(doc, resources, b"XObject").unwrap_or_default();
    x.set(name.to_vec(), form);
    resources.set(b"XObject".to_vec(), Object::Dict(x));
}

/// Adds `fonts`; those an earlier change added and `content` no longer names go.
fn with_fonts(doc: &Document, resources: &mut Dict, fonts: &[(Vec<u8>, Object)], content: Option<&[u8]>) {
    let mut all = doc_dict(doc, resources, b"Font").unwrap_or_default();
    if let Some(c) = content {
        let used: HashSet<Vec<u8>> = pdfcraft_content::parse(c).ops.iter().filter(|o| o.is("Tf")).filter_map(|o| o.name(0).map(<[u8]>::to_vec)).collect();
        let old: Vec<Vec<u8>> = all.iter().map(|(k, _)| k.clone()).filter(|k| k.starts_with(b"Quiet") && !used.contains(k)).collect();
        for k in old { all.remove(&k); }
    }
    for (n, o) in fonts { all.set(n.clone(), o.clone()) }
    if !all.is_empty() { resources.set(b"Font".to_vec(), Object::Dict(all)) }
}

/// Puts `ops` over everything on the page, in the page's own space whatever its content left set.
pub(crate) fn over(doc: &mut Document, p: &pdfcraft_model::Page, ops: &[Op], resources: Dict) -> Result<(), Error> {
    let own = sheet::streams(doc, &p.dict)?;
    let mut contents: Vec<Object> = own.iter().map(|s| s.0.clone()).collect();
    let mut data = vec![];
    if own.first().is_none_or(|s| s.1 != PRE) {
        let (mut open, mut under) = (0usize, 0usize);
        for op in Pieces::join(&own.iter().map(|s| s.1.as_slice()).collect::<Vec<_>>()).parse().ops {
            if op.is("q") { open += 1 } else if op.is("Q") { if open == 0 { under += 1 } else { open -= 1 } }
        }
        let mut pre = PRE.to_vec();
        for _ in 0..under.min(64) { pre.splice(0..0, *b"q ") ; }
        contents.insert(0, Object::Ref(doc.add(Object::Stream(Stream::flate(Dict::new(), if under == 0 { PRE } else { &pre })))));
        data.extend("Q ".repeat(open.min(512) + 1).into_bytes());
        data.push(b'\n');
    }
    data.extend(serialize_ops(ops));
    contents.push(Object::Ref(doc.add(Object::Stream(Stream::flate(Dict::new(), &data)))));
    doc.update_dict(p.obj, |d| { d.set(b"Contents".to_vec(), Object::Array(contents)); d.set(b"Resources".to_vec(), Object::Dict(resources)) }).map_err(|e| Error::Refused(e.to_string()))
}

/// New words on the page, their first line's top left at `at`'s, as wide as it is.
pub(crate) fn write(doc: &mut Document, page: usize, g: &Geometry, at: Rect, text: &str, set: &Type) -> Result<(), Error> {
    let p = page_of(doc, page)?;
    let chars = clean(text);
    if chars.iter().all(|c| c.is_whitespace()) { return Err(Error::Nothing) }
    if chars.iter().any(|c| joined(*c)) { return Err(Error::Refused("letters of this script change with their neighbours".into())) }
    let size = set.size.unwrap_or(12.).clamp(1., 1000.) as f64;
    let family = set.family.clone().unwrap_or_default();
    let want = Want { serif: ["times", "song", "georgia", "宋"].iter().any(|n| family.to_lowercase().contains(n)), family, bold: set.bold == Some(true), italic: set.italic == Some(true), mono: false };
    let mut kit = Kit::default();
    let mut new = vec![];
    for c in &chars {
        if *c == '\n' { new.push(New { text: "\n".into(), keep: None, like: 0, hard: true, draw: Draw::Gap, w: 0. }); continue }
        let found = kit.face(&want, *c);
        let (draw, w) = match found { Some((f, w)) => (Draw::Face(f, *c), w * size / 1000.), None if *c == ' ' => (Draw::Gap, size * 0.28), None => return Err(Error::Refused(format!("no font has {c:?}"))) };
        new.push(New { text: c.to_string(), keep: None, like: 0, hard: false, draw, w });
    }
    let faces = kit.write(doc)?;
    let resources = p.dict.get(b"Resources").and_then(|r| doc.dict(r)).unwrap_or_default();
    let names = names(doc, &resources, faces.len());
    let step = |i: usize| new[i].w;
    let (x0, width, lead) = (at.x0 as f64, ((at.x1 - at.x0) as f64).max(size), set.lead.map_or(1.35, |l| l.clamp(0.5, 5.) as f64) * size);
    // From view space, where y goes down, to the page's own.
    let back = g.to_view.inverse();
    let mut ops = vec![Op::new("q", vec![]), rgb("rg", set.color.unwrap_or([0.; 3])), Op::new("BT", vec![])];
    let (mut i, mut r) = (0, 0);
    while i < new.len() {
        let l = line(&new, &step, i, width);
        let y = at.y0 as f64 + size * 0.8 + r as f64 * lead;
        let mut open: Option<(usize, f64, Vec<Object>, Vec<u8>)> = None;
        let flush = |o: &mut Option<(usize, f64, Vec<Object>, Vec<u8>)>, ops: &mut Vec<Op>| if let Some((_, _, mut parts, b)) = o.take() { parts.push(string(b)); ops.push(Op::new("TJ", vec![Object::Array(parts)])) };
        for (n, x) in place(&new, &step, &l, x0, width, set.align.unwrap_or_default(), size) {
            let Draw::Face(f, c) = new[n].draw else { continue };
            let (code, w) = faces[f].chars.get(&c).copied().unwrap_or_default();
            if open.as_ref().is_none_or(|o| o.0 != f) {
                flush(&mut open, &mut ops);
                ops.push(Op::new("Tf", vec![Object::Name(names[f].clone()), num(size)]));
                ops.push(matrix("Tm", back * aff([1., 0., 0., -1., x, y])));
                open = Some((f, x, vec![], vec![]));
            }
            let o = open.as_mut().unwrap();
            let adj = (o.1 - x) * 1000. / size;
            if adj.abs() > 0.5 { if !o.3.is_empty() { o.2.push(string(std::mem::take(&mut o.3))) } o.2.push(num((adj * 100.).round() / 100.)); o.1 = x }
            o.3.extend(code.to_be_bytes());
            o.1 += w * size / 1000.;
        }
        flush(&mut open, &mut ops);
        i = l.to;
        if l.hard && i < new.len() { i += 1 } else { while i < new.len() && new[i].text == " " { i += 1 } }
        r += 1;
    }
    ops.extend([Op::new("ET", vec![]), Op::new("Q", vec![])]);
    let mut resources = resources;
    let fonts: Vec<(Vec<u8>, Object)> = names.into_iter().zip(faces).map(|(n, f)| (n, f.font)).collect();
    with_fonts(doc, &mut resources, &fonts, None);
    over(doc, &p, &sheet::apart(sheet::another(), ops), resources)
}

/// A picture on the page, over what is there.
pub(crate) fn picture(doc: &mut Document, page: usize, g: &Geometry, at: Rect, image: pdfcraft_cos::ObjRef) -> Result<(), Error> {
    let p = page_of(doc, page)?;
    let mut resources = p.dict.get(b"Resources").and_then(|r| doc.dict(r)).unwrap_or_default();
    let mut all = doc_dict(doc, &resources, b"XObject").unwrap_or_default();
    let name = (0..).map(|i| format!("QuietIm{i}").into_bytes()).find(|n| !all.contains(n)).unwrap_or_default();
    all.set(name.clone(), Object::Ref(image));
    resources.set(b"XObject".to_vec(), Object::Dict(all));
    let (w, h) = ((at.x1 - at.x0) as f64, (at.y1 - at.y0) as f64);
    // The unit square with its foot down, as shown.
    let m = g.to_view.inverse() * aff([w, 0., 0., -h, at.x0 as f64, at.y1 as f64]);
    over(doc, &p, &[Op::new("q", vec![]), matrix("cm", m), Op::new("Do", vec![Object::Name(name)]), Op::new("Q", vec![])], resources)
}
