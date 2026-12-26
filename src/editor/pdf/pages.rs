//! Drawing a PDF's pages: what to ask the reader for next, one job at a time off the main thread,
//! and the pictures kept. A page shows a small whole picture of itself first, stretched, then sharp
//! ones at the size on screen; far in, only the parts in view are drawn.

use super::{Moving, PdfView};
use gpui::*;
use quiet_pdf::{Cancel, Error, Link, OutlineItem, Reader, Region, RenderRequest, TextPage};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// A page's small picture, in pixels; a sharp page drawn whole up to `WHOLE`, past it in squares of `TILE`.
const PREVIEW: f32 = 350_000.;
const WHOLE: u64 = 6_000_000;
pub(super) const TILE: u32 = 1536;
/// What the pictures out of sight may hold.
const KEEP_SHARP: usize = 96 << 20;
const KEEP_PREVIEW: usize = 32 << 20;
const KEEP_THUMBS: usize = 24 << 20;
/// A page known to take less than this is drawn sharp at once when nothing moves.
const QUICK: Duration = Duration::from_millis(50);
/// Pages whose glyph boxes are kept.
const KEEP_TEXT: usize = 24;
/// Pages read at a time for 查找.
const SCAN: usize = 16;

/// A sharp picture: part `tile` of page `page` drawn `w` device pixels wide.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Key { pub page: usize, pub w: u32, pub tile: (u32, u32) }

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Job { Preview(usize), /// The panel's, so many pixels wide.
    Thumb(usize, u32), Tile(Key), Text(usize), Links(usize), Outline, Marks, Fields, Contents(usize), Scan(Vec<usize>), /// Off the page (`lift`), and the page as a change would leave it.
    Lift(Box<super::lift::Taking>), Trial(Box<super::lift::Trying>) }

/// `rev`: the changes its page had had when it was asked for (`edit`).
pub(super) struct Pic { pub im: Arc<RenderImage>, bytes: usize, pub used: u64, pub rev: u32 }

enum Done { Pic(usize, Arc<RenderImage>), Text(TextPage), Links(Vec<Link>), Outline(Vec<OutlineItem>), Marks(Vec<quiet_pdf::edit::Mark>), Fields(Vec<quiet_pdf::edit::Field>), Contents(quiet_pdf::edit::Contents), Scan(Vec<(usize, String)>), Lift(Arc<RenderImage>, Arc<RenderImage>), Trial(Arc<RenderImage>, Option<quiet_pdf::Rect>) }

#[derive(Default)]
pub(super) struct Cache {
    pub previews: HashMap<usize, Pic>,
    pub sharp: HashMap<Key, Pic>,
    /// The panel's.
    pub thumbs: HashMap<usize, Pic>,
    /// Pages that couldn't be drawn, and why.
    pub failed: HashMap<usize, Error>,
    pub texts: HashMap<usize, Arc<TextPage>>,
    /// The words of every page read so far, without their boxes: what 查找 looks through.
    pub plain: HashMap<usize, Arc<str>>,
    pub links: HashMap<usize, Arc<Vec<Link>>>,
    pub outline: Option<Vec<OutlineItem>>,
    /// How long a page's last picture took.
    cost: HashMap<usize, Duration>,
    running: Option<(Job, Cancel)>,
    _task: Option<Task<()>>,
}

/// The device pixels of a sheet.
pub(super) fn pixels(w: f32, h: f32, sf: f32) -> (u32, u32) { ((w * sf).round().max(1.) as u32, (h * sf).round().max(1.) as u32) }

/// The parts page `page` (`size` device pixels) is drawn in that touch `seen` (device pixels of the
/// page, x then y).
pub(super) fn tiles(page: usize, (w, h): (u32, u32), seen: (std::ops::Range<f32>, std::ops::Range<f32>)) -> Vec<(Key, Region)> {
    if w as u64 * h as u64 <= WHOLE { return vec![(Key { page, w, tile: (0, 0) }, Region { x: 0, y: 0, width: w, height: h })] }
    let span = |r: &std::ops::Range<f32>, max: u32| {
        let a = (r.start.max(0.) as u32).min(max - 1) / TILE;
        a..=((r.end.max(1.).ceil() as u32).min(max) - 1).max(a * TILE) / TILE
    };
    span(&seen.1, h).flat_map(|ty| span(&seen.0, w).map(move |tx| (tx, ty))).map(|(tx, ty)| {
        let (x, y) = (tx * TILE, ty * TILE);
        (Key { page, w, tile: (tx, ty) }, Region { x: x as i32, y: y as i32, width: TILE.min(w - x), height: TILE.min(h - y) })
    }).collect()
}

fn picture(b: quiet_pdf::Bitmap) -> Option<Arc<RenderImage>> {
    let mut px = b.rgba;
    for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2) }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(b.width, b.height, px)?)])))
}

fn run(doc: &dyn Reader, job: &Job, size: (f32, f32), region: Option<Region>, c: &Cancel) -> Result<Done, Error> {
    let draw = |page: usize, w: u32, r: Region| {
        let b = doc.render(&RenderRequest::page(page, w as f32 / size.0.max(0.01)).region(r), Some(c))?;
        let bytes = b.rgba.len();
        picture(b).map(|im| Done::Pic(bytes, im)).ok_or(Error::TooLarge)
    };
    match job {
        Job::Preview(p) => {
            let k = (PREVIEW / (size.0 * size.1).max(1.)).sqrt();
            let (w, h) = ((size.0 * k).round().max(1.) as u32, (size.1 * k).round().max(1.) as u32);
            draw(*p, w, Region { x: 0, y: 0, width: w, height: h })
        }
        Job::Thumb(p, w) => draw(*p, *w, Region { x: 0, y: 0, width: *w, height: (*w as f32 * size.1 / size.0.max(0.01)).round().max(1.) as u32 }),
        Job::Tile(key) => draw(key.page, key.w, region.ok_or(Error::NoPage(key.page))?),
        Job::Text(p) => doc.text(*p).map(Done::Text),
        Job::Links(p) => doc.links(*p).map(Done::Links),
        Job::Contents(p) => doc.contents(*p).map(Done::Contents),
        Job::Lift(t) => super::lift::take_off(doc, t, size).map(|(a, b)| Done::Lift(a, b)),
        Job::Trial(t) => doc.trial(&t.edit, &[], &RenderRequest::page(t.page, t.w as f32 / size.0.max(0.01)).region(t.region)).and_then(|(b, at)| Ok(Done::Trial(picture(b).ok_or(Error::TooLarge)?, at))),
        Job::Marks => doc.marks().map(Done::Marks),
        Job::Fields => doc.fields().map(Done::Fields),
        Job::Outline => doc.outline().map(Done::Outline),
        Job::Scan(pages) => {
            let mut out = vec![];
            for p in pages {
                if c.is_cancelled() { break }
                // a page that can't be read has nothing to find
                out.push((*p, doc.text(*p).map(|t| t.text).unwrap_or_default()));
            }
            Ok(Done::Scan(out))
        }
    }
}

impl PdfView {
    /// The parts of page `n` in sight, at the size it shows.
    pub(super) fn tiles_seen(&self, n: usize) -> Vec<(Key, Region)> {
        let Some(s) = self.sheets.all.get(n) else { return vec![] };
        let (x, y, vw, vh) = self.window_on();
        let sf = self.sf;
        tiles(n, pixels(s.w, s.h, sf), (((x - s.x) * sf)..((x + vw - s.x) * sf), ((y - s.y) * sf)..((y + vh - s.y) * sf)))
    }

    fn has_picture(&self, n: usize) -> bool { self.cache.previews.contains_key(&n) || self.cache.sharp.keys().any(|k| k.page == n) }

    /// A sharp picture there and up to date.
    fn sharp(&self, k: &Key) -> bool { self.cache.sharp.get(k).is_some_and(|p| p.rev == self.rev(k.page)) }
    fn small(&self, n: usize) -> bool { self.cache.previews.get(&n).is_some_and(|p| p.rev == self.rev(n)) }

    fn next_job(&self) -> Option<(Job, Option<Region>)> {
        let c = &self.cache;
        let ok = |n: &usize| !c.failed.contains_key(n);
        // a hit to go to waits for where its words are
        if let Some(n) = self.waits_for_text() && !c.texts.contains_key(&n) { return Some((Job::Text(n), None)) }
        let quick = |n: &usize| self.moving == Moving::Still && c.cost.get(n).is_some_and(|d| *d < QUICK);
        if let Some(n) = self.shown.clone().filter(ok).find(|n| !self.has_picture(*n) && !quick(n)) { return Some((Job::Preview(n), None)) }
        if self.moving == Moving::Still {
            // under the hand: before anything
            if let Some(t) = self.to_try() { return Some((Job::Trial(Box::new(t)), None)) }
            if self.held() && let Some(t) = self.to_lift() { return Some((super::lift::job(t), None)) }
            if let Some((k, r)) = self.shown.clone().filter(ok).flat_map(|n| self.tiles_seen(n)).find(|(k, _)| !self.sharp(k)) { return Some((Job::Tile(k), Some(r))) }
            // their cards have a column of their own: before the page has stood long without it
            if self.edit.marks.is_none() { return Some((Job::Marks, None)) }
            if let Some(n) = self.contents_wanted().filter(|_| self.quiet_now()) { return Some((Job::Contents(n), None)) }
            if let Some(t) = self.to_lift() { return Some((super::lift::job(t), None)) }
            if let Some(n) = self.shown.clone().find(|n| !c.texts.contains_key(n)) { return Some((Job::Text(n), None)) }
            if let Some(n) = self.shown.clone().find(|n| !c.links.contains_key(n)) { return Some((Job::Links(n), None)) }
            if self.forms.fields.is_none() { return Some((Job::Fields, None)) }
            if let Some((n, w)) = self.thumb_wanted() { return Some((Job::Thumb(n, w), None)) }
            if c.outline.is_none() { return Some((Job::Outline, None)) }
        }
        let last = self.sheets.all.len();
        let near = (self.shown.end..(self.shown.end + 2).min(last)).chain(self.shown.start.saturating_sub(1)..self.shown.start).chain(self.shown.clone().filter(|n| c.previews.contains_key(n)));
        if let Some(n) = near.clone().filter(ok).find(|n| !self.small(*n)) { return Some((Job::Preview(n), None)) }
        if self.moving == Moving::Still {
            let next = (self.shown.end < last).then_some(self.shown.end).filter(ok);
            if let Some(n) = next && let Some(s) = self.sheets.all.get(n) {
                let size = pixels(s.w, s.h, self.sf);
                if size.0 as u64 * size.1 as u64 <= WHOLE
                    && let Some((k, r)) = tiles(n, size, (0. ..1., 0. ..1.)).into_iter().find(|(k, _)| !self.sharp(k)) { return Some((Job::Tile(k), Some(r))) }
            }
            let scan = self.to_scan(SCAN);
            if !scan.is_empty() { return Some((Job::Scan(scan), None)) }
        }
        None
    }

    /// Starts the next job if none runs, and gives up one that no longer matters while a page in
    /// sight has nothing to show.
    pub(super) fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        if let Some((job, cancel)) = &self.cache.running {
            let bare = self.shown.clone().any(|n| !self.has_picture(n) && !self.cache.failed.contains_key(&n));
            let wanted = match job {
                Job::Preview(p) => self.shown.contains(p) || !bare,
                Job::Tile(k) => !bare && (!self.shown.contains(&k.page) || self.sheets.all.get(k.page).is_some_and(|s| pixels(s.w, s.h, self.sf).0 == k.w)) || self.shown.contains(&k.page) && self.moving == Moving::Still,
                Job::Thumb(..) => !bare && !self.held(),
                Job::Scan(_) => !bare && !self.held() && self.shown.clone().all(|n| self.cache.failed.contains_key(&n) || self.tiles_seen(n).iter().all(|(k, _)| self.sharp(k))),
                _ => true,
            };
            if !wanted { cancel.cancel() }
            return
        }
        let Some((job, region)) = self.next_job() else { return };
        let size = match &job { Job::Preview(p) | Job::Thumb(p, _) => Some(*p), Job::Tile(k) => Some(k.page), Job::Lift(t) => Some(t.page), Job::Trial(t) => Some(t.page), _ => None }
            .and_then(|p| doc.pages().get(p).map(|p| (p.width, p.height))).unwrap_or((1., 1.));
        let cancel = Cancel::new();
        self.cache.running = Some((job.clone(), cancel.clone()));
        let start = Instant::now();
        let rev = match &job { Job::Preview(p) | Job::Thumb(p, _) | Job::Tile(Key { page: p, .. }) | Job::Contents(p) => self.rev(*p), Job::Lift(t) => self.rev(t.page), Job::Trial(t) => self.rev(t.page), _ => 0 };
        let work = cx.background_executor().spawn({ let job = job.clone(); async move { run(&*doc, &job, size, region, &cancel) } });
        self.cache._task = Some(cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |v, cx| {
                v.cache.running = None;
                v.take(job, done, rev, start.elapsed(), cx);
                cx.notify();
            });
        }));
    }

    fn take(&mut self, job: Job, done: Result<Done, Error>, rev: u32, took: Duration, cx: &mut Context<Self>) {
        let tick = self.tick;
        let c = &mut self.cache;
        match (job, done) {
            (_, Err(Error::Cancelled)) => {}
            (Job::Preview(p), Ok(Done::Pic(bytes, im))) => {
                c.cost.insert(p, took);
                if let Some(old) = c.previews.insert(p, Pic { im, bytes, used: tick, rev }) { cx.drop_image(old.im, None) }
            }
            (Job::Thumb(p, _), Ok(Done::Pic(bytes, im))) => if let Some(old) = c.thumbs.insert(p, Pic { im, bytes, used: tick, rev }) { cx.drop_image(old.im, None) },
            (Job::Tile(k), Ok(Done::Pic(bytes, im))) => {
                c.cost.insert(k.page, took);
                if let Some(old) = c.sharp.insert(k, Pic { im, bytes, used: tick, rev }) { cx.drop_image(old.im, None) }
                self.tidy(k.page, cx);
                self.settle_ghosts(k.page);
            }
            (Job::Preview(p) | Job::Thumb(p, _) | Job::Tile(Key { page: p, .. }), Err(e)) => { log::info!("pdf page {p}: {e}"); c.failed.insert(p, e); }
            (Job::Text(p), r) => {
                let t = match r { Ok(Done::Text(t)) => t, _ => TextPage::default() };
                c.plain.entry(p).or_insert_with(|| t.text.as_str().into());
                c.texts.insert(p, Arc::new(t));
                self.trim_texts();
                self.text_came(p, cx);
            }
            (Job::Links(p), r) => { c.links.insert(p, Arc::new(match r { Ok(Done::Links(l)) => l, _ => vec![] })); }
            // changes made meanwhile brought theirs
            (Job::Marks, r) => if self.edit.marks.is_none() { self.edit.marks = Some(Arc::new(match r { Ok(Done::Marks(m)) => m, _ => vec![] })) },
            (Job::Fields, r) => if self.forms.fields.is_none() { self.forms.fields = Some(Arc::new(match r { Ok(Done::Fields(f)) => f, _ => vec![] })) },
            (Job::Contents(p), r) => { self.contents_came(p, rev, match r { Ok(Done::Contents(c)) => c, Err(e) => { log::info!("pdf page {p}: {e}"); Default::default() } _ => Default::default() }); self.run_due(cx) }
            (Job::Lift(t), r) => self.lift_came(*t, match r { Ok(Done::Lift(a, b)) => Some((a, b)), Err(e) => { log::info!("pdf: nothing taken off a page: {e}"); None } _ => None }, rev, took),
            (Job::Trial(t), r) => self.trial_came(*t, match r { Ok(Done::Trial(im, at)) => Some((im, at)), _ => None }, took),
            (Job::Outline, r) => self.set_outline(match r { Ok(Done::Outline(o)) => o, _ => vec![] }),
            (Job::Scan(_), Ok(Done::Scan(pages))) => {
                let new: Vec<usize> = pages.iter().map(|(p, _)| *p).collect();
                for (p, t) in pages { c.plain.insert(p, t.into()); }
                self.scanned(&new, cx);
            }
            _ => {}
        }
        self.evict(cx);
    }

    /// Page `p` shows all its parts at the size on screen: those at other sizes go.
    fn tidy(&mut self, p: usize, cx: &mut Context<Self>) {
        let Some(s) = self.sheets.all.get(p) else { return };
        let w = pixels(s.w, s.h, self.sf).0;
        if !self.tiles_seen(p).iter().all(|(k, _)| self.sharp(k)) { return }
        let old: Vec<Key> = self.cache.sharp.keys().filter(|k| k.page == p && k.w != w).copied().collect();
        for k in old { if let Some(x) = self.cache.sharp.remove(&k) { cx.drop_image(x.im, None) } }
    }

    fn evict(&mut self, cx: &mut Context<Self>) {
        fn over<K: Copy + Eq + std::hash::Hash>(m: &mut HashMap<K, Pic>, keep: usize, seen: impl Fn(&K) -> bool, cx: &mut App) {
            let mut all: usize = m.values().map(|p| p.bytes).sum();
            if all <= keep { return }
            let mut old: Vec<(u64, K)> = m.iter().filter(|(k, _)| !seen(k)).map(|(k, p)| (p.used, *k)).collect();
            old.sort_by_key(|(used, _)| *used);
            for (_, k) in old {
                if all <= keep { break }
                if let Some(p) = m.remove(&k) { all -= p.bytes; cx.drop_image(p.im, None) }
            }
        }
        // what shows, and the page after it, drawn ahead of time
        let near = self.shown.start..self.shown.end + 1;
        over(&mut self.cache.sharp, KEEP_SHARP, |k| near.contains(&k.page), cx);
        let near = self.shown.start.saturating_sub(1)..self.shown.end + 2;
        over(&mut self.cache.previews, KEEP_PREVIEW, |p| near.contains(p), cx);
        let seen = self.side.seen.clone();
        over(&mut self.cache.thumbs, KEEP_THUMBS, |p| seen.contains(p), cx);
    }

    fn trim_texts(&mut self) {
        let mid = (self.shown.start + self.shown.end) / 2;
        while self.cache.texts.len() > KEEP_TEXT {
            let Some(far) = self.cache.texts.keys().copied().max_by_key(|p| p.abs_diff(mid)) else { return };
            self.cache.texts.remove(&far);
        }
        if self.cache.links.len() > KEEP_TEXT { let shown = self.shown.clone(); self.cache.links.retain(|p, _| shown.contains(p)) }
    }

    /// The pages were put in another order (`map`: where each was): their pictures go with them, but
    /// for those of `new`, whose looks changed. What was read of them is read again.
    pub(super) fn move_cache(&mut self, map: &[Option<usize>], new: &[usize], cx: &mut App) {
        let mut c = std::mem::take(&mut self.cache);
        if let Some((_, cancel)) = &c.running { cancel.cancel() }
        let to: HashMap<usize, usize> = map.iter().enumerate().filter_map(|(n, was)| Some(((*was)?, n))).filter(|(_, n)| !new.contains(n)).collect();
        let fresh = |was: usize, p: &Pic, rev: &dyn Fn(usize) -> u32| p.rev == rev(was);
        let rev = |n: usize| self.rev(n);
        let mut gone = vec![];
        let mut kept = Cache { outline: None, ..Cache::default() };
        for (n, p) in c.previews.drain() { match to.get(&n) { Some(t) if fresh(n, &p, &rev) => { kept.previews.insert(*t, Pic { rev: 0, ..p }); } _ => gone.push(p.im) } }
        for (n, p) in c.thumbs.drain() { match to.get(&n) { Some(t) if fresh(n, &p, &rev) => { kept.thumbs.insert(*t, Pic { rev: 0, ..p }); } _ => gone.push(p.im) } }
        for (k, p) in c.sharp.drain() { match to.get(&k.page) { Some(t) if fresh(k.page, &p, &rev) => { kept.sharp.insert(Key { page: *t, ..k }, Pic { rev: 0, ..p }); } _ => gone.push(p.im) } }
        for im in gone { cx.drop_image(im, None) }
        self.cache = kept;
    }

    /// Everything drawn and read goes: the file changed, or the view closed.
    pub(super) fn drop_cache(&mut self, cx: &mut App) {
        let c = std::mem::take(&mut self.cache);
        if let Some((_, cancel)) = &c.running { cancel.cancel() }
        for p in c.previews.into_values().chain(c.sharp.into_values()).chain(c.thumbs.into_values()) { cx.drop_image(p.im, None) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Region, tiles};

    #[test]
    fn a_page_in_parts() {
        // a page on a 2x screen: whole
        assert_eq!(tiles(3, (1587, 2245), (0. ..10., 0. ..10.)).len(), 1);
        // far in: only what is in sight, the last ones cut to the page
        let t = tiles(3, (6000, 8000), (1400. ..3200., 7000. ..9000.));
        assert_eq!(t.iter().map(|(k, _)| k.tile).collect::<Vec<_>>(), vec![(0, 4), (1, 4), (2, 4), (0, 5), (1, 5), (2, 5)]);
        assert_eq!(t[3].1, Region { x: 0, y: 7680, width: 1536, height: 320 });
        // out of sight above: the nearest row, nothing outside the page
        assert!(tiles(0, (6000, 8000), (-500. ..-10., -500. ..-10.)).iter().all(|(k, _)| k.tile == (0, 0)));
    }
}
