//! 瀑布流, how a 图库 (`Meta::is_gallery`) shows: its pictures, each at its column's width and its
//! own shape (`layout.rs`), less those a document shows (its own, not the folder's). Its subfolders
//! sit apart above, in one row of tiles; 显示子文件夹里的图片 lays the pictures under them out too. A
//! 图库 is made with 新建, or is any folder with pictures and nothing else in it. An ordinary folder
//! doesn't show this way (the maintainer, 2026-12-26: the view goes with the kind): pictures beside
//! its notes are cards of their own on its page (`folder_page::loose`).
//!
//! The pictures are listed off the window's thread (`scan.rs`) and decoded at the size a
//! column shows them through the documents' picture cache (`editor::image::picture`): decoded
//! as they come into view, let go a while after they leave it. Only the cards in and near
//! the scrolled view are built each frame, so a folder of thousands scrolls like a short one.
//!
//! Every card rides a spring to its place (`sidebar_drag::Spring`): when the 大小 or 间距
//! slider moves, the window narrows or a file comes in, the cards slide and resize to their new
//! places instead of jumping, the card at the top of the view holding still. A picture opens
//! in the viewer (`viewer.rs`) by growing out of its card, and shrinks back into it.
//!
//! Each folder's view and settings are this computer's (`folder-views.json` beside the app's settings).

pub(crate) mod files;
pub(crate) mod layout;
pub(crate) mod scan;
pub(crate) mod viewer;

pub(crate) use scan::Pic;
use crate::design::self;
use crate::design::motion::Spring;
use crate::design::color;
use crate::l10n::tr;
use crate::store::Entry;
use gpui::*;
use layout::Layout;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use web_time::Instant;

/// The 大小 slider: a column this wide at its left end and at its right.
const SIZE: (f32, f32) = (120., 420.);
const SIZE_DEFAULT: f32 = 0.4;
/// The 间距 slider: no gap at its left end, this much at its right.
const GAP_MAX: f32 = 24.;
const GAP_DEFAULT: f32 = 1. / 3.;
/// A card's corners: `rounded-md` under the design's base radius, as a picture in a page is near.
pub(crate) const RADIUS: f32 = design::R - 4.;
/// Documents, 数据库 and 画板 among the pictures: the 宫格's card, 5:6.
/// Built beyond the view above and below, by viewport heights: a fast flick finds cards
/// already there, and a card about to come into view is already decoding.
pub(crate) const AHEAD: f32 = 0.75;
/// Ahead of the way the page last scrolled, more: those cards decode before they show.
pub(crate) const AHEAD_LEAD: f32 = 1.5;
pub(crate) const AHEAD_TRAIL: f32 = 0.5;
/// A picture comes in over this long, from its few blurred pixels (`image::tiny`) or colour.
pub(crate) const FADE: f32 = 0.28;
/// The page's sides and top, as the 宫格's.
pub(crate) const SIDE: f32 = 24.;
pub(crate) const TOP: f32 = 16.;
/// A subfolder above a 瀑布流: the 宫格's folder card at this size (its 5:6), with this much room
/// above it in the row for its papers to rise into.
/// The 宫格's folder card's shape, a little smaller.
pub(crate) const TILE: (f32, f32) = (164., 196.);
pub(crate) const TILE_ROOM: f32 = 14.;
/// Below the tiles, inside the row (which clips): their shadow's reach.
pub(crate) const TILE_SHADOW: f32 = 30.;
/// 显示's labels before the sliders and the subfolder switch.
pub(crate) const LABEL_W: f32 = 72.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageView { Grid, List, Masonry, Table }
impl PageView {
    pub(crate) fn key(self) -> &'static str { match self { Self::Grid => "grid", Self::List => "list", Self::Masonry => "masonry", Self::Table => "table" } }
    pub(crate) fn of(key: &str) -> Option<Self> { match key { "grid" => Some(Self::Grid), "list" => Some(Self::List), "masonry" => Some(Self::Masonry), "table" => Some(Self::Table), _ => None } }
    pub(crate) fn icon(self) -> &'static str { match self { Self::Grid => "view-grid", Self::List => "view-list", Self::Masonry => "view-masonry", Self::Table => "doc-table" } }
}

/// A folder's view and its 瀑布流 settings as kept on disk; what is unset is the default.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Look {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gap: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) deep: bool,
    /// 表格 (文件夹表): its views, as `folder::views_json` writes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    table: Option<String>,
}
impl Look {
    pub(crate) fn size(&self) -> f32 { self.size.unwrap_or(SIZE_DEFAULT).clamp(0., 1.) }
    pub(crate) fn gap(&self) -> f32 { self.gap.unwrap_or(GAP_DEFAULT).clamp(0., 1.) }
    pub(crate) fn column(&self) -> f32 { SIZE.0 + (SIZE.1 - SIZE.0) * self.size() }
    pub(crate) fn spacing(&self) -> f32 { (GAP_MAX * self.gap()).round() }
}

/// A folder's pictures as last read, and whether a read is under way.
pub(crate) struct Scan { pub(crate) pics: Option<Rc<Vec<Pic>>>, pub(crate) stamp: Option<std::time::SystemTime>, pub(crate) reading: bool, pub(crate) checked: Instant, /** Changed here: read again at once. */ pub(crate) stale: bool }

/// A card: a page of `entries` or a picture of the listing, by its place there.
#[derive(Clone, Copy)]
pub(crate) enum Kind { Pic(usize) }
#[derive(Clone)]
pub(crate) struct Card { pub(crate) key: SharedString, pub(crate) kind: Kind, pub(crate) ratio: f32 }
/// The cards in order and the pictures among them (indices into the listing), for the viewer.
pub(crate) struct Cards { pub(crate) list: Vec<Card>, pub(crate) pics: Rc<Vec<usize>> }

#[derive(Default)]
pub(crate) struct Motion {
    pub(crate) folder: Option<String>,
    pub(crate) cards: Option<(u64, Rc<Cards>)>,
    pub(crate) layout: Option<(u64, Rc<Layout>)>,
    /// The layout's places by card, for the next change to start from.
    pub(crate) targets: HashMap<SharedString, [f32; 4]>,
    pub(crate) springs: HashMap<SharedString, Spring<4>>,
    pub(crate) last: Option<Instant>,
    /// Each card's box in the window last frame: where the viewer grows from and shrinks to.
    pub(crate) shown: HashMap<SharedString, Bounds<Pixels>>,
    /// The column width pictures are decoded for (`rung`), and the one before it, drawn while
    /// the new size decodes; held while a slider is.
    pub(crate) decode: (f32, f32),
    /// The width the layout was last made for.
    pub(crate) width: f32,
    /// The view's top last frame, and which way it last moved (1 down, -1 up): the cards
    /// ahead that way decode first.
    pub(crate) top: f32,
    pub(crate) heading: f32,
    /// Each picture's lean under the pointer.
    pub(crate) hovers: HashMap<SharedString, Lean>,
    /// When the view last scrolled: pictures passing under a still pointer don't lean in.
    pub(crate) scrolled: Option<Instant>,
}

/// Under the pointer a picture leans in: it grows inside its card by `HOVER_ZOOM`, the card itself
/// staying put (no rise, no deeper shadow), so it covers nothing at any spacing. In over `HOVER_IN`,
/// out over `HOVER_OUT`, eased out and done on time: a spring's long slow tail drew the picture a
/// fraction of a pixel larger each frame, and its detail shimmered as it settled. Grown, it is drawn
/// from a decode half again as large, so the detail is sampled down, never up.
pub(crate) const HOVER_IN: f32 = 0.3;
pub(crate) const HOVER_OUT: f32 = 0.2;
pub(crate) const HOVER_ZOOM: f32 = 0.04;

/// A lean on its way from `from` to `to` (0 or 1) since `at`, eased out over `dur` seconds.
#[derive(Clone, Copy)]
pub(crate) struct Lean { pub(crate) from: f32, pub(crate) to: f32, pub(crate) at: Instant, pub(crate) dur: f32 }
impl Lean {
    fn t(&self, now: Instant) -> f32 { (now.duration_since(self.at).as_secs_f32() / self.dur).min(1.) }
    pub(crate) fn value(&self, now: Instant) -> f32 { self.from + (self.to - self.from) * (1. - (1. - self.t(now)).powi(4)) }
    pub(crate) fn done(&self, now: Instant) -> bool { self.t(now) >= 1. }
}
/// How long after the view stops scrolling the picture under the pointer counts as hovered.
pub(crate) const HOVER_STILL: std::time::Duration = std::time::Duration::from_millis(150);
/// How long the pointer rests on a picture before it decodes at the viewer's size.
pub(crate) const DWELL: std::time::Duration = std::time::Duration::from_millis(120);

/// Before a picture's path, its id among the keys' items (`page_keys`): no page has one like it.
pub(crate) const PICTURES: &str = "pictures:";

/// Which slider the pointer holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held { Size, Gap }

pub(crate) struct Masonry {
    pub(crate) scroll: ScrollHandle,
    /// The subfolder row's sideways scroll.
    pub(crate) subs_scroll: ScrollHandle,
    pub(crate) bar: Rc<design::ScrollBar>,
    looks: RefCell<Option<HashMap<String, Look>>>,
    pub(crate) scans: RefCell<HashMap<(PathBuf, bool), Scan>>,
    pub(crate) motion: RefCell<Motion>,
    pub(crate) viewer: RefCell<Option<viewer::Viewer>>,
    pub(crate) held: Cell<Option<Held>>,
    /// The picture under the pointer (its place in the listing): decoded ahead at the viewer's size.
    pub(crate) hover: Cell<Option<(usize, Instant)>>,
    /// Last frame: the card area's top left in the window, and how far it starts below the
    /// scrolled content's top (the subfolders above it).
    pub(crate) origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) above: Rc<Cell<f32>>,
    /// The content area's left edge in the window, where the viewer's glass begins.
    pub(super) left: Rc<Cell<f32>>,
    /// The pictures on an ordinary folder's page (`folder_page::loose`), in its order.
    page: RefCell<Option<(Rc<Vec<Pic>>, Rc<Vec<usize>>)>>,
}

impl Default for Masonry {
    fn default() -> Self {
        Masonry { scroll: ScrollHandle::new(), subs_scroll: ScrollHandle::new(), bar: Rc::new(design::ScrollBar::corners(0., design::scroll::WINDOW_R)), looks: Default::default(), scans: Default::default(),
            motion: Default::default(), viewer: Default::default(), held: Cell::new(None), hover: Cell::new(None), origin: Default::default(), above: Default::default(), left: Default::default(), page: Default::default() }
    }
}

fn looks_path() -> PathBuf { crate::store::Store::settings_dir().join("folder-views.json") }

/// Decode pictures for columns this wide: a few steps apart, so the 大小 slider and a window
/// being resized decode again now and then, not every frame.
pub(crate) fn rung(col_w: f32) -> f32 { [160., 240., 320., 480., 640.].into_iter().find(|r| *r >= col_w).unwrap_or(col_w.ceil()) }

/// A picture's long edge to decode at `col` wide.
pub(crate) fn decode_long(col: f32, ratio: f32) -> f32 { col.max(layout::card_h(col, ratio)) }

impl Masonry {
    /// 显示's 瀑布流 settings for folder page `folder`, under its views: 大小 and 间距 with their values (a double click resets one), 显示子文件夹里的图片, and 恢复默认.
    pub(crate) fn menu_rows(self: &Rc<Self>, folder: &str, subfolders: bool) -> Vec<AnyElement> {
        let look = self.look(folder);
        let g = design::geo();
        // labels where the menu rows' are, in a column as wide as the longest
        let row = |label: &'static str| div().h(px(g.menu_row_h)).pl(px(g.menu_row_px + 4.)).pr(px(g.menu_row_px)).flex().items_center().gap(px(12.))
            .child(div().w(px(LABEL_W)).flex_none().text_size(px(g.text)).text_color(color::foreground()).child(label));
        let slider = |held: Held, id: &'static str, value: f32| {
            const THUMB: f32 = design::control::SLIDER_THUMB;
            let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
            let (b1, b2, b3) = (bounds.clone(), bounds.clone(), bounds);
            let (f1, f2) = (folder.to_string(), folder.to_string());
            let set = move |m: &Masonry, folder: &str, x: Pixels, b: Bounds<Pixels>| {
                let t = ((f32::from(x - b.left()) - THUMB / 2.) / (f32::from(b.size.width) - THUMB).max(1.)).clamp(0., 1.);
                m.set_look(folder, false, |l| match held { Held::Size => l.size = Some(t), Held::Gap => l.gap = Some(t) });
            };
            let set2 = set;
            let (me, me2, up, up_out) = (self.clone(), self.clone(), (self.clone(), folder.to_string()), (self.clone(), folder.to_string()));
            // the drag follows the pointer anywhere in the window, not only over the track
            div().id(id).relative().flex_1().py(px(2.)).child(design::Slider::new((id, 0usize), value))
                .child(canvas(move |b, _, _| b1.set(b), move |_, _, window, _| {
                    let (me, b3, f2) = (me.clone(), b3.clone(), f2.clone());
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
                        if phase != DispatchPhase::Bubble || ev.pressed_button != Some(MouseButton::Left) { return }
                        if me.held.get() == Some(held) { set2(&me, &f2, ev.position.x, b3.get()); window.refresh(); }
                    });
                }).absolute().inset_0())
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // a double click puts it back to the default
                    if ev.click_count == 2 { me2.set_look(&f1, true, |l| match held { Held::Size => l.size = None, Held::Gap => l.gap = None }); window.refresh(); return }
                    me2.held.set(Some(held)); set(&me2, &f1, ev.position.x, b2.get()); window.refresh();
                })
                .on_mouse_up(MouseButton::Left, move |_, window, _| if up.0.release_slider(&up.1) { window.refresh() })
                .on_mouse_up_out(MouseButton::Left, move |_, window, _| if up_out.0.release_slider(&up_out.1) { window.refresh() })
        };
        // the value in points beside its slider
        let value = |v: f32| div().w(px(26.)).flex_none().text_right().text_size(px(g.text)).text_color(color::muted_foreground()).child(format!("{}", v.round() as i32));
        let (f, f2, m, m2) = (folder.to_string(), folder.to_string(), self.clone(), self.clone());
        let custom = look.size.is_some() || look.gap.is_some() || look.deep;
        let mut rows = vec![
            row(tr("大小", "Size")).child(slider(Held::Size, "masonry-size", look.size())).child(value(look.column())).into_any_element(),
            row(tr("间距", "Spacing")).child(slider(Held::Gap, "masonry-gap", look.gap())).child(value(look.spacing())).into_any_element(),
            design::MenuItem::new("masonry-deep").label(tr("显示子文件夹里的图片", "Pictures in subfolders")).switch(look.deep)
                .on_click(move |_, window, _| { m.set_look(&f, true, |l| l.deep = !l.deep); window.refresh(); }).into_any_element(),
            design::MenuItem::new("masonry-reset").label(tr("恢复默认", "Reset to default")).disabled(!custom)
                .on_click(move |_, window, _| { m2.set_look(&f2, true, |l| { l.size = None; l.gap = None; l.deep = false; }); window.refresh(); }).into_any_element(),
        ];
        if !subfolders { rows.remove(2); }
        rows
    }

    /// The pictures on ordinary folder `folder`'s page this frame.
    pub(crate) fn on_page(&self, folder: &str, pics: Option<(Rc<Vec<Pic>>, Rc<Vec<usize>>)>) {
        let mut m = self.motion.borrow_mut();
        if m.folder.as_deref() != Some(folder) { *m = Motion { folder: Some(folder.to_string()), cards: m.cards.take(), ..Default::default() }; }
        *self.page.borrow_mut() = pics;
    }

    /// Notes the box `path` shows in there, for the viewer to grow from.
    pub(crate) fn record(self: &Rc<Self>, path: &std::path::Path) -> impl IntoElement + use<> {
        let (me, key) = (self.clone(), SharedString::from(path.to_string_lossy().into_owned()));
        canvas(move |b, _, _| { me.motion.borrow_mut().shown.insert(key, b); }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// The viewer has `path` out of its card.
    pub(crate) fn out_of_card(&self, path: &std::path::Path) -> bool {
        self.viewer.borrow().as_ref().filter(|v| !v.ended).and_then(|v| v.hides()).is_some_and(|k| std::path::Path::new(k.as_ref()) == path)
    }

    /// Opens the picture of a folder page's card `id` (`Loose::id`), growing out of it.
    pub(crate) fn open_card(&self, id: &str, window: &mut Window, cx: &mut App) {
        let Some((pics, order)) = self.page.borrow().clone() else { return };
        let key = id.strip_prefix(PICTURES).unwrap_or(id);
        let Some(at) = order.iter().position(|i| pics[*i].path.to_string_lossy() == key) else { return };
        let from = self.motion.borrow().shown.get(key).copied();
        if let Some(b) = from { self.motion.borrow_mut().decode.0 = rung(f32::from(b.size.width)); }
        self.open_picture(pics, order, at, from, window, cx);
    }

    /// The viewer over that page, and where the page's left edge is.
    pub(crate) fn over_page(self: &Rc<Self>, window: &Window) -> Option<AnyElement> {
        if self.viewer.borrow().as_ref().is_some_and(|v| v.ended) { *self.viewer.borrow_mut() = None; }
        // boxes are noted again by the cards on screen
        self.motion.borrow_mut().shown.clear();
        let left = self.left.clone();
        Some(div().absolute().inset_0().child(canvas(move |b, _, _| left.set(f32::from(b.left())), |_, _, _, _| {}).absolute().inset_0()).children(self.render_viewer(window)).into_any_element())
    }

    /// Pictures put in or taken out here: every folder's read again at its next frame.
    pub(crate) fn recheck(&self) { for s in self.scans.borrow_mut().values_mut() { s.stale = true; } }

    /// A slider let go: its folder's look written. True when one was held.
    pub(crate) fn release_slider(&self, folder: &str) -> bool {
        if self.held.take().is_none() { return false }
        self.set_look(folder, true, |_| {});
        true
    }

    fn with_looks<T>(&self, f: impl FnOnce(&mut HashMap<String, Look>) -> T) -> T {
        let mut l = self.looks.borrow_mut();
        f(l.get_or_insert_with(|| std::fs::read(looks_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
    }
    /// Folder page `folder`'s 表格 views, as kept.
    pub(crate) fn table_views(&self, folder: &str) -> Option<String> { self.look(folder).table }
    pub(crate) fn set_table_views(&self, folder: &str, json: &str) { self.set_look(folder, true, |l| l.table = Some(json.to_string())) }
    pub(crate) fn look(&self, folder: &str) -> Look { self.with_looks(|l| l.get(folder).cloned().unwrap_or_default()) }
    pub(crate) fn set_look(&self, folder: &str, save: bool, f: impl FnOnce(&mut Look)) {
        self.with_looks(|l| {
            f(l.entry(folder.to_string()).or_default());
            if save && let Ok(b) = serde_json::to_vec_pretty(l) {
                let (path, tmp) = (looks_path(), looks_path().with_extension("json.tmp"));
                if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &path)) { eprintln!("无法保存文件夹视图：{e}"); }
            }
        })
    }
}

/// A folder of its own (one with a 正文 is a page with child pages, a card like the others).
pub(crate) fn is_subfolder(e: &Entry) -> bool { e.meta.folder.is_some() && e.note.is_none() }
