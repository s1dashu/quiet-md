//! 设置 › 快捷键: each action's keys, recorded here, and the system-wide ones.
use crate::settings::view::SettingsView;
use gpui::*;
use gpui::prelude::FluentBuilder;
use std::collections::BTreeMap;
use crate::{l10n::tr, theme::Theme};
use crate::shortcuts::{GLOBAL_DEFAULT, GROUPS, LAST_DEFAULT, LAST_ID, Shortcuts, TOGGLE_DEFAULT, TOGGLE_ID, change, clear_button, conflicts, first_group_hint, global_key, info, is_global, key_of, label, pretty, rebuild, rows, unparse, write};

impl SettingsView {
    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        self.shortcut_strokes.clear();
        if self.shortcut_recording.take().is_some() {
            rebuild(cx);
            cx.emit(crate::settings::view::SettingsAsk::Hotkeys);
        }
    }

    pub(crate) fn start_recording(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_recording = Some(id.to_string());
        self.shortcut_error = None;
        crate::quick_note::suspend_hotkey();
        window.focus(&self.focus, cx);
        cx.clear_key_bindings();
        cx.notify();
    }

    pub(crate) fn reset_shortcut(&mut self, id: &str, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_error = change(id, None, cx).err().map(|e| (id.to_string(), e.to_string()));
        rebuild(cx);
        cx.notify();
    }

    fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        let mut custom: BTreeMap<String, String> = cx.global::<Shortcuts>().custom.iter().filter(|(k, _)| is_global(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        // Keep the separately configured global key usable after resetting app keys.
        let defaults = Shortcuts { base: cx.global::<Shortcuts>().base.clone(), custom: custom.clone() };
        let global_key = custom.get("global").map(String::as_str).unwrap_or(GLOBAL_DEFAULT).to_string();
        for other in conflicts(&defaults, "global", &global_key) { custom.insert(other, String::new()); }
        let last_key = custom.get(LAST_ID).map(String::as_str).unwrap_or(LAST_DEFAULT).to_string();
        for other in conflicts(&defaults, LAST_ID, &last_key) { custom.insert(other, String::new()); }
        let toggle_key = custom.get(TOGGLE_ID).map(String::as_str).unwrap_or(TOGGLE_DEFAULT).to_string();
        for other in conflicts(&defaults, TOGGLE_ID, &toggle_key) { custom.insert(other, String::new()); }
        match write(&custom) {
            Ok(()) => { cx.global_mut::<Shortcuts>().custom = custom; self.shortcut_error = None; }
            Err(e) => self.shortcut_error = Some((String::new(), e.to_string())),
        }
        rebuild(cx);
        cx.refresh_windows();
        cx.notify();
    }

    fn save_recorded_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.shortcut_recording.clone() else { return };
        if self.shortcut_strokes.is_empty() { return; }
        match change(&id, Some(self.shortcut_strokes.join(" ")), cx) {
            Ok(()) => { self.cancel_shortcut_recording(cx); self.shortcut_error = None; }
            Err(e) => { self.shortcut_error = Some((id, e.to_string())); cx.clear_key_bindings(); }
        }
        cx.notify();
    }

    fn clear_shortcut(&mut self, id: &str, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_error = change(id, Some(String::new()), cx).err().map(|e| (id.to_string(), e.to_string()));
        cx.notify();
    }

    pub(crate) fn record_shortcut(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.shortcut_recording.clone() else { return false };
        cx.stop_propagation();
        if ev.is_held { return true; }
        let plain = ev.keystroke.modifiers == Modifiers::default();
        if plain && ev.keystroke.key == "escape" { self.cancel_shortcut_recording(cx); cx.notify(); return true; }
        if plain && ev.keystroke.key == "enter" { self.save_recorded_shortcut(cx); return true; }
        if plain && ev.keystroke.key == "backspace" { self.shortcut_strokes.pop(); self.shortcut_error = None; cx.notify(); return true; }
        if matches!(ev.keystroke.key.as_str(), "shift" | "alt" | "ctrl" | "cmd" | "fn" | "control" | "platform" | "function") { return true; }
        self.shortcut_error = None;
        let m = ev.keystroke.modifiers;
        if self.shortcut_strokes.is_empty() && !(m.platform || m.control || m.alt) {
            self.shortcut_error = Some((id, first_group_hint().into()));
        } else if self.shortcut_strokes.len() >= if is_global(&id) { 1 } else { 4 } {
            self.shortcut_error = Some((id, tr("已达到组合键上限，请保存或按退格修改", "Save or press Backspace to edit the sequence").into()));
        } else { self.shortcut_strokes.push(unparse(&ev.keystroke)); }
        cx.notify(); true
    }

    fn shortcut_recorder(&self, cx: &mut Context<Self>) -> AnyElement {
        let key = self.shortcut_strokes.join(" ");
        let id = self.shortcut_recording.as_deref().unwrap_or("");
        let replaced = conflicts(cx.global::<Shortcuts>(), id, &key).iter().map(|n| label(n).unwrap_or(n).to_string()).collect::<Vec<_>>();
        div().flex().flex_col().gap(px(6.)).py(px(6.))
            .child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(if is_global(id) {
                tr("按下组合键，回车保存 · Esc 取消 · 退格重录", "Press a shortcut, Enter to save · Esc to cancel · Backspace to edit")
            } else { tr("连续输入最多四组，回车保存 · Esc 取消 · 退格修改", "Record up to four strokes, Enter to save · Esc to cancel · Backspace to edit") }))
            .when(!replaced.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(format!("{}{}", tr("保存后将取消以下快捷键绑定：", "Saving will unbind: "), replaced.join("、")))))
            .child(div().flex().gap(px(8.))
                .when(!key.is_empty(), |d| d.child(crate::settings::link_button("shortcut-save", tr("保存", "Save")).on_click(cx.listener(|w, _, _, cx| w.save_recorded_shortcut(cx)))))
                .child(crate::settings::link_button("shortcut-cancel", tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.cancel_shortcut_recording(cx); cx.notify(); }))))
            .into_any_element()
    }

    /// 快捷键's controls on the page title's line: 全部恢复默认 (once something
    /// is changed) and a compact search field, like a toolbar search.
    pub(crate) fn shortcut_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let customized = cx.try_global::<Shortcuts>().is_some_and(|s| s.custom.keys().any(|k| !is_global(k)));
        div().flex_none().flex().items_center().gap(px(8.))
            .when(customized, |d| d.child(crate::settings::link_button("shortcuts-reset-all", tr("全部恢复默认", "Reset all")).on_click(cx.listener(|w, _, _, cx| w.reset_all_shortcuts(cx)))))
            .child(crate::design::Field::new("shortcuts-search").sized(crate::design::FieldSize::Sm).w(px(200.))
                .child(crate::design::icon("search", 14., crate::design::color::muted_foreground()))
                .child(div().flex_1().min_w_0().child(self.settings_filter.clone())))
            .into_any_element()
    }

    pub(crate) fn shortcut_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.settings_filter.read(cx).query().trim().to_lowercase();
        let customized = cx.try_global::<Shortcuts>().map(|s| s.custom.keys().filter(|k| !is_global(k)).cloned().collect::<Vec<_>>()).unwrap_or_default();
        let mut groups: Vec<Vec<AnyElement>> = (0..GROUPS.len()).map(|_| vec![]).collect();
        for (id, title, key) in rows(cx).into_iter().filter(|(id, _, _)| !is_global(id)) {
            let Some((g, zh, en)) = info(&id) else { continue };
            if !q.is_empty() && ![zh.to_lowercase(), en.to_lowercase(), pretty(&key).to_lowercase(), key.to_lowercase()].iter().any(|s| s.contains(&q)) && !fdl_core::spell::matches(zh, &q) { continue; }
            let recording = self.shortcut_recording.as_ref() == Some(&id);
            let error = self.shortcut_error.as_ref().filter(|(e, _)| *e == id).map(|(_, m)| m.clone());
            let is_custom = customized.contains(&id);
            let (rec, reset, clear) = (id.clone(), id.clone(), id.clone());
            let shown_key = if recording { self.shortcut_strokes.join(" ") } else { key.clone() };
            groups[g].push(div().group("shortcut-row").w_full().px(px(16.)).py(px(7.)).flex().flex_col().gap(px(2.))
                .child(div().w_full().min_h(px(28.)).flex().items_center().gap(px(12.))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.)).child(title))
                    .when(is_custom && !recording, |d| d.child(crate::settings::link_button(SharedString::from(format!("reset-{reset}")), tr("恢复默认", "Reset"))
                        .on_click(cx.listener(move |w, _, _, cx| w.reset_shortcut(&reset, cx)))))
                    .when(!recording && !key.is_empty(), |d| d.child(clear_button(SharedString::from(format!("clear-{clear}"))).on_click(cx.listener(move |w, _, _, cx| w.clear_shortcut(&clear, cx)))))
                    .child(crate::settings::keycap(SharedString::from(id.clone()), &shown_key, recording)
                        .on_click(cx.listener(move |w, _, window, cx| w.start_recording(&rec, window, cx)))))
                .when(recording, |d| d.child(self.shortcut_recorder(cx)))
                .children(error.map(|e| div().text_size(px(12.)).line_height(px(17.)).text_color(Theme::danger()).child(e)))
                .into_any_element());
        }
        let empty = groups.iter().all(|g| g.is_empty());
        let general_error = self.shortcut_error.as_ref().filter(|(id, _)| id.is_empty()).map(|(_, e)| e.clone());
        // The system-wide shortcuts, laid out as the rest: a cleared key is off (not registered).
        let global = global_key();
        let last = key_of(cx, LAST_ID);
        let toggle = key_of(cx, TOGGLE_ID);
        let matches = |zh: &str, en: &str, key: &str| q.is_empty() || [zh.to_lowercase(), en.to_lowercase(), key.to_lowercase()].iter().any(|s| s.contains(&q)) || fdl_core::spell::matches(zh, &q);
        let show_global = cfg!(target_os = "macos") && (matches("快速新建笔记", "Quick note", &pretty(&global)) || matches("打开上次使用的文档", "Open last used document", &pretty(&last)) || matches("显示 / 隐藏 Quiet", "Show / hide Quiet", &pretty(&toggle)));
        let empty = empty && !show_global;
        let global_row = |id: &'static str, n: u32, title: &'static str, key: String, default: &'static str, cx: &mut Context<Self>| {
            let recording = self.shortcut_recording.as_deref() == Some(id);
            // its own failure under it: a refused change, or a key the system wouldn't take
            let error = self.shortcut_error.as_ref().filter(|(e, _)| e == id).map(|(_, e)| e.clone())
                .or_else(|| (!key.is_empty()).then(|| crate::quick_note::hotkey_error(n)).flatten());
            div().group("shortcut-row").w_full().px(px(16.)).py(px(7.)).flex().flex_col().gap(px(2.))
                .child(div().w_full().min_h(px(28.)).flex().items_center().gap(px(12.))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.)).child(title))
                    .when(key != default && !recording, |d| d.child(crate::settings::link_button(SharedString::from(format!("{id}-reset")), tr("恢复默认", "Reset")).on_click(cx.listener(move |w, _, _, cx| w.reset_shortcut(id, cx)))))
                    .when(!recording && !key.is_empty(), |d| d.child(clear_button(SharedString::from(format!("{id}-clear"))).on_click(cx.listener(move |w, _, _, cx| w.clear_shortcut(id, cx)))))
                    .child(crate::settings::keycap(SharedString::from(format!("{id}-key")), &if recording { self.shortcut_strokes.join(" ") } else { key }, recording).on_click(cx.listener(move |w, _, window, cx| w.start_recording(id, window, cx)))))
                .when(recording, |d| d.child(self.shortcut_recorder(cx)))
                .children(error.map(|e| div().text_size(px(12.)).line_height(px(17.)).text_color(Theme::danger()).child(e)))
                .into_any_element()
        };
        let global_group = crate::design::rows::group("shortcuts-global", Some(tr("全局", "Global")), vec![
            global_row("global", 1, tr("快速新建笔记", "Quick note"), global, GLOBAL_DEFAULT, cx),
            global_row(LAST_ID, 2, tr("打开上次使用的文档", "Open last used document"), last, LAST_DEFAULT, cx),
            // #408: brings Quiet to the front, or hides it when it is in front; no key by default.
            global_row(TOGGLE_ID, 3, tr("显示 / 隐藏 Quiet", "Show / hide Quiet"), toggle, TOGGLE_DEFAULT, cx),
        ]);
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .children(general_error.map(|e| div().px(px(4.)).text_size(px(12.)).line_height(px(18.)).text_color(Theme::danger()).child(e)))
            .when(show_global, |d| d.child(global_group))
            .when(empty, |d| d.child(div().py(px(40.)).flex().justify_center().text_size(px(13.)).text_color(Theme::text_caption()).child(tr("没有匹配的快捷键", "No matching shortcuts"))))
            .children(groups.into_iter().enumerate().filter(|(_, rows)| !rows.is_empty()).map(|(g, rows)| crate::design::rows::group(("shortcuts-group", g), Some(tr(GROUPS[g].0, GROUPS[g].1)), rows)))
            .into_any_element()
    }
}
