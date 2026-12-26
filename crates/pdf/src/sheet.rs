//! What a page's content says, glyph by glyph, with where in the content each one is drawn: what
//! changing the words already on a page works from (rewrite.rs).
//!
//! A `Sheet` is one content stream read through, the page's own or that of a form it draws once.
//! Glyphs are put into lines by the same code that reads a page's text (`text::lines`), and lines
//! into paragraphs here: a line goes on with the paragraph above when it is as far below as the
//! others, in the same size, and the paragraph's last line had no room for its first word.

use crate::geometry::Geometry;
use crate::text::{cjk, hangul, lines, Raw};
use crate::{Error, Rect};
use kurbo::{Affine, Point, Vec2};
use pdfcraft_content::{Op, Pieces};
use pdfcraft_cos::{Dict, Document, DecodeBudget, ObjRef, Object};
use pdfcraft_fonts::pdf::{base_font_name, vertical_cmap_name, Metrics};
use std::collections::HashMap;
use std::rc::Rc;

/// The most glyphs read on a page, forms drawn, and how deep in one another.
const GLYPHS: usize = 200_000;
const FORMS: usize = 200;
const DEEP: usize = 4;

pub(crate) struct Font { pub metrics: Metrics, /// The glyph names in a Type 1 program: the only way to tell what a cut-down one has.
    pub glyphs: Option<std::collections::HashSet<String>>, /// Its codes' glyph names, where its encoding gives any.
    pub names: HashMap<u8, String>, pub vertical: bool, pub family: String, pub bold: bool, pub italic: bool, pub serif: bool, pub mono: bool }

/// The graphics state words are drawn in.
#[derive(Clone)]
pub(crate) struct State {
    pub ctm: Affine,
    pub font: Option<Rc<Font>>,
    pub name: Vec<u8>,
    pub size: f64, pub tc: f64, pub tw: f64, pub tz: f64, pub tl: f64, pub ts: f64, pub tr: i64, pub lw: f64,
    /// The operators that set the colours in force, and the `gs` ones since the page began.
    pub fill: Vec<Op>, pub stroke: Vec<Op>, pub gs: Vec<Op>,
    /// Boxes drawing is cut to (view space), with how many `q` were open when each was set.
    pub clips: Vec<(usize, kurbo::Rect)>,
}

/// One entry of a show operator: a glyph, or a move in thousandths of an em.
pub(crate) enum Item { Glyph(usize), Skip(f64) }

/// A line or a shape painted: its box (view space), the operators from its first to the one that
/// paints it, and what is in force after.
pub(crate) struct Shape { pub rect: kurbo::Rect, pub ops: std::ops::Range<usize>, pub ctm: Affine, pub clips: Vec<(usize, kurbo::Rect)>, /// It can be moved: its path only paints.
    pub loose: bool, /// What sets the colours and the line it is painted with.
    pub look: Rc<Vec<Op>> }

/// A show operator.
pub(crate) struct Show {
    pub state: State,
    pub items: Vec<Item>,
    /// The line matrix after it, and how far along it the pen is then.
    pub tlm: Affine, pub along: f64,
    /// The marked-content operators around it.
    pub marked: Vec<usize>,
}

pub(crate) struct Glyph {
    pub op: usize,
    pub code: Vec<u8>,
    /// The text matrix where it is drawn, and how far the pen goes on (text space).
    pub tm: Affine, pub advance: f64,
    pub raw: Raw,
    /// The same glyph drawn again in the same place (a poor man's bold).
    pub twins: Vec<usize>,
    /// Which of the paragraphs put here by themselves it is of (`apart`); 0: none.
    pub own: i64,
}

/// The marked content around words moved, pasted or added by hand: a paragraph of their own, whatever
/// they stand next to or over.
const APART: &[u8] = b"QuietWords";
/// `ops` in it; 0: as they are.
pub(crate) fn apart(own: i64, ops: Vec<Op>) -> Vec<Op> {
    if own == 0 || ops.is_empty() { return ops }
    let mut d = Dict::new();
    d.set(b"N".to_vec(), Object::Int(own));
    let mut v = vec![Op::new("BDC", vec![Object::Name(APART.to_vec()), Object::Dict(d)])];
    v.extend(ops);
    v.push(Op::new("EMC", vec![]));
    v
}
/// A number no other paragraph has.
pub(crate) fn another() -> i64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    ((crate::edit::seed() / 1000).wrapping_add(N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) % 0x7fff_fff0) as i64 + 1
}

/// Which stream: the page's own, or the form reached by drawing these names one inside another.
pub(crate) type Path = Vec<Vec<u8>>;

pub(crate) struct Sheet {
    pub path: Path,
    pub pieces: Pieces,
    pub ops: Vec<Op>,
    pub resources: Dict,
    pub glyphs: Vec<Glyph>,
    pub shows: HashMap<usize, Show>,
    /// The lines and shapes painted, in order.
    pub shapes: Vec<Shape>,
    /// The matrix and the `q`s open after each `Q`.
    pub closes: Vec<(usize, usize, Affine)>,
}

pub(crate) fn aff(m: [f64; 6]) -> Affine { Affine::new(m) }

/// The linear part of a matrix.
pub(crate) fn linear(a: Affine) -> Affine { let c = a.as_coeffs(); Affine::new([c[0], c[1], c[2], c[3], 0., 0.]) }

/// A page's own streams' bytes, in order.
pub(crate) fn streams(doc: &Document, page: &Dict) -> Result<Vec<(Object, Vec<u8>)>, Error> {
    let list = match page.get(b"Contents") { None => vec![], Some(c) => match &*doc.resolve(c) { Object::Array(a) => a.clone(), _ => vec![c.clone()] } };
    let mut budget = DecodeBudget::page();
    list.into_iter().map(|e| {
        let data = match &*doc.resolve(&e) {
            // Rewriting half of a damaged stream would lose the other half.
            Object::Stream(s) => match budget.decode_with_damage(doc, s, usize::MAX) { Ok((d, false)) => d, _ => return Err(Error::Refused("the page's content is damaged".into())) },
            _ => vec![],
        };
        Ok((e, data))
    }).collect()
}

/// The page's sheets, its own first.
pub(crate) fn read(doc: &Document, page: &pdfcraft_model::Page, g: &Geometry) -> Result<Vec<Sheet>, Error> {
    let resources = page.dict.get(b"Resources").and_then(|r| doc.dict(r)).unwrap_or_default();
    let own = streams(doc, &page.dict)?;
    let pieces = Pieces::join(&own.iter().map(|s| s.1.as_slice()).collect::<Vec<_>>());
    let mut r = Reading { doc, out: vec![], drawn: HashMap::new(), glyphs: 0, fonts: HashMap::new() };
    let start = State { ctm: g.to_view, font: None, name: vec![], size: 0., tc: 0., tw: 0., tz: 1., tl: 0., ts: 0., tr: 0, lw: 1., fill: vec![], stroke: vec![], gs: vec![], clips: vec![(0, kurbo::Rect::new(0., 0., g.size.0, g.size.1))] };
    r.form(vec![], vec![], pieces, resources, start, 0)?;
    // A form drawn twice is two places on the page: neither can be changed alone.
    let twice: Vec<ObjRef> = r.drawn.iter().filter(|(_, n)| **n > 1).map(|(r, _)| *r).collect();
    Ok(r.out.into_iter().filter(|(_, from)| !from.iter().any(|f| twice.contains(f))).map(|(s, _)| s).collect())
}

struct Reading<'a> { doc: &'a Document, out: Vec<(Sheet, Vec<ObjRef>)>, drawn: HashMap<ObjRef, usize>, glyphs: usize, fonts: HashMap<ObjRef, Rc<Font>> }

impl Reading<'_> {
    fn font(&mut self, resources: &Dict, name: &[u8]) -> Option<Rc<Font>> {
        let all = doc_dict(self.doc, resources, b"Font")?;
        let entry = all.get(name)?;
        let r = entry.as_ref();
        if let Some(f) = r.and_then(|r| self.fonts.get(&r)) { return Some(f.clone()) }
        let d = self.doc.dict(entry)?;
        let metrics = Metrics::from_dict(self.doc, &d);
        let vertical = d.get(b"Encoding").is_some_and(|e| match &*self.doc.resolve(e) { Object::Name(n) => vertical_cmap_name(n), Object::Stream(s) => s.dict.int(b"WMode") == Some(1), _ => false });
        let base = base_font_name(self.doc, &d);
        let family = pdfcraft_edit::strip_subset_tag(&base).to_string();
        let flags = descriptor(self.doc, &d).and_then(|d| d.int(b"Flags")).unwrap_or(0);
        let low = family.to_ascii_lowercase();
        let has = |all: &[&str]| all.iter().any(|w| low.contains(w));
        let mut names = HashMap::new();
        if let Some(e) = doc_dict(self.doc, &d, b"Encoding").and_then(|e| e.get(b"Differences").map(|a| self.doc.resolve(a))) && let Some(a) = e.as_array() {
            let mut at = 0i64;
            for o in a { if let Some(n) = o.as_int() { at = n } else if let Some(n) = o.as_name() { if let Ok(c) = u8::try_from(at) { names.insert(c, String::from_utf8_lossy(n).into_owned()); } at += 1 } }
        }
        let f = Rc::new(Font {
            glyphs: type1(self.doc, &d), names,
            vertical, bold: metrics.bold, italic: metrics.italic,
            mono: flags & 1 != 0 || has(&["mono", "courier", "consol", "menlo", "cmtt"]),
            serif: !has(&["sans", "gothic", "arial", "helvet", "hei", "gulim", "dotum"]) && (flags & 2 != 0 || has(&["times", "serif", "roman", "nimbusrom", "termes", "utopia", "charter", "bookman", "minion", "caslon", "baskerville", "didot", "song", "sun", "ming", "mincho", "georgia", "garamond", "palatino", "cambria", "cmr", "cmbx", "cmti", "kai", "batang"])),
            family, metrics,
        });
        if let Some(r) = r { self.fonts.insert(r, f.clone()); }
        Some(f)
    }

    fn form(&mut self, path: Path, from: Vec<ObjRef>, pieces: Pieces, resources: Dict, start: State, deep: usize) -> Result<(), Error> {
        let ops = pieces.parse().ops;
        let mut s = Sheet { path: path.clone(), pieces, ops: vec![], resources: resources.clone(), glyphs: vec![], shows: HashMap::new(), shapes: vec![], closes: vec![] };
        let (mut st, mut stack) = (start, Vec::<State>::new());
        let (mut tlm, mut along) = (Affine::IDENTITY, 0.);
        let mut marked: Vec<usize> = vec![];
        let mut own = 0;
        let mut seen: HashMap<(String, i64, i64, i64), usize> = HashMap::new();
        let (mut shape, mut cut): (Option<kurbo::Rect>, bool) = (None, false);
        let mut path_from: Option<usize> = None;
        let mut look: Rc<Vec<Op>> = Rc::default();
        let mut inner = vec![];
        for (i, op) in ops.iter().enumerate() {
            let n = |k: usize| op.num(k).unwrap_or(0.);
            if matches!(op.op.as_slice(), b"re" | b"m") && path_from.is_none() { path_from = Some(i) }
            match op.op.as_slice() {
                b"q" => { if stack.len() < 512 { stack.push(st.clone()) } else { return Err(Error::Refused("the page's content nests too deep".into())) } }
                b"Q" => if let Some(b) = stack.pop() { st = b; s.closes.push((i, stack.len(), st.ctm)) },
                b"cm" => if let Some(m) = op.nums::<6>() { st.ctm *= aff(m) },
                b"BT" => { tlm = Affine::IDENTITY; along = 0. }
                b"Tf" => { st.name = op.name(0).unwrap_or_default().to_vec(); st.size = n(1); st.font = self.font(&resources, &st.name) }
                b"Tc" => st.tc = n(0), b"Tw" => st.tw = n(0), b"Tz" => st.tz = n(0) / 100., b"TL" => st.tl = n(0), b"Ts" => st.ts = n(0), b"Tr" => st.tr = n(0) as i64, b"w" => st.lw = n(0),
                b"g" | b"rg" | b"k" | b"cs" => st.fill = vec![op.clone()],
                b"G" | b"RG" | b"K" | b"CS" => st.stroke = vec![op.clone()],
                b"sc" | b"scn" => { st.fill.truncate(1); st.fill.push(op.clone()) }
                b"SC" | b"SCN" => { st.stroke.truncate(1); st.stroke.push(op.clone()) }
                b"gs" => {
                    if let Some(d) = op.name(0).and_then(|k| doc_dict(self.doc, &resources, b"ExtGState")?.get(k).and_then(|e| self.doc.dict(e))) {
                        // A font set this way has no name to set it again by.
                        if d.contains(b"Font") { st.font = None }
                        if let Some(w) = d.get(b"LW").and_then(|w| self.doc.resolve(w).as_f64()) { st.lw = w }
                    }
                    if st.gs.len() < 64 { st.gs.push(op.clone()) }
                }
                b"Td" | b"TD" => { if op.is("TD") { st.tl = -n(1) } tlm *= Affine::translate((n(0), n(1))); along = 0. }
                b"Tm" => if let Some(m) = op.nums::<6>() { tlm = aff(m); along = 0. },
                b"T*" => { tlm *= Affine::translate((0., -st.tl)); along = 0. }
                b"BMC" | b"BDC" | b"EMC" => {
                    if op.is("EMC") { marked.pop(); } else { marked.push(i) }
                    own = marked.iter().rev().filter(|m| ops[**m].name(0) == Some(APART)).find_map(|m| match ops[*m].operands.get(1) { Some(Object::Dict(d)) => d.get(b"N").and_then(|n| n.as_f64()).map(|n| n as i64), _ => None }).unwrap_or(0);
                }
                b"re" => if let Some([x, y, w, h]) = op.nums::<4>() { let r = st.ctm.transform_rect_bbox(kurbo::Rect::new(x, y, x + w, y + h).abs()); shape = Some(shape.map_or(r, |s| s.union(r))) },
                b"m" | b"l" | b"c" | b"v" | b"y" => { let k = op.operands.len(); if k >= 2 { let p = st.ctm * Point::new(n(k - 2), n(k - 1)); shape = Some(shape.map_or(kurbo::Rect::from_points(p, p), |s| s.union_pt(p))) } }
                b"W" | b"W*" => cut = true,
                b"n" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => {
                    if cut && let Some(r) = shape { st.clips.push((stack.len(), r)) }
                    if !op.is("n") && let Some(r) = shape && s.shapes.len() < 50_000 {
                        let now: Vec<Op> = st.gs.iter().chain(&st.fill).chain(&st.stroke).cloned().chain([Op::new("w", vec![pdfcraft_content::num(st.lw)])]).collect();
                        if *look != now { look = Rc::new(now) }
                        s.shapes.push(Shape { look: look.clone(), rect: r, ops: path_from.unwrap_or(i)..i + 1, ctm: st.ctm, clips: st.clips.clone(), loose: !cut && path_from.is_some_and(|f| ops[f..i].iter().all(|o| matches!(o.op.as_slice(), b"re" | b"m" | b"l" | b"c" | b"v" | b"y" | b"h"))) }) }
                    path_from = None;
                    (shape, cut) = (None, false);
                }
                b"Do" => if deep < DEEP && let Some(name) = op.name(0) { inner.push((name.to_vec(), st.clone())) },
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if op.is("\"") { st.tw = n(0); st.tc = n(1) }
                    if op.is("'") || op.is("\"") { tlm *= Affine::translate((0., -st.tl)); along = 0. }
                    let mut items = vec![];
                    let parts: Vec<Object> = match op.operands.last() { Some(Object::Array(a)) => a.clone(), Some(o) => vec![o.clone()], None => vec![] };
                    let font = st.font.clone();
                    for part in parts {
                        if let Some(v) = part.as_f64() {
                            if !font.as_ref().is_some_and(|f| f.vertical) { along -= v / 1000. * st.size * st.tz }
                            items.push(Item::Skip(v));
                            continue;
                        }
                        let (Some(b), Some(f)) = (part.as_string(), &font) else { continue };
                        let (mut at, bytes) = (0, &b.bytes);
                        for (code, len) in f.metrics.codes(bytes) {
                            self.glyphs += 1;
                            if self.glyphs > GLYPHS { return Err(Error::TooComplex) }
                            let space = if code == 32 && len == 1 { st.tw } else { 0. };
                            let advance = if f.vertical { 0. } else { (f.metrics.width(code) * st.size + st.tc + space) * st.tz };
                            let tm = tlm * Affine::translate((along, 0.));
                            let text: String = f.metrics.text_of(code).map(|t| t.chars().filter(|c| !c.is_control()).map(crate::text::plain).collect()).unwrap_or_default();
                            // One the file gives no letter for stays in its place among the others.
                            let text = if text.is_empty() { "\u{fffd}".into() } else { text };
                            let raw = raw(&st, tm, advance, text, f.vertical);
                            let id = s.glyphs.len();
                            // Where it is on a grid of a twentieth of its em.
                            let cell = (raw.em * 0.05).max(1e-6);
                            let (cx, cy) = ((raw.origin.x / cell).round() as i64, (raw.origin.y / cell).round() as i64);
                            let first = (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))).find_map(|(x, y)| seen.get(&(raw.text.clone(), cx + x, cy + y, own)).copied());
                            match first { Some(k) if !raw.text.trim().is_empty() => s.glyphs[k].twins.push(id), _ => { seen.insert((raw.text.clone(), cx, cy, own), id); } }
                            s.glyphs.push(Glyph { op: i, code: bytes[at..at + len].to_vec(), tm, advance, raw, twins: vec![], own });
                            items.push(Item::Glyph(id));
                            (along, at) = (along + advance, at + len);
                        }
                    }
                    s.shows.insert(i, Show { state: st.clone(), items, tlm, along, marked: marked.clone() });
                }
                _ => {}
            }
        }
        s.ops = ops;
        self.out.push((s, from.clone()));
        for (name, mut st) in inner {
            let Some(entry) = doc_dict(self.doc, &resources, b"XObject").and_then(|x| x.get(&name).cloned()) else { continue };
            let Some(r) = entry.as_ref() else { continue };
            let Object::Stream(f) = &*self.doc.get(r) else { continue };
            if f.dict.name(b"Subtype") != Some(b"Form") || from.contains(&r) { continue }
            *self.drawn.entry(r).or_default() += 1;
            if self.drawn[&r] > 1 || self.drawn.len() > FORMS { continue }
            let Ok(data) = f.decoded_strict_within(64 << 20) else { continue };
            let nums = |k: &[u8]| f.dict.get(k).and_then(|m| self.doc.resolve(m).as_array().map(|a| a.iter().filter_map(|v| self.doc.resolve(v).as_f64()).collect::<Vec<_>>()));
            if let Some(m) = nums(b"Matrix").and_then(|m| <[f64; 6]>::try_from(m).ok()) { st.ctm *= aff(m) }
            if let Some(b) = nums(b"BBox").and_then(|b| <[f64; 4]>::try_from(b).ok()) { st.clips.push((0, st.ctm.transform_rect_bbox(kurbo::Rect::new(b[0], b[1], b[2], b[3]).abs()))) }
            // What was cut before the form was drawn can't be left from inside it.
            for c in &mut st.clips { c.0 = 0 }
            let own = f.dict.get(b"Resources").and_then(|r| self.doc.dict(r)).unwrap_or_else(|| resources.clone());
            let (mut path, mut from) = (path.clone(), from.clone());
            path.push(name);
            from.push(r);
            self.form(path, from, Pieces::join(&[data]), own, st, deep + 1)?;
        }
        Ok(())
    }
}

pub(crate) fn doc_dict(doc: &Document, d: &Dict, key: &[u8]) -> Option<Dict> { d.get(key).and_then(|v| doc.dict(v)) }

fn descriptor(doc: &Document, font: &Dict) -> Option<Dict> {
    if let Some(d) = doc_dict(doc, font, b"FontDescriptor") { return Some(d) }
    let all = doc.resolve(font.get(b"DescendantFonts")?);
    doc_dict(doc, &doc.dict(all.as_array()?.first()?)?, b"FontDescriptor")
}

/// The glyph names of an embedded Type 1 program: its second part, unscrambled.
fn type1(doc: &Document, font: &Dict) -> Option<std::collections::HashSet<String>> {
    let program = doc.resolve(descriptor(doc, font)?.get(b"FontFile")?);
    let Object::Stream(s) = &*program else { return None };
    let data = s.decoded_strict_within(16 << 20).ok()?;
    let start = data.windows(5).position(|w| w == b"eexec")? + 5;
    let mut rest = &data[start..];
    while rest.first().is_some_and(|b| b.is_ascii_whitespace()) { rest = &rest[1..] }
    let hex: Vec<u8>;
    if rest.iter().take(8).all(u8::is_ascii_hexdigit) {
        let d: Vec<u8> = rest.iter().filter_map(|b| (*b as char).to_digit(16).map(|v| v as u8)).collect();
        hex = d.as_chunks::<2>().0.iter().map(|p| p[0] << 4 | p[1]).collect();
        rest = &hex;
    }
    let mut r = 55665u16;
    let plain: Vec<u8> = rest.iter().map(|c| { let p = c ^ (r >> 8) as u8; r = (*c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719); p }).collect();
    let from = plain.windows(12).position(|w| w == b"/CharStrings")? + 12;
    // Each is `/name length RD bytes ND`.
    let (mut at, mut out) = (from, std::collections::HashSet::new());
    while let Some(k) = plain.get(at..)?.iter().position(|b| *b == b'/') {
        let name: Vec<u8> = plain[at + k + 1..].iter().take_while(|b| !b.is_ascii_whitespace()).take(64).copied().collect();
        at += k + 1 + name.len();
        let len: String = plain[at..].iter().skip(1).take_while(|b| b.is_ascii_digit()).map(|b| *b as char).collect();
        let Ok(n) = len.parse::<usize>() else { break };
        out.insert(String::from_utf8_lossy(&name).into_owned());
        at += 1 + len.len() + 4 + n;
        if at >= plain.len() || out.len() > 70_000 { break }
    }
    (!out.is_empty()).then_some(out)
}

fn raw(st: &State, tm: Affine, advance: f64, text: String, vertical: bool) -> Raw {
    let t = st.ctm * tm;
    let origin = t * Point::new(0., st.ts);
    let side = t * Point::new(advance, st.ts) - origin;
    let up = t * Point::new(0., st.ts + st.size) - origin;
    // A space with no width still has a way it runs.
    let way = t * Point::new(st.size * st.tz, st.ts) - origin;
    let dir = if way.length() > 1e-9 { way.normalize() } else { Vec2::new(1., 0.) };
    let quad = [origin - up * 0.2, origin + side - up * 0.2, origin + side + up * 0.8, origin + up * 0.8];
    Raw { text, quad, origin, dir, em: up.length(), advance: side.dot(dir), vertical }
}

/// Words that are one paragraph, as they stand.
pub(crate) struct Para {
    pub sheet: usize,
    pub rows: Vec<Row>,
    /// Its words, each with the glyph that draws it and the row it is on. A space that isn't drawn
    /// has none.
    pub cells: Vec<Cell>,
    pub align: Align,
    /// Where its lines start and end (view space), and the room there is to the right.
    pub left: f64, pub right: f64, pub room: f64,
    pub lead: f64, pub em: f64,
    pub rect: kurbo::Rect,
    /// `Glyph::own`.
    pub own: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct Cell { pub text: String, pub glyph: Option<usize>, pub row: usize }

pub(crate) struct Row { pub y: f64, pub x0: f64, pub x1: f64, /// Its cells.
    pub cells: std::ops::Range<usize>, /// Glyphs that aren't words: blanks at its end, a hyphen the line was broken at.
    pub tail: Vec<usize> }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Align { #[default] Left, Center, Right, Justify }

impl Para {
    pub fn text(&self) -> String { self.cells.iter().map(|c| c.text.as_str()).collect() }
}

/// A line's glyphs as words.
struct Piece { sheet: usize, items: Vec<(String, Option<usize>)>, tail: Vec<usize>, y: f64, x0: f64, x1: f64, em: f64, bbox: kurbo::Rect, band: usize, bold: bool, own: i64 }

fn bullet(items: &[(String, Option<usize>)]) -> bool {
    let head: String = items.iter().take(8).map(|i| i.0.as_str()).collect();
    let mut c = head.chars();
    match c.next() {
        Some('•' | '◦' | '▪' | '■' | '●' | '○' | '–' | '—' | '·' | '※' | '◆' | '➢' | '✓' | '§') => true,
        Some('-' | '*') => c.next() == Some(' '),
        Some('(' | '（') => { let r: String = c.collect(); r.find([')', '）']).is_some_and(|i| i > 0 && r[..i].chars().count() <= 4) }
        Some(a) if a.is_ascii_digit() || "一二三四五六七八九十".contains(a) => {
            let r: String = c.collect();
            let r = r.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || "一二三四五六七八九十".contains(c));
            r.starts_with(['、', ')', '）']) || (r.starts_with(' ') && head.contains('.') && !head.starts_with('0'))
        }
        Some('第') => { let r: String = c.collect(); r.chars().take(5).any(|c| "章节条部篇".contains(c)) }
        _ => false,
    }
}

/// The paragraphs of a page, those that can be changed: words that read left to right, seen.
pub(crate) fn paragraphs(sheets: &[Sheet], g: &Geometry) -> Vec<Para> {
    let mut out = vec![];
    let mut all: Vec<Piece> = vec![];
    for (n, s) in sheets.iter().enumerate() {
        let twins: std::collections::HashSet<usize> = s.glyphs.iter().flat_map(|g| g.twins.iter().copied()).collect();
        let seen: Vec<usize> = (0..s.glyphs.len()).filter(|i| {
            let (g, st) = (&s.glyphs[*i], &s.shows[&s.glyphs[*i].op].state);
            let c = g.raw.bbox().center();
            // Read by a scanner and laid unseen over the picture, cut away, or standing on its side.
            !twins.contains(i) && st.tr < 3 && !g.raw.vertical && g.raw.dir.x > 0.999 && g.raw.em > 0.5 && g.raw.em < 2000. 
                // (past the page's edge, `clips[0]`, is another matter: below)
                && st.clips.iter().skip(1).all(|(_, r)| r.inflate(1., 1.).contains(c))
        }).collect();
        let owns: std::collections::BTreeSet<i64> = seen.iter().map(|i| s.glyphs[*i].own).collect();
        for own in owns {
        let seen: Vec<usize> = seen.iter().copied().filter(|i| s.glyphs[*i].own == own).collect();
        let raws: Vec<Raw> = seen.iter().map(|i| s.glyphs[*i].raw.clone()).collect();
        for l in lines(&raws) {
            let ink = |k: &usize| !raws[*k].text.trim().is_empty();
            let (Some(a), Some(b)) = (l.glyphs.iter().position(ink), l.glyphs.iter().rposition(ink)) else { continue };
            // A line half off the page is whole all the same; one that is all off it is nobody's, unless it was put there.
            if own == 0 && !l.glyphs[a..=b].iter().any(|k| s.shows[&s.glyphs[seen[*k]].op].state.clips.first().is_none_or(|(_, r)| r.inflate(1., 1.).contains(raws[*k].bbox().center()))) { continue }
            let mut items: Vec<(String, Option<usize>)> = vec![];
            let mut prev: Option<&Raw> = None;
            for k in &l.glyphs[a..=b] {
                let r = &raws[*k];
                if let Some(p) = prev {
                    let gap = r.origin.x - (p.origin.x + p.advance);
                    let spaced = |r: &Raw| r.text.chars().all(|c| cjk(c) && !hangul(c));
                    let wide = gap > l.em.max(r.em) * if spaced(p) && spaced(r) { 1. } else { 0.18 };
                    if wide && !p.text.ends_with(' ') && !r.text.starts_with(' ') { items.push((" ".into(), None)) }
                }
                let t = if r.text.trim().is_empty() { " ".to_string() } else { r.text.chars().map(|c| crate::text::ligature(c).map_or_else(|| c.to_string(), str::to_string)).collect() };
                items.push((t, Some(seen[*k])));
                prev = Some(r);
            }
            let tail = l.glyphs[..a].iter().chain(&l.glyphs[b + 1..]).map(|k| seen[*k]).collect();
            let inked: Vec<&Raw> = l.glyphs[a..=b].iter().map(|k| &raws[*k]).collect();
            // The baseline most of it sits on: a raised number at its end isn't it.
            let mut ys: Vec<f64> = inked.iter().filter(|r| r.em > l.em * 0.8).map(|r| r.origin.y).collect();
            ys.sort_by(f64::total_cmp);
            let bbox = inked.iter().skip(1).fold(inked[0].bbox(), |b, r| b.union(r.bbox()));
            let last = inked[inked.len() - 1];
            let heavy = l.glyphs[a..=b].iter().filter(|k| { let gl = &s.glyphs[seen[**k]]; s.shows[&gl.op].state.font.as_ref().is_some_and(|f| f.bold) }).count() * 2 > inked.len();
            all.push(Piece { sheet: n, items, tail, y: ys.get(ys.len() / 2).copied().unwrap_or(inked[0].origin.y), x0: inked[0].origin.x, x1: last.origin.x + last.advance, em: l.em, bbox, band: n * 100_000 + l.band, bold: heavy, own });
        }
        }
    }
    all.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));

    // Blocks: lines one under another at the same distance, in the same size and weight.
    // How far below each its next line is: one nearer to that than to the one above begins a block.
    let below: Vec<f64> = all.iter().enumerate().map(|(i, p)| all[i + 1..].iter().take(200).filter(|q| q.sheet == p.sheet && q.own == p.own && q.band != p.band && q.y > p.y + p.em * 0.7 && (q.em - p.em).abs() < p.em * 0.12 && q.x0 < p.x1 && q.x1 > p.x0).map(|q| q.y - p.y).next().unwrap_or(f64::MAX)).collect();
    let mut blocks: Vec<Vec<usize>> = vec![];
    for (i, p) in all.iter().enumerate() {
        let fits = |b: &Vec<usize>| -> Option<f64> {
            let last = &all[*b.last()?];
            let d = p.y - last.y;
            let em = p.em.max(last.em);
            if last.sheet != p.sheet || last.own != p.own || last.band == p.band || p.bold != last.bold || p.em.min(last.em) < em * 0.88 || d < em * 0.7 || d > em * 2.3 { return None }
            if b.len() == 1 && below[i] < d - em * 0.15 { return None }
            if b.len() > 1 { let l = last.y - all[b[b.len() - 2]].y; if (d - l).abs() > em * 0.2 { return None } }
            let (l, r) = b.iter().fold((f64::MAX, f64::MIN), |(l, r), k| (l.min(all[*k].x0), r.max(all[*k].x1)));
            let over = p.x1.min(r) - p.x0.max(l);
            (over > 0.5 * (p.x1 - p.x0).min(r - l)).then_some(d)
        };
        // The nearest above it, unless another line of its own row already took it.
        match (0..blocks.len()).rev().take(400).filter_map(|k| Some((k, fits(&blocks[k])?))).min_by(|a, b| a.1.total_cmp(&b.1)) {
            Some((k, _)) => blocks[k].push(i),
            None => blocks.push(vec![i]),
        }
    }

    for b in &blocks {
        let (l, r) = b.iter().fold((f64::MAX, f64::MIN), |(l, r), k| (l.min(all[*k].x0), r.max(all[*k].x1)));
        let em = all[b[0]].em;
        let middle = |k: usize| ((all[k].x0 + all[k].x1) / 2. - (l + r) / 2.).abs() < em * 0.3;
        let centred = b.len() > 1 && b.iter().all(|k| middle(*k)) && b.iter().any(|k| all[*k].x0 > l + em * 0.8);
        let mut part: Vec<usize> = vec![];
        for (n, k) in b.iter().enumerate() {
            if let Some(last) = part.last().map(|k| &all[*k]) {
                let p = &all[*k];
                // The first word's width: had it fitted, the line above was ended on purpose.
                let word: f64 = first_word(p, &sheets[p.sheet]);
                let short = r - last.x1 > word + em * 0.35;
                // Set in from the line above and from the one below: a paragraph's first line.
                let set_in = p.x0 > last.x0 + em * 0.8 && b.get(n + 1).is_none_or(|q| all[*q].x0 < p.x0 - em * 0.8) && !(part.len() == 1 && bullet(&last.items));
                let set_out = p.x0 < last.x0 - em * 0.8 && part.len() > 1;
                            if bullet(&p.items) || (!centred && (short || set_in || set_out)) { out_push(&mut out, &all, &part, (l, r), centred, g); part.clear() }
            }
            part.push(*k);
        }
        out_push(&mut out, &all, &part, (l, r), centred, g);
    }
    out.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0).then(a.rect.x0.total_cmp(&b.rect.x0)));
    // One line may grow to the right as far as the next words, or the page's own margin.
    let margin = out.iter().map(|p| p.rect.x1).fold(0., f64::max).max(g.size.0 - out.iter().map(|p| p.rect.x0).fold(f64::MAX, f64::min).clamp(18., 100.)).min(g.size.0 - 9.);
    let boxes: Vec<kurbo::Rect> = out.iter().map(|p| p.rect).collect();
    for p in &mut out {
        let next = boxes.iter().filter(|b| b.x0 >= p.rect.x1 - 1. && b.y0 < p.rect.y1 - 1. && b.y1 > p.rect.y0 + 1.).map(|b| b.x0 - p.em * 0.5).fold(margin, f64::min);
        p.room = next.max(p.right);
    }
    out
}

fn first_word(p: &Piece, s: &Sheet) -> f64 {
    let mut end = p.x0;
    for (t, g) in &p.items {
        if t == " " { break }
        if let Some(g) = g { let r = &s.glyphs[*g].raw; end = r.origin.x + r.advance }
        if t.chars().all(|c| cjk(c) && !hangul(c)) { break }
    }
    end - p.x0
}

/// Whether a hyphen at a line's end is the word's own ("end-to-", "multi-"), not one put in to break it.
fn compound(all: &[Piece], a: &[(String, Option<usize>)], b: &[(String, Option<usize>)]) -> bool {
    let word = |i: &mut dyn Iterator<Item = &(String, Option<usize>)>| i.map(|t| t.0.as_str()).take_while(|t| t.chars().all(char::is_alphabetic)).map(str::to_string).collect::<Vec<_>>();
    let mut head = word(&mut a[..a.len() - 1].iter().rev());
    head.reverse();
    let (head, end) = (head.concat().to_lowercase(), word(&mut b.iter()).concat().to_lowercase());
    // "state-of-" has shown what it is.
    if a[..a.len() - 1].iter().rev().find(|t| !t.0.chars().all(char::is_alphabetic)).is_some_and(|t| t.0 == "-") { return true }
    let (whole, split) = (format!("{head}{end}"), format!("{head}-{end}"));
    let (mut joined, mut apart) = (false, false);
    for p in all { let t: String = p.items.iter().map(|i| i.0.as_str()).collect::<String>().to_lowercase(); joined |= t.contains(&whole); apart |= t.contains(&split) }
    if joined != apart { return apart }
    ["non", "multi", "self", "well", "high", "low", "long", "short", "end", "real", "two", "three", "four", "one", "single", "cross", "half", "full", "large", "small", "so", "ill", "first", "second", "third", "state", "data", "time", "user", "open", "semi", "quasi"].contains(&head.as_str())
}

fn out_push(out: &mut Vec<Para>, all: &[Piece], part: &[usize], (l, r): (f64, f64), centred: bool, g: &Geometry) {
    let Some(first) = part.first().map(|k| &all[*k]) else { return };
    let em = first.em;
    let mut p = Para { sheet: first.sheet, rows: vec![], cells: vec![], align: Align::Left, left: 0., right: 0., room: 0., lead: 0., em, rect: first.bbox, own: first.own };
    for (n, k) in part.iter().enumerate() {
        let piece = &all[*k];
        let (mut items, mut tail) = (piece.items.clone(), piece.tail.clone());
        let start = p.cells.len();
        let next = part.get(n + 1).map(|k| &all[*k].items);
        let join = next.map(|next| {
            let (a, b) = (items.last().and_then(|i| i.0.chars().last()).unwrap_or(' '), next[0].0.chars().next().unwrap_or(' '));
            if a == '-' && b.is_lowercase() && items.len() > 1 && items[items.len() - 2].0.chars().all(char::is_alphabetic) && !compound(all, &items, next) { tail.extend(items.pop().and_then(|i| i.1)); return false }
            if a == '\u{ad}' { tail.extend(items.pop().and_then(|i| i.1)); return false }
            if a == '-' && items.len() > 1 && items[items.len() - 2].0 != " " { return false }
            !(cjk(a) && !hangul(a) && cjk(b) && !hangul(b)) && a != ' '
        });
        p.cells.extend(items.into_iter().map(|(text, glyph)| Cell { text, glyph, row: n }));
        if join == Some(true) { p.cells.push(Cell { text: " ".into(), glyph: None, row: n }) }
        p.rows.push(Row { y: piece.y, x0: piece.x0, x1: piece.x1, cells: start..p.cells.len(), tail });
        p.rect = p.rect.union(piece.bbox);
    }
    let rows = &p.rows;
    let body = if rows.len() > 1 { &rows[1..] } else { &rows[..] };
    p.left = body.iter().map(|r| r.x0).fold(f64::MAX, f64::min);
    // A paragraph of one line or two has the margins of those around it.
    p.right = if rows.len() > 2 { rows.iter().map(|r| r.x1).fold(f64::MIN, f64::max) } else { r };
    p.lead = if rows.len() > 1 { (rows[rows.len() - 1].y - rows[0].y) / (rows.len() - 1) as f64 } else {
        let near = all.iter().filter(|q| q.sheet == first.sheet && (q.em - em).abs() < em * 0.1 && q.x0 < first.x1 && q.x1 > first.x0).map(|q| (q.y - first.y).abs()).filter(|d| *d > em * 0.9 && *d < em * 1.9).fold(f64::MAX, f64::min);
        if near < f64::MAX { near } else { em * 1.3 }
    };
    let full = &rows[..rows.len() - 1];
    let flush = |a: f64, b: f64| (a - b).abs() < em * 0.25;
    p.align = if centred || (rows.len() == 1 && ((first.x0 + first.x1) / 2. - g.size.0 / 2.).abs() < 1.5 && (l + r - 2. * first.x0).abs() > em && first.x1 - first.x0 < g.size.0 * 0.8 && first.x0 > g.size.0 * 0.2) { Align::Center }
        else if full.len() > 1 && full.iter().filter(|r| flush(r.x1, p.right)).count() * 8 >= full.len() * 7 { Align::Justify }
        else if rows.len() > 1 && rows.iter().all(|r| flush(r.x1, rows[0].x1)) && !rows.iter().all(|r| flush(r.x0, rows[0].x0)) { Align::Right }
        else if full.len() == 1 && flush(rows[0].x1, r) && all.iter().filter(|q| flush(q.x1, r)).count() > 2 { Align::Justify }
        else { Align::Left };
    out.push(p);
}

/// The colour a state fills with, near enough to show.
pub(crate) fn color(doc: &Document, resources: &Dict, fill: &[Op]) -> [f32; 3] {
    let Some(op) = fill.last() else { return [0.; 3] };
    let v: Vec<f32> = op.operands.iter().filter_map(|o| o.as_f64()).map(|v| v.clamp(0., 1.) as f32).collect();
    let ink = fill.first().filter(|o| o.is("cs")).and_then(|o| doc_dict(doc, resources, b"ColorSpace")?.get(o.name(0)?).map(|c| doc.resolve(c))).is_some_and(|c| c.as_array().and_then(|a| a.first()?.as_name().map(|n| n == b"Separation")).unwrap_or(false));
    match v[..] { [a] if ink => [1. - a; 3], [a] => [a; 3], [r, g, b] => [r, g, b], [c, m, y, k] => [(1. - c) * (1. - k), (1. - m) * (1. - k), (1. - y) * (1. - k)], _ => [0.; 3] }
}

pub(crate) fn shown(r: kurbo::Rect) -> Rect { Rect::of(r) }
