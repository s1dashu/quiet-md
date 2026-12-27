//! A folder page's folders: a glass folder with its documents tucked inside as paper,
//! and dragging a document card into one.
//!
//! The folder is painted, not laid out: the papers tilt and fan, which GPUI
//! elements cannot, so back plate, papers and the frosted front are paths in
//! two canvases (papers below, glass above), with the labels as ordinary
//! elements between and over them. Every motion is a spring
//! (`design::motion::{Fade, Spring}`): hover lifts the papers out one after
//! another while the front leans back; a dragged card turns into a paper,
//! the folder opens its mouth under it, and a drop slides it in behind the
//! glass while the folder dips.
use fdl_core::vfs::PathExt as _;
 
use crate::design::motion::{Fade, Spring};
use crate::store::Entry;
use crate::theme::{self, Theme, craft, ca};
use gpui::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use web_time::Instant;

/// The tab's share of a folder card's height: the card is a document card's
/// size, tab included (`folder_page.rs`), the body below the tab.
pub(crate) const TAB: f32 = 0.06;
/// Papers peeking out of a folder.
pub(crate) const PAPERS: usize = 3;
/// The carried paper: the size a paper has inside a folder, from the moment it
/// is picked up until it is let go (same proportions as a card).
pub(crate) const MINI_W: f32 = 110.;
pub(crate) const MINI_H: f32 = MINI_W * 264. / 236.;

#[derive(Default)]
pub(crate) struct FolderCards {
    pub(crate) fx: HashMap<String, FolderFx>,
    pub(crate) hovered: Option<String>,
    pub(crate) drag: Option<CardDrag>,
    /// Files dragged in from outside.
    pub(crate) file_drop: Option<FileDrop>,
    /// Last-frame window bounds of the folder and document cards, by entry id.
    pub(crate) bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Each card's / list row's place in the layout, before `motion` moves it
    /// (`card_motion`): a reorder is aimed at these, so cards making room never move the targets.
    pub(crate) slots: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// How far each card / row stands from its layout place, gliding to make room (手动排序).
    pub(crate) motion: RefCell<HashMap<String, (Spring<2>, Instant)>>,
    /// The folder cards' papers and counts, kept while the entries hold (`Entries::generation`).
    pub(crate) papers: RefCell<Papers>,
    /// Touch: the ways up drawn this frame (a phone's 「‹」, a path's folders), by the folder each
    /// opens: a carried card held on one goes back there (`spring_open`).
    pub(crate) ups: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
}

impl FolderCards {
    /// The list draws only the rows in view: forget the places of rows scrolled away.
    pub(crate) fn clear_row_bounds(&self) {
        self.bounds.borrow_mut().clear();
        self.slots.borrow_mut().clear();
    }
}

/// Each folder's children (indices into the entries, in their order), and
/// each card's papers and count by (folder, front paper). Looking for a
/// card's papers walked every entry once per folder under it, each frame.
#[derive(Default)]
pub(crate) struct Papers { pub(crate) key: Option<u64>, pub(crate) children: HashMap<String, Vec<usize>>, pub(crate) cards: HashMap<(String, Option<String>), (Rc<[Entry]>, usize)> }

pub(crate) struct FolderFx {
    /// Hover: the papers rise, the front leans back.
    pub(crate) open: Fade,
    /// A card held over it: the papers part and the front drops further.
    pub(crate) mouth: Fade,
    /// Each paper's rise; the back ones are softer, so they follow the front.
    pub(crate) papers: [Fade; PAPERS],
    /// Kicked on press and on a drop: the front dips and springs back.
    pub(crate) dip: Fade,
    /// A dropped document sliding in (card-local x, y, w, h).
    pub(crate) arrival: Option<(String, Spring<4>)>,
    /// The paper kept in front: the last one dropped in.
    pub(crate) front: Option<String>,
    pub(crate) last: Option<Instant>,
}

impl FolderFx {
    pub(crate) fn new() -> Self {
        Self {
            open: Fade::new(0., 260., 21.),
            mouth: Fade::new(0., 300., 23.),
            papers: [Fade::new(0., 320., 21.), Fade::new(0., 230., 18.), Fade::new(0., 170., 15.5)],
            dip: Fade::new(0., 520., 15.),
            arrival: None,
            front: None,
            last: None,
        }
    }

    /// One frame of the hover, drop and press springs; true while any still moves. Not
    /// animating, each is put straight where it goes.
    pub(crate) fn settle(&mut self, dt: f32, animate: bool) -> bool {
        let mut moving = false;
        for f in [&mut self.open, &mut self.mouth, &mut self.dip].into_iter().chain(&mut self.papers) {
            if animate { moving |= f.step(dt); } else { f.p = f.to; f.v = 0.; }
        }
        moving
    }
}

/// Whether folder cards and the 瀑布流's pictures move under the pointer: always, at every
/// 设置 › 动效 (克制, the default, too — the rise is the card's look), unless the system asks
/// for less motion (`reduce_motion`), which puts them straight where they go.
pub(crate) fn hover_motion() -> bool { hover_motion_with(crate::reduce_motion::on()) }
pub(crate) fn hover_motion_with(reduce_motion: bool) -> bool { !reduce_motion }

pub(crate) struct CardDrag {
    pub(crate) id: String,
    pub(crate) start: Point<Pixels>,
    pub(crate) at: Point<Pixels>,
    pub(crate) started: bool,
    /// Where on the card it was picked up (0–1), kept on the carried paper.
    pub(crate) grab: (f32, f32),
    /// The card's bounds when picked up; a cancelled drag flies back there.
    pub(crate) origin: Bounds<Pixels>,
    /// The carried paper in window coordinates (x, y, w, h).
    pub(crate) rect: Spring<4>,
    /// The folder under the pointer: a drop puts the document inside.
    pub(crate) over: Option<String>,
    pub(crate) returning: bool,
    pub(crate) last: Option<Instant>,
    /// 手动排序: the page's cards / rows as laid out when it was picked up, in their order.
    /// Empty otherwise: a drop only goes into a folder.
    pub(crate) slots: Vec<(String, Option<Bounds<Pixels>>)>,
    /// Where it goes among the others (an index into `slots` without it): the gap the others open.
    pub(crate) target: usize,
    /// Carried as a row's face rather than a paper: a folder card, or any row of the list.
    pub(crate) chip: bool,
    pub(crate) list: bool,
    /// Picked up by a long press (touch): the finger carries it and the grid
    /// scrolls when it nears the top or bottom.
    pub(crate) touch: bool,
    /// A folder carried: it and every folder inside it, which cannot take it.
    pub(crate) excluded: std::collections::HashSet<String>,
    /// Touch: the folder held over and since when; held there `SPRING` it opens (Finder's spring-loaded folders).
    pub(crate) dwell: Option<(String, Instant)>,
    /// Touch: the folder opened under the finger: let go anywhere on its page, it goes in there.
    pub(crate) into: Option<String>,
    /// Touch: the way up held (「‹」 or a path's folder: the folder it opens) and since when.
    pub(crate) up: Option<(String, Instant)>,
}

/// Touch: how long a carried card waits over a folder before the folder opens under it.
pub(crate) const SPRING: f32 = 0.8;

/// Touch: how near the grid's top or bottom edge a carried card scrolls it, and how fast.
pub(crate) const EDGE: f32 = 48.;
pub(crate) const EDGE_SPEED: f32 = 600.;

/// Which way a carried card at `y` scrolls a list spanning `top`..`bottom`: -1 up, 1 down.
pub(crate) fn edge_scroll(y: f32, top: f32, bottom: f32) -> f32 {
    if y < top + EDGE { -1. } else if y > bottom - EDGE { 1. } else { 0. }
}

/// The carried row face (a folder card's, a list row's).
pub(crate) const CHIP_H: f32 = 40.;
pub(crate) const CHIP_W: f32 = 260.;

/// What lies on a paper: drawn lines, a real title over drawn lines, or real content.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Face { Sketch, Titled, Content }

/// One paper's pose in card coordinates: centre, size and tilt (radians).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Paper { pub(crate) cx: f32, pub(crate) cy: f32, pub(crate) w: f32, pub(crate) h: f32, pub(crate) rot: f32, pub(crate) seed: u64 }

/// Everything both canvases need for one frame.
#[derive(Clone)]
pub(crate) struct Pose {
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) lift: f32,
    pub(crate) open: f32,
    /// Front's top edge: left (higher) and right, and how far its top corners reach in
    /// (negative: out, the flap tipping toward the viewer as it opens).
    pub(crate) yl: f32,
    pub(crate) yr: f32,
    pub(crate) inset: f32,
    pub(crate) papers: Vec<Paper>,
}

pub(crate) fn seed(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    id.hash(&mut h);
    h.finish()
}

/// A rounded rectangle turned by `rot` about its centre (card-local `c`, painted at `o`).
pub(crate) fn rounded(o: Point<Pixels>, c: (f32, f32), w: f32, h: f32, r: f32, rot: f32) -> Option<Path> {
    let mut pb = PathBuilder::fill();
    append_rounded(&mut pb, o, c, w, h, r, rot);
    pb.build().ok()
}

fn append_rounded(pb: &mut PathBuilder, o: Point<Pixels>, c: (f32, f32), w: f32, h: f32, r: f32, rot: f32) {
    let (s, k) = rot.sin_cos();
    let r = r.min(w / 2.).min(h / 2.);
    let mut first = true;
    for (ox, oy, start) in [(w / 2. - r, -h / 2. + r, -90f32), (w / 2. - r, h / 2. - r, 0.), (-w / 2. + r, h / 2. - r, 90.), (-w / 2. + r, -h / 2. + r, 180.)] {
        for i in 0..=6 {
            let a = (start + 15. * i as f32).to_radians();
            let (x, y) = (ox + r * a.cos(), oy + r * a.sin());
            let p = o + point(px(c.0 + x * k - y * s), px(c.1 + x * s + y * k));
            if first { pb.move_to(p); first = false; } else { pb.line_to(p); }
        }
    }
    pb.close();
}

// Paths share their curves on clone. Keep the last geometry per sheet and translate
// from its original position when scrolling, never from the previous frame.
struct SheetPaths {
    paper: Paper,
    origin: Point<Pixels>,
    face: Face,
    rim: Option<Path>,
    fill: Option<Path>,
    heading: Option<Path>,
    lines: Option<Path>,
}

thread_local! {
    static SHEETS: RefCell<HashMap<u64, SheetPaths>> = RefCell::default();
}

impl Paper {
    /// A point on the paper, from its own top-left corner.
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let (s, k) = self.rot.sin_cos();
        let (lx, ly) = (x - self.w / 2., y - self.h / 2.);
        (self.cx + lx * k - ly * s, self.cy + lx * s + ly * k)
    }

    /// The sheet, its hairline edge, a soft shadow and, unless real content
    /// lies on it, lines of "text" (below a real title when `titled`).
    pub(crate) fn paint(&self, o: Point<Pixels>, face: Face, window: &mut Window) {
        let b = Bounds::new(o + point(px(self.cx - self.w / 2.), px(self.cy - self.h / 2.)), size(px(self.w), px(self.h)));
        window.paint_drop_shadows(b, Corners::all(px(10.)), &[BoxShadow { color: theme::rgbaf(0, 0, 0, if theme::dark() { 0.3 } else { 0.07 }), offset: point(px(0.), px(3.)), blur_radius: px(10.), spread_radius: px(0.), inset: false }]);
        SHEETS.with_borrow_mut(|cache| {
            if cache.len() >= 128 && !cache.contains_key(&self.seed) { cache.clear(); }
            let paths = cache.entry(self.seed).or_insert_with(|| self.paths(o, face));
            if paths.paper != *self || paths.face != face { *paths = self.paths(o, face); }
            let at = |p: &Path| if paths.origin == o { p.clone() } else { p.transformed(1., o - paths.origin) };
            if let Some(p) = &paths.rim { window.paint_path(at(p), ca(craft::N1000, 0.08)); }
            if let Some(p) = &paths.fill { window.paint_path(at(p), theme::raised(Theme::bg_body())); }
            if let Some(p) = &paths.heading { window.paint_path(at(p), ca(craft::N900, 0.55)); }
            if let Some(p) = &paths.lines { window.paint_path(at(p), ca(craft::N1000, 0.10)); }
        });
    }

    fn paths(&self, o: Point<Pixels>, face: Face) -> SheetPaths {
        let mut paths = SheetPaths {
            paper: *self, origin: o, face,
            rim: rounded(o, (self.cx, self.cy), self.w + 1., self.h + 1., 10.5, self.rot),
            fill: rounded(o, (self.cx, self.cy), self.w, self.h, 10., self.rot),
            heading: None, lines: None,
        };
        if face == Face::Content { return paths; }
        let mut rng = self.seed;
        let mut next = || { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; (rng % 1000) as f32 / 1000. };
        let pad = 12.;
        let mut y = if face == Face::Titled { 36. } else {
            // An untitled paper still carries a heading.
            let len = (self.w - 2. * pad) * (0.42 + 0.3 * next());
            paths.heading = rounded(o, self.at(pad + len / 2., 16.), len, 4., 2., self.rot);
            30.
        };
        let mut pb = PathBuilder::fill();
        let mut has_lines = false;
        while y < self.h - 14. {
            let full = self.w - 2. * pad;
            let len = if next() < 0.2 { full * (0.3 + 0.3 * next()) } else { full * (0.72 + 0.28 * next()) };
            append_rounded(&mut pb, o, self.at(pad + len / 2., y), len, 3., 1.5, self.rot);
            has_lines = true;
            y += 8.5;
        }
        if has_lines { paths.lines = pb.build().ok(); }
        paths
    }
}

/// The folder's back: a plate with a tab on its top-left.
pub(crate) fn back_plate(o: Point<Pixels>, p: &Pose, window: &mut Window) {
    if let Some(path) = plate_path(o, p.w, p.h, p.lift) {
        window.paint_path(path, linear_gradient(180., linear_color_stop(ca(craft::N1000, 0.11), 0.), linear_color_stop(ca(craft::N1000, 0.07), 1.)));
    }
}

/// The folder's outline: its tab at the top left, the body under it, `lift` up.
fn plate_path(o: Point<Pixels>, w: f32, h: f32, lift: f32) -> Option<gpui::Path> {
    let r = 18.;
    let top = TAB * h + lift;
    let tab_top = lift;
    let tab = 0.40 * w;
    let pt = |x: f32, y: f32| o + point(px(x), px(y));
    let mut pb = PathBuilder::fill();
    pb.move_to(pt(0., h - r + lift));
    pb.line_to(pt(0., tab_top + r));
    pb.curve_to(pt(r, tab_top), pt(0., tab_top));
    pb.line_to(pt(tab - 22., tab_top));
    pb.cubic_bezier_to(pt(tab + 14., top), pt(tab - 6., tab_top), pt(tab - 2., top));
    pb.line_to(pt(w - r, top));
    pb.curve_to(pt(w, top + r), pt(w, top));
    pb.line_to(pt(w, h - r + lift));
    pb.curve_to(pt(w - r, h + lift), pt(w, h + lift));
    pb.line_to(pt(r, h + lift));
    pb.curve_to(pt(0., h - r + lift), pt(0., h + lift));
    pb.close();
    pb.build().ok()
}

/// A folder still on its way (iOS's 文件夹 page while the account's folders come down): a folder
/// card's outline in grey, `lit` (0–1) the light passing over it, as `loading::sidebar_rows`.
pub(crate) fn folder_skeleton(w: f32, h: f32, lit: f32) -> impl IntoElement {
    let a = if theme::dark() { 0.10 + 0.08 * lit } else { 0.05 + 0.05 * lit };
    canvas(|_, _, _| {}, move |b, _, window, _| {
        if let Some(path) = plate_path(b.origin, w, h, 0.) { window.paint_path(path, ca(craft::N1000, a)); }
    }).w(px(w)).h(px(h))
}

/// The frosted front: a sheet whose top steps down from a raised left part,
/// milky at the top and nearly opaque where the name sits, with a lit edge.
pub(crate) fn glass(o: Point<Pixels>, p: &Pose, window: &mut Window) {
    let (w, h, r) = (p.w, p.h + p.lift, 18.);
    let (yl, yr, i) = (p.yl + p.lift, p.yr + p.lift, p.inset);
    let step = 0.44 * w;
    let pt = |x: f32, y: f32| o + point(px(x), px(y));
    let edge = |pb: &mut PathBuilder| {
        pb.move_to(pt(i, yl + r));
        pb.curve_to(pt(i + r, yl), pt(i, yl));
        pb.line_to(pt(step - 16., yl));
        pb.cubic_bezier_to(pt(step + 26., yr), pt(step + 6., yl), pt(step + 6., yr));
        pb.line_to(pt(w - i - r, yr));
        pb.curve_to(pt(w - i, yr + r), pt(w - i, yr));
    };
    // The whole folder's shadow sits under the front.
    let lift = -p.lift / 4.;
    window.paint_drop_shadows(Bounds::new(pt(6., yr + 10.), size(px(w - 12.), px(h - yr - 10.))), Corners::all(px(r)),
        &[BoxShadow { color: theme::rgbaf(0, 0, 0, if theme::dark() { 0.35 } else { 0.06 + 0.04 * lift }), offset: point(px(0.), px(8. + 6. * lift)), blur_radius: px(22. + 10. * lift), spread_radius: px(-2.), inset: false }]);
    let mut pb = PathBuilder::fill();
    edge(&mut pb);
    pb.line_to(pt(w, h - r));
    pb.curve_to(pt(w - r, h), pt(w, h));
    pb.line_to(pt(r, h));
    pb.curve_to(pt(0., h - r), pt(0., h));
    pb.close();
    let face = theme::raised(Theme::bg_body());
    if let Ok(path) = pb.build() {
        // Milky where the papers show through, all but opaque by the name; a faint
        // cool tint keeps the glass apart from the white papers behind it.
        window.paint_path(path.clone(), linear_gradient(180., linear_color_stop(face.opacity(0.78), 0.), linear_color_stop(face.opacity(0.97), 0.42)));
        window.paint_path(path, linear_gradient(180., linear_color_stop(ca(craft::N1000, 0.012), 0.), linear_color_stop(ca(craft::N1000, 0.035), 1.)));
    }
    let mut hair = PathBuilder::stroke(px(1.));
    edge(&mut hair);
    hair.line_to(pt(w, h - r));
    hair.curve_to(pt(w - r, h), pt(w, h));
    hair.line_to(pt(r, h));
    hair.curve_to(pt(0., h - r), pt(0., h));
    hair.close();
    if let Ok(path) = hair.build() { window.paint_path(path, ca(craft::N1000, 0.07)); }
    // The lit top edge: brighter as the front leans into the light.
    let mut lit = PathBuilder::stroke(px(1.5));
    edge(&mut lit);
    if let Ok(path) = lit.build() { window.paint_path(path, theme::rgbaf(255, 255, 255, if theme::dark() { 0.18 } else { 0.85 + 0.15 * p.open.clamp(0., 1.) })); }
}

/// The order shown while dragging: the others as they were, the carried one at its gap.
pub(crate) fn drag_order(d: &CardDrag) -> Vec<&str> {
    let mut order: Vec<&str> = d.slots.iter().map(|(id, _)| id.as_str()).filter(|id| *id != d.id).collect();
    order.insert(d.target.min(order.len()), &d.id);
    order
}

/// Where the pointer aims a reorder: the folder whose middle it is on (`over`), or
/// the gap before or after the card / row under it, by which half it is on (else
/// the nearest one). The places are the pickup layout's, read through the drag's
/// order, so the gap moving never moves what is under the pointer; on the gap
/// itself nothing changes.
pub(crate) fn aim_reorder(d: &CardDrag, at: Point<Pixels>, takes: &dyn Fn(&str) -> bool) -> (Option<String>, Option<usize>) {
    let order = drag_order(d);
    let placed = d.slots.iter().enumerate().filter_map(|(i, (_, b))| b.map(|b| (i, b)));
    let far = |b: &Bounds<Pixels>| { let (dx, dy) = (f32::from(at.x - b.center().x), f32::from(at.y - b.center().y)); if d.list { dy.abs() } else { dx * dx + dy * dy } };
    let hit = placed.clone().find(|(_, b)| b.contains(&at));
    let Some((k, b)) = hit.or_else(|| placed.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))) else { return (None, None) };
    let Some(&occupant) = order.get(k).filter(|o| **o != d.id) else { return (None, None) };
    let (x, y) = (f32::from(at.x - b.left()) / f32::from(b.size.width), f32::from(at.y - b.top()) / f32::from(b.size.height));
    // A folder's middle takes it in; its sides, like any other card, are gaps.
    if hit.is_some() && takes(occupant) && (0.25..0.75).contains(if d.list { &y } else { &x }) { return (Some(occupant.to_string()), None); }
    let Some(j) = order.iter().filter(|o| **o != d.id).position(|o| *o == occupant) else { return (None, None) };
    let after = if d.list { y >= 0.5 } else { x >= 0.5 };
    (None, Some(j + usize::from(after)))
}

// ---- Files dragged in from the Finder

/// A drag of files from outside (the Finder) over a folder's page:
/// the list dims behind a receiving tray, a glass folder whose papers (one
/// per file, up to three) rise out of it, follow the pointer and part as it
/// comes near; let go, they slide in, the folder dips, and the documents are
/// imported where it says. Held over a folder card, that folder opens its
/// mouth instead and the tray steps back.
pub(crate) struct FileDrop {
    pub(crate) paths: Vec<std::path::PathBuf>,
    md: usize,
    xml: usize,
    /// CSV / TSV: each becomes a 数据库.
    csv: usize,
    /// 思源笔记 exports (`.sy.zip`).
    sy: usize,
    dirs: usize,
    other: usize,
    /// The pictures among them, and whether they are over a 图库 (its page or its card), which takes those.
    pics: usize,
    gallery: bool,
    /// Over a 卡片笔记夹, which takes pictures too, a card for each.
    wall: bool,
    pub(crate) at: Point<Pixels>,
    /// The folder card under the pointer.
    pub(crate) over: Option<String>,
    /// The pane's bounds last frame: anywhere in it takes the drop.
    pub(crate) zone: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Where it was let go, which the ripple spreads from.
    pub(crate) drop_at: Point<Pixels>,
    pub(crate) inside: bool,
    pub(crate) show: Fade,
    pub(crate) veil: Fade,
    pub(crate) arm: Fade,
    pub(crate) dip: Fade,
    pub(crate) land: Fade,
    pub(crate) shake: Fade,
    pub(crate) rise: [Fade; PAPERS],
    /// The pointer's place over the tray (−1…1 each way), which the papers lean toward.
    pub(crate) tilt: Spring<2>,
    /// Let go: where the files went (None: the top of 我的文档).
    pub(crate) landed: Option<Option<String>>,
    pub(crate) leaving: bool,
    pub(crate) born: Instant,
    pub(crate) last: Option<Instant>,
}

/// Tray illustration: the glass folder's box.
pub(crate) const ART_W: f32 = 196.;
pub(crate) const ART_H: f32 = 168.;

impl FileDrop {
    pub(crate) fn new(paths: Vec<std::path::PathBuf>) -> Self {
        let (mut md, mut xml, mut csv, mut sy, mut dirs, mut other, mut pics) = (0, 0, 0, 0, 0, 0, 0);
        for p in &paths {
            if p.fs_is_dir() { dirs += 1; }
            else if crate::local_files::is_markdown_path(p) { md += 1; }
            else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) { xml += 1; }
            else if crate::transfer::is_csv_path(p) { csv += 1; }
            else if crate::transfer::is_siyuan_zip(p) { sy += 1; }
            else { other += 1; }
            if crate::masonry::files::only_pictures(std::slice::from_ref(p)).len() == 1 { pics += 1; }
        }
        Self {
            paths, md, xml, csv, sy, dirs, other, pics, gallery: false, wall: false, at: point(px(0.), px(0.)), over: None, zone: Default::default(), inside: false, drop_at: point(px(0.), px(0.)),
            show: Fade::new(0., 240., 21.), veil: Fade::new(0., 160., 25.), arm: Fade::new(0., 300., 23.),
            dip: Fade::new(0., 520., 15.), land: Fade::new(0., 150., 21.), shake: Fade::new(0., 700., 9.),
            // Each paper surfaces a little after the one in front.
            rise: [Fade::new(0., 320., 21.), Fade::new(0., 210., 17.), Fade::new(0., 140., 14.)],
            tilt: Spring::new([0., 0.]), landed: None, leaving: false, born: Instant::now(), last: None,
        }
    }

    /// What would go in: the pictures into a 图库, what can be imported into any other folder.
    pub(crate) fn importable(&self) -> usize { if self.gallery { self.pics } else { self.md + self.xml + self.csv + self.sy + self.dirs + if self.wall { self.pics } else { 0 } } }

    /// The pointer went somewhere else that takes the drop (the sidebar).
    pub(crate) fn leave(&mut self) { if self.landed.is_none() { self.leaving = true; } }

    /// "2 个 Markdown 文件 · 1 个文件夹".
    pub(crate) fn summary(&self) -> String {
        let mut parts = vec![];
        if self.gallery {
            let other = self.paths.len() - self.pics;
            if self.pics > 0 { parts.push(crate::localized_count!(self.pics, "{} 张图片", "{} picture", "{} pictures", self.pics)); }
            if other > 0 && !parts.is_empty() { parts.push(crate::localized_format!("{} 个不支持的文件会被跳过", "{} unsupported skipped", other)); }
            return parts.join(" · ")
        }
        if self.md > 0 { parts.push(crate::localized_count!(self.md, "{} 个 Markdown 文件", "{} Markdown file", "{} Markdown files", self.md)); }
        if self.xml > 0 { parts.push(crate::localized_count!(self.xml, "{} 个 DocxXML 文件", "{} DocxXML file", "{} DocxXML files", self.xml)); }
        if self.csv > 0 { parts.push(crate::localized_count!(self.csv, "{} 个 CSV 文件", "{} CSV file", "{} CSV files", self.csv)); }
        if self.sy > 0 { parts.push(crate::localized_count!(self.sy, "{} 个思源笔记导出包", "{} SiYuan export", "{} SiYuan exports", self.sy)); }
        if self.dirs > 0 { parts.push(crate::localized_count!(self.dirs, "{} 个文件夹", "{} folder", "{} folders", self.dirs)); }
        if self.wall && self.pics > 0 { parts.push(crate::localized_count!(self.pics, "{} 张图片", "{} picture", "{} pictures", self.pics)); }
        let other = if self.wall { self.other.saturating_sub(self.pics) } else { self.other };
        if other > 0 && !parts.is_empty() { parts.push(crate::localized_format!("{} 个不支持的文件会被跳过", "{} unsupported skipped", other)); }
        parts.join(" · ")
    }

    /// The front paper's tag: what kind of file leads.
    pub(crate) fn tag(&self) -> Option<&'static str> {
        if self.gallery { None } else if self.md > 0 { Some("MD") } else if self.xml > 0 { Some("XML") } else if self.csv > 0 { Some("CSV") } else if self.sy > 0 { Some("SY") } else { None }
    }
}

pub(crate) mod drag;
mod file_drop;

#[cfg(test)]
mod tests {
    use super::{CardDrag, FolderFx, Spring, aim_reorder, drag_order, hover_motion_with};
    use gpui::{Bounds, point, px, size};

    /// Four cards in a row, 100 wide with 20 between; C is a folder; A is carried.
    fn row(target: usize) -> CardDrag {
        let slot = |i: usize| Some(Bounds::new(point(px(i as f32 * 120.), px(0.)), size(px(100.), px(120.))));
        let slots = ["A", "B", "C", "D"].iter().enumerate().map(|(i, k)| (k.to_string(), slot(i))).collect();
        CardDrag { id: "A".into(), start: point(px(50.), px(60.)), at: point(px(50.), px(60.)), started: true, grab: (0.5, 0.5), origin: slot(0).unwrap(),
            rect: Spring::new([0.; 4]), over: None, returning: false, last: None, slots, target, chip: false, list: false, touch: false, excluded: Default::default(), dwell: None, into: None, up: None }
    }
    fn aim(d: &CardDrag, x: f32) -> (Option<String>, Option<usize>) { aim_reorder(d, point(px(x), px(60.)), &|k| k == "C") }

    /// 0.2.14 put the papers straight at their place unless 动效 was 丰富 (83553f55): at the
    /// default the hover lost its rise. At 克制, 80 ms in, the papers are on their way, not there.
    #[test]
    fn a_hovered_folder_card_rises_at_the_default_motion() {
        assert!(!crate::prefs::motion_high(), "the default 动效 is 克制");
        assert!(hover_motion_with(false), "folder cards move at the default 动效");
        assert!(!hover_motion_with(true), "Reduce Motion puts them in place");
        let mut fx = FolderFx::new();
        fx.open.to = 1.;
        for p in &mut fx.papers { p.to = 1.; }
        let mut moving = false;
        for _ in 0..10 { moving = fx.settle(1. / 120., hover_motion_with(false)); }
        assert!(moving, "still rising after 10 frames");
        for (i, p) in fx.papers.iter().enumerate() { assert!(p.p > 0.05 && p.p < 0.95, "paper {i} at {} after 83 ms: midway, not jumped", p.p); }
        assert!(fx.open.p > 0.05 && fx.open.p < 0.95);
        let mut still = FolderFx::new();
        still.open.to = 1.;
        assert!(!still.settle(1. / 120., hover_motion_with(true)) && still.open.p == 1., "Reduce Motion: there at once");
    }

    #[test]
    fn the_half_of_a_card_says_before_or_after_it() {
        let d = row(0);
        assert_eq!(aim(&d, 130.), (None, Some(0)), "B's left half: before B, where it was");
        assert_eq!(aim(&d, 190.), (None, Some(1)), "B's right half: after B");
        assert_eq!(aim(&d, 470.), (None, Some(3)), "past D: last");
        assert_eq!(aim(&d, 112.), (None, Some(0)), "the gutter: the nearest card's half");
    }

    #[test]
    fn a_folders_middle_takes_it_in_its_sides_reorder() {
        let d = row(0);
        assert_eq!(aim(&d, 290.), (Some("C".into()), None));
        assert_eq!(aim(&d, 245.), (None, Some(1)), "C's left edge: before C");
        assert_eq!(aim(&d, 335.), (None, Some(2)), "C's right edge: after C");
    }

    /// The places are the pickup layout's: once the gap moved under the pointer, it stays.
    #[test]
    fn the_gap_under_the_pointer_holds_still() {
        let mut d = row(0);
        let (_, t) = aim(&d, 190.);
        d.target = t.unwrap();
        assert_eq!(drag_order(&d), ["B", "A", "C", "D"]);
        assert_eq!(aim(&d, 150.), (None, None), "on the gap itself nothing changes");
        assert_eq!(aim(&d, 170.), (None, None));
        assert_eq!(aim(&d, 60.), (None, Some(1)), "B, now first, right half: after it, as it is");
    }

    #[test]
    fn a_carried_card_scrolls_the_grid_only_near_its_edges() {
        assert_eq!(super::edge_scroll(110., 100., 900.), -1.);
        assert_eq!(super::edge_scroll(500., 100., 900.), 0.);
        assert_eq!(super::edge_scroll(880., 100., 900.), 1.);
        // Past the edges (the finger on the toolbar above) it keeps going.
        assert_eq!(super::edge_scroll(40., 100., 900.), -1.);
        assert_eq!(super::edge_scroll(960., 100., 900.), 1.);
    }
}
