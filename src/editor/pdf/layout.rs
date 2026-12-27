//! Where a PDF's pages lie: one under another, centred, each at its own size. Pure arithmetic, in
//! points of the pane ("px"); a page's own points are "pt" (72 to the inch).

use quiet_pdf::PageInfo;

/// A page's points at 100%, as every other reader and browser counts it (96 a CSS inch).
pub(super) const ACTUAL: f32 = 96. / 72.;
/// Beside the widest page, above the first, between two; under the last, clear of the bar.
pub(super) const SIDE: f32 = 24.;
pub(super) const TOP: f32 = 24.;
pub(super) const GAP: f32 = 12.;
pub(super) const BOTTOM: f32 = 72.;
const MIN: f32 = 0.1;
const MAX: f32 = 8.;
/// What ⌘+ and ⌘− step through.
const STEPS: [f32; 18] = [0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4., 6., 8.];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum Zoom {
    /// As wide as the pane, up to 100%: how a file opens.
    #[default]
    Auto,
    Width,
    /// A whole page in the pane.
    Page,
    /// 1 is 100%.
    At(f32),
}

/// A page in the scrolled content; `k` is px a pt.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Sheet { pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub k: f32 }

#[derive(Clone, Default, Debug)]
pub(super) struct Sheets { pub all: Vec<Sheet>, pub width: f32, pub height: f32, /// What the percentage shows.
    pub zoom: f32 }

/// The size most pages have: one wide drawing among them doesn't shrink the rest. A scan's pages can
/// each have a size of their own (one book's went from 108 to 663 points wide): no size is then most
/// of them, and it is the middle one, no less than a letter sheet's width (what such a file says of
/// its size means little), with `true`: every page is shown as wide as that.
fn usual(pages: &[PageInfo]) -> (f32, f32, bool) {
    let mut n: std::collections::HashMap<(i32, i32), usize> = Default::default();
    for p in pages { *n.entry((p.width.round() as i32, p.height.round() as i32)).or_default() += 1 }
    let best = pages.iter().map(|p| (p.width, p.height)).max_by_key(|(w, h)| n[&(w.round() as i32, h.round() as i32)]);
    if pages.len() > 2 && n.values().max().is_some_and(|m| m * 2 < pages.len()) {
        let mut all: Vec<(f32, f32)> = pages.iter().map(|p| (p.width, p.height)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (w, h) = all[all.len() / 2];
        let up = (612. / w.max(1.)).max(1.);
        return (w.max(1.) * up, h.max(1.) * up, true);
    }
    best.map_or((612., 792., false), |(w, h)| (w.max(1.), h.max(1.), false))
}

impl Sheets {
    /// `pages` in a pane `view` wide and tall, on a screen of `sf` device pixels a point: every
    /// page starts and ends on one, so its picture is shown pixel for pixel.
    pub fn new(pages: &[PageInfo], view: (f32, f32), zoom: Zoom, sf: f32) -> Self {
        let (uw, uh, even) = usual(pages);
        let room = (view.0 - 2. * SIDE).max(40.);
        let fit = room / uw;
        let k = match zoom {
            Zoom::Auto => fit.min(ACTUAL),
            Zoom::Width => fit,
            Zoom::Page => fit.min((view.1 - 2. * GAP).max(40.) / uh),
            Zoom::At(z) => z * ACTUAL,
        }.clamp(MIN * ACTUAL, MAX * ACTUAL);
        let snap = |v: f32| (v * sf).round() / sf;
        let (mut y, mut widest) = (TOP, 0f32);
        let mut all: Vec<Sheet> = pages.iter().map(|p| {
            let k = if even { k * uw / p.width.max(1.) } else { k };
            // a page wider than the others comes down to the pane by itself, unless a size was asked for
            let k = if matches!(zoom, Zoom::At(_)) { k } else { k.min(room / p.width.max(1.)) };
            let (w, h) = (snap(p.width * k).max(1. / sf), snap(p.height * k).max(1. / sf));
            let s = Sheet { x: 0., y: snap(y), w, h, k };
            y += h + GAP;
            widest = widest.max(w);
            s
        }).collect();
        let width = view.0.max(widest + 2. * SIDE);
        for s in &mut all { s.x = snap((width - s.w) / 2.) }
        Sheets { all, width, height: (y - GAP + BOTTOM).max(0.), zoom: k / ACTUAL }
    }

    /// The pages that show between `top` and `bottom`.
    pub fn within(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let from = self.all.partition_point(|s| s.y + s.h <= top);
        let to = self.all.partition_point(|s| s.y < bottom);
        from..to.max(from)
    }

    /// The page at `y`, or the nearest above it.
    pub fn at(&self, y: f32) -> usize { self.all.partition_point(|s| s.y <= y).saturating_sub(1) }

    /// The page being read in a pane showing `top` to `top + h`: the one across its middle, but the
    /// last once the end is in sight.
    pub fn reading(&self, top: f32, h: f32) -> usize {
        if top > 0. && top + h >= self.height - 1. { return self.all.len().saturating_sub(1) }
        self.at(top + h / 2.)
    }

    /// `y` as a page and points down it, and back: how a place is remembered across sizes.
    pub fn place(&self, y: f32) -> (usize, f32) { let n = self.at(y); (n, self.all.get(n).map_or(0., |s| (y - s.y) / s.k)) }
    pub fn y_of(&self, (page, pt): (usize, f32)) -> f32 { self.all.get(page.min(self.all.len().saturating_sub(1))).map_or(0., |s| s.y + pt.min(s.h / s.k + GAP) * s.k) }
}

/// The next size up or down from `z`.
pub(super) fn step(z: f32, up: bool) -> f32 {
    if up { STEPS.into_iter().find(|s| *s > z * 1.01).unwrap_or(MAX) } else { STEPS.into_iter().rev().find(|s| *s < z * 0.99).unwrap_or(MIN) }
}
pub(super) fn clamp(z: f32) -> f32 { z.clamp(MIN, MAX) }

#[cfg(test)]
mod tests {
    use super::*;
    fn page(width: f32, height: f32) -> PageInfo { PageInfo { width, height, rotation: 0 } }

    #[test]
    fn a_scan_whose_pages_all_differ_is_one_width() {
        let scan: Vec<PageInfo> = [108., 108., 144., 640., 655., 660., 663.].map(|w| page(w, w * 1.4)).into();
        for zoom in [Zoom::Auto, Zoom::Width, Zoom::At(2.)] {
            let s = Sheets::new(&scan, (1200., 800.), zoom, 1.);
            assert!(s.all.iter().all(|p| (p.w - s.all[0].w).abs() <= 1.), "{zoom:?} {:?}", s.all);
            assert!((s.all[0].h / s.all[0].w - 1.4).abs() < 0.01);
        }
        let small: Vec<PageInfo> = [108., 109., 144., 145., 663.].map(|w| page(w, w * 1.4)).into();
        assert_eq!(Sheets::new(&small, (1200., 800.), Zoom::Auto, 1.).all[0].w, (612. * ACTUAL).round());
        // most pages alike: a small one among them keeps its size
        let s = Sheets::new(&[page(600., 800.), page(300., 200.), page(600., 800.)], (1200., 800.), Zoom::Auto, 1.);
        assert_eq!(s.all[1].w * 2., s.all[0].w);
    }

    #[test]
    fn pages_fit_the_pane() {
        let a4 = vec![page(595., 842.); 3];
        // room to spare: 100%, in the middle
        let s = Sheets::new(&a4, (1200., 800.), Zoom::Auto, 2.);
        assert_eq!((s.zoom, s.all[0].w, s.width), (1., 793.5, 1200.));
        assert_eq!(s.all[0].x, 203.5);
        assert_eq!(s.all[1].y, TOP + s.all[0].h + GAP);
        // a narrow pane: as wide as it allows, and only as far down as the pages go
        let n = Sheets::new(&a4, (400., 800.), Zoom::Auto, 2.);
        assert_eq!((n.all[0].w, n.width), (352., 400.));
        assert!(n.height < s.height);
        // asked for bigger than the pane: it scrolls across
        let z = Sheets::new(&a4, (400., 800.), Zoom::At(2.), 2.);
        assert_eq!(z.width, z.all[0].w + 2. * SIDE);
        // a whole page
        let p = Sheets::new(&a4, (1200., 800.), Zoom::Page, 2.);
        assert!(p.all[0].h <= 800. - 2. * GAP + 0.5);
    }

    #[test]
    fn a_wide_page_among_others() {
        let mix = vec![page(595., 842.), page(842., 595.), page(3000., 1000.), page(595., 842.)];
        let s = Sheets::new(&mix, (900., 800.), Zoom::Auto, 1.);
        assert_eq!(s.zoom, 1.);
        assert_eq!((s.all[0].w, s.all[1].w, s.all[2].w), (793., 852., 852.));
        // at a size asked for they all have it
        let s = Sheets::new(&mix, (900., 800.), Zoom::At(1.), 1.);
        assert_eq!(s.all[2].w, 4000.);
    }

    #[test]
    fn places() {
        let s = Sheets::new(&vec![page(600., 800.); 100], (1000., 700.), Zoom::Auto, 2.);
        assert_eq!(s.within(0., 700.), 0..1);
        assert_eq!(s.within(s.all[4].y - 5., s.all[5].y + 5.), 4..6);
        let y = s.all[7].y + 100.;
        let n = Sheets::new(&vec![page(600., 800.); 100], (300., 700.), Zoom::Auto, 2.);
        let (p, pt) = s.place(y);
        assert_eq!(p, 7);
        assert_eq!(n.place(n.y_of((p, pt))).0, 7);
        assert!((s.y_of((p, pt)) - y).abs() < 0.1);
        assert_eq!(s.reading(s.height - 700., 700.), 99);
        assert_eq!(s.reading(0., 700.), 0);
        assert_eq!(Sheets::new(&[], (1000., 700.), Zoom::Auto, 2.).reading(0., 700.), 0);
    }

    #[test]
    fn steps() {
        assert_eq!((step(1., true), step(1., false), step(0.83, true), step(8., true), step(0.1, false)), (1.1, 0.9, 0.9, 8., 0.1));
    }
}
