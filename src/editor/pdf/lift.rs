//! Something on a page taken off it to be moved: itself, clear all around, and what is under it
//! (`Reader::lift`). Dragged, it follows the pointer over the page as it is without it; let go, it stays
//! where it was put until the page's own picture shows it there. It is read as soon as it is picked, so
//! that a drag has it from the first.

use super::content::What;
use super::edit::{self, At, INKS, Of, STAMP_H, Seen, Style, TICK, Tool, moves};
use super::pages::{Job, TILE, pixels};
use super::{Moving, PdfView};
use gpui::*;
use quiet_pdf::edit::{Alter, Edit, Look, Pt, Shape, Type};
use quiet_pdf::{Bitmap, Rect, Region};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind { Mark, Words, Picture, Field, /// Several at once: the box around them.
    Group, /// Not on the page yet: how it is going to look, in the middle of it.
    New }

/// A piece of a page's picture, or something drawn like one, and the part of the page it covers.
#[derive(Clone)]
pub(super) struct Piece { pub at: Rect, pub im: Arc<RenderImage> }

#[derive(Clone)]
pub(super) struct Lifted {
    /// The same for as long as it is the same thing, wherever it goes.
    pub id: u64,
    pub page: usize,
    pub kind: Kind,
    /// Where it is, and where it was when `own` was drawn.
    pub now: Rect,
    pub base: Rect,
    own: Piece,
    /// The page without it, everywhere it has been since: whichever of its changes the page's picture
    /// shows, it isn't seen there twice.
    unders: Vec<Piece>,
    /// How many pixels wide the page was then, and which of its changes it had.
    w: u32,
    rev: u32,
}

/// What to take off a page: the change that would delete it.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Taking { pub page: usize, pub kind: Kind, pub rect: Rect, remove: Edit, pub region: Region, w: u32 }

/// A change tried while the button is held: lines break elsewhere, a border keeps its width.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Trying { pub page: usize, pub edit: Edit, pub region: Region, pub w: u32 }
/// How that part of the page would look, and where the words it is about would be.
pub(super) struct Tried { pub page: usize, pub edit: Edit, pub piece: Piece, pub words: Option<Rect> }

#[derive(Default)]
pub(super) struct Lifts {
    pub tried: Option<Tried>,
    /// What a tool will put down, as the page is going to show it: the change, where it was tried, itself.
    look: Option<(Edit, u32, Pt, Piece)>,
    all: Vec<Rc<Lifted>>,
    /// Every picture made here: out of the graphics memory once nothing holds it.
    made: Vec<Arc<RenderImage>>,
    /// What couldn't be taken off, or not in reasonable time, and as of which change.
    not: Option<(usize, Kind, Rect, u32)>,
    ids: u64,
    /// What taking things off this file costs, a page's time.
    slow: HashMap<usize, bool>,
}

/// Room for what is drawn past a thing's box: a line's width, an arrow's head, a slanted letter.
const ROOM: f32 = 7.;
/// The most of one, in pixels; larger, it is taken less sharp.
const MOST: f32 = 6_000_000.;

fn same(a: &Rect, b: &Rect) -> bool { [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(a, b)| (a - b).abs() < 1.5) }
pub(super) fn shifted(r: &Rect, by: (f32, f32)) -> Rect { Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 } }

/// `r` of a page `wide` points wide in pixels, the page `w` of them or as many as there may be.
fn part(r: &Rect, w: u32, wide: f32) -> (Region, u32) {
    let f = w as f32 / wide;
    let w = (w as f32 * (MOST / (r.width() * r.height() * f * f).max(1.)).sqrt().min(1.)).round().max(1.) as u32;
    let f = w as f32 / wide;
    let (x, y) = ((r.x0 * f).floor(), (r.y0 * f).floor());
    (Region { x: x as i32, y: y as i32, width: ((r.x1 * f).ceil() - x).max(1.) as u32, height: ((r.y1 * f).ceil() - y).max(1.) as u32 }, w)
}
fn on_page(q: &Region, w: u32, wide: f32) -> Rect { let f = w as f32 / wide; Rect { x0: q.x as f32 / f, y0: q.y as f32 / f, x1: (q.x as f32 + q.width as f32) / f, y1: (q.y as f32 + q.height as f32) / f } }

/// GPUI's pixels: blue first, colour not thinned by how clear it is.
pub(super) fn image_of(mut b: Bitmap) -> Option<Arc<RenderImage>> {
    for p in b.rgba.as_chunks_mut::<4>().0 {
        if p[3] != 255 && p[3] != 0 { for i in 0..3 { p[i] = (p[i] as u32 * 255 / p[3] as u32).min(255) as u8 } }
        p.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(b.width, b.height, b.rgba)?)])))
}

/// The two pictures, off the main thread.
pub(super) fn take_off(doc: &dyn quiet_pdf::Reader, t: &Taking, size: (f32, f32)) -> Result<(Arc<RenderImage>, Arc<RenderImage>), quiet_pdf::Error> {
    let (own, under) = doc.lift(&t.remove, &quiet_pdf::RenderRequest::page(t.page, t.w as f32 / size.0.max(0.01)).region(t.region))?;
    image_of(own).zip(image_of(under)).ok_or(quiet_pdf::Error::TooLarge)
}

impl Lifted {
    /// Itself, where it is.
    pub fn piece(&self) -> Piece { Piece { at: self.moved(&self.own.at, &self.now), im: self.own.im.clone() } }
    /// Where what was at `base` goes with it at `to`.
    fn moved(&self, r: &Rect, to: &Rect) -> Rect {
        let (sx, sy) = (to.width() / self.base.width().max(0.1), to.height() / self.base.height().max(0.1));
        let (x, y) = (|v: f32| to.x0 + (v - self.base.x0) * sx, |v: f32| to.y0 + (v - self.base.y0) * sy);
        Rect { x0: x(r.x0), y0: y(r.y0), x1: x(r.x1), y1: y(r.y1) }
    }
    /// The page's sheet at `on`'s scale: what was under it, and itself at `to` (gone: nowhere).
    pub fn paint(&self, to: Option<&Rect>, clip: Option<&Rect>, on: impl Fn(&Rect) -> Bounds<Pixels>, window: &mut Window) {
        for u in &self.unders { let _ = window.paint_image(on(&u.at), on(&u.at), Corners::default(), u.im.clone(), 0, false); }
        let Some(to) = to else { return };
        let at = on(&self.moved(&self.own.at, to));
        let draw = |window: &mut Window| { let _ = window.paint_image(at, at, Corners::default(), self.own.im.clone(), 0, false); };
        match clip { Some(c) => window.with_content_mask(Some(ContentMask { bounds: on(c) }), draw), None => draw(window) }
    }
}

impl PdfView {
    /// The one at `r` on page `n`, if it is off the page already.
    pub(super) fn lifted(&self, n: usize, kind: Kind, r: &Rect) -> Option<&Rc<Lifted>> { self.lifts.all.iter().rev().find(|l| l.page == n && l.kind == kind && same(&l.now, r)) }

    /// It is about to be: nothing stands in for it yet.
    fn lifting(&self, n: usize, kind: Kind, r: &Rect) -> bool {
        let no = self.lifts.not.as_ref().is_some_and(|x| (x.0, x.1, x.3) == (n, kind, self.rev(n)) && same(&x.2, r));
        !no && self.lifts.slow.get(&n) != Some(&true) && self.doc.is_some()
    }

    /// What is seen of the thing at `from` as it is dragged to `to`.
    pub(super) fn carried(&self, n: usize, kind: Kind, from: Rect, to: Rect) -> Option<Seen> {
        if let Some(l) = self.lifted(n, kind, &from) { return Some(Seen::Lifted { it: l.clone(), to: Some(to), clip: None }) }
        // a moment, and it comes off; the frame goes with the pointer meanwhile
        if self.lifting(n, kind, &from) { return None }
        Some(Seen::Moved { from, to, ground: self.ground(n, &from) })
    }

    /// What the size being dragged comes to, as the page would show it.
    pub(super) fn trying(&self, n: usize) -> Option<&Tried> { self.lifts.tried.as_ref().filter(|t| t.page == n) }

    /// The change what is being dragged comes to, not tried yet.
    pub(super) fn to_try(&self) -> Option<Trying> {
        if !self.quiet_now() || !self.can_edit() { return None }
        let (page, edit, over) = self.sizing_mark().or_else(|| self.sizing_words()).or_else(|| self.sizing_field())?;
        if self.lifts.slow.get(&page) == Some(&true) || self.lifts.tried.as_ref().is_some_and(|t| t.page == page && t.edit == edit) { return None }
        let s = self.sheets.all.get(page)?;
        let (pw, ph) = (s.w / s.k, s.h / s.k);
        let (w0, _) = pixels(s.w, s.h, self.sf);
        let r = Rect { x0: (over.x0 - ROOM).max(0.), y0: (over.y0 - ROOM).max(0.), x1: (over.x1 + ROOM).min(pw), y1: (over.y1 + ROOM).min(ph) };
        if r.width() <= 0. || r.height() <= 0. { return None }
        let (region, w) = part(&r, w0, pw);
        Some(Trying { page, edit, region, w })
    }
    pub(super) fn trial_came(&mut self, t: Trying, done: Option<(Arc<RenderImage>, Option<Rect>)>, took: std::time::Duration) {
        self.lifts.slow.insert(t.page, took > std::time::Duration::from_millis(150));
        let (Some((im, words)), Some(s)) = (done, self.sheets.all.get(t.page)) else { return };
        self.lifts.made.push(im.clone());
        // let go of meanwhile
        if !self.held() { return }
        let at = on_page(&t.region, t.w, s.w / s.k);
        self.lifts.tried = Some(Tried { page: t.page, edit: t.edit, piece: Piece { at, im }, words });
    }
    /// The button is up: what was tried stands until the page has it.
    pub(super) fn tried(&mut self, n: usize) -> Option<Seen> { self.lifts.tried.take().filter(|t| t.page == n).map(|t| Seen::Sheet(t.piece)) }

    /// The thing at `from` is let go at `to`: what stands there until the page shows it, and from now on
    /// it is that one.
    pub(super) fn land(&mut self, n: usize, kind: Kind, from: Rect, to: Rect) -> Seen {
        let Some(l) = self.lifted(n, kind, &from).cloned() else { return Seen::Moved { from, to, ground: self.ground(n, &from) } };
        let mut new = Lifted { now: to, ..(*l).clone() };
        new.unders.extend(self.paper(n, &new.moved(&new.own.at, &to), &l.unders));
        let new = Rc::new(new);
        self.put_lift(new.clone());
        // one place at a time
        self.edit.ghosts.retain(|g| !matches!(&g.what, Seen::Lifted { it, .. } if it.id == new.id));
        Seen::Lifted { it: new, to: Some(to), clip: None }
    }

    /// The thing at `r` deleted, or only the part in `clip` left of it.
    pub(super) fn cut(&mut self, n: usize, kind: Kind, r: &Rect, clip: Option<Rect>) -> Option<Seen> {
        let l = self.lifted(n, kind, r)?.clone();
        self.edit.ghosts.retain(|g| !matches!(&g.what, Seen::Lifted { it, .. } if it.id == l.id));
        Some(Seen::Lifted { to: clip.map(|_| l.now), it: l, clip })
    }

    /// A picture new on page `n`: there at once, to be picked and dragged like any other.
    pub(super) fn laid_on(&mut self, n: usize, kind: Kind, rect: Rect, im: Arc<RenderImage>) -> Seen {
        self.lifts.ids += 1;
        let l = Rc::new(Lifted { id: self.lifts.ids, page: n, kind, now: rect, base: rect, own: Piece { at: rect, im }, unders: self.paper(n, &rect, &[]).into_iter().collect(), w: 0, rev: self.rev(n) });
        self.put_lift(l.clone());
        Seen::Lifted { it: l, to: Some(rect), clip: None }
    }

    /// Another picture where the one at `r` was.
    pub(super) fn swapped(&mut self, n: usize, r: &Rect, to: Rect, im: Arc<RenderImage>) -> Option<Seen> {
        let l = self.lifted(n, Kind::Picture, r)?.clone();
        self.edit.ghosts.retain(|g| !matches!(&g.what, Seen::Lifted { it, .. } if it.id == l.id));
        self.lifts.ids += 1;
        let new = Rc::new(Lifted { id: self.lifts.ids, now: to, base: to, own: Piece { at: to, im }, w: 0, ..(*l).clone() });
        self.put_lift(new.clone());
        Some(Seen::Lifted { it: new, to: Some(to), clip: None })
    }

    fn put_lift(&mut self, l: Rc<Lifted>) {
        let all = &mut self.lifts.all;
        all.retain(|o| o.id != l.id && !(o.page == l.page && o.kind == l.kind && same(&o.now, &l.now)));
        for im in std::iter::once(&l.own.im).chain(l.unders.iter().map(|u| &u.im)) { if !self.lifts.made.iter().any(|m| Arc::ptr_eq(m, im)) { self.lifts.made.push(im.clone()) } }
        all.push(l);
        if all.len() > 4 { all.remove(0); }
    }

    /// The page's picture as it is now in `r`, with `over` laid on it: what will be under what is put there.
    fn paper(&self, n: usize, r: &Rect, over: &[Piece]) -> Option<Piece> {
        let s = self.sheets.all.get(n)?;
        let (w, h) = pixels(s.w, s.h, self.sf);
        let f = w as f32 / (s.w / s.k);
        let (x0, y0) = ((r.x0 * f).floor().max(0.) as u32, (r.y0 * f).floor().max(0.) as u32);
        let (x1, y1) = (((r.x1 * f).ceil().max(0.) as u32).min(w), ((r.y1 * f).ceil().max(0.) as u32).min(h));
        if x1 <= x0 || y1 <= y0 || (x1 - x0) as f32 * (y1 - y0) as f32 > 2. * MOST { return None }
        let (cw, ch) = (x1 - x0, y1 - y0);
        let mut px = vec![0u8; (cw * ch * 4) as usize];
        // the parts of the page that hold it, all of them there
        let mut left = cw as u64 * ch as u64;
        for (k, p) in self.cache.sharp.iter().filter(|(k, _)| k.page == n && k.w == w) {
            let (z, from) = (p.im.size(0), p.im.as_bytes(0)?);
            let (tx, ty) = (k.tile.0 * TILE, k.tile.1 * TILE);
            let (ax, bx) = (x0.max(tx), x1.min(tx + z.width.0 as u32));
            let (ay, by) = (y0.max(ty), y1.min(ty + z.height.0 as u32));
            if ax >= bx || ay >= by { continue }
            for y in ay..by {
                let (a, b) = ((((y - ty) * z.width.0 as u32 + ax - tx) * 4) as usize, (((y - y0) * cw + ax - x0) * 4) as usize);
                let len = ((bx - ax) * 4) as usize;
                px[b..b + len].copy_from_slice(from.get(a..a + len)?);
            }
            left -= (bx - ax) as u64 * (by - ay) as u64;
        }
        if left > 0 { return None }
        for o in over {
            let (z, from) = (o.im.size(0), o.im.as_bytes(0)?);
            let (zw, zh) = (z.width.0 as f32, z.height.0 as f32);
            for y in 0..ch {
                let v = (((y0 + y) as f32 + 0.5) / f - o.at.y0) / o.at.height() * zh;
                if v < 0. || v >= zh { continue }
                for x in 0..cw {
                    let u = (((x0 + x) as f32 + 0.5) / f - o.at.x0) / o.at.width() * zw;
                    if u < 0. || u >= zw { continue }
                    let (a, b) = ((v as usize * zw as usize + u as usize) * 4, ((y * cw + x) * 4) as usize);
                    px[b..b + 4].copy_from_slice(from.get(a..a + 4)?);
                }
            }
        }
        let im = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(cw, ch, px)?)]));
        Some(Piece { at: Rect { x0: x0 as f32 / f, y0: y0 as f32 / f, x1: x1 as f32 / f, y1: y1 as f32 / f }, im })
    }

    /// Page `n` highlighted in `boxes`, from its own picture: the colour goes under the words as the
    /// page is going to have it, not over them, so nothing changes when it does.
    /// Lines under or through them go over: `on`.
    pub(super) fn tinted(&mut self, n: usize, boxes: &[Rect], within: &Rect, c: edit::Rgb, on: bool) -> Option<Vec<Piece>> {
        // the scale the file is drawn at: the sheet's own is off by what it was rounded by, half a pixel far down a page
        let (true_w, s) = (self.doc.as_ref()?.pages().get(n)?.width, self.sheets.all.get(n)?);
        let off = s.w / s.k / true_w.max(0.01);
        let all: Option<Vec<Piece>> = boxes.iter().map(|r| {
            let scaled = |r: &Rect| Rect { x0: r.x0 * off, y0: r.y0 * off, x1: r.x1 * off, y1: r.y1 * off };
            // cut to the box of all of them besides, as the file's drawing is: a pixel half in is a quarter tinted
            let (r, b) = (&scaled(r), scaled(within));
            let p = self.paper(n, r, &[])?;
            let (z, at) = (p.im.size(0), p.at);
            let (w, h) = (z.width.0 as usize, z.height.0 as usize);
            let mut px = p.im.as_bytes(0)?.to_vec();
            // how much of each column and row the box covers
            let cover = |a: f32, b: f32, from: f32, to: f32, n: usize| { let f = n as f32 / (to - from); (0..n).map(|i| (((b - from) * f).min(i as f32 + 1.) - ((a - from) * f).max(i as f32)).clamp(0., 1.)).collect::<Vec<_>>() };
            let both = |a: Vec<f32>, b: Vec<f32>| a.into_iter().zip(b).map(|(a, b)| a * b).collect::<Vec<_>>();
            let (xs, ys) = (both(cover(r.x0, r.x1, at.x0, at.x1, w), cover(b.x0, b.x1, at.x0, at.x1, w)), both(cover(r.y0, r.y1, at.y0, at.y1, h), cover(b.y0, b.y1, at.y0, at.y1, h)));
            for (y, row) in px.chunks_exact_mut(w * 4).enumerate() { for (x, q) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let a = xs[x] * ys[y];
                for i in 0..3 { let v = q[i] as f32; q[i] = (v + a * (c[2 - i] * if on { 255. } else { v } - v)).round() as u8 }
            } }
            Some(Piece { at, im: Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(w as u32, h as u32, px)?)])) })
        }).collect();
        let all = all?;
        self.lifts.made.extend(all.iter().map(|p| p.im.clone()));
        Some(all)
    }

    /// What the tool in the hand would put on page `n` at `p`, and the box it is in.
    fn to_put(&self, n: usize, p: Pt) -> Option<(Edit, Rect)> {
        let add = |shape: Shape, look: Look| Edit::Add { page: n, shape, look, text: String::new() };
        let sheet = Rect { x0: p.0, y0: p.1, x1: p.0 + 24., y1: p.1 + 24. };
        let note = Look { color: INKS[3], ..Look::default() };
        if let Some(c) = &self.edit.card && matches!(c.of, Of::New(..)) { return Some((add(Shape::Note(p), note), sheet)) }
        Some(match self.edit.tool.as_ref()? {
            Tool::Note => (add(Shape::Note(p), note), sheet),
            Tool::Stamp(w) => { let half = STAMP_H * (0.6 + w.chars().map(|c| if c.is_ascii() { 0.35 } else { 0.6 }).sum::<f32>()); (add(Shape::Stamp { at: p, height: STAMP_H, words: w.clone() }, edit::look(Style::Stamp).0), Rect { x0: p.0 - half, y0: p.1 - STAMP_H, x1: p.0 + half, y1: p.1 + STAMP_H }) }
            Tool::Tick(k) => { let h = TICK / 2.; let r = Rect { x0: p.0 - h, y0: p.1 - h, x1: p.0 + h, y1: p.1 + h }; (add(Shape::Tick(*k, r), edit::look(Style::Pen).0), r) }
            Tool::File => (add(Shape::File { at: p, name: "a".into() }, Look { color: INKS[5], ..Look::default() }), sheet),
            _ => return None,
        })
    }
    fn middle(&self, n: usize) -> Option<Pt> { let s = self.sheets.all.get(n)?; Some(((s.w / s.k / 2.).round(), (s.h / s.k / 2.).round())) }
    /// It at `p`, as the page is going to show it, once that has been drawn.
    pub(super) fn put_seen(&self, n: usize, p: Pt) -> Option<Seen> {
        let (edit, _, from, piece) = self.lifts.look.as_ref()?;
        let Edit::Add { page, .. } = edit else { return None };
        if self.to_put(*page, *from)?.0 != *edit { return None }
        self.sheets.all.get(n)?;
        Some(Seen::Sheet(Piece { at: shifted(&piece.at, (p.0 - from.0, p.1 - from.1)), im: piece.im.clone() }))
    }
    fn to_look(&self) -> Option<Taking> {
        let page = self.shown.start;
        let p = self.middle(page)?;
        let (edit, r) = self.to_put(page, p)?;
        let s = self.sheets.all.get(page)?;
        let (region, w) = part(&Rect { x0: r.x0 - ROOM, y0: r.y0 - ROOM, x1: r.x1 + ROOM, y1: r.y1 + ROOM }, pixels(s.w, s.h, self.sf).0, s.w / s.k);
        if self.lifts.look.as_ref().is_some_and(|l| l.1 == w && match (&l.0, &edit) { (Edit::Add { shape: a, look: b, .. }, Edit::Add { shape: c, look: d, .. }) => a == c && b == d, _ => false }) || self.lifts.not.as_ref().is_some_and(|n| n.1 == Kind::New && n.0 == page) { return None }
        Some(Taking { page, kind: Kind::New, rect: Rect { x0: p.0, y0: p.1, x1: p.0, y1: p.1 }, remove: edit, w, region })
    }

    /// What is to be taken off its page now: what is picked, or, where that is quick, under the pointer.
    pub(super) fn to_lift(&self) -> Option<Taking> {
        if self.moving != Moving::Still || !self.quiet_now() || !self.can_edit() { return None }
        if let Some(t) = self.to_look() { return Some(t) }
        let mut want: Vec<(usize, Kind, Rect, Edit)> = vec![];
        if self.content.on {
            if self.content.crop.is_some() || self.content.typing.is_some() || self.content.tool.is_some() { return None }
            if let Some((page, r, off)) = self.several_off() { want.push((page, Kind::Group, r, off)) }
            for p in self.content_near() {
                let Some(c) = self.contents_fresh(p.page) else { continue };
                want.extend(match p.what {
                    What::Words(i) => c.words.get(i).map(|w| (p.page, Kind::Words, w.rect, Edit::Reword { page: p.page, at: i, was: w.text.clone(), text: String::new(), set: Type::default(), to: None })),
                    What::Picture(i) => c.images.get(i).map(|w| (p.page, Kind::Picture, w.rect, Edit::Image { page: p.page, at: w.at, change: Alter::Delete })),
                });
            }
        } else if let Some((id, page, r)) = self.field_picked() { want.push((page, Kind::Field, r, Edit::DeleteField { name: id.0, at: id.1 })) }
        else if self.several().is_some() { if let Some((page, r, off)) = self.several_off() { want.push((page, Kind::Group, r, off)) } }
        else if let Some(m) = self.edit.picked.and_then(|at: At| self.mark(at)).filter(|m| moves(m) && self.edit.words.is_none()) { want.push((m.page, Kind::Mark, m.rect, Edit::Remove(vec![(m.page, m.index)]))) }
        want.into_iter().find_map(|(page, kind, rect, remove)| {
            let s = self.sheets.all.get(page)?;
            let (pw, ph) = (s.w / s.k, s.h / s.k);
            let rev = self.rev(page);
            let (w0, _) = pixels(s.w, s.h, self.sf);
            let r = Rect { x0: (rect.x0 - ROOM).max(0.), y0: (rect.y0 - ROOM).max(0.), x1: (rect.x1 + ROOM).min(pw), y1: (rect.y1 + ROOM).min(ph) };
            if r.width() <= 0. || r.height() <= 0. || self.lifts.not.as_ref().is_some_and(|x| (x.0, x.1, x.3) == (page, kind, rev) && same(&x.2, &rect)) { return None }
            let (region, w) = part(&r, w0, pw);
            if self.lifted(page, kind, &rect).is_some_and(|l| l.rev == rev && l.w == w) { return None }
            Some(Taking { page, kind, rect, remove, w, region })
        })
    }

    pub(super) fn lift_came(&mut self, t: Taking, done: Option<(Arc<RenderImage>, Arc<RenderImage>)>, rev: u32, took: std::time::Duration) {
        self.lifts.slow.insert(t.page, took > std::time::Duration::from_millis(150));
        if t.kind == Kind::New && let (Some((own, _)), Some(s)) = (&done, self.sheets.all.get(t.page)) {
            self.lifts.made.push(own.clone());
            self.lifts.look = Some((t.remove, t.w, (t.rect.x0, t.rect.y0), Piece { at: on_page(&t.region, t.w, s.w / s.k), im: own.clone() }));
            return
        }
        // it changed meanwhile: asked for again
        if rev != self.rev(t.page) || !self.quiet_now() { return }
        let Some((own, under)) = done else { self.lifts.not = Some((t.page, t.kind, t.rect, rev)); return };
        let Some(s) = self.sheets.all.get(t.page) else { return };
        let at = on_page(&t.region, t.w, s.w / s.k);
        let id = match self.lifted(t.page, t.kind, &t.rect) { Some(l) => l.id, None => { self.lifts.ids += 1; self.lifts.ids } };
        self.put_lift(Rc::new(Lifted { id, page: t.page, kind: t.kind, now: t.rect, base: t.rect, own: Piece { at, im: own }, unders: vec![Piece { at, im: under }], w: t.w, rev }));
    }

    /// Page `n` changed. What was taken off it was under or over something that may be other now: read
    /// again, but for what the change itself moved, and what is in the hand.
    pub(super) fn lifts_after(&mut self, n: usize, ghost: Option<u64>) {
        let rev = self.rev(n);
        let (mut held, mut own) = (vec![], None);
        for g in &self.edit.ghosts { if let Seen::Lifted { it, .. } = &g.what { held.push(it.id); if Some(g.id) == ghost { own = Some(it.id) } } }
        held.extend(self.in_hand().map(|l| l.id));
        self.lifts.all.retain(|l| l.page != n || held.contains(&l.id));
        for l in &mut self.lifts.all {
            // as sharp as it was, if it is as large
            if l.page == n && Some(l.id) == own && (l.now.width() - l.base.width()).abs() < 0.1 && (l.now.height() - l.base.height()).abs() < 0.1 { Rc::make_mut(l).rev = rev }
        }
    }

    /// The page's picture is up to date: only what is under it where it is now matters.
    pub(super) fn lifts_settled(&mut self, n: usize) {
        for l in self.lifts.all.iter_mut().filter(|l| l.page == n && l.unders.len() > 1) {
            let l = Rc::make_mut(l);
            let last = l.unders.pop();
            l.unders = last.into_iter().collect();
        }
    }

    pub(super) fn drop_lifts(&mut self) { let l = &mut self.lifts; l.all.clear(); (l.not, l.tried) = (None, None); }

    /// Pictures nothing holds any more leave the graphics memory.
    pub(super) fn sweep_lifts(&mut self, cx: &mut App) { for im in self.lifts.made.extract_if(.., |im| Arc::strong_count(im) == 1) { cx.drop_image(im, None) } }
}

/// The job, for `pages`.
pub(super) fn job(t: Taking) -> Job { Job::Lift(Box::new(t)) }
