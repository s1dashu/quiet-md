//! The board's two faces over one engine and one file: Excalidraw's (the default, upstream's
//! chrome and rules as they are) and a 飞书-style one. A skin is data, three parts read where
//! they apply instead of "if 飞书" checks spread about: the chrome (`chrome::render` hands over to
//! `feishu::render`, the one place that branches), the interaction rules (`Rules`: what a click
//! with a shape tool leaves, whether a new shape opens its text, quick create), and the style of
//! new elements (`seed` on the app state's current item, `style` per element type in
//! `current_opts`). Excalidraw's parts are all "nothing", so that face stays as it was, pixel for
//! pixel. Switching only changes the preference (`BoardPrefs::skin`, every board): the file never
//! changes. The rows this follows are in local-docs T64's table (measured on 飞书 2026-12-25).

pub mod feishu;

use super::app_state::{AppState, ArrowType, StrokeRoundness, StrokeWidthKey};
use super::new_element::ElementOpts;
use super::types::{Arrowhead, ElementType, FillStyle, TextAlign};
use crate::board::consts::font_family;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Skin { #[default] Excalidraw, Feishu }

/// 0 not read yet, else the skin + 1.
static CURRENT: AtomicU8 = AtomicU8::new(0);

impl Skin {
    pub fn parse(s: &str) -> Skin { if s == "feishu" { Skin::Feishu } else { Skin::Excalidraw } }
    pub fn as_str(self) -> &'static str { match self { Skin::Excalidraw => "", Skin::Feishu => "feishu" } }

    /// The skin every board shows (the preference, read once).
    pub fn current() -> Skin {
        match CURRENT.load(Ordering::Relaxed) {
            0 => { let s = Skin::parse(&crate::prefs::prefs().board.skin); CURRENT.store(s as u8 + 1, Ordering::Relaxed); s }
            n => if n == 2 { Skin::Feishu } else { Skin::Excalidraw },
        }
    }

    /// Switched to `s`: kept in the preferences.
    pub fn set_current(self) -> anyhow::Result<()> {
        let s = self;
        CURRENT.store(s as u8 + 1, Ordering::Relaxed);
        let mut p = crate::prefs::prefs();
        if p.board.skin == s.as_str() { return Ok(()); }
        p.board.skin = s.as_str().into();
        crate::prefs::save(&p)
    }

    pub fn rules(self) -> &'static Rules { match self { Skin::Excalidraw => &EXCALIDRAW, Skin::Feishu => &feishu::RULES } }

    /// A board opening with this skin, or switched to it: the current item's style for new
    /// elements (Excalidraw's are the app state's own defaults, put back).
    pub fn seed(self, a: &mut AppState) {
        crate::board::handles::set_tight(self == Skin::Feishu);
        let r = self.rules();
        crate::board::snapping::set_snap_distance(r.snap.unwrap_or(crate::board::snapping::SNAP_DISTANCE));
        crate::board::binding::set_magnet(r.magnet);
        crate::board::bounds::set_arrow_look((self == Skin::Feishu).then_some(feishu::ARROW_LOOK));
        crate::board::look::set_sticky_look(if self == Skin::Feishu { feishu::STICKY_LOOK } else { crate::board::look::StickyLook::UPSTREAM });
        let d = AppState::default();
        let s = match self { Skin::Excalidraw => None, Skin::Feishu => Some(feishu::SEED) };
        a.current_item_stroke_color = s.map_or(d.current_item_stroke_color, |s| s.stroke.into());
        a.current_item_background_color = s.map_or(d.current_item_background_color, |s| s.background.into());
        a.current_item_fill_style = s.map_or(d.current_item_fill_style, |_| FillStyle::Solid);
        a.current_item_stroke_width_key = s.map_or(d.current_item_stroke_width_key, |_| StrokeWidthKey::Medium);
        a.current_item_roughness = s.map_or(d.current_item_roughness, |_| 0.);
        // Helvetica, not Nunito: CoreText falls back from Nunito Medium to PingFang SC Medium,
        // heavier than 飞书's Regular CJK; from Helvetica to PingFang SC Regular (checked with
        // CTFontCreateForString, 12-25)
        a.current_item_font_family = s.map_or(d.current_item_font_family, |_| font_family::HELVETICA);
        a.current_item_font_size = s.map_or(d.current_item_font_size, |s| s.font_size);
        a.current_item_text_align = s.map_or(d.current_item_text_align, |_| TextAlign::Center);
        a.current_item_roundness = s.map_or(d.current_item_roundness, |_| StrokeRoundness::Round);
        a.current_item_arrow_type = s.map_or(d.current_item_arrow_type, |_| ArrowType::Elbow);
        a.current_item_end_arrowhead = s.map_or(d.current_item_end_arrowhead, |_| Some(Arrowhead::Arrow));
        a.current_item_stickynote_background_color = r.sticky.map_or(d.current_item_stickynote_background_color, |n| n.fill.into());
        a.current_item_stickynote_stroke_color = r.sticky.map_or(d.current_item_stickynote_stroke_color, |n| n.ink.into());
        a.objects_snap_mode_enabled = !a.grid_mode_enabled && (s.is_some() || crate::prefs::prefs().board.snap_to_objects);
    }

    /// The selection's colour (box, handles, quick-create points), where the skin has its own.
    pub fn selection(self) -> Option<gpui::Hsla> { (self == Skin::Feishu).then(feishu::selection) }

    /// A new element of type `ty` styled with the current item (`o`): the skin's own colors for
    /// a type while the current item still has the seeded ones (a color picked stays picked).
    pub fn style(self, ty: ElementType, a: &AppState, o: &mut ElementOpts) {
        if self == Skin::Feishu { feishu::style(ty, a, o) }
    }
}

/// How a skin's tools behave where the two differ.
pub struct Rules {
    /// A click (no drag) with the rectangle, diamond or ellipse tool leaves one this size
    /// (Excalidraw: nothing; a sticky note always gets its own).
    pub click_size: Option<[f64; 2]>,
    /// A new shape opens its text for typing.
    pub edit_on_create: bool,
    /// The selected shape shows quick-create points: the next node this far away.
    pub quick_create: Option<f64>,
    /// A click on the lone selected shape, anywhere on it, opens its text (Excalidraw: only on the label).
    pub click_edits_selected: bool,
    /// A double click on empty canvas offers the skin's shape picker (Excalidraw: new text).
    pub dbl_empty_picker: bool,
    /// A rounded rectangle's corner radius (Excalidraw: its adaptive 32, `None`).
    pub corner: Option<f64>,
    /// Screen px a press moves before it drags the selection (Excalidraw: 0).
    pub drag_threshold: f64,
    /// Object-snap reach, screen px (Excalidraw: core's 8).
    pub snap: Option<f64>,
    /// An arrow end's pull to a side's midpoint or a corner, screen px (Excalidraw: its zones).
    pub magnet: Option<f64>,
    /// The zoom a board opens at: everything shown at it when it fits, else zoomed out just
    /// enough (Excalidraw: zoom to fit, never past 100%).
    pub open_zoom: Option<f64>,
    /// Sticky notes (Excalidraw: upstream's, `None`).
    pub sticky: Option<StickyRules>,
}

/// A skin's sticky notes.
#[derive(Clone, Copy, Debug)]
pub struct StickyRules {
    /// A click leaves a square this big (Excalidraw: `DEFAULT_STICKY_NOTE_SIZE`, 250).
    pub size: f64,
    /// Sharp corners (Excalidraw: rounded with the current item).
    pub square: bool,
    /// A drag leaves the dragged box and the corner handles resize freely, Shift keeping the
    /// ratio, like a shape's (Excalidraw: square unless Shift, corners keep the ratio).
    pub free_ratio: bool,
    /// The label's font-size ceiling: the fit shrinks long text from it (Excalidraw: the current item's size).
    pub font: f64,
    /// The new note's paper and ink.
    pub fill: &'static str,
    pub ink: &'static str,
}

static EXCALIDRAW: Rules = Rules { click_size: None, edit_on_create: false, quick_create: None, click_edits_selected: false, dbl_empty_picker: false, corner: None, drag_threshold: 0., snap: None, magnet: None, open_zoom: None, sticky: None };
