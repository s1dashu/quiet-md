//! 设置 › 同步 and 网络与隐私 › 网络代理, on the settings page.
use crate::settings::view::SettingsView;
use crate::cloud::Cloud;
use crate::l10n::tr;
use fdl_core::remote::cloud::status::*;
use gpui::*;
use crate::design::rows::group;
use crate::cloud::ui::page::{page, web};

impl SettingsView {
    pub(crate) fn sync_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.host.cloud.clone();
        crate::cloud::ui::space::set_open_menu(self.pref_menu.as_ref().map(|m| m.id().clone()));
        // Not on iOS either: a phone's folders are the account's, added and removed in the cloud (no path, no 添加…).
        let local = (!web() && !crate::cloud::sync_first()).then(|| self.local_folders(cx));
        // A made-up status (`QUIET_CLOUD_FAKE`) lends its states to this computer's folders, in
        // order, so a harness run shows each one's place and ⋯ too.
        if cx.global::<Cloud>().fake && let Some(l) = &local {
            let mut s = Cloud::status(cx).clone();
            let tops = self.store.top_folders();
            for (f, t) in s.folders.iter_mut().zip(&tops) { (f.key, f.name) = (t.0.clone(), t.1.clone()); }
            if l.rows.len() > s.folders.len() { s.folders.extend(tops[s.folders.len()..].iter().map(|t| FolderSync { key: t.0.clone(), name: t.1.clone(), library: None, state: SyncState::Off, conflicts: 0 })); }
            return page(&s, Cloud::view(cx), &on, local, None).into_any_element();
        }
        // Text boxes to connect (and, in the app, deploy) with.
        let own = Cloud::status(cx);
        let wants = crate::cloud::ui::own::choosing(own) || own.server.as_ref().is_some_and(|_| !matches!(own.account, AccountState::SignedIn { .. }));
        let inputs = wants.then(|| super::own_server::inputs(cx));
        let more = if Cloud::view(cx).sub.is_none() { (self.host.sync_sections)(cx) } else { vec![] };
        page(Cloud::status(cx), Cloud::view(cx), &on, local, inputs).children(more).into_any_element()
    }

    /// 网络代理 typed: kept, and used from the next request on, once empty or an address.
    pub(crate) fn proxy_typed(&mut self, text: String, cx: &mut Context<Self>) {
        #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
        if text.is_empty() || fdl_core::remote::proxy::valid(&text) {
            fdl_core::remote::proxy::set_override(Some(text.clone()));
            self.set_pref(|p| p.sync_proxy = text, cx);
        }
        #[cfg(any(target_family = "wasm", target_os = "ios"))]
        let _ = text;
        cx.notify();
    }

    /// 设置 › 网络与隐私 › 网络代理: the proxy sync, signing in, update checks, 飞书 and downloads go through; empty follows the system's
    /// (its PAC script too). Saved as typed once it reads as an address; red until then.
    pub(crate) fn proxy_group(&self, cx: &mut Context<Self>) -> Div {
        let f = self.sync_proxy_field.read(cx);
        let text = f.text.trim().to_string();
        #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
        let ok = text.is_empty() || fdl_core::remote::proxy::valid(&text);
        #[cfg(any(target_family = "wasm", target_os = "ios"))]
        let ok = { let _ = text; true };
        let field = crate::design::Field::new("sync-proxy").sized(crate::design::FieldSize::Sm).invalid(!ok).w(px(200.))
            .child(div().flex_1().min_w_0().child(self.sync_proxy_field.clone()));
        // a field: under the words on a phone, as `settings::row` lays one out
        group("privacy-proxy", None, vec![crate::design::rows::row(tr("网络代理", "Proxy"), Some(tr("留空则跟随系统代理。连不上时填代理地址，如 127.0.0.1:7890。", "Empty follows the system proxy. Can’t connect? Enter your proxy’s address, like 127.0.0.1:7890.").into()), field).into_any_element()])
    }
}
