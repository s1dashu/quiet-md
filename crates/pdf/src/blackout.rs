//! Blacking out: what is under a box leaves the file, and black is drawn in its place.
//!
//! PdfCraft's redaction does the taking out (vendor/pdfcraft/redact): letters, the pixels of images,
//! parts of drawings, comments, form fields, tags, and what the file says of itself that repeats them.
//! Then the file as it will be saved is read back twice, by PdfCraft's own second reader and by this
//! crate's, which shares no code with it, and drawn beside what it was. A page where something is left
//! under a box, or where something beside the boxes went too, is made a picture of itself first, the
//! boxes black in it. If that doesn't pass either, nothing is changed.

use crate::edit::{Place, Session, no};
use crate::geometry::Geometry;
use crate::{Document, Error, Options, Reader, Rect, RenderRequest};
use pdfcraft_annot as an;
use pdfcraft_cos::{Dict, Object, Stream};
use pdfcraft_cos as cos;
use pdfcraft_redact as rd;
use std::collections::{BTreeMap, BTreeSet};

type Areas = BTreeMap<usize, Vec<Rect>>;

/// Dots an inch of a page made a picture.
const DOTS: f32 = 200.;
/// Beside the boxes, this part of a page may look otherwise than it did (a line cut where it met one).
const OTHER: f32 = 0.002;

/// The file without what is under `areas`, and the pages changed.
pub(crate) fn apply(s: &mut Session, areas: &[(usize, Vec<Rect>)], geometry: &[Geometry]) -> Result<(cos::Document, Vec<usize>), Error> {
    let mut all = Areas::new();
    for (p, r) in areas.iter().filter(|a| !a.1.is_empty()) {
        Place::on(geometry, *p)?;
        let size = geometry[*p].size;
        // what sticks out over the page's edge has nothing to take
        let r: Vec<Rect> = r.iter().map(|r| Rect { x0: r.x0.max(0.), y0: r.y0.max(0.), x1: r.x1.min(size.0 as f32), y1: r.y1.min(size.1 as f32) }).collect();
        if r.iter().any(|r| ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) || r.x1 <= r.x0 || r.y1 <= r.y0) { return Err(no("an area without a size")) }
        all.entry(*p).or_default().extend(r);
    }
    if all.is_empty() { return Err(Error::Nothing) }
    rd::image::provide(draw);
    let was = open(s, &s.doc)?;
    // Comments and fields under a box go whole: what they showed beside it isn't held against the page.
    let whole: Vec<(usize, Rect)> = s.marks(geometry).into_iter().map(|m| (m.page, m.rect)).chain(s.fields(geometry).into_iter().flat_map(|f| f.boxes.into_iter().map(|b| (b.0, b.1)))).filter(|(p, r)| all.get(p).is_some_and(|b| b.iter().any(|b| b.x0 < r.x1 && b.x1 > r.x0 && b.y0 < r.y1 && b.y1 > r.y0))).collect();
    let mut flat = BTreeSet::new();
    loop {
        let (doc, wrong) = attempt(s, &all, &flat, geometry, &was, &whole)?;
        let new: BTreeSet<usize> = wrong.keys().copied().filter(|p| !flat.contains(p)).collect();
        if wrong.is_empty() { s.pictured = flat.into_iter().collect(); return Ok((doc, all.into_keys().collect())) }
        if new.is_empty() { return Err(Error::Remains(wrong.into_iter().map(|(p, w)| format!("page {}: {w}", p + 1)).collect::<Vec<_>>().join("; "))) }
        flat.extend(new);
    }
}

fn open(s: &Session, doc: &cos::Document) -> Result<Document, Error> { Document::open_in(s.written_of(doc)?.0, s.password(), &Options::default(), true) }

/// Takes it out, the pages in `flat` made pictures first; and what is wrong with the result, by page.
fn attempt(s: &mut Session, areas: &Areas, flat: &BTreeSet<usize>, geometry: &[Geometry], was: &Document, whole: &[(usize, Rect)]) -> Result<(cos::Document, BTreeMap<usize, String>), Error> {
    let mut doc = s.doc.clone();
    let meta = s.meta();
    for p in flat { picture(&mut doc, *p, &areas[p], geometry, was)? }
    let mut own = Vec::new();
    for (page, rects) in areas {
        let p = Place::on(geometry, *page)?;
        own.extend(rects.iter().map(|r| (*page, p.rect(r))));
        let shape = an::Shape::Redact { quads: rects.iter().map(|r| p.quad(r)).collect(), overlay: String::new(), look: Default::default() };
        let style = an::Style { color: [0.; 3], fill: Some([0.; 3]), ..Default::default() };
        an::add_annotation(&mut doc, &an::NewAnnotation { page: *page, shape, style, contents: String::new(), author: String::new() }, &meta).map_err(no)?;
    }
    let pages: Vec<usize> = areas.keys().copied().collect();
    let report = match rd::apply(&mut doc, Some(&pages)) {
        Ok(r) => r,
        // Something on these pages it can't follow: a picture has nothing to follow.
        Err(e) if flat.len() < pages.len() => return Ok((doc, pages.into_iter().filter(|p| !flat.contains(p)).map(|p| (p, e.to_string())).collect())),
        Err(e) => return Err(no(e)),
    };
    doc.require_full_save();
    let bytes = s.written_of(&doc)?.0;
    let mut wrong: BTreeMap<usize, String> = BTreeMap::new();
    let back = cos::Document::open_with_password(std::sync::Arc::new(bytes.clone()), s.password()).map_err(no)?;
    for (p, w) in rd::remains(&back, &own, &doc, &report.overlays) { let e = wrong.entry(p).or_default(); if !e.is_empty() { e.push_str(", ") } e.push_str(&w) }
    let now = Document::open_in(bytes, s.password(), &Options::default(), true)?;
    for (page, rects) in areas {
        if wrong.contains_key(page) { continue }
        if let Some(w) = differs(was, &now, *page, rects, whole, flat.contains(page))? { wrong.insert(*page, w); }
    }
    Ok((doc, wrong))
}

/// What this crate's reader finds wrong with a page: letters under the boxes, no black there, or
/// something gone from beside them.
fn differs(was: &Document, now: &Document, page: usize, rects: &[Rect], whole: &[(usize, Rect)], flat: bool) -> Result<Option<String>, Error> {
    let under = |x: f32, y: f32, by: f32| rects.iter().any(|r| x > r.x0 - by && x < r.x1 + by && y > r.y0 - by && y < r.y1 + by);
    let t = now.text(page)?;
    let left = t.glyphs.iter().filter(|g| !t.text[g.start as usize..g.end as usize].trim().is_empty() && under((g.rect.x0 + g.rect.x1) / 2., (g.rect.y0 + g.rect.y1) / 2., 0.)).count();
    if left > 0 { return Ok(Some(format!("{left} letters are still read"))) }
    let size = &now.pages()[page];
    let k = (1400. / size.width.max(size.height)).min(1.5);
    let (a, b) = (was.render(&RenderRequest::page(page, k), None)?, now.render(&RenderRequest::page(page, k), None)?);
    if (a.width, a.height) != (b.width, b.height) { return Ok(Some("another size".into())) }
    let (mut other, mut light) = (0usize, 0usize);
    for (i, (p, q)) in a.rgba.as_chunks::<4>().0.iter().zip(b.rgba.as_chunks::<4>().0.iter()).enumerate() {
        let (x, y) = (((i as u32 % a.width) as f32 + 0.5) / k, ((i as u32 / a.width) as f32 + 0.5) / k);
        if under(x, y, -1.5 / k) && (i as u32 % a.width) + 1 < a.width && (i as u32 / a.width) + 1 < a.height { light += q[..3].iter().any(|v| *v > 8) as usize }
        else if !under(x, y, 3.) && p.iter().zip(q).any(|(p, q)| p.abs_diff(*q) > 40) && !whole.iter().any(|(p, r)| *p == page && x > r.x0 - 3. && x < r.x1 + 3. && y > r.y0 - 3. && y < r.y1 + 3.) { other += 1 }
    }
    if light > 0 { return Ok(Some(format!("{light} pixels aren't black"))) }
    let share = other as f32 / (a.width * a.height).max(1) as f32;
    // fine lines drawn from a picture are drawn a little otherwise
    Ok((share > if flat { 0.25 } else { OTHER }).then(|| format!("{:.1}% of the page beside the boxes changed", share * 100.)))
}

/// The page as a picture of itself, black under `rects`: its words, drawings and tags all gone.
fn picture(doc: &mut cos::Document, page: usize, rects: &[Rect], geometry: &[Geometry], was: &Document) -> Result<(), Error> {
    let g = geometry.get(page).ok_or(Error::NoPage(page))?;
    let area = g.size.0 as f32 * g.size.1 as f32;
    let k = (DOTS / 72.).min((40e6 / area.max(1.)).sqrt());
    // Its annotations stay what they are: drawn without them.
    let own = pdfcraft_model::pages(doc).into_iter().nth(page).ok_or(Error::NoPage(page))?;
    let mut alone = doc.clone();
    alone.update_dict(own.obj, |d| { d.remove(b"Annots"); }).map_err(no)?;
    let one = pdfcraft_organize::extract_pages(&alone, &[page]).map_err(no)?;
    let bytes = cos::write_full(&one, &Default::default()).map_err(no)?;
    let mut b = Document::open_in(bytes, None, &Options::default(), true)?.render(&RenderRequest::page(0, k), None)?;
    for r in rects {
        let (x0, y0, x1, y1) = ((r.x0 * k).floor().max(0.) as u32, (r.y0 * k).floor().max(0.) as u32, ((r.x1 * k).ceil() as u32).min(b.width), ((r.y1 * k).ceil() as u32).min(b.height));
        for y in y0..y1 { for x in x0..x1 { let i = ((y * b.width + x) * 4) as usize; b.rgba[i..i + 3].fill(0) } }
    }
    let rgb: Vec<u8> = b.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let image = doc.add(Object::Stream(coded(&rgb, b.width, b.height)?));
    // The unit square onto the page as shown, turned back into the page's own space.
    let m = g.to_view.inverse() * kurbo::Affine::new([b.width as f64 / k as f64, 0., 0., -(b.height as f64) / k as f64, 0., b.height as f64 / k as f64]);
    let c = m.as_coeffs().map(|v| format!("{v:.5}")).join(" ");
    let content = doc.add(Object::Stream(Stream::flate(Dict::new(), format!("q {c} cm /Page Do Q").as_bytes())));
    let (mut named, mut resources) = (Dict::new(), Dict::new());
    named.set(b"Page".to_vec(), Object::Ref(image));
    resources.set(b"XObject".to_vec(), Object::Dict(named));
    // With it goes what repeats the page's words elsewhere: its tags, and the file's packet about itself.
    let words = was.text(page)?;
    let said: Vec<String> = rects.iter().flat_map(|r| {
        let mut runs = vec![String::new()];
        for g in &words.glyphs {
            let (x, y) = ((g.rect.x0 + g.rect.x1) / 2., (g.rect.y0 + g.rect.y1) / 2.);
            if x > r.x0 && x < r.x1 && y > r.y0 && y < r.y1 { if let Some(l) = runs.last_mut() { l.push_str(&words.text[g.start as usize..g.end as usize]) } } else if runs.last().is_some_and(|l| !l.is_empty()) { runs.push(String::new()) }
        }
        runs
    }).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| t.chars().count() > 2).collect();
    doc.update_dict(own.obj, |d| {
        for k in ["Contents", "Resources", "Thumb", "Metadata", "PieceInfo", "StructParents", "Group", "AF"] { d.remove(k.as_bytes()); }
        d.set(b"Contents".to_vec(), Object::Ref(content));
        d.set(b"Resources".to_vec(), Object::Dict(resources));
    }).map_err(no)?;
    if let Some(root) = doc.trailer().reference(b"Root") { doc.update_dict(root, |d| { for k in ["StructTreeRoot", "MarkInfo", "Metadata", "PieceInfo"] { d.remove(k.as_bytes()); } }).map_err(no)? }
    for k in ["Title", "Author", "Subject", "Keywords"] {
        if pdfcraft_organize::info(doc, k).is_some_and(|v| said.iter().any(|s| v.contains(s.as_str()))) { pdfcraft_organize::set_info(doc, k, "").map_err(no)? }
    }
    Ok(())
}

/// The smaller of a photograph's code and a drawing's.
fn coded(rgb: &[u8], w: u32, h: u32) -> Result<Stream, Error> {
    let mut d = Dict::new();
    for (k, v) in [("Type", "XObject"), ("Subtype", "Image"), ("ColorSpace", "DeviceRGB")] { d.set(k.as_bytes().to_vec(), Object::name(v)) }
    for (k, v) in [("Width", w), ("Height", h), ("BitsPerComponent", 8)] { d.set(k.as_bytes().to_vec(), Object::Int(v as i64)) }
    let plain = Stream::flate(d.clone(), rgb);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode(rgb, w, h, image::ExtendedColorType::Rgb8).map_err(no)?;
    if plain.raw.len() <= out.len() { return Ok(plain) }
    d.set(b"Filter".to_vec(), Object::name("DCTDecode"));
    Ok(Stream::from_raw(d, out))
}

/// An image of `doc`'s, `w` × `h`, as this crate's reader draws it: alone on a page its size.
fn draw(doc: &cos::Document, s: &Stream, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut d = doc.clone();
    let page = pdfcraft_model::pages(&d).into_iter().next()?.obj;
    let mut own = s.clone();
    own.dict.remove(b"OC");
    let image = d.add(Object::Stream(own));
    let content = d.add(Object::Stream(Stream::flate(Dict::new(), format!("{w} 0 0 {h} 0 0 cm /I Do").as_bytes())));
    let (mut named, mut resources) = (Dict::new(), Dict::new());
    named.set(b"I".to_vec(), Object::Ref(image));
    resources.set(b"XObject".to_vec(), Object::Dict(named));
    let all = Object::Array(vec![Object::Int(0), Object::Int(0), Object::Int(w as i64), Object::Int(h as i64)]);
    d.update_dict(page, |p| {
        for k in ["Annots", "StructParents", "Group", "UserUnit", "BleedBox", "TrimBox", "ArtBox", "Thumb", "Metadata", "PieceInfo", "AF"] { p.remove(k.as_bytes()); }
        p.set(b"MediaBox".to_vec(), all.clone());
        p.set(b"CropBox".to_vec(), all);
        p.set(b"Rotate".to_vec(), Object::Int(0));
        p.set(b"Contents".to_vec(), Object::Ref(content));
        p.set(b"Resources".to_vec(), Object::Dict(resources));
    }).ok()?;
    let one = pdfcraft_organize::extract_pages(&d, &[0]).ok()?;
    let r = Document::open_in(cos::write_full(&one, &Default::default()).ok()?, None, &Options::default(), true).ok()?;
    let b = r.render(&RenderRequest::page(0, 1.), None).ok()?;
    if (b.width as usize, b.height as usize) != (w, h) || b.skipped_images > 0 { return None }
    Some(b.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect())
}
