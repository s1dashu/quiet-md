//! What is left of end-to-end encryption in the interface (cloud-e2ee-removal.md; the user, 2026-12-18): the
//! dialog that takes the recovery code, which a folder still encrypted that no device here can open offers in its
//! 需要处理 row (输入恢复码…, `attention`). With the keys open, the next sync makes the folder plaintext. Goes with the
//! migration (下线条件 there).

use super::*;

/// What a code that didn't open the keys says to the person (the engine's error).
pub(crate) fn stopped_text(e: &str) -> String {
    use crate::l10n::tr;
    let e = e.strip_prefix("encrypted, locked here: ").unwrap_or(e);
    if e.starts_with("recovery: ") || e.contains("recovery code") { tr("恢复码不对，请对照着再输一次。", "That recovery code isn’t right. Check it and try again.").into() }
    // the connection's and the service's own words ("offline: The request timed out.") are for the log
    else if e.starts_with("offline: ") { tr("连不上云端，检查网络后再试。", "Couldn’t reach the cloud. Check your connection and try again.").into() }
    else if e.starts_with("not signed in or not allowed: ") { tr("登录已失效，重新登录后再试。", "Your sign-in has expired. Sign in again and try once more.").into() }
    else { log::warn!("e2ee: recovery stopped: {e}"); tr("没有完成，请再试一次。", "It didn’t finish. Try again.").into() }
}

/// 输入恢复码: a layer of its own over the window (`shell::Ask::Close` when done).
pub struct Form { pub(crate) a: Entity<crate::design::Input>, pub(crate) busy: bool, pub(crate) error: Option<String> }

impl EventEmitter<crate::shell::Ask> for Form {}

impl Form {
    /// Opens it, the field taking the keyboard.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let a = cx.new(|cx| { let mut f = crate::design::Input::new(tr("如 ABCD-EFGH-…，以前的 24 个词也可以", "Like ABCD-EFGH-…, or the 24 words of an older code").to_string(), window, cx); f.max_len = Some(400); f.size = 14.; f });
        cx.subscribe_in(&a, window, |f, _, ev: &crate::input::TextFieldEvent, window, cx| match ev {
            crate::input::TextFieldEvent::Submit => f.submit(window, cx),
            crate::input::TextFieldEvent::Cancel => f.close(window, cx),
            crate::input::TextFieldEvent::Changed if f.error.is_some() => { f.error = None; cx.notify() }
            _ => {}
        }).detach();
        let h = a.focus_handle(cx);
        window.focus(&h, cx);
        Form { a, busy: false, error: None }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.dismiss_virtual_keyboard();
        cx.emit(crate::shell::Ask::Close);
    }

    /// The code goes to the runtime, and the dialog waits for it with a spinner: closed once the keys open
    /// (the folders sync then), or what went wrong under the field (a mistyped code).
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return }
        let text = self.a.read(cx).text.trim().to_string();
        if text.is_empty() { return }
        self.busy = true;
        self.error = None;
        Cloud::e2ee(super::super::E2eeAct::Recover(text), cx);
        window.dismiss_virtual_keyboard();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            let done = this.update_in(cx, |f, window, cx| {
                if !f.busy { return true }
                let e = Cloud::status(cx).e2ee.clone();
                if e.recovering { return false }
                match e.recover_error { Some(why) => { f.busy = false; f.error = Some(why); cx.notify() } None => f.close(window, cx) }
                true
            }).unwrap_or(true);
            if done { break }
        }).detach();
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::design::{Button, Spinner, color};
        let vw = f32::from(window.viewport_size().width);
        let lede = tr("这个文件夹是旧版本加密的，这台设备打不开。输入当时导出的恢复码，它就会转成普通的云端文件夹，继续同步；还在用旧版本的设备，要更新后才能接着同步它。", "This folder was encrypted by an older version, and this device can’t open it. Enter the recovery code you exported then, and it becomes an ordinary cloud folder and keeps syncing; devices still on an older version need updating to sync it again.");
        let input = div().w_full().relative().child(crate::design::Field::new("e2ee-form-a").focused(self.a.read(cx).is_focused(window)).invalid(self.error.is_some()).child(div().flex_1().min_w_0().child(self.a.clone()))).children(crate::devtools::anchor_probe("e2ee-form-a"));
        let body = div().w_full().flex().flex_col().gap(px(8.)).child(input)
            .children(self.busy.then(|| div().flex().items_center().gap(px(8.)).text_size(px(13.)).line_height(px(18.)).text_color(color::muted_foreground())
                .child(Spinner::new(14.).id("e2ee-form-busy")).child(tr("正在打开，网络慢时要一两分钟…", "Opening it. On a slow network this takes a minute or two…"))))
            .children(self.error.clone().map(|e| div().text_size(px(13.)).line_height(px(18.)).text_color(color::destructive()).child(crate::ui::ui_para(SharedString::from(e)))));
        let dialog = crate::design::Dialog::new("e2ee-recover")
            .w(px(if crate::theme::compact(vw) { (vw - 32.).min(460.) } else { 460. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|f, _, window, cx| f.close(window, cx)))
            .title(tr("输入恢复码", "Enter Recovery Code"))
            .description(lede)
            .child(body)
            .footer(div().w_full().flex().items_center().justify_end().gap(px(8.))
                .child(Button::outline("e2ee-recover-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|f, _, window, cx| f.close(window, cx))))
                .child(Button::primary("e2ee-recover-go").label(tr("打开", "Open")).disabled(self.busy).on_click(cx.listener(|f, _, window, cx| f.submit(window, cx)))
                    .relative().children(crate::devtools::anchor_probe("e2ee-recover-go"))));
        crate::design::scrim().child(dialog)
    }
}
