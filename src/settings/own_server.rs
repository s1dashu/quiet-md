//! 设置 › 同步's text boxes for a server of one's own (connect, deploy).
use crate::cloud::ui::*;
use crate::cloud::Cloud;
use crate::settings::view::SettingsView;
use crate::l10n::tr;
use fdl_core::remote::cloud::status::*;
use gpui::*;
use crate::design::color;
use crate::cloud::ui::own::{Boxes, Flow, Input, Inputs, clear, text};

/// The boxes, made the first time; ↩ in one connects or deploys.
pub fn inputs(cx: &mut Context<SettingsView>) -> Inputs {
    if !cx.has_global::<Boxes>() {
        let field = |placeholder: &'static str, mono: bool, cx: &mut Context<SettingsView>| cx.new(|cx| { let mut f = crate::input::TextField::new(placeholder, cx); f.placeholder_color = color::muted_foreground(); f.mono = mono; f });
        let connect = field(tr("https://…/pair#…", "https://…/pair#…"), true, cx);
        let token = field(tr("Cloudflare API 令牌", "Cloudflare API token"), true, cx);
        let domain = field(tr("sync.example.com", "sync.example.com"), false, cx);
        let submit = |act: Act| move |_: &mut SettingsView, _: Entity<crate::input::TextField>, ev: &crate::input::TextFieldEvent, cx: &mut Context<SettingsView>| {
            if *ev != crate::input::TextFieldEvent::Submit { return }
            match act {
                Act::Connect => { let t = text(Input::Connect, cx); if !t.trim().is_empty() { Cloud::connect(&t, cx) } }
                _ => {
                    let (t, d) = (text(Input::Token, cx), text(Input::Domain, cx));
                    if t.trim().is_empty() { return }
                    match Cloud::status(cx).setup.clone() { Some(Setup::Token { recover: Some(base), .. }) => Cloud::recover(Some(&t), &base, cx), _ => Cloud::deploy(&t, Some(d.trim().to_string()).filter(|d| !d.is_empty()), cx) }
                    clear(Input::Token, cx)
                }
            }
        };
        let subs = vec![cx.subscribe(&connect, submit(Act::Connect)), cx.subscribe(&token, submit(Act::Deploy)), cx.subscribe(&domain, submit(Act::Deploy))];
        cx.set_global(Boxes { connect, token, domain, _subs: subs });
    }
    let b = cx.global::<Boxes>();
    let boxed = |id: &'static str, e: &Entity<crate::input::TextField>| crate::design::Field::new(id).w_full().child(div().flex_1().min_w_0().flex().child(e.clone())).into_any_element();
    let f = cx.try_global::<Flow>().cloned().unwrap_or_default();
    Inputs { connect: boxed("sync-own-connect-field", &b.connect), token: boxed("sync-own-token-field", &b.token), domain: boxed("sync-own-domain-field", &b.domain), connect_open: f.connect_open, domain_open: f.domain_open }
}
