//! The window's side of `update`: the required update's dialog or banner in a window, and what
//! updating asks of the app.

use crate::update::*;
use gpui::{prelude::FluentBuilder, *};

/// What `update` asks of the app.
pub fn host() {
    let _ = HOST.set(Host {
        quit: crate::app::quit,
        main_window: |cx| cx.active_window().or_else(|| cx.windows().first().copied()).filter(|w| w.downcast::<crate::app::Workspace>().is_some()),
    });
}

/// The required update in a window: the dialog once the package is ready
/// ([`blocking`]), else a banner at the foot of the window that leaves the
/// notes usable (downloading, offline, a failed download or install).
pub fn prompt(window: &mut Window, cx: &mut Context<crate::app::Workspace>) -> Option<AnyElement> {
    use crate::{l10n::tr, theme::{self, craft}, ui};
    use crate::design::{Button, ButtonSize, Dialog, Popover, color, scrim};
    let f = forced(cx)?;
    let state = state(cx);
    if blocking(cx) {
        let State::Ready(m, _) = &state else { return None };
        let body = crate::localized_format!("这个版本需要更新后才能继续使用。{} 已下载好，重启即可完成更新，打开的文档会先保存。", "This version must be updated before you continue. Version {} is downloaded; Quiet restarts to finish, and open documents are saved first.", m.version);
        let dialog = Dialog::alert("forced-update-dialog").title(tr("需要更新 Quiet", "Quiet needs to update"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().flex_col().gap(px(8.))
                .children(f.message().map(|t| div().child(ui::ui_para(t.to_string()))))
                .child(div().text_color(color::muted_foreground()).child(ui::ui_para(body))))
            .footer(div().flex().justify_end()
                .child(Button::primary("forced-update-restart").label(tr("立即重启更新", "Restart and Update")).on_click(|_, _, cx| install(cx))));
        return Some(deferred(scrim().id("forced-update-mask").occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(dialog)).with_priority(crate::design::layer::LIFT).into_any_element());
    }
    let (text, retry): (String, bool) = match (&state, &f.error) {
        (State::Installing(_), _) => return None,
        (State::Ready(..), Some(e)) => (crate::localized_format!("无法完成必需的更新：{}", "Couldn't finish a required update: {}", e), true),
        (State::Downloading(m), _) => (crate::localized_format!("正在下载必需的更新 {}… {:.0}%", "Downloading a required update ({})… {:.0}%", m.version, progress(m) * 100.), false),
        _ => (crate::localized_format!("这个版本需要更新到 {} 或更高。暂时无法下载，联网后会自动重试。", "This version must be updated to {} or later. The download retries automatically once you're online.", f.min), true),
    };
    let width = (f32::from(window.viewport_size().width) - 32.).clamp(200., 560.);
    let card = Popover::new("forced-update-banner").w(px(width)).flex().items_start().gap(px(10.)).px(px(14.)).py(px(10.))
        .child(div().relative().mt(px(2.)).size(px(16.)).flex_none().flex().items_center().justify_center()
            .child(ui::icon("circle-filled", 16., theme::c(craft::O400)).absolute().top_0().left_0())
            .child(ui::icon("info-mark", 12., gpui::white())))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(ui::ui_para(text))
            .children(f.message().map(|t| div().text_size(px(12.)).line_height(px(18.)).text_color(color::muted_foreground()).truncate().child(t.to_string()))))
        .when(retry, |d| d.child(Button::outline("forced-update-retry").sized(ButtonSize::Tool).label(tr("重试", "Retry")).on_click(|_, _, cx| retry_forced(cx))));
    Some(deferred(div().absolute().left_0().right_0().bottom(px(16.)).flex().justify_center().child(card)).with_priority(crate::design::layer::MENU).into_any_element())
}
