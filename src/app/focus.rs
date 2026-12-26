//! The window's side of `focus` (its `impl Workspace`): moved here from src/focus.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace; use crate::design::HEADER_H;
use crate::ui::{TipExt, TitleBarExt};
use gpui::{prelude::FluentBuilder, *};
use crate::focus::{SLIDE, Saved, exit_button, hint, lights};

impl Workspace {
    /// Whether 专注模式 can start here: a document's own page (not a 数据库, 画板 or 电子表格 file).
    pub fn can_focus(&self, cx: &App) -> bool {
        self.view == crate::shell::View::Doc && self.current.is_some()
            && self.editor.as_ref().is_none_or(|e| { let e = e.read(cx); !e.table_file && !e.board_file && !e.sheet_file })
    }

    pub fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_mode.on() { self.leave_focus(window, cx) } else { self.enter_focus(cx) }
    }

    /// The 「…」 menu's switch: on, it slides over in the open menu, then the menu closes with
    /// the rest of the window. There is no menu to turn it off from; leaving is the strip's 退出,
    /// the shortcut or Esc, and the switch reads off again next time.
    pub fn focus_switch(&mut self, cx: &mut Context<Self>) {
        if self.focus_mode.switch() { return }
        self.focus_mode.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLIDE).await;
            let _ = this.update(cx, |w, cx| { w.focus_mode.pending = false; w.enter_focus(cx); });
        }).detach();
    }

    pub fn enter_focus(&mut self, cx: &mut Context<Self>) {
        if self.focus_mode.on() || !self.can_focus(cx) { return }
        self.doc_menu = false;
        self.doc_sub = None;
        self.focus_mode.saved = Some(Saved { sidebar_open: self.sidebar_open, sidebar_auto_hidden: self.sidebar_auto_hidden });
        self.focus_mode.reveal = false;
        self.focus_mode.from = 0.;
        self.sidebar_open = false;
        self.sidebar_auto_hidden = false;
        if let Some(ed) = &self.editor { ed.update(cx, |e, cx| { e.focus_mode = true; cx.notify(); }); }
        cx.notify();
    }

    pub fn leave_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.focus_mode.saved.take() else { return };
        self.sidebar_open = saved.sidebar_open;
        self.sidebar_auto_hidden = saved.sidebar_auto_hidden;
        self.focus_mode.reveal = false;
        self.focus_mode.lights.set(1.);
        lights(window, 1.);
        if let Some(ed) = &self.editor { ed.update(cx, |e, cx| { e.focus_mode = false; cx.notify(); }); }
        cx.notify();
    }

    /// Each frame: leave when the page is no longer a document's, and keep the traffic lights
    /// with the strip. In full screen the system has the title bar, and they are left alone.
    pub(crate) fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_mode.on() {
            return;
        }
        if !self.can_focus(cx) { return self.leave_focus(window, cx) }
        if let Some(ed) = &self.editor && !ed.read(cx).focus_mode { ed.update(cx, |e, cx| { e.focus_mode = true; cx.notify(); }); }
        let alpha = if window.is_fullscreen() { 1. } else { self.focus_mode.opacity() };
        if (alpha - self.focus_mode.lights.get()).abs() > 0.004 {
            self.focus_mode.lights.set(alpha);
            lights(window, alpha);
        }
        if self.focus_mode.moving() { window.request_animation_frame(); }
    }

    /// The header in 专注模式: an empty strip that drags the window like a title bar and, while
    /// the pointer is on it, shows 退出 where the header's buttons end, as far from the edge.
    pub(crate) fn focus_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let o = self.focus_mode.opacity();
        div().id("focus-bar").h(px(HEADER_H)).flex_none().flex().items_center().justify_end()
            .pr(px(crate::ui::header_right_inset()))
            .title_bar()
            .on_hover(cx.listener(|w, on: &bool, _, cx| { w.focus_mode.set_reveal(*on); cx.notify(); }))
            .when(o > 0., |d| d.child(
                div().opacity(o).child(exit_button("focus-exit").no_drag()
                    .tip(crate::l10n::tr("退出专注模式", "Exit Focus Mode"), Some(hint()))
                    .on_click(cx.listener(|w, _, window, cx| w.leave_focus(window, cx)))),
            ))
            .into_any_element()
    }
}
