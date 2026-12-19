//! The window's side of `agent_panel` (its `impl Workspace`): moved here from src/agent_panel.rs,
//! which keeps the feature's own types and logic.
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]
use crate::app::Workspace;
use crate::agent_panel::*;
use crate::agent_context::*;
#[cfg_attr(not(target_family = "wasm"), allow(unused_imports))]
use gpui::*;

/// The document `id` of `ws`, named.
pub fn doc_of(ws: &Workspace, id: &str) -> Option<Doc> {
    let e = ws.entries.iter().find(|e| e.id == id && e.meta.folder.is_none())?;
    let top = ws.store.top_path(&e.top).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    Some(Doc { title: crate::l10n::display_title(&e.title), path: cli_path(&top, &e.meta.rel) })
}

/// In the panel: `window.quietPanel`, and a look every 350 ms that opens what the page asked for
/// and tells the host what is open and selected when that changed.
#[cfg(target_family = "wasm")]
pub fn start(cx: &mut App) {
    use wasm_bindgen::prelude::*;
    let Some(w) = web_sys::window() else { return };
    let panel = js_sys::Object::new();
    let open = Closure::<dyn Fn(JsValue)>::new(|t: JsValue| if let Some(t) = t.as_string() { TO_OPEN.with(|o| o.borrow_mut().push(t)) });
    let theme = Closure::<dyn Fn(JsValue)>::new(|t: JsValue| if let Some(t) = t.as_string() { THEME.with(|o| *o.borrow_mut() = Some(t)) });
    let _ = js_sys::Reflect::set(&panel, &"open".into(), open.as_ref());
    let _ = js_sys::Reflect::set(&panel, &"theme".into(), theme.as_ref());
    let _ = js_sys::Reflect::set(&w, &"quietPanel".into(), &panel);
    open.forget();
    theme.forget();
    // every key, before the focused view takes it (`keyed`)
    cx.intercept_keystrokes(|ev, _, cx| keyed(&ev.keystroke, cx)).detach();
    cx.spawn(async |cx| {
        let mut last = None::<Vec<Block>>;
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
            cx.update(|cx| {
                take_asks(cx);
                if !available() { return }
                let now = look(cx);
                if last.as_ref() != Some(&now) { context(&now); last = Some(now); }
            });
        }
    }).detach();
}

/// The front window's Workspace.
#[cfg(target_family = "wasm")]
fn front(cx: &App) -> Option<WindowHandle<Workspace>> {
    cx.active_window().and_then(|w| w.downcast::<Workspace>()).or_else(|| cx.windows().into_iter().find_map(|w| w.downcast::<Workspace>()))
}

/// The context as it is now: the open document, then what is attached (taking in the selection
/// now, and marking the passages in the page).
#[cfg(target_family = "wasm")]
fn look(cx: &mut App) -> Vec<Block> {
    let Some(h) = front(cx) else { return vec![context_block(None)] };
    h.update(cx, |ws, window, cx| {
        let doc = ws.current.as_deref().and_then(|id| doc_of(ws, id));
        let mut blocks = vec![context_block(doc.as_ref())];
        let Some(editor) = ws.editor.clone() else { ATTACHED.with(|a| a.borrow_mut().clear()); return blocks };
        // the user gone to the host's composer to write (the page without the focus, and no press
        // or key in it since): what is attached stays as it was
        let g = GESTURE.with(|g| g.get());
        let away = !window.is_window_active() && SEEN.with(|s| s.replace(g.n)) == g.n;
        if window.is_window_active() { SEEN.with(|s| s.set(g.n)) }
        if live_on() && away {
            ATTACHED.with(|a| blocks.extend(a.borrow().all().map(|p| p.block.clone())));
        } else if live_on() {
            let now = doc.as_ref().and_then(|d| editor.read(cx).live_pick(d, window, cx));
            let changed = ATTACHED.with(|a| a.borrow_mut().see(now, g));
            // the passages marked in the page, as they are now (the bar can let one go)
            let marks = doc.as_ref().map(|d| marks(&d.path)).unwrap_or_default();
            if editor.read(cx).attached != marks { editor.update(cx, |e, cx| { e.attached = marks; cx.notify() }); }
            if changed {
                window.refresh();
                // the first time: what happens, once (设置 says how to turn it off)
                if !crate::prefs::prefs().live_context_hinted && ATTACHED.with(|a| !a.borrow().is_empty()) {
                    ws.set_pref(|p| p.live_context_hinted = true, cx);
                    let l = crate::l10n::lang();
                    ws.show_toast_kind(crate::ui::ToastKind::Info, &crate::l10n::localized(l, "划选的内容会自动作为上下文给 {}", || format!("划选的内容会自动作为上下文给 {}", host_name()), || format!("What you select goes to {} as context", host_name())), cx);
                }
            }
            ATTACHED.with(|a| blocks.extend(a.borrow().all().map(|p| p.block.clone())));
        } else if ATTACHED.with(|a| a.borrow_mut().clear()) {
            editor.update(cx, |e, cx| { e.attached.clear(); cx.notify() });
        }
        blocks
    }).unwrap_or_else(|_| vec![context_block(None)])
}

/// What the page asked for: documents to open (once the library is listed) and the theme.
#[cfg(target_family = "wasm")]
fn take_asks(cx: &mut App) {
    let Some(h) = front(cx) else { return };
    if let Some(t) = THEME.with(|t| t.borrow_mut().take()) {
        let to = if t == "dark" { "dark" } else { "light" };
        let _ = h.update(cx, |ws, _, cx| if crate::prefs::prefs().appearance != to { ws.set_pref(|p| p.appearance = to.into(), cx) });
    }
    if TO_OPEN.with(|o| o.borrow().is_empty()) || h.read(cx).map_or(true, |ws| ws.store.loading()) { return }
    for t in TO_OPEN.with(|o| std::mem::take(&mut *o.borrow_mut())) {
        let _ = h.update(cx, |ws, window, cx| match link_for(ws, &t) {
            Some(url) => ws.open_link(&url, window, cx),
            None => { ws.show_toast_kind(crate::ui::ToastKind::Error, crate::l10n::tr("找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "Document not found: it may have been moved or deleted, or its folder isn't in the sidebar"), cx); cx.notify(); }
        });
    }
}

/// `target` as a `quietmd://` link: one already, or a document path as the CLI takes it
/// (`工作/周报`, `工作/周报.xml#3~k7f2`, a title), resolved the way session.rs `find_entry` does.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn link_for(ws: &Workspace, target: &str) -> Option<String> {
    use fdl_core::app_url::{SCHEME, Target};
    let t = target.trim();
    if t.get(..SCHEME.len() + 3).is_some_and(|s| s.eq_ignore_ascii_case(&format!("{SCHEME}://"))) { return Some(t.to_string()) }
    let (path, block) = match t.split_once('#') { Some((p, b)) => (p, Some(format!("#{b}"))), None => (t, None) };
    let tops: Vec<(String, String)> = ws.entries.iter().map(|e| e.top.clone()).collect::<std::collections::BTreeSet<_>>().into_iter()
        .map(|k| { let n = ws.store.top_path(&k).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default(); (k, n) }).collect();
    let id = find_doc(ws.entries.iter().filter(|e| e.meta.folder.is_none()).map(|e| (e.id.as_str(), e.top.as_str(), e.meta.rel.as_str(), e.title.as_str())), &tops, path)?;
    let top = ws.entries.iter().find(|e| e.id == id).map(|e| e.top.clone());
    Some(Target::Doc { top, doc: id, block: block.filter(|b| fdl_core::block_ref::parse(b).is_some()), comment: None, element: None }.to_url())
}
