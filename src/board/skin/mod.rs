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
            0 => { let s = Skin::parse(&crate::prefs::prefs().board.skin); CURRENT.store(s as u8 + 1, Ordering::Relaxed); s.knobs(); s }
            n => if n == 2 { Skin::Feishu } else { Skin::Excalidraw },
        }
    }

    /// Switched to `s`: kept in the preferences.
    pub fn set_current(self) -> anyhow::Result<()> {
        let s = self;
        CURRENT.store(s as u8 + 1, Ordering::Relaxed);
        s.knobs();
        let mut p = crate::prefs::prefs();
        if p.board.skin == s.as_str() { return Ok(()); }
        p.board.skin = s.as_str().into();
        crate::prefs::save(&p)
    }

    pub fn rules(self) -> &'static Rules { match self { Skin::Excalidraw => &EXCALIDRAW, Skin::Feishu => &feishu::RULES } }

    /// The process-wide knobs core reads for this skin (handles, snapping, magnet, arrowheads,
    /// sticky paper): set whenever the current skin is read first or changes, so every board agrees.
    fn knobs(self) {
        crate::board::handles::set_tight(self == Skin::Feishu);
        let r = self.rules();
        crate::board::snapping::set_snap_distance(r.snap.unwrap_or(crate::board::snapping::SNAP_DISTANCE));
        crate::board::binding::set_magnet(r.magnet);
        crate::board::bounds::set_arrow_look((self == Skin::Feishu).then_some(feishu::ARROW_LOOK));
        crate::board::look::set_sticky_look(if self == Skin::Feishu { feishu::STICKY_LOOK } else { crate::board::look::StickyLook::UPSTREAM });
        // 飞书 calls an unnamed frame 分区 (display only: the file keeps no name)
        crate::board::look::set_frame_name((self == Skin::Feishu).then(|| crate::l10n::tr("分区", "Frame")));
    }

    /// The style this skin's new elements start with, never touched by the user.
    pub fn defaults(self) -> Style {
        let mut a = AppState::default();
        if self == Skin::Feishu {
            let s = feishu::SEED;
            let n = self.rules().sticky;
            a.current_item_stroke_color = s.stroke.into();
            a.current_item_background_color = s.background.into();
            a.current_item_fill_style = FillStyle::Solid;
            a.current_item_stroke_width_key = StrokeWidthKey::Medium;
            a.current_item_roughness = 0.;
            // Helvetica, not Nunito: CoreText falls back from Nunito Medium to PingFang SC Medium,
            // heavier than 飞书's Regular CJK; from Helvetica to PingFang SC Regular (checked with
            // CTFontCreateForString, 12-25)
            a.current_item_font_family = font_family::HELVETICA;
            a.current_item_font_size = s.font_size;
            a.current_item_text_align = TextAlign::Center;
            a.current_item_roundness = StrokeRoundness::Round;
            a.current_item_arrow_type = ArrowType::Elbow;
            a.current_item_end_arrowhead = Some(Arrowhead::Arrow);
            if let Some(n) = n { a.current_item_stickynote_background_color = n.fill.into(); a.current_item_stickynote_stroke_color = n.ink.into(); }
        }
        Style::of(&a)
    }

    /// A board's style moving from skin `from` (None: a board opening) to this one: what it used
    /// under `from` is remembered for `from`, and it takes what it last used under this skin, or
    /// the skin's defaults. Each skin keeps its own "last used" (a colour picked under 飞书 is
    /// there again when 飞书 comes back, and doesn't follow into Excalidraw).
    pub fn adopt(self, a: &mut AppState, from: Option<Skin>) {
        self.adopt_in(&mut REMEMBERED.lock().unwrap(), a, from, || crate::prefs::prefs().board.snap_to_objects);
    }

    /// `adopt` with the memory and the snap preference passed in (tests).
    pub(crate) fn adopt_in(self, m: &mut [Option<Style>; 2], a: &mut AppState, from: Option<Skin>, snap_pref: impl FnOnce() -> bool) {
        if let Some(f) = from { m[f as usize] = Some(Style::of(a)); }
        // a board opening under Excalidraw with nothing remembered keeps the app state's own
        // defaults as they are (the default face, untouched)
        if from.is_none() && self == Skin::Excalidraw && m[0].is_none() { return; }
        m[self as usize].clone().unwrap_or_else(|| self.defaults()).apply(a);
        a.objects_snap_mode_enabled = !a.grid_mode_enabled && (self == Skin::Feishu || snap_pref());
    }

    /// The selection's colour (box, handles, quick-create points), where the skin has its own.
    pub fn selection(self) -> Option<gpui::Hsla> { (self == Skin::Feishu).then(feishu::selection) }

    /// A new element of type `ty` styled with the current item (`o`): the skin's own colors for
    /// a type while the current item still has the seeded ones (a color picked stays picked).
    pub fn style(self, ty: ElementType, a: &AppState, o: &mut ElementOpts) {
        if self == Skin::Feishu { feishu::style(ty, a, o) }
    }
}

/// What the user last chose for new elements: every `current_item_*` of the app state.
#[derive(Clone, Debug, PartialEq)]
pub struct Style(AppState);

/// Each skin's last-used style (by `Skin as usize`), for every board.
static REMEMBERED: std::sync::Mutex<[Option<Style>; 2]> = std::sync::Mutex::new([None, None]);

impl Style {
    pub fn of(a: &AppState) -> Style {
        let mut s = AppState::default();
        macro_rules! take { ($($f:ident),*) => { $( s.$f = a.$f.clone(); )* } }
        take!(current_item_stroke_color, current_item_background_color, current_item_stickynote_stroke_color, current_item_stickynote_background_color,
            current_item_fill_style, current_item_stroke_width_key, current_item_stroke_style, current_item_roughness, current_item_stroke_variability,
            current_item_opacity, current_item_font_family, current_item_font_size, current_item_text_align, current_item_start_arrowhead,
            current_item_end_arrowhead, current_item_roundness, current_item_arrow_type);
        Style(s)
    }
    pub fn apply(&self, a: &mut AppState) {
        let s = &self.0;
        macro_rules! give { ($($f:ident),*) => { $( a.$f = s.$f.clone(); )* } }
        give!(current_item_stroke_color, current_item_background_color, current_item_stickynote_stroke_color, current_item_stickynote_background_color,
            current_item_fill_style, current_item_stroke_width_key, current_item_stroke_style, current_item_roughness, current_item_stroke_variability,
            current_item_opacity, current_item_font_family, current_item_font_size, current_item_text_align, current_item_start_arrowhead,
            current_item_end_arrowhead, current_item_roundness, current_item_arrow_type);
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

#[cfg(test)]
mod tests {
    use super::{AppState, Skin, Style};

    /// Two boards open; the skin switched 飞书 → Excalidraw → 飞书 on the first, the second catching
    /// up as it next draws: both make what a board that never switched makes, and a colour picked
    /// under one skin stays that skin's.
    #[test]
    fn switching_back_and_forth_leaves_each_skin_its_own_style() {
        let mut m = [None, None];
        let fresh = |s: Skin| { let mut a = AppState::default(); s.adopt_in(&mut [None, None], &mut a, None, || false); Style::of(&a) };
        let (mut a, mut b) = (AppState::default(), AppState::default());
        Skin::Feishu.adopt_in(&mut m, &mut a, None, || false);
        Skin::Feishu.adopt_in(&mut m, &mut b, None, || false);
        assert_eq!(Style::of(&a), Skin::Feishu.defaults());
        Skin::Excalidraw.adopt_in(&mut m, &mut a, Some(Skin::Feishu), || false);
        assert_eq!(Style::of(&a), fresh(Skin::Excalidraw));
        // a colour picked under Excalidraw
        a.current_item_stroke_color = "#e03131".into();
        Skin::Feishu.adopt_in(&mut m, &mut a, Some(Skin::Excalidraw), || false);
        assert_eq!(Style::of(&a), Skin::Feishu.defaults());
        // the second board never saw Excalidraw: it is already 飞书's
        assert_eq!(Style::of(&b), Skin::Feishu.defaults());
        // back to Excalidraw: its own pick again
        Skin::Excalidraw.adopt_in(&mut m, &mut a, Some(Skin::Feishu), || false);
        assert_eq!(a.current_item_stroke_color, "#e03131");
        assert_eq!(a.current_item_roughness, AppState::default().current_item_roughness);
        // and a board opening under Excalidraw with nothing remembered keeps the app's defaults
        let mut c = AppState::default();
        Skin::Excalidraw.adopt_in(&mut [None, None], &mut c, None, || true);
        assert_eq!(Style::of(&c), Style::of(&AppState::default()));
        assert_eq!(c.objects_snap_mode_enabled, AppState::default().objects_snap_mode_enabled);
    }
}
