use crate::store::Entry;
use crate::design::motion::{Fade, HOVER_IN, SHOW, Spring};
use crate::theme::Theme;
use crate::ui::{icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use rustc_hash::FxHashMap;
use std::{cell::Cell, collections::HashSet, rc::Rc};
use web_time::Instant;

pub(crate) const PITCH: f32 = crate::sidebar::ROW_H + crate::sidebar::ROW_GAP;
/// Whether clicking a folder open or shut animates (the drawer below): 外观 ›
/// 动画 › 丰富. Otherwise rows appear and go in the same frame. Lifting and
/// dropping an open folder keep their drawers either way.
pub(crate) fn animate_folding() -> bool { crate::prefs::motion_high() }
/// Where a row at tree depth `depth` is drawn: a top-level folder is a group heading at the left
/// edge, and what it holds starts there too (no indent for the heading's level).
pub(crate) fn vx(depth: usize) -> f32 { depth.saturating_sub(1) as f32 * crate::sidebar::INDENT }
/// Room above every top-level folder's heading but the first, so the groups stand apart:
/// `g[s]` is what the headings before slot `s` add, and row `i` sits `g[i + 1]` further down.
pub(crate) fn group_gaps(rows: &[Row]) -> Vec<f32> {
    let mut acc = 0.;
    std::iter::once(0.).chain(rows.iter().enumerate().map(|(i, r)| { if i > 0 && r.depth == 0 { acc += crate::sidebar::TOP_GAP; } acc })).collect()
}

/// Where a top-level folder's heading dragged to `y` (its middle, in the list) goes among `rows`
/// (the others'): before the heading whose top is nearest, or after the last group.
pub(crate) fn top_slot(rows: &[Row], g: &[f32], y: f32) -> usize {
    // how far slot `i`'s middle (row `i`'s, as it stands with no slot open) is from `y`
    let off = |i: usize| (i as f32 * PITCH + g[(i + 1).min(rows.len())] + crate::sidebar::ROW_H / 2. - y).abs();
    rows.iter().enumerate().filter(|(_, r)| r.depth == 0).map(|(i, _)| i).chain([rows.len()])
        .min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(rows.len())
}

/// A row of the tree; its entry is shared with the cached rows (`RowCache`).
#[derive(Clone)]
pub(crate) struct Row { pub(crate) entry: Rc<Entry>, pub(crate) depth: usize }

/// The tree's rows, kept while the entries (`key`: their `generation`), order, the
/// folders' own sorts (`overrides`: a new map on every change) and
/// expanded folders stay as they were: building them
/// walks every entry, most of a frame in a vault of 15,000 notes.
#[derive(Default)]
pub(crate) struct RowCache {
    pub(crate) folders_only: bool,
    pub(crate) key: (u64, u64),
    pub(crate) order: Option<crate::folder_page::Order>,
    pub(crate) overrides: Rc<crate::folder_page::FolderSorts>,
    pub(crate) expanded: HashSet<String>,
    pub(crate) rows: Rc<Vec<Row>>,
    pub(crate) by_id: Rc<Vec<usize>>,
    pub(crate) parents: HashSet<String>,
}

/// A row whose middle a drop goes into: a plain folder. A document, one with child pages (#357)
/// too, only opens a slot before or after it (#418): dropping on a page reorders, never nests.
pub(crate) fn takes_drop(e: &Entry) -> bool { takes_files(e) && !e.meta.is_gallery() }
/// Files from the Finder: a 图库 takes the pictures among them.
pub(crate) fn takes_files(e: &Entry) -> bool { e.meta.folder.is_some() && e.note.is_none() }

/// How deep a slot between `prev` and `next` sits, `desired` by the pointer's x: one under `prev`
/// only when it is a folder or its children are shown right below it (among a page's child pages).
pub(crate) fn slot_depth(prev: Option<&Row>, next: Option<&Row>, desired: usize) -> usize {
    let max = prev.map_or(0, |p| p.depth + usize::from(takes_drop(&p.entry) || next.is_some_and(|n| n.depth > p.depth)));
    let min = next.map_or(0, |r| r.depth);
    desired.clamp(min.min(max), max)
}

/// Seconds a dragged row must rest on a collapsed folder before it opens.
pub(crate) const DWELL: f32 = 0.45;

/// Everything a row animates besides its place: entering, hover wash, the glow
/// after landing, the icon's bounce and the card it sinks back from.
#[derive(Clone, Copy)]
pub(crate) struct RowFx { pub(crate) show: Fade, pub(crate) hover: Fade, pub(crate) glow: Fade, pub(crate) pop: Fade, pub(crate) lift: Fade }
impl RowFx {
    pub(crate) fn new() -> Self {
        Self { show: SHOW, hover: Fade::new(0., HOVER_IN.0, HOVER_IN.1), glow: Fade::new(0., 22., 9.4),
            pop: Fade::new(1., 600., 15.), lift: Fade::new(0., 170., 26.) }
    }
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        let mut m = false;
        for f in [&mut self.show, &mut self.hover, &mut self.glow, &mut self.pop, &mut self.lift] { m |= f.step(dt); }
        m
    }
}

/// A row that just left the list some other way than its folder closing (it was
/// deleted, or lifted with a dragged folder): it fades out where it stood.
pub(crate) struct Leaving { pub(crate) row: Row, pub(crate) pos: Spring, pub(crate) alpha: Fade }

/// A folder opening or closing, as one drawer: a clip under the folder's row
/// that grows or shrinks, its rows already in their final places inside, so
/// the edge reveals them in reading order and nothing ever overlaps. The rows
/// below ride on the edge. `folder: None`: the whole list as one drawer;
/// `anchor`: a lifted folder has no row on screen, so its drawer closes at
/// that row index instead (the slot the row left).
///
/// Timed, not sprung: the edge only travels the part of the drawer that can
/// be seen (the rest appears or goes at once), in a time that grows with that
/// distance — a couple of rows in 0.15 s, a screenful in 0.25 s — on an
/// ease-out, so it starts at once and stops without a crawl. Closing takes
/// four fifths of that. Reversing starts a new run from where the edge is.
pub(crate) struct Drawer { pub(crate) folder: Option<String>, pub(crate) rows: Vec<Row>, pub(crate) opening: bool, pub(crate) anchor: Option<usize>, pub(crate) h: f32, from: f32, t: f32, dur: Option<f32>, pub(crate) done: bool }
impl Drawer {
    pub(crate) fn new(folder: Option<String>, rows: Vec<Row>, opening: bool, anchor: Option<usize>, h: f32) -> Self {
        Self { folder, rows, opening, anchor, h, from: h, t: 0., dur: None, done: false }
    }
    /// One frame: `span` is how far the edge can travel on screen, `full` the drawer's whole height.
    pub(crate) fn step(&mut self, dt: f32, span: f32, full: f32) {
        let span = span.clamp(PITCH.min(full), full.max(0.));
        let goal = if self.opening { span } else { 0. };
        let dur = *self.dur.get_or_insert_with(|| {
            self.from = self.h.min(span);
            let open = (0.13 + 0.012 * (goal - self.from).abs() / PITCH).clamp(0.15, 0.25);
            if self.opening { open } else { open * 0.8 }
        });
        self.t += dt;
        let x = (self.t / dur).min(1.);
        self.h = self.from + (goal - self.from) * (1. - (1. - x).powi(3));
        if x >= 1. { self.done = true; if self.opening { self.h = full; } }
    }
}

/// The selection: drawn under its row, moving with it (folders opening, rows
/// making room in a drag). A click moves it to the new row at once; with
/// 动画 › 丰富 it glides there instead.
pub(crate) struct Pill { pub(crate) id: String, pub(crate) pos: Spring, pub(crate) travel: bool }

pub(crate) struct Drag {
    pub(crate) id: String,
    pub(crate) start: Point<Pixels>,
    pub(crate) at: Point<Pixels>,
    pub(crate) offset: Point<Pixels>,
    pub(crate) started: bool,
    pub(crate) excluded: HashSet<String>,
    pub(crate) index: usize,
    pub(crate) depth: usize,
    pub(crate) initial_depth: usize,
    pub(crate) parent: Option<String>,
    pub(crate) original_index: usize,
    pub(crate) original_depth: usize,
    pub(crate) hover: Option<(String, Instant)>,
    pub(crate) ghost: Spring,
    pub(crate) lift: Fade,
}

#[derive(Default)]
pub(crate) struct SidebarDrag {
    pub active: Option<Drag>,
    pub(crate) bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) measured_offset: Rc<Cell<Pixels>>,
    pub(crate) springs: FxHashMap<String, Spring>,
    pub(crate) last_frame: Option<Instant>,
    pub(crate) fx: FxHashMap<String, RowFx>,
    pub(crate) shown: Rc<Vec<Row>>,
    /// Width and hovered row when every row spring reached rest in the ordinary tree layout.
    pub(crate) settled: Option<(f32, Option<String>)>,
    /// The sidebar's width last frame: resizing it moves every row's right edge with it at once.
    pub(crate) last_width: Option<f32>,
    pub(crate) leaving: FxHashMap<String, Leaving>,
    pub(crate) hovered: Option<String>,
    /// The row whose menu is open: it stays as hovered, its chevron with it, the pointer in the menu or not.
    pub(crate) held: Option<String>,
    pub(crate) primed: bool,
    pub(crate) pill: Option<Pill>,
    pub(crate) zone: Option<(Spring<4>, Fade)>,
    pub(crate) slot: Option<(Spring, Fade)>,
    pub(crate) drawers: Vec<Drawer>,
    /// The folders open last frame, to notice one opening or closing.
    pub(crate) was_open: HashSet<String>,
    /// A folder just opened or closed: its open icon fading in or out over the closed one (#750); gone once still.
    pub(crate) icon_open: FxHashMap<String, Fade>,
    /// A dropped folder whose rows should open back out under it.
    pub(crate) reopen: Option<String>,
    /// The rename field fading in over its row.
    pub(crate) rename_fx: Option<(String, Fade)>,
    /// The press that is about to click a row landed on a folder's icon
    /// (its chevron), and whether ⌥ was down: that folds the whole subtree.
    pub icon_press: bool,
    pub icon_alt: bool,
    /// The press held ⌘ (Ctrl elsewhere): the row opens in a tab of its own, behind (tabs.rs).
    pub tab_press: bool,
    /// The second press of a double click: opens a normal tab instead of a preview one (#906).
    pub double_press: bool,
    /// The press was on a checked row in 批量操作: a drag carries all the checked rows, a click unchecks it.
    pub batch_press: bool,
    /// The tree's rows, and the folders with something in them (they get a chevron).
    pub(crate) rows: std::cell::RefCell<RowCache>,
    /// 置顶's rows, dragged into an order of their own (`pin_drag`).
    pub pins: crate::pin_drag::PinRows,
}

impl SidebarDrag {
    /// How far a row's hover has faded in (0–1): drives its wash and its buttons.
    pub(crate) fn reveal(&self, id: &str) -> f32 { self.fx.get(id).map_or(0., |f| f.hover.unit()) }
    /// The folder icon's scale (rests at 1, bounces when kicked).
    pub(crate) fn pop(&self, id: &str) -> f32 { self.fx.get(id).map_or(1., |f| f.pop.p.max(0.5)) }
    /// How far a folder's icon shows it open (0 closed – 1 open): its state, or on its way there.
    pub(crate) fn open_icon(&self, id: &str, open: bool) -> f32 { self.icon_open.get(id).map_or(if open { 1. } else { 0. }, Fade::unit) }
    pub(crate) fn has_children(&self, id: &str) -> bool { self.rows.borrow().parents.contains(id) }
    /// How far the rename field on `id` has faded in (0–1).
    pub(crate) fn rename_in(&self, id: &str) -> f32 { self.rename_fx.as_ref().filter(|(r, _)| r == id).map_or(1., |(_, f)| f.unit()) }
    pub(crate) fn kick(&mut self, id: &str, v: f32) { if let Some(f) = self.fx.get_mut(id) { f.pop.v += v; self.settled = None; } }
}

/// A row's face without its controls: the drag ghost and rows on their way out. Folders keep one glyph, open or not.
pub(crate) fn row_face(e: &Entry) -> Div {
    div().h(px(crate::sidebar::ROW_H)).w_full().pl(px(6.)).flex().items_center()
        .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().map(|d| match &e.icon {
            _ if e.meta.folder.is_some() && e.note.is_none() => d.child(icon(crate::search::folder_glyph(&e.meta), crate::sidebar::ROW_ICON, Theme::icon())),
            _ if e.meta.named_by_file() => d.child(icon(crate::search::file_glyph(&e.meta), crate::sidebar::ROW_ICON, Theme::icon())),
            Some(em) => d.text_size(px(13.)).line_height(px(20.)).child(em.clone()),
            None => d.child(icon("doc", crate::sidebar::ROW_ICON, Theme::icon())),
        }))
        .child(div().pl(px(9.)).flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.))
            .child(ui_text(crate::l10n::display_title(&e.title)).strut()))
}

pub(crate) fn faded(shadows: Vec<BoxShadow>, a: f32) -> Vec<BoxShadow> {
    shadows.into_iter().map(|mut s| { s.color = s.color.opacity(a); s }).collect()
}

/// What a click on a folder's row does, from where it landed (`on_icon`: the chevron), whether the
/// folder's page is the one shown and whether it is unfolded: (open its page, unfold it — else fold).
/// Every click flips the fold; the row also opens the page when another is shown (opening a folder
/// elsewhere, by search, links or back, leaves the tree alone, #556).
/// With 设置 › 通用 › 点击文件夹名时展开 off (#736) the name only opens the page and leaves the fold
/// alone, as Finder's sidebar does; the chevron still folds. (open its page, the fold to set).
pub(crate) fn folder_click(on_icon: bool, shown: bool, unfolded: bool, name_unfolds: bool) -> (bool, Option<bool>) {
    (!on_icon && !shown, (on_icon || name_unfolds).then_some(!unfolded))
}

#[cfg(test)]
mod tests {
    use super::{Entry, PITCH, Row, Spring, folder_click, group_gaps, slot_depth, takes_drop, top_slot};

    /// #470: a folder unfolded while a page inside it is open folds at the first click on its row
    /// (and its page opens), as Obsidian's do; a folded one unfolds and opens; on the folder's own
    /// page, and from the chevron, a click only flips the fold.
    #[test]
    fn one_click_on_a_folder_row_flips_its_fold() {
        assert_eq!(folder_click(false, false, true, true), (true, Some(false)));
        assert_eq!(folder_click(false, false, false, true), (true, Some(true)));
        assert_eq!(folder_click(false, true, true, true), (false, Some(false)));
        assert_eq!(folder_click(false, true, false, true), (false, Some(true)));
        for shown in [false, true] {
            for name in [false, true] {
                assert_eq!(folder_click(true, shown, true, name), (false, Some(false)));
                assert_eq!(folder_click(true, shown, false, name), (false, Some(true)));
            }
        }
        // #736: the setting off, the name opens the page and leaves the fold as it is.
        assert_eq!(folder_click(false, false, true, false), (true, None));
        assert_eq!(folder_click(false, true, false, false), (false, None));
    }

    /// A row thousands of rows down settles as one at the top does, in the same frames: its last
    /// substeps used to be smaller than one float step at that y, and it asked for frames forever.
    #[test]
    fn a_deep_row_settles_like_a_shallow_one() {
        let frames = |y: f32| {
            let mut s = Spring::<1>::from_to([y - 6.], [y]);
            let mut path = vec![];
            while s.step(1. / 120.) { path.push(s.p[0] - y); assert!(path.len() < 400, "still moving at y {y}"); }
            path
        };
        let top = frames(0.);
        for y in [100., 5_000., 50_000., 100_000., 450_000.] {
            let deep = frames(y);
            assert!(deep.len().abs_diff(top.len()) <= 1, "y {y}: {} frames, at the top {}", deep.len(), top.len());
        }
        // The motion near the origin is the old absolute integration's.
        let (mut p, mut v, mut old) = (-6f32, 0f32, vec![]);
        loop {
            for _ in 0..4 { v += (420. * (0. - p) - 31. * v) / 120. / 4.; p += v / 120. / 4.; }
            if p.abs() < 0.05 && v.abs() < 0.1 { break }
            old.push(p);
        }
        assert_eq!(old.len(), top.len());
        for (a, b) in old.iter().zip(&top) { assert!((a - b).abs() < 1e-4, "{a} vs {b}"); }
    }

    fn row(kind: &str, depth: usize) -> Row {
        let meta = crate::store::Meta { folder: (kind != "doc").then(String::new), ..Default::default() };
        let note = (kind == "page").then(|| "note".to_string());
        Row { entry: Entry { id: kind.into(), meta, title: String::new(), icon: None, body: "".into(), props: None, reminders: vec![], links: vec![], note, top: String::new(), tags: vec![], aliases: vec![] }.into(), depth }
    }

    /// A top-level folder's heading lands before another's heading or after the last group, never inside one.
    #[test]
    fn a_top_level_folder_lands_between_the_others() {
        // the other two: A (two rows open under it) and B (one)
        let rows = [row("folder", 0), row("doc", 1), row("doc", 1), row("folder", 0), row("doc", 1)];
        let g = group_gaps(&rows);
        let mid = |i: usize| i as f32 * PITCH + g[i + 1] + crate::sidebar::ROW_H / 2.;
        assert_eq!(top_slot(&rows, &g, mid(0) - 20.), 0);
        assert_eq!(top_slot(&rows, &g, mid(1)), 0, "nearer A's heading than B's");
        assert_eq!(top_slot(&rows, &g, mid(2) + 10.), 3);
        assert_eq!(top_slot(&rows, &g, mid(4) + 20.), 5, "after the last group");
    }

    /// #418: a drop on a document, one with child pages too, reorders; only a folder takes it in.
    #[test]
    fn only_folders_take_a_drop_into_them() {
        assert!(takes_drop(&row("folder", 0).entry));
        assert!(!takes_drop(&row("doc", 0).entry));
        assert!(!takes_drop(&row("page", 0).entry), "a document with child pages is not a drop target");
    }

    /// A slot's depth: pulled right under a document it stays beside it; under a folder it goes in.
    #[test]
    fn a_slot_nests_only_under_folders_and_among_shown_child_pages() {
        let (doc, page, folder) = (row("doc", 0), row("page", 0), row("folder", 0));
        assert_eq!(slot_depth(Some(&doc), None, 3), 0);
        assert_eq!(slot_depth(Some(&page), None, 3), 0, "a collapsed page does not take the row as a child");
        assert_eq!(slot_depth(Some(&folder), None, 3), 1);
        assert_eq!(slot_depth(Some(&folder), None, 0), 0);
        // An expanded page: the slot before its first child page is among them (reordering child pages).
        let kid = row("doc", 1);
        assert_eq!(slot_depth(Some(&page), Some(&kid), 0), 1);
        // Between two child pages, or dragged out past the last one.
        assert_eq!(slot_depth(Some(&kid), Some(&row("doc", 1)), 0), 1);
        assert_eq!(slot_depth(Some(&kid), Some(&doc), 1), 1, "after the last child page, kept among them");
        assert_eq!(slot_depth(Some(&kid), Some(&doc), 0), 0, "or pulled left, out of them");
        assert_eq!(slot_depth(Some(&kid), None, 0), 0, "out of the child pages");
        assert_eq!(slot_depth(Some(&kid), None, 1), 1);
        assert_eq!(slot_depth(None, Some(&doc), 2), 0);
    }
}
