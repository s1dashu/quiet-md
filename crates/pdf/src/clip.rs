//! Things of a page copied and put on another: its own words, in their own fonts; its pictures, with what
//! they are cut to; annotations. A copy is a PDF of one page, as the page they are from but for everything
//! else, so it goes to another file as well as to the same one.

use crate::edit::{Pt, no};
use crate::geometry::{self, Geometry};
use crate::rewrite::{alone, letters_of, matrix, over, page_of, with};
use crate::sheet::{self, doc_dict, paragraphs};
use crate::Error;
use kurbo::{Affine, PathEl, Shape as _, Vec2};
use pdfcraft_annot as an;
use pdfcraft_content::{num, Op};
use pdfcraft_cos::{self as cos, Dict, Document, Object};
use pdfcraft_edit as ed;
use pdfcraft_organize as org;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// One of a page's, as `Contents` and `Mark` have it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Thing { Words { at: usize, was: String }, /// `Image::at`.
    Image(usize), Mark(usize) }

/// The most copied at once.
const OBJECTS: usize = 50_000;
const BYTES: usize = 256 << 20;

const KINDS: [(&[u8], &str); 5] = [(b"Font", "Quiet"), (b"XObject", "QuietIm"), (b"ExtGState", "QuietGs"), (b"ColorSpace", "QuietCs"), (b"Pattern", "QuietPt")];

/// What the operators copied name, under names free where they go.
struct Names { there: Dict, new: Dict, given: HashMap<(usize, usize, Vec<u8>), Vec<u8>>, next: usize }
impl Names {
    fn free(&mut self, dst: &Document, kind: usize) -> Vec<u8> {
        let there = doc_dict(dst, &self.there, KINDS[kind].0).unwrap_or_default();
        loop {
            let n = format!("{}{}", KINDS[kind].1, self.next).into_bytes();
            self.next += 1;
            if !there.contains(&n) { return n }
        }
    }
    fn put(&mut self, dst: &Document, kind: usize, o: Object) -> Vec<u8> {
        let name = self.free(dst, kind);
        let key = KINDS[kind].0.to_vec();
        let mut d = match self.new.get(&key) { Some(Object::Dict(d)) => d.clone(), _ => Dict::new() };
        d.set(name.clone(), o);
        self.new.set(key, Object::Dict(d));
        name
    }
    /// `ops` naming what they name of `from` (the resources numbered `of`) by its new name.
    fn rename(&mut self, dst: &Document, src: &Document, from: &Dict, of: usize, ops: &mut Vec<Op>) {
        ops.retain_mut(|op| {
            let (kind, at) = match op.op.as_slice() {
                b"Tf" => (0, 0), b"Do" => (1, 0), b"gs" => (2, 0), b"cs" | b"CS" => (3, 0),
                b"scn" | b"SCN" => (4, op.operands.len().wrapping_sub(1)),
                _ => return true,
            };
            let Some(Object::Name(n)) = op.operands.get(at).cloned() else { return true };
            if kind == 3 && matches!(n.as_slice(), b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK" | b"Pattern") { return true }
            let new = match self.given.get(&(of, kind, n.to_vec())) {
                Some(new) => new.clone(),
                None => {
                    let Some(o) = doc_dict(src, from, KINDS[kind].0).and_then(|d| d.get(&n).cloned()) else { return kind == 0 };
                    let new = self.put(dst, kind, o);
                    self.given.insert((of, kind, n.to_vec()), new.clone());
                    new
                }
            };
            op.operands[at] = Object::Name(new);
            true
        });
    }
}

struct From<'a> { doc: &'a Document, page: usize, g: &'a Geometry }

/// Puts `things` of `src` on `page`, `by` further on than they are there; all of them without `things`.
fn lay(dst: &mut Document, page: usize, g: &Geometry, src: &From, things: Option<&[Thing]>, by: Vec2, meta: &mut dyn FnMut() -> an::Meta) -> Result<(), Error> {
    let p = page_of(dst, page)?;
    let from = page_of(src.doc, src.page)?;
    let mut resources = p.dict.get(b"Resources").and_then(|r| dst.dict(r)).unwrap_or_default();
    let mut names = Names { there: resources.clone(), new: Dict::new(), given: HashMap::new(), next: 0 };
    // from where it was seen to where it is to be, in the new page's own space
    let go = g.to_view.inverse() * Affine::translate(by);
    let mut ops = vec![];

    let wanted = |t: &dyn Fn(&Thing) -> bool| things.is_none_or(|a| a.iter().any(t));
    let images = if wanted(&|t| matches!(t, Thing::Image(_))) { ed::page_images(src.doc, src.page).map_err(no)? } else { vec![] };
    let clear = if images.is_empty() { vec![] } else { ed::image_opacities(src.doc, src.page).unwrap_or_default() };
    let own = from.dict.get(b"Resources").and_then(|r| src.doc.dict(r)).unwrap_or_default();
    for (at, i) in images.iter().enumerate().filter(|(at, _)| wanted(&|t| *t == Thing::Image(*at))) {
        let m = go * src.g.to_view;
        let mut o = vec![Op::new("q", vec![])];
        for c in &i.clips {
            let b = c.path.bounding_box();
            // the page's own edge, or a box around it: it would only cut it where it goes
            if !c.app_crop && (c.path.area().abs() - b.area()).abs() < 0.01 * b.area().max(1.) && b.inflate(0.5, 0.5).contains_rect(kurbo::Rect::new(i.rect[0], i.rect[1], i.rect[2], i.rect[3])) { continue }
            if c.app_crop { o.push(Op::new("MP", vec![Object::name("PdfCraftImageCrop")])) }
            let pt = |ps: &[kurbo::Point]| ps.iter().flat_map(|p| [num(p.x), num(p.y)]).collect::<Vec<_>>();
            let mut last = kurbo::Point::ZERO;
            for e in (m * (*c.path).clone()).elements().iter().copied() {
                match e {
                    PathEl::MoveTo(a) => { o.push(Op::new("m", pt(&[a]))); last = a }
                    PathEl::LineTo(a) => { o.push(Op::new("l", pt(&[a]))); last = a }
                    PathEl::QuadTo(a, b) => { o.push(Op::new("c", pt(&[last.lerp(a, 2. / 3.), b.lerp(a, 2. / 3.), b]))); last = b }
                    PathEl::CurveTo(a, b, c) => { o.push(Op::new("c", pt(&[a, b, c]))); last = c }
                    PathEl::ClosePath => o.push(Op::new("h", vec![])),
                }
            }
            o.push(Op::new(if c.even_odd { "W*" } else { "W" }, vec![]));
            o.push(Op::new("n", vec![]));
        }
        if let Some(a) = clear.get(at).filter(|a| **a < 1.) {
            let mut d = Dict::new();
            for k in [b"ca", b"CA"] { d.set(k.to_vec(), num(*a)) }
            let n = names.put(dst, 2, Object::Dict(d));
            o.push(Op::new("gs", vec![Object::Name(n)]));
        }
        o.push(matrix("cm", m * Affine::new(i.draw_matrix)));
        let mut draw = vec![Op::new("Do", vec![Object::Name(i.name.clone().into_bytes())])];
        names.rename(dst, src.doc, &own, 0, &mut draw);
        if draw.is_empty() { continue }
        o.extend(draw);
        o.push(Op::new("Q", vec![]));
        ops.extend(o);
    }

    if wanted(&|t| matches!(t, Thing::Words { .. })) {
        let sheets = sheet::read(src.doc, &from, src.g)?;
        let all = paragraphs(&sheets, src.g);
        let mut which: Vec<usize> = match things {
            None => (0..all.len()).collect(),
            Some(t) => t.iter().filter_map(|t| match t { Thing::Words { at, was } => Some(all.get(*at).filter(|p| p.text() == *was).map(|_| *at).or_else(|| all.iter().position(|p| p.text() == *was)).ok_or(Error::Nothing)), _ => None }).collect::<Result<_, _>>()?,
        };
        which.sort_unstable();
        which.dedup();
        for para in which.into_iter().map(|i| &all[i]) {
            let s = &sheets[para.sheet];
            let mut o = vec![];
            for h in s.shapes.iter().filter(|h| h.loose && with(para, &h.rect)) {
                o.extend([Op::new("q", vec![]), matrix("cm", go * h.ctm)]);
                o.extend(h.look.iter().cloned());
                o.extend(s.ops[h.ops.clone()].iter().cloned());
                o.push(Op::new("Q", vec![]));
            }
            for (st, run) in letters_of(s, para)? { o.extend(alone(st, go * st.ctm, run)) }
            names.rename(dst, src.doc, &s.resources, para.sheet + 1, &mut o);
            ops.extend(sheet::apart(sheet::another(), o));
        }
    }

    if !ops.is_empty() {
        let new = Object::Dict(std::mem::take(&mut names.new));
        org::reachable(src.doc, &new, OBJECTS, BYTES).map_err(no)?;
        if let Object::Dict(new) = org::import_value(dst, src.doc, &new).map_err(no)? {
            for (kind, _) in KINDS {
                let Some(Object::Dict(more)) = new.get(kind) else { continue };
                let mut d = doc_dict(dst, &resources, kind).unwrap_or_default();
                for (k, v) in more.iter() { d.set(k.clone(), v.clone()) }
                resources.set(kind.to_vec(), Object::Dict(d));
            }
        }
        over(dst, &p, &ops, resources)?;
    }

    if wanted(&|t| matches!(t, Thing::Mark(_))) {
        let list = from.dict.get(b"Annots").and_then(|a| src.doc.resolve(a).as_array().cloned()).unwrap_or_default();
        for m in an::summaries(src.doc).iter().filter(|m| m.page == src.page && an::is_comment_subtype(&m.subtype) && m.parent.is_none() && wanted(&|t| *t == Thing::Mark(m.index))) {
            let Some(mut d) = list.get(m.index).and_then(|a| src.doc.dict(a)) else { continue };
            // its page, its window, its answers and its name are the first one's
            for k in [b"P".as_slice(), b"Popup", b"Parent", b"IRT", b"RT", b"StructParent", b"OC", b"NM"] { d.remove(k); }
            let flags = d.get(b"F").and_then(|f| src.doc.resolve(f).as_f64()).unwrap_or(0.) as i64;
            d.set(b"F".to_vec(), Object::Int(flags & !(128 | 512)));
            let d = Object::Dict(d);
            org::reachable(src.doc, &d, OBJECTS, BYTES).map_err(no)?;
            let Object::Dict(mut d) = org::import_value(dst, src.doc, &d).map_err(no)? else { continue };
            let meta = meta();
            d.set(b"P".to_vec(), Object::Ref(p.obj));
            d.set(b"NM".to_vec(), cos::PdfString::literal(meta.id.as_bytes().to_vec()));
            let new = dst.add(Object::Dict(d));
            let now = page_of(dst, page)?;
            let mut list = now.dict.get(b"Annots").and_then(|a| dst.resolve(a).as_array().cloned()).unwrap_or_default();
            list.push(Object::Ref(new));
            let at = list.len() - 1;
            dst.update_dict(p.obj, |d| d.set(b"Annots".to_vec(), Object::Array(list))).map_err(no)?;
            let r = m.rect.map(|v| v as f64);
            let mid = kurbo::Point::new((r[0] + r[2]) / 2., (r[1] + r[3]) / 2.);
            let off = go * src.g.to_view * mid - mid;
            if off.hypot() > 1e-6 { an::move_annotation(dst, page, at, off.x, off.y, &meta).map_err(no)? }
        }
    }
    Ok(())
}

/// A file of one page like that one, with nothing on it.
fn blank(g: &Geometry) -> Vec<u8> {
    let c = g.crop;
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut at = vec![];
    for (i, o) in ["<</Type/Catalog/Pages 2 0 R>>".to_string(), "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(), format!("<</Type/Page/Parent 2 0 R/MediaBox[{} {} {} {}]/Rotate {}/Resources<<>>>>", c.x0, c.y0, c.x1, c.y1, g.rotation)].iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let x = out.len();
    out.extend(b"xref\n0 4\n0000000000 65535 f \n");
    for a in at { out.extend(format!("{a:010} 00000 n \n").bytes()) }
    out.extend(format!("trailer\n<</Size 4/Root 1 0 R>>\nstartxref\n{x}\n%%EOF\n").bytes());
    out
}

pub(crate) fn copy(doc: &Document, page: usize, g: &Geometry, things: &[Thing], meta: &mut dyn FnMut() -> an::Meta) -> Result<Vec<u8>, Error> {
    let mut out = Document::open_with_password(Arc::new(blank(g)), None).map_err(no)?;
    lay(&mut out, 0, g, &From { doc, page, g }, Some(things), Vec2::ZERO, meta)?;
    if !out.is_modified() { return Err(Error::Nothing) }
    cos::write_full(&out, &cos::SaveOptions { object_streams: true, ..Default::default() }).map_err(no)
}

pub(crate) fn paste(doc: &mut Document, page: usize, g: &Geometry, clip: Vec<u8>, by: Pt, meta: &mut dyn FnMut() -> an::Meta) -> Result<(), Error> {
    let src = Document::open_with_password(Arc::new(clip), None).map_err(no)?;
    let p = page_of(&src, 0)?;
    let b: Vec<f64> = p.dict.get(b"MediaBox").and_then(|b| src.resolve(b).as_array().map(|a| a.iter().filter_map(|v| v.as_f64()).collect())).unwrap_or_default();
    let turn = p.dict.get(b"Rotate").and_then(|r| r.as_f64()).unwrap_or(0.);
    let [x0, y0, x1, y1] = <[f64; 4]>::try_from(b).map_err(|_| Error::Nothing)?;
    let sg = geometry::shown(kurbo::Rect::new(x0, y0, x1, y1), turn as u16);
    lay(doc, page, g, &From { doc: &src, page: 0, g: &sg }, None, Vec2::new(by.0 as f64, by.1 as f64), meta)
}
