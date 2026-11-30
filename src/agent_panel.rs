//! Quiet in an agent's side panel (Codex's MCP App, integrations/codex/PANEL.md): what the app
//! tells the agent's thread through the page's `window.quietHost` (a draft in the composer, its
//! quote a titled item the host shows as one removable label; the model context: the document
//! that is open, under its own label) and the page's way back in,
//! `window.quietPanel` (open a document a tool result names, follow the host's theme). Anywhere
//! but the panel there is no host: every call is a no-op and `available()` is false, so the
//! desktop draws nothing of this.

use crate::app::Workspace;
use crate::editor::core::Core;
use crate::settings::{Lang, tr};
use gpui::*;

/// A quote put in the composer is cut here.
const QUOTE_CHARS: usize = 1200;

/// Whether a host answered the page's `ui/initialize` (wasm in the panel only).
pub fn available() -> bool { host::call("available", None).is_some_and(|v| v) }
/// Into the composer, not sent: the user reads it and sends it. False when the host can't.
pub fn draft(blocks: &[Block]) -> bool { host::call("draft", Some(&blocks_json(blocks))).is_some_and(|v| v) }
/// Into the thread, sent.
#[allow(dead_code)]
pub fn send(blocks: &[Block]) -> bool { host::call("send", Some(&blocks_json(blocks))).is_some_and(|v| v) }
/// What the model sees of the panel, under the block's title; each call replaces the last.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn context(b: &Block) { host::call("context", Some(&blocks_json(std::slice::from_ref(b)))); }

/// A text content block of `ui/message` or `ui/update-model-context`. A titled one is an item of
/// its own (OpenAI's `openai/title`): one label in the composer, removed as a whole; untitled text
/// is the message's own words.
#[derive(Clone, Debug, PartialEq)]
pub struct Block { pub title: Option<String>, pub text: String }

/// `[{ text, title? }]`, for the page (panel.html turns titles into `_meta`).
fn blocks_json(blocks: &[Block]) -> String {
    serde_json::Value::Array(blocks.iter().map(|b| match &b.title { Some(t) => serde_json::json!({ "text": b.text, "title": t }), None => serde_json::json!({ "text": b.text }) }).collect()).to_string()
}
/// Show `target` (`DOC#REF`, as the CLI names it) in the desktop app (`open_in_quiet`).
pub fn open_app(target: &str) { host::call("openApp", Some(target)); }
/// The page embeds the app (`window.QUIET_MD_EMBED`): an agent's panel.
pub fn embedded() -> bool {
    #[cfg(target_family = "wasm")] { crate::web::embedded() }
    #[cfg(not(target_family = "wasm"))] { false }
}

#[cfg(target_family = "wasm")]
mod host {
    use wasm_bindgen::{JsCast, JsValue};
    /// `window.quietHost[name](arg)`, its answer as a bool; None when there is no such function.
    pub fn call(name: &str, arg: Option<&str>) -> Option<bool> {
        let w = web_sys::window()?;
        let h = js_sys::Reflect::get(&w, &"quietHost".into()).ok().filter(|v| v.is_object())?;
        let f: js_sys::Function = js_sys::Reflect::get(&h, &name.into()).ok()?.dyn_into().ok()?;
        let r = match arg { Some(a) => f.call1(&h, &JsValue::from_str(a)), None => f.call0(&h) };
        r.map_err(|e| log::warn!("quietHost.{name}: {e:?}")).ok().map(|v| v.is_truthy())
    }
}
#[cfg(not(target_family = "wasm"))]
mod host {
    pub fn call(_: &str, _: Option<&str>) -> Option<bool> { None }
}

/// The open document as the agent names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub title: String,
    /// Its path as the `quiet` CLI takes it: the top-level folder's name, then the path in it
    /// without the extension (`工作/周报`).
    pub path: String,
}

/// What is selected: its text and the refs of the blocks it is in (`#3~k7f2`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    pub text: String,
    pub refs: Vec<String>,
}

/// The selection of `core`: text in the page (not the title), else whole blocks; None when nothing is.
pub fn picked(core: &Core) -> Option<Picked> {
    let blocks = core.selected_blocks();
    let text = if core.block_sel.is_some() {
        let items = fdl_core::block_ref::items(&core.doc);
        blocks.iter().filter_map(|id| items.iter().find(|it| it.block.id == *id).map(|it| fdl_core::block_ref::text_of(it.block))).collect::<Vec<_>>().join("\n")
    } else if core.sel.is_collapsed() { return None } else { core.selected_text() };
    let refs: Vec<String> = blocks.iter().filter_map(|id| fdl_core::block_ref::pin_of(&core.doc, *id)).collect();
    if text.trim().is_empty() && refs.is_empty() { return None }
    Some(Picked { text, refs })
}

/// `path` in top-level folder `top`, as the CLI names it (session.rs `full_path`, the extension off:
/// the CLI finds a document by its path without it).
pub fn cli_path(top: &str, rel: &str) -> String {
    let rel = rel.trim_matches('/');
    let rel = match rel.rsplit_once('.') { Some((stem, ext)) if !ext.contains('/') && !stem.is_empty() && !stem.ends_with('/') => stem, _ => rel };
    if top.is_empty() { rel.to_string() } else if rel.is_empty() { top.to_string() } else { format!("{top}/{rel}") }
}

/// The document `id` of `ws`, named.
pub fn doc_of(ws: &Workspace, id: &str) -> Option<Doc> {
    let e = ws.entries.iter().find(|e| e.id == id && e.meta.folder.is_none())?;
    let top = ws.store.top_path(&e.top).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    Some(Doc { title: crate::settings::display_title(&e.title), path: cli_path(&top, &e.meta.rel) })
}

/// Where a quote is: `工作/周报#3~k7f2`, more blocks after `、`.
fn place(path: &str, refs: &[String]) -> String {
    match refs { [] => path.to_string(), [one] => format!("{path}{one}"), [first, rest @ ..] => format!("{path}{first}、{}", rest.join("、")) }
}

/// At most `n` characters of `s`, `…` when cut.
fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) { Some((i, _)) => format!("{}…", &s[..i]), None => s.to_string() }
}

/// `s` as a Markdown blockquote.
fn quote(s: &str) -> String { s.trim_end().lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n") }

/// `localized_format!` in language `l` (the tests pick one).
macro_rules! say {
    ($l:expr, $zh:literal, $en:literal $(, $arg:expr)* $(,)?) => { crate::settings::localized($l, $zh, || format!($zh $(, $arg)*), || format!($en $(, $arg)*)) };
}

/// The quote's label: `Quiet · 周报 #3` (block numbers, without their fingerprints).
fn label(doc: &Doc, p: &Picked) -> String {
    let refs: Vec<&str> = p.refs.iter().map(|r| r.split('~').next().unwrap_or(r)).collect();
    if refs.is_empty() { format!("Quiet · {}", doc.title) } else { format!("Quiet · {} {}", doc.title, refs.join(" ")) }
}

/// The selection as one titled item: the quote and where it is.
fn quoted(l: Lang, doc: &Doc, p: &Picked) -> Block {
    let (at, q) = (place(&doc.path, &p.refs), quote(&cut(&p.text, QUOTE_CHARS)));
    Block { title: Some(label(doc, p)), text: say!(l, "《{}》中的这段：\n\n{}\n\n位置：{}", "This passage of “{}”:\n\n{}\n\nLocation: {}", doc.title, q, at) }
}

/// 问 Codex: the quote alone, for the user to ask about.
pub fn ask_blocks(doc: &Doc, p: &Picked) -> Vec<Block> { ask_in(crate::settings::lang(), doc, p) }
fn ask_in(l: Lang, doc: &Doc, p: &Picked) -> Vec<Block> { vec![quoted(l, doc, p)] }

/// 批注: the quote, then the note as the user's own words, an instruction for the agent to carry
/// out with the CLI.
pub fn note_blocks(doc: &Doc, p: &Picked, note: &str) -> Vec<Block> { note_in(crate::settings::lang(), doc, p, note) }
fn note_in(l: Lang, doc: &Doc, p: &Picked, note: &str) -> Vec<Block> {
    let at = place(&doc.path, &p.refs);
    vec![quoted(l, doc, p), Block { title: None, text: say!(l, "在 {} 处：{}（用 quiet CLI 定位并修改）", "At {}: {} (Use the quiet CLI to find it and make the change.)", at, note.trim()) }]
}

/// The model context: which document is open, under a label naming it. Not the selection: that
/// goes with 问 Codex / 批注, as the user picks it.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn context_block(doc: Option<&Doc>) -> Block { context_in(crate::settings::lang(), doc) }
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
fn context_in(l: Lang, doc: Option<&Doc>) -> Block {
    match doc {
        None => Block { title: Some("Quiet".into()), text: say!(l, "Quiet：没有打开文档", "Quiet: no document open") },
        Some(doc) => Block { title: Some(say!(l, "Quiet：{}", "Quiet: {}", doc.title)), text: say!(l, "正在 Quiet 里看《{}》\n文档（quiet CLI 路径）：{}", "Open in Quiet: “{}”\nDocument (quiet CLI path): {}", doc.title, doc.path) },
    }
}

/// The Workspace that shows `editor`, and the document in it, then `f` (after the current update:
/// the editor's handlers run inside its window's).
pub fn with_doc(editor: Entity<crate::editor::view::Editor>, cx: &mut App, f: impl FnOnce(Doc, &mut App) + 'static) {
    cx.defer(move |cx| {
        let doc = cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).find_map(|h| {
            let ws = h.read(cx).ok()?;
            if ws.editor.as_ref() != Some(&editor) { return None }
            doc_of(ws, ws.current.as_deref()?)
        });
        if let Some(d) = doc { f(d, cx) }
    });
}

// ---- the selection toolbar's two buttons and 批注's box (editor/overlays.rs, the gallery)

/// 问 Codex.
pub fn ask_button(id: impl Into<ElementId>) -> crate::design::Button {
    use crate::ui::TipExt;
    crate::design::Button::ghost(id).sized(crate::design::ButtonSize::Sm).editor_icon("ask-agent").tip_above(tr("问 Codex", "Ask Codex"), None)
}

/// 批注.
pub fn note_button(id: impl Into<ElementId>) -> crate::design::Button {
    use crate::ui::TipExt;
    crate::design::Button::ghost(id).sized(crate::design::ButtonSize::Sm).editor_icon("comment").tip_above(tr("批注", "Comment"), None)
}

pub const NOTE_W: f32 = 320.;

/// 批注's box: the quote on a line, the field (Enter puts the instruction in the composer, Esc
/// cancels), 取消 / 放入输入框.
pub fn note_box(id: &'static str, quote_text: &str, field: impl IntoElement, can_send: bool,
    on_send: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> crate::design::Popover {
    use crate::design::{Button, ButtonSize, Popover, color};
    use gpui::prelude::FluentBuilder;
    let line = cut(quote_text.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), 60);
    Popover::new(id).p(px(12.)).w(px(NOTE_W)).flex().flex_col().gap(px(8.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(div().flex().items_center().gap(px(6.)).min_w_0()
            .child(div().flex_none().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(color::border()))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(12.)).text_color(color::muted_foreground()).child(line)))
        .child(field)
        .child(div().flex().items_center().justify_end().gap(px(8.))
            .child(Button::ghost((id, 0usize)).sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(on_cancel))
            .child(Button::primary((id, 1usize)).sized(ButtonSize::Sm).label(tr("放入输入框", "Put in composer")).disabled(!can_send).when(can_send, |b| b.on_click(on_send))))
}

/// A 数据表 in the panel: the browser has no SQLite, so the table opens in the desktop app.
pub fn table_fallback() -> Div {
    use crate::design::{Button, ButtonSize, color};
    use gpui::prelude::FluentBuilder;
    div().flex().flex_col().items_center().gap(px(12.)).p(px(24.))
        .child(div().text_size(px(14.)).text_color(color::muted_foreground()).child(tr("数据表在这里还打不开", "Data tables don't open here yet")))
        .when(available(), |d| d.child(Button::outline("table-open-app").sized(ButtonSize::Sm).label(tr("在 Quiet 中打开", "Open in Quiet"))
            .on_click(|_, _, _| if let Some(p) = current_path() { open_app(&p) })))
}

// ---- the loop (wasm)

#[cfg(target_family = "wasm")]
thread_local! {
    /// Documents the page asked to open (`quietPanel.open`), waiting for the window.
    static OPEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
    /// The host's theme (`quietPanel.theme`), waiting.
    static THEME: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// The open document's path, for 在 Quiet 中打开.
    static CURRENT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The open document's path (`工作/周报`) as the last look saw it.
pub fn current_path() -> Option<String> {
    #[cfg(target_family = "wasm")] { CURRENT.with(|c| c.borrow().clone()) }
    #[cfg(not(target_family = "wasm"))] { None }
}

/// In the panel: `window.quietPanel`, and a look every 350 ms that opens what the page asked for
/// and, every other time, tells the host what is open and selected when that changed.
#[cfg(target_family = "wasm")]
pub fn start(cx: &mut App) {
    use wasm_bindgen::prelude::*;
    let Some(w) = web_sys::window() else { return };
    let panel = js_sys::Object::new();
    let open = Closure::<dyn Fn(JsValue)>::new(|t: JsValue| if let Some(t) = t.as_string() { OPEN.with(|o| o.borrow_mut().push(t)) });
    let theme = Closure::<dyn Fn(JsValue)>::new(|t: JsValue| if let Some(t) = t.as_string() { THEME.with(|o| *o.borrow_mut() = Some(t)) });
    let _ = js_sys::Reflect::set(&panel, &"open".into(), open.as_ref());
    let _ = js_sys::Reflect::set(&panel, &"theme".into(), theme.as_ref());
    let _ = js_sys::Reflect::set(&w, &"quietPanel".into(), &panel);
    open.forget();
    theme.forget();
    cx.spawn(async |cx| {
        let (mut last, mut tick) = (None::<Block>, 0u32);
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
            tick += 1;
            cx.update(|cx| {
                take_asks(cx);
                if tick % 2 == 0 && available() {
                    let now = look(cx);
                    if last.as_ref() != Some(&now) { context(&now); last = Some(now); }
                }
            });
        }
    }).detach();
}

/// The front window's Workspace.
#[cfg(target_family = "wasm")]
fn front(cx: &App) -> Option<WindowHandle<Workspace>> {
    cx.active_window().and_then(|w| w.downcast::<Workspace>()).or_else(|| cx.windows().into_iter().find_map(|w| w.downcast::<Workspace>()))
}

/// The context as it is now.
#[cfg(target_family = "wasm")]
fn look(cx: &App) -> Block {
    let Some(ws) = front(cx).and_then(|h| h.read(cx).ok()) else { return context_block(None) };
    let doc = ws.current.as_deref().and_then(|id| doc_of(ws, id));
    CURRENT.with(|c| *c.borrow_mut() = doc.as_ref().map(|d| d.path.clone()));
    context_block(doc.as_ref())
}

/// What the page asked for: documents to open (once the library is listed) and the theme.
#[cfg(target_family = "wasm")]
fn take_asks(cx: &mut App) {
    let Some(h) = front(cx) else { return };
    if let Some(t) = THEME.with(|t| t.borrow_mut().take()) {
        let to = if t == "dark" { "dark" } else { "light" };
        let _ = h.update(cx, |ws, _, cx| if crate::settings::prefs().appearance != to { ws.set_pref(|p| p.appearance = to.into(), cx) });
    }
    if OPEN.with(|o| o.borrow().is_empty()) || h.read(cx).map_or(true, |ws| ws.store.loading()) { return }
    for t in OPEN.with(|o| std::mem::take(&mut *o.borrow_mut())) {
        let _ = h.update(cx, |ws, window, cx| match link_for(ws, &t) {
            Some(url) => ws.open_link(&url, window, cx),
            None => { ws.show_toast_kind(crate::ui::ToastKind::Error, tr("找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "Document not found: it may have been moved or deleted, or its folder isn't in the sidebar"), cx); cx.notify(); }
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
    Some(Target::Doc { top, doc: id, block: block.filter(|b| fdl_core::block_ref::parse(b).is_some()) }.to_url())
}

/// The one document (id, top key, path in its top, title) at `spec`: its top-level folder first
/// (by key, else name), then the path, the path without its extension, the title or file name.
/// A spec whose first part names no top-level folder is looked for in all of them.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
fn find_doc<'a>(docs: impl Iterator<Item = (&'a str, &'a str, &'a str, &'a str)> + Clone, tops: &[(String, String)], spec: &str) -> Option<String> {
    let s = spec.trim().trim_start_matches("./").trim_matches('/');
    if s.is_empty() { return None }
    if let Some((id, ..)) = docs.clone().find(|d| d.0 == s) { return Some(id.to_string()) }
    let (first, rest) = s.split_once('/').unwrap_or((s, ""));
    let top = tops.iter().find(|t| t.0 == first).or_else(|| tops.iter().find(|t| t.1.to_lowercase() == first.to_lowercase()));
    let stem = |rel: &str| rel.rsplit_once('.').map_or(rel.to_string(), |(a, _)| a.to_string());
    let pick = |want: &str, top: Option<&str>| -> Option<String> {
        let in_top = docs.clone().filter(|d| top.is_none_or(|t| d.1 == t));
        for test in [&(|d: &(&str, &str, &str, &str)| d.2 == want) as &dyn Fn(&(&str, &str, &str, &str)) -> bool,
            &|d| stem(d.2) == want, &|d| d.3 == want || stem(d.2.rsplit('/').next().unwrap_or("")) == want] {
            let hits: Vec<_> = in_top.clone().filter(|d| test(d)).collect();
            if hits.len() == 1 { return Some(hits[0].0.to_string()) }
            if hits.len() > 1 { return None }
        }
        None
    };
    match top { Some(t) if !rest.is_empty() => pick(rest, Some(&t.0)), _ => pick(s, None) }
}

#[cfg(test)]
mod tests {
    use super::{Block, Doc, Lang, Picked, ask_in, cli_path, context_in, cut, find_doc, note_in};

    #[test]
    fn paths_are_the_clis() {
        assert_eq!(cli_path("工作", "周报.xml"), "工作/周报");
        assert_eq!(cli_path("工作", "/项目/方案/方案.md"), "工作/项目/方案/方案");
        assert_eq!(cli_path("工作", "v1.2/说明"), "工作/v1.2/说明");
        assert_eq!(cli_path("", "a.xml"), "a");
    }

    #[test]
    fn documents_are_found_as_the_cli_finds_them() {
        let docs = [("d1", "k1", "周报.xml", "周报"), ("d2", "k1", "项目/方案.md", "方案"), ("d3", "k2", "周报.xml", "周报"), ("d4", "k2", "随笔.xml", "春天")];
        let tops = [("k1".to_string(), "工作".to_string()), ("k2".to_string(), "生活".to_string())];
        let find = |s| find_doc(docs.iter().copied(), &tops, s);
        assert_eq!(find("工作/周报").as_deref(), Some("d1"));
        assert_eq!(find("生活/周报.xml").as_deref(), Some("d3"));
        assert_eq!(find("k2/周报").as_deref(), Some("d3"));
        assert_eq!(find("工作/项目/方案").as_deref(), Some("d2"));
        assert_eq!(find("方案").as_deref(), Some("d2"));
        assert_eq!(find("春天").as_deref(), Some("d4"));
        assert_eq!(find("d4").as_deref(), Some("d4"));
        assert_eq!(find("周报"), None, "in two top-level folders");
        assert_eq!(find("工作/没有"), None);
    }

    #[test]
    fn what_the_composer_gets() {
        let doc = Doc { title: "周报".into(), path: "工作/周报".into() };
        let p = Picked { text: "第一行\n\n第二行".into(), refs: vec!["#3~k7f2".into()] };
        let ask = ask_in(Lang::Zh, &doc, &p);
        assert_eq!(ask, vec![Block { title: Some("Quiet · 周报 #3".into()), text: "《周报》中的这段：\n\n> 第一行\n>\n> 第二行\n\n位置：工作/周报#3~k7f2".into() }]);
        let note = note_in(Lang::Zh, &doc, &p, " 改成被动语态 ");
        assert_eq!(note[0], ask[0], "the quote is the label, not the note's text");
        assert_eq!(note[1], Block { title: None, text: "在 工作/周报#3~k7f2 处：改成被动语态（用 quiet CLI 定位并修改）".into() });
        let two = Picked { text: "x".into(), refs: vec!["#3~k7f2".into(), "#4~abcd".into()] };
        assert_eq!(ask_in(Lang::Zh, &doc, &two)[0].title.as_deref(), Some("Quiet · 周报 #3 #4"));
        assert!(note_in(Lang::Zh, &doc, &two, "n")[1].text.starts_with("在 工作/周报#3~k7f2、#4~abcd 处：n"));
        let c = context_in(Lang::Zh, Some(&doc));
        assert_eq!(c.title.as_deref(), Some("Quiet：周报"));
        assert_eq!(c.text, "正在 Quiet 里看《周报》\n文档（quiet CLI 路径）：工作/周报");
        assert_eq!(context_in(Lang::En, Some(&doc)).title.as_deref(), Some("Quiet: 周报"));
        assert_eq!(super::blocks_json(&note), r#"[{"text":"《周报》中的这段：\n\n> 第一行\n>\n> 第二行\n\n位置：工作/周报#3~k7f2","title":"Quiet · 周报 #3"},{"text":"在 工作/周报#3~k7f2 处：改成被动语态（用 quiet CLI 定位并修改）"}]"#);
        assert_eq!(cut(&"字".repeat(5), 3), "字字字…");
    }
}
