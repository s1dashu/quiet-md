//! Signing in with a code sent by email, in the app (the web client has app.quiet.md's own pages):
//! the address, 发送验证码, then the six digits, which sign in as soon as all six are there (typed,
//! pasted with the rest of the email's words, or full-width from a Chinese input method; the field
//! keeps only digits). A wrong code says so and empties the field; a spent one asks for a new code,
//! 重新发送 waits out the minute the service asks for. A layer of its own over the window
//! (`shell::Ask::Close` when done): on the desktop and in Settings › Sync a dialog; on iOS's sign-in
//! page the same fields stand in for the buttons (`inline`, drawn by `mobile::sign_in_page`). `link`:
//! the address is added to the account signed in (登录方式) instead of signing in.

use super::*;
use crate::design::{Button, ButtonSize, Dialog, Field, Spinner, color};
use crate::input::TextFieldEvent;
use crate::shell::Ask;
use gpui::prelude::FluentBuilder;
use web_time::{Duration, Instant};

pub struct EmailLogin {
    pub link: bool,
    pub email: Entity<crate::design::Input>,
    pub code: Entity<crate::design::Input>,
    /// The code was sent to this address: the second step.
    pub sent_to: Option<String>,
    /// When 重新发送 may be pressed.
    pub resend_at: Instant,
    pub busy: bool,
    pub error: Option<String>,
}

impl EventEmitter<Ask> for EmailLogin {}

impl EmailLogin {
    /// Opens it (`link`: to add an address to the account); the address field takes the keyboard.
    pub fn new(link: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let email = cx.new(|cx| { let mut f = crate::design::Input::new("name@example.com", window, cx); f.email = true; f.max_len = Some(254); f.size = 14.; f });
        let code = cx.new(|cx| { let mut f = crate::design::Input::new("123456", window, cx); f.digits = true; f.max_len = Some(6); f.mono = true; f.size = 20.; f.line_height = 28.; f });
        cx.subscribe_in(&email, window, |l, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => l.send(window, cx),
            TextFieldEvent::Cancel => l.close(window, cx),
            TextFieldEvent::Changed if l.error.is_some() => { l.error = None; cx.notify() },
            _ => {}
        }).detach();
        cx.subscribe_in(&code, window, |l, f, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => l.verify(window, cx),
            TextFieldEvent::Cancel => l.close(window, cx),
            // all six there (a paste, the last digit typed, an input method's commit): straight on
            TextFieldEvent::Changed => if fdl_core::remote::cloud::local::clean_code(&f.read(cx).text).len() == 6 { l.verify(window, cx) } else if l.error.is_some() { l.error = None; cx.notify() },
            _ => {}
        }).detach();
        let h = email.focus_handle(cx);
        window.focus(&h, cx);
        EmailLogin { link, email, code, sent_to: None, resend_at: Instant::now(), busy: false, error: None }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // its fields go with it: so does the keyboard they brought up (Android leaves it up otherwise)
        window.dismiss_virtual_keyboard();
        cx.emit(Ask::Close);
    }

    /// 发送验证码 (or 重新发送): to the address typed, then the code field takes the keyboard.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return }
        // with what an input method is still composing: an address typed with 拼音 on is its letters
        let email = self.sent_to.clone().unwrap_or_else(|| self.email.read(cx).text.trim().to_string());
        if !email.contains('@') || email.len() < 3 { self.error = Some(error_text("bad_email")); cx.notify(); return }
        self.busy = true;
        self.error = None;
        let task = Cloud::email_send(email.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |l, window, cx| {
                l.busy = false;
                match r {
                    Ok(wait) => {
                        l.sent_to = Some(email);
                        l.resend_at = Instant::now() + Duration::from_secs(wait.max(1));
                        l.code.update(cx, |f, cx| f.set_text("", cx));
                        let h = l.code.focus_handle(cx);
                        window.focus(&h, cx);
                        // Android shows its keyboard only when asked: the address's went down with 发送 (#620)
                        window.request_virtual_keyboard();
                        l.tick(window, cx);
                    }
                    Err(e) => l.error = Some(error_text(&e)),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Redraws once a second until 重新发送 can be pressed (its label counts down).
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let go = this.update(cx, |l, cx| { cx.notify(); Instant::now() < l.resend_at + Duration::from_secs(1) }).unwrap_or(false);
            if !go { break }
        }).detach();
    }

    /// The code typed: signs in (or adds the address); a wrong one empties the field for another try.
    fn verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(email) = self.sent_to.clone() else { return };
        if self.busy { return }
        let code = fdl_core::remote::cloud::local::clean_code(&self.code.read(cx).text);
        if code.len() != 6 { self.error = Some(tr("请输入邮件里的 6 位验证码。", "Enter the 6-digit code from the email.").to_string()); cx.notify(); return }
        self.busy = true;
        self.error = None;
        let task = Cloud::email_verify(email, code, self.link, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |l, window, cx| {
                l.busy = false;
                match r {
                    Ok(()) => l.close(window, cx),
                    Err(e) => {
                        l.error = Some(error_text(&e));
                        l.code.update(cx, |f, cx| f.set_text("", cx));
                        let h = l.code.focus_handle(cx);
                        window.focus(&h, cx);
                        window.request_virtual_keyboard();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Back to the address (换一个邮箱).
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sent_to = None;
        self.error = None;
        let h = self.email.focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// The step's sentence under the title.
    fn lede(&self) -> String {
        match &self.sent_to {
            Some(e) => crate::localized_format!("验证码已发到 {}，10 分钟内有效。没收到的话，看看垃圾邮件。", "We sent a code to {}. It works for 10 minutes; if it isn’t there, look in spam.", e),
            None if self.link => tr("我们会给这个邮箱发一个验证码。添加后，用它也能登录这个账号。", "We’ll send a code to this address. Once it’s added, you can sign in to this account with it too.").to_string(),
            None => tr("我们会给你的邮箱发一个 6 位验证码，不需要密码。", "We’ll send a 6-digit code to your email. No password needed.").to_string(),
        }
    }

    /// The fields, the step's button, and under the code 重新发送 and 换一个邮箱: shared by the dialog and iOS's page.
    fn body(&self, big: bool, window: &Window, cx: &mut Context<Self>) -> (Div, Div) {
        let field = if self.sent_to.is_some() { self.code.clone() } else { self.email.clone() };
        let focused = field.read(cx).is_focused(window);
        let body = div().w_full().flex().flex_col().gap(px(8.))
            .child(Field::new(if self.sent_to.is_some() { "email-login-code" } else { "email-login-address" }).focused(focused).invalid(self.error.is_some()).when(big, |f| f.h(px(48.)))
                .child(div().flex_1().min_w_0().child(field)))
            .children(self.error.clone().map(|e| div().text_size(px(13.)).line_height(px(18.)).text_color(color::destructive()).child(crate::ui::ui_para(SharedString::from(e)))));
        let busy = self.busy;
        let primary = if self.sent_to.is_some() {
            Button::primary("email-login-verify").label(if self.link { tr("添加", "Add") } else { tr("登录", "Sign In") })
                .on_click(cx.listener(|l, _, window, cx| l.verify(window, cx)))
        } else {
            Button::primary("email-login-send").label(tr("发送验证码", "Send Code"))
                .on_click(cx.listener(|l, _, window, cx| l.send(window, cx)))
        }.disabled(busy).when(big, |b| b.sized(ButtonSize::Lg).w_full());
        let wait = self.resend_at.saturating_duration_since(Instant::now()).as_secs();
        let more = self.sent_to.is_some().then(|| div().flex().flex_wrap().items_center().gap(px(4.))
            .child(Button::link("email-login-resend").sized(ButtonSize::Sm).disabled(busy || wait > 0)
                .label(if wait > 0 { crate::localized_format!("{} 秒后可重新发送", "Resend in {}s", wait) } else { tr("重新发送", "Resend Code").to_string() })
                .on_click(cx.listener(|l, _, window, cx| l.send(window, cx))))
            .child(Button::link("email-login-back").sized(ButtonSize::Sm).disabled(busy).label(tr("换一个邮箱", "Use Another Email"))
                .on_click(cx.listener(|l, _, window, cx| l.back(window, cx)))));
        let spin = busy.then(|| Spinner::new(16.).id("email-login-busy"));
        let actions = if big {
            // a phone: the button full width, then the links, then 返回
            div().w_full().flex().flex_col().items_center().gap(px(8.)).child(primary).children(spin).children(more)
                .child(Button::ghost("email-login-cancel").sized(ButtonSize::Default).label(tr("返回", "Back")).on_click(cx.listener(|l, _, window, cx| l.close(window, cx))))
        } else {
            div().w_full().flex().items_center().gap(px(8.)).child(div().flex_1().children(more)).children(spin)
                .child(Button::outline("email-login-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|l, _, window, cx| l.close(window, cx))))
                .child(primary)
        };
        (body, actions)
    }
}

impl Render for EmailLogin {
    /// The desktop's (and Settings › Sync's) dialog over the window; on iOS's sign-in page, in the
    /// place of the providers' buttons (`mobile::sign_in_col` wide), kept above the keyboard.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vw = f32::from(window.viewport_size().width);
        let lede = self.lede();
        if mobile::sign_in_gate(cx) == Some(true) {
            let (body, actions) = self.body(true, window, cx);
            return div().w(px(mobile::sign_in_col(vw))).flex().flex_col().items_center().gap(px(16.))
                .child(div().w_full().text_center().text_size(px(crate::platform::text(15.))).line_height(px(crate::platform::text(21.))).text_color(color::muted_foreground()).child(crate::ui::ui_para(SharedString::from(lede))))
                .child(body).child(actions).into_any_element()
        }
        let title = match (&self.sent_to, self.link) { (Some(_), _) => tr("输入验证码", "Enter the Code"), (None, true) => tr("添加邮箱", "Add an Email"), (None, false) => tr("用邮箱登录", "Sign in with Email") };
        let (body, actions) = self.body(false, window, cx);
        let dialog = Dialog::new("email-login")
            .w(px(if crate::theme::compact(vw) { (vw - 32.).min(420.) } else { 420. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|l, _, window, cx| l.close(window, cx)))
            .title(title)
            .description(lede)
            .child(body)
            .footer(actions);
        crate::design::scrim().child(dialog).into_any_element()
    }
}

/// Why it didn't go, in the person's words (`Cloud::email_send` / `email_verify`'s errors).
pub(crate) fn error_text(e: &str) -> String {
    match e {
        "bad_email" => tr("这不像是一个邮箱地址，请检查一下。", "That doesn’t look like an email address. Please check it.").to_string(),
        "wrong" => tr("验证码不对，请对照邮件再输一次。", "That code isn’t right. Check the email and try again.").to_string(),
        "expired" => tr("验证码已过期或已经用过，请重新发送。", "That code has expired or was already used. Send a new one.").to_string(),
        "rate_limited" => tr("发送得太频繁了，请稍后再试。", "Too many codes asked for just now. Please try again later.").to_string(),
        "unavailable" => tr("现在发不了邮件，请稍后再试。", "The email can’t be sent right now. Please try again later.").to_string(),
        e if e == fdl_core::remote::cloud::api::CLOSED_BETA => tr("Quiet 云同步正在封闭测试，这个邮箱还不在测试名单里。", "Quiet sync is in a closed beta, and this email isn’t on the list yet.").to_string(),
        e => crate::localized_format!("没能登录：{}", "Couldn’t sign in: {}", e),
    }
}
