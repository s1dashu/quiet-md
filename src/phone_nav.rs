//! A phone's navigation, as `UINavigationController` keeps it: a top-level
//! folder's page at the root, a folder's page and a document pushed on top. A pushed page has
//! 「‹ 上一级」 at its top left, named after the page it goes back to, and a
//! swipe from the screen's leading edge takes it back, the page following
//! the finger and the gesture cancellable halfway (the platform decides,
//! `BackGestureEvent`). The pages under it are the ones visited; a page
//! reached some other way (launch, the drawer, search) goes back to the
//! level above it: its folder, up to its top-level folder, which is a root (there
//! is no page above the top-level folders; iOS's `Place::Home` is only the page
//! held while no folder is on the device yet).


use crate::l10n::{display_title, tr};
use crate::store::Entry;
use crate::theme::Theme;
use gpui::{prelude::FluentBuilder, *};
use std::time::Duration;
use web_time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum Place { Folder(String), Doc(String), Home }

/// The pages visited under the one shown, and a back swipe under way.
#[derive(Default)]
pub struct PhoneNav {
    pub(crate) stack: Vec<Place>,
    pub(crate) seen: Option<Place>,
    /// The page shown next is the one gone back to, not a new one.
    pub(crate) popping: bool,
    /// The finger's progress across the screen, 0 to 1.
    pub(crate) swipe: Option<f32>,
    /// After the finger lifts: the page settling, back (`true`) or in place.
    pub(crate) settle: Option<(Instant, f32, bool)>,
    /// The page drawn under a swipe (`render_back_layer`): its own 「‹」 is its own way back.
    pub(crate) under: Option<Place>,
}

/// UINavigationController's transition: about a third of a second, easing out.
pub(crate) const SETTLE: Duration = Duration::from_millis(300);
/// How far the page underneath starts to the left, as a share of the width.
pub(crate) const PARALLAX: f32 = 0.3;

/// What the window holds that the stack reads: the page shown (None: no page of the stack's, as
/// 设置), the library's rows, and the row a document hangs under (a page's, its own).
pub(crate) struct Here<'a> { pub now: Option<Place>, pub entries: &'a [Entry], pub row_of: &'a dyn Fn(&str) -> String }

impl Here<'_> {
    fn alive(&self, p: &Place) -> bool {
        match p { Place::Folder(id) | Place::Doc(id) => self.entries.iter().any(|e| &e.id == id), Place::Home => true }
    }

    /// The level above `p`: its folder (a top-level folder's page has none above it).
    fn up_of(&self, p: &Place) -> Option<Place> {
        let row = match p { Place::Folder(id) => id.clone(), Place::Doc(id) => (self.row_of)(id), Place::Home => return None };
        let parent = self.entries.iter().find(|e| e.id == row).and_then(|e| e.meta.parent.clone());
        parent.filter(|id| self.entries.iter().any(|e| &e.id == id && e.meta.folder.is_some())).map(Place::Folder)
    }
}

/// A top-level folder's page: the root, with the drawer's button where 「‹」 would be (iOS has no
/// page above them; `Place::Home` is only the page held while no folder is here yet).
pub(crate) fn at_root(p: &Place) -> bool {
    *p == Place::Home || matches!(p, Place::Folder(id) if crate::shared_store::top_of_row(id).is_some())
}

/// A place's name, as 「‹」 shows it.
pub(crate) fn name(p: &Place, entries: &[Entry]) -> String {
    match p {
        Place::Folder(id) | Place::Doc(id) => entries.iter().find(|e| &e.id == id).map(|e| display_title(&e.title)).unwrap_or_else(|| tr("文件夹", "Folder").to_string()),
        Place::Home => tr("文件夹", "Folders").to_string(),
    }
}

/// How far a back swipe has the page this frame.
pub(crate) enum Progress {
    /// In place.
    Still,
    /// Pushed aside by this share of the width; `moving`: settling, so draw the next frame too.
    Aside { by: f32, moving: bool },
    /// Settled off the screen: go back now.
    Gone,
}

impl PhoneNav {
    /// Where 「‹」 and the edge swipe go: the page visited before, else the level above.
    pub(crate) fn back_target(&self, here: &Here) -> Option<Place> {
        let (now, stack) = match &self.under {
            Some(p) if self.stack.last() == Some(p) => (p.clone(), &self.stack[..self.stack.len() - 1]),
            Some(p) => (p.clone(), &self.stack[..]),
            None => (here.now.clone()?, &self.stack[..]),
        };
        stack.last().filter(|p| **p != now && here.alive(p)).cloned().or_else(|| here.up_of(&now))
    }

    /// Each frame on a phone: a page shown since the last one is pushed on
    /// the one before it (or, already under it, unwinds to it); a top-level folder's page is a root.
    pub(crate) fn track(&mut self, now: Option<Place>) {
        let Some(now) = now else { return };
        if self.seen.as_ref() == Some(&now) { return }
        if std::mem::take(&mut self.popping) {
        } else if at_root(&now) {
            self.stack.clear();
        } else if let Some(i) = self.stack.iter().rposition(|p| *p == now) {
            self.stack.truncate(i);
        } else if let Some(prev) = self.seen.take() {
            self.stack.push(prev);
            if self.stack.len() > 64 { self.stack.remove(0); }
        }
        self.seen = Some(now);
    }

    /// Going back to `to`: the page shown next is that one, off the stack.
    pub(crate) fn going_back(&mut self, to: &Place) {
        if self.stack.last() == Some(to) { self.stack.pop(); }
        self.popping = true;
    }

    /// The platform's back swipe. `can`: there is a page to go back to. Returns whether one began
    /// (the page in front then steps aside: its keyboard, its caret).
    pub(crate) fn gesture(&mut self, ev: &BackGestureEvent, can: bool) -> bool {
        match ev.phase {
            BackGesturePhase::Started => {
                if !can { return false }
                self.swipe = Some(0.);
                self.settle = None;
                return true
            }
            BackGesturePhase::Progressed => if self.swipe.is_some() { self.swipe = Some(ev.progress) },
            BackGesturePhase::Committed | BackGesturePhase::Cancelled => if let Some(p) = self.swipe.take() {
                self.settle = Some((Instant::now(), p, ev.phase == BackGesturePhase::Committed));
            },
        }
        false
    }

    /// How far the page is pushed aside this frame. A settled swipe that went back goes back once
    /// the page is off the screen.
    pub(crate) fn progress(&mut self) -> Progress {
        if let Some((t0, from, commit)) = self.settle {
            // Reduce Motion: no slide.
            let t = if crate::platform::system().reduce_motion { 1. } else { (t0.elapsed().as_secs_f32() / SETTLE.as_secs_f32()).min(1.) };
            let to = if commit { 1. } else { 0. };
            if t >= 1. {
                self.settle = None;
                return if commit { Progress::Gone } else { Progress::Still }
            }
            return Progress::Aside { by: from + (to - from) * (1. - (1. - t).powi(3)), moving: true }
        }
        self.swipe.map_or(Progress::Still, |by| Progress::Aside { by, moving: false })
    }
}

/// 「‹ 上一级」: the chevron on the drawer's icon column, the page it goes back to beside it.
/// `lit` and `up`: a carried card held on it (touch, a folder's page), lighting it and its target.
pub(crate) fn back_button(name: String, lit: bool, up: Option<AnyElement>, go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    // The bar starts at TOUCH_BUTTON_X: the 22pt chevron centred where a 44pt button's glyph is.
    div().id("phone-back").relative().flex_none().h(px(44.)).max_w(px(200.)).pl(px(crate::design::T.tool_h / 2. - 11.)).pr(px(8.))
        .flex().items_center().gap(px(2.)).cursor_pointer().active(|s| s.opacity(0.5))
        .when(lit, |d| d.rounded(px(crate::design::R)).bg(crate::design::color::accent()))
        .children(up)
        .text_size(px(17.)).text_color(crate::design::color::foreground())
        .child(crate::design::icon("chevron-left", 22., crate::design::color::foreground()).flex_none())
        .child(div().min_w_0().truncate().child(crate::editor_ui::ui_text(name)))
        .on_click(go)
        .into_any_element()
}

/// The page gone back to, under the one sliding away (`progress` of the way): it comes in from
/// the left, dimmed until it is uncovered. `page`: that page drawn, None for a document (another
/// can't be drawn without opening it: its title on a blank page).
pub(crate) fn back_layer(page: Option<AnyElement>, name: String, progress: f32, top: f32, vw: f32) -> AnyElement {
    let page = page.unwrap_or_else(|| div().size_full().px(px(24.)).pt(px(64.)).text_size(px(28.)).font_weight(FontWeight::BOLD).text_color(Theme::text())
        .child(crate::editor_ui::ui_text(name)).into_any_element());
    let dim = 0.12 * (1. - progress);
    div().absolute().top_0().bottom_0().w(px(vw)).left(px(-(1. - progress) * vw * PARALLAX)).pt(px(top))
        .flex().bg(Theme::bg_body()).overflow_hidden().child(page)
        .child(div().absolute().inset_0().bg(black().opacity(dim)))
        .into_any_element()
}
