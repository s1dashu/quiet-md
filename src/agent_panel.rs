//! Quiet in an agent's side panel (Codex's MCP App, integrations/codex/PANEL.md): what the app
//! tells the agent's thread through the page's `window.quietHost` — the model context: the document
//! that is open, then what the user selected, each under its own label — and the page's way back in,
//! `window.quietPanel` (open a document a tool result names, follow the host's theme). Anywhere
//! but the panel there is no host: every call is a no-op and `available()` is false, so the
//! desktop draws nothing of this.
//!
//! What is selected goes along as it is selected (2026-12-14, no button to press): text, a 数据表's
//! cells, rows or columns, a 画板's elements. A plain selection replaces what went before; one made
//! with ⌘ (Ctrl elsewhere) held adds to it, in order; a click elsewhere or Esc lets it all go.
//! Codex shows the context as a tag on its composer; Claude shows nothing, so the panel says what
//! is attached at its foot (`attached_bar`). 设置 › 编辑 › 划选自动作为上下文 turns it off.

// The desktop has no host: what reads the selection runs only in the web build's loop (`start`).
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]

use crate::agent_context::*;
#[cfg(test)]
use crate::l10n::Lang;
use gpui::*;

/// Whether a host answered the page's `ui/initialize` (wasm in the panel only).
pub fn available() -> bool { host::call("available", None).is_some_and(|v| v) }
/// What the model sees of the panel, each block under its title; each call replaces the last.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn context(blocks: &[Block]) { host::call("context", Some(&blocks_json(blocks))); }

/// `[{ text, title? }]`, for the page (panel.html turns titles into `_meta`).
fn blocks_json(blocks: &[Block]) -> String {
    serde_json::Value::Array(blocks.iter().map(|b| match &b.title { Some(t) => serde_json::json!({ "text": b.text, "title": t }), None => serde_json::json!({ "text": b.text }) }).collect()).to_string()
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
pub(crate) mod host {
    pub fn call(_: &str, _: Option<&str>) -> Option<bool> { None }
}

/// What is attached: the passages kept by ⌘-selecting, in order, then the selection now. A press
/// starts a gesture (`Gesture`): what is selected after it replaces the selection now (a drag
/// growing, a word picked), and the gesture decides what becomes of the passages before it.
#[derive(Default, Debug)]
pub struct Attached { pub kept: Vec<Passage>, pub live: Option<Passage>, gesture: u64 }

/// A press or a key: its number (one more each time), whether ⌘ (Ctrl) was held, and whether it
/// was Esc (what is selected after it is not taken: the editor makes Esc select the block).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gesture { pub n: u64, pub adding: bool, pub escaped: bool }

impl Attached {
    /// Every passage, in order.
    pub fn all(&self) -> impl Iterator<Item = &Passage> { self.kept.iter().chain(self.live.iter()) }
    pub fn len(&self) -> usize { self.kept.len() + usize::from(self.live.is_some()) }
    pub fn is_empty(&self) -> bool { self.len() == 0 }

    /// What is selected now (`now`), after press `g`; true when what is attached changed.
    pub fn see(&mut self, now: Option<Passage>, g: Gesture) -> bool {
        if g.escaped { self.gesture = g.n; return self.clear() }
        let fresh = g.n != self.gesture;
        self.gesture = g.n;
        let same = self.live.as_ref().map(|l| &l.key) == now.as_ref().map(|p| &p.key);
        if same && !(fresh && !g.adding && !self.kept.is_empty()) { return false }
        if fresh {
            if g.adding { if let Some(l) = self.live.take() && !self.kept.iter().any(|k| k.key == l.key) { self.kept.push(l) } }
            else { self.kept.clear() }
        }
        match now {
            Some(p) => { self.kept.retain(|k| k.key != p.key); self.live = Some(p) }
            // nothing selected: a ⌘-click keeps what was; anything else lets it go
            None if g.adding => self.live = None,
            None => { self.kept.clear(); self.live = None }
        }
        true
    }

    /// Esc, or 清除: nothing attached.
    pub fn clear(&mut self) -> bool { let had = !self.is_empty(); self.kept.clear(); self.live = None; had }

    /// One passage let go (the bar's ×).
    pub fn remove(&mut self, key: &str) -> bool {
        let n = self.len();
        self.kept.retain(|k| k.key != key);
        if self.live.as_ref().is_some_and(|l| l.key == key) { self.live = None }
        n != self.len()
    }
}

thread_local! {
    pub(crate) static ATTACHED: std::cell::RefCell<Attached> = std::cell::RefCell::new(Attached::default());
    pub(crate) static GESTURE: std::cell::Cell<Gesture> = const { std::cell::Cell::new(Gesture { n: 0, adding: false, escaped: false }) };
    /// The bar at the panel's foot shows the list (Claude).
    static OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The gesture the loop last looked at (`look`).
    pub(crate) static SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Where the bar is: a press on it is no gesture.
    static BAR_AT: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}

/// A press in the window: a new gesture, adding when ⌘ (Ctrl) is held.
pub fn pressed(m: &Modifiers, cx: &App) { let adding = m.secondary(cx); GESTURE.with(|g| g.set(Gesture { n: g.get().n + 1, adding, escaped: false })) }

/// A key in the window: Esc lets it all go; a key without ⌘ (Ctrl) is a new gesture (Shift and the
/// arrows select anew); a shortcut (⌘C) changes nothing.
pub fn keyed(k: &Keystroke, cx: &App) {
    let escaped = k.key == "escape";
    if !escaped && (k.modifiers.secondary(cx) || k.modifiers.alt) { return }
    GESTURE.with(|g| g.set(Gesture { n: g.get().n + 1, adding: false, escaped }))
}

/// Whether selections go along (设置 › 编辑 › 划选自动作为上下文, on by default).
pub fn live_on() -> bool { crate::prefs::prefs().live_context }

/// The selections marked in the page of `editor` (`doc`): the passages with a place there but the
/// selection now (the editor draws that one).
pub fn marks(doc: &str) -> Vec<fdl_core::editor::core::Selection> {
    let prefix = format!("t:{doc}:");
    ATTACHED.with(|a| a.borrow().kept.iter().filter(|p| p.key.starts_with(&prefix)).filter_map(|p| p.mark).collect())
}

/// 设置 › 编辑 › 划选自动作为上下文, in an agent's panel only (None elsewhere): its name and what it
/// says (`mac`: ⌘ to add, else Ctrl). The selection is the context (2026-12-14); this turns it off.
pub fn live_context_setting(mac: bool) -> Option<(SharedString, SharedString)> {
    if !crate::platform::embedded() { return None }
    let host = host_name();
    let key = if mac { "⌘" } else { "Ctrl" };
    Some((crate::l10n::tr("划选自动作为上下文", "Selection as context").into(), crate::localized_format!("选中的文字、表格和画板内容会自动交给 {}，按住 {} 再选可以附上多段。关闭后 {} 只知道打开的是哪篇文档。", "What you select in text, tables and boards goes to {} as context; hold {} to add more. When off, {} only knows which document is open.", host, key, host).into()))
}

/// Who answers the page: Claude's MCP Apps host, else Codex (the panel's first host).
pub fn host_name() -> &'static str { if host::call("isClaude", None).is_some_and(|v| v) { "Claude" } else { "Codex" } }

/// 已附给 Claude：N 段, at the panel's foot when Claude is the host (Codex shows the context on its
/// composer): a click lists them, each with × to let it go, and 全部清除. With it, unseen, what
/// watches the presses (`pressed`) wherever they land in the window; keys are watched from `start`.
pub fn attached_bar(window: &Window) -> Option<AnyElement> {
    if !crate::platform::embedded() { return None }
    let watch = canvas(|_, _, _| (), |_, _, window, _| window.on_mouse_event(|ev: &MouseDownEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && !BAR_AT.with(|b| b.get()).is_some_and(|b| b.contains(&ev.position)) { pressed(&ev.modifiers, cx) }
    }))
        .absolute().size_0();
    let n = ATTACHED.with(|a| a.borrow().len());
    if n == 0 || host_name() != "Claude" { OPEN.with(|o| o.set(false)); BAR_AT.with(|b| b.set(None)); return Some(watch.into_any_element()) }
    let items = ATTACHED.with(|a| a.borrow().all().map(|p| (p.key.clone(), p.block.title.clone().unwrap_or_default())).collect::<Vec<_>>());
    let act = std::rc::Rc::new(|act: BarAct, cx: &mut App| {
        let changed = match act {
            BarAct::Toggle => { OPEN.with(|o| o.set(!o.get())); true }
            BarAct::Remove(k) => ATTACHED.with(|a| a.borrow_mut().remove(&k)),
            BarAct::Clear => { OPEN.with(|o| o.set(false)); ATTACHED.with(|a| a.borrow_mut().clear()) }
        };
        if changed { cx.refresh_windows() }
    });
    // at the window's foot, centred, as the toasts are placed (design::toast)
    let (vw, vh) = (window.viewport_size().width, window.viewport_size().height);
    let bar = deferred(anchored().anchor(Anchor::BottomLeft).position(point(px(0.), vh - px(12.))).position_mode(AnchoredPositionMode::Window)
        .child(div().w(vw).flex().justify_center().child(div().relative().child(bar_view(OPEN.with(|o| o.get()), &items, "Claude", act))
            .child(canvas(|b, _, _| BAR_AT.with(|at| at.set(Some(b))), |_, _, _, _| ()).absolute().inset_0())))).with_priority(crate::design::layer::AGENT);
    Some(div().child(watch).child(bar).into_any_element())
}

/// What the bar's buttons do.
pub enum BarAct { Toggle, Remove(String), Clear }

/// The bar itself (the gallery shows one): `open` listing `items` (key, label), its buttons
/// doing `act`.
pub fn bar_view(open: bool, items: &[(String, String)], host: &str, act: std::rc::Rc<dyn Fn(BarAct, &mut App)>) -> AnyElement {
    use crate::design::{Button, ButtonSize, color};
    let l = crate::l10n::lang();
    let on = |f: fn(&str) -> BarAct, k: &str| { let (act, k) = (act.clone(), k.to_string()); move |_: &ClickEvent, _: &mut Window, cx: &mut App| act(f(&k), cx) };
    let head = Button::ghost("live-bar").sized(ButtonSize::Sm).icon(if open { "chevron-down" } else { "chevrons-up-down" })
        .label(say!(l, "已附给 {}：{} 段", "Attached for {}: {}", host, items.len()))
        .on_click(on(|_| BarAct::Toggle, ""));
    let list = open.then(|| div().flex().flex_col().gap(px(2.)).pb(px(4.)).children(items.iter().enumerate().map(|(i, (key, label))| {
        div().flex().items_center().gap(px(4.)).h(px(28.)).pl(px(8.))
            .child(div().flex_1().min_w_0().truncate().text_color(color::foreground()).child(label.clone()))
            .child(Button::ghost(("live-x", i)).sized(ButtonSize::Sm).icon("x").on_click(on(|k| BarAct::Remove(k.into()), key)))
    })).child(div().flex().justify_end().child(Button::ghost("live-clear").sized(ButtonSize::Sm).label(say!(l, "全部清除", "Clear all")).on_click(on(|_| BarAct::Clear, "")))));
    crate::design::Popover::new("live-attached").occlude().w(px(280.)).p(px(4.)).flex().flex_col().text_size(px(13.))
        .children(list).child(div().flex().justify_center().child(head)).into_any_element()
}

// ---- the loop (wasm)

#[cfg(target_family = "wasm")]
thread_local! {
    /// Documents the page asked to open (`quietPanel.open`), waiting for the window.
    pub(crate) static TO_OPEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
    /// The host's theme (`quietPanel.theme`), waiting.
    pub(crate) static THEME: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The one document (id, top key, path in its top, title) at `spec`: its top-level folder first
/// (by key, else name), then the path, the path without its extension, the title or file name.
/// A spec whose first part names no top-level folder is looked for in all of them.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub(crate) fn find_doc<'a>(docs: impl Iterator<Item = (&'a str, &'a str, &'a str, &'a str)> + Clone, tops: &[(String, String)], spec: &str) -> Option<String> {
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
    use super::{Attached, Block, BoardItem, Doc, Gesture, Lang, Passage, Picked, TablePick, board_in, cli_path, context_in, cut, find_doc, quoted, table_in};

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
    fn what_the_context_gets() {
        let doc = Doc { title: "周报".into(), path: "工作/周报".into() };
        let p = Picked { text: "第一行\n\n第二行".into(), refs: vec!["#3~k7f2".into()] };
        let ask = vec![quoted(Lang::Zh, &doc, &p)];
        assert_eq!(ask, vec![Block { title: Some("第一行 第二行".into()), text: "《周报》中的这段：\n\n> 第一行\n>\n> 第二行\n\n位置：工作/周报#3~k7f2".into() }]);
        let two = Picked { text: "x".into(), refs: vec!["#3~k7f2".into(), "#4~abcd".into()] };
        assert_eq!(quoted(Lang::Zh, &doc, &two).title.as_deref(), Some("x"));
        let c = context_in(Lang::Zh, Some(&doc));
        assert_eq!(c.title.as_deref(), Some("Quiet：周报"));
        assert_eq!(c.text, "正在 Quiet 里看《周报》\n文档（quiet CLI 路径）：工作/周报");
        assert_eq!(context_in(Lang::En, Some(&doc)).title.as_deref(), Some("Quiet: 周报"));
        assert_eq!(super::blocks_json(&ask), r#"[{"text":"《周报》中的这段：\n\n> 第一行\n>\n> 第二行\n\n位置：工作/周报#3~k7f2","title":"第一行 第二行"}]"#);
        assert_eq!(cut(&"字".repeat(5), 3), "字字字…");
        // a long selection: its start on one line; a picture (no words): its block
        let long = Picked { text: "三个维度综合下来，Microsoft Office\n（尤其是 Excel）是有史以来最成功的桌面软件之一，没有之二。".into(), refs: vec!["#3~k7f2".into()] };
        assert_eq!(quoted(Lang::Zh, &doc, &long).title.as_deref(), Some("三个维度综合下来，Microsoft Office （尤其是 Excel）是有史…"));
        let blank = Picked { text: " \n".into(), refs: vec!["#5~aaaa".into()] };
        assert_eq!(quoted(Lang::Zh, &doc, &blank).title.as_deref(), Some("周报 #5"));
    }

    #[test]
    fn a_table_quote() {
        let doc = Doc { title: "读书".into(), path: "生活/读书".into() };
        let p = TablePick { table: "书单".into(), header: vec!["书名".into(), "作者".into()], rows: vec![(12, vec!["三体".into(), "刘|慈欣".into()]), (15, vec!["球状闪电".into(), String::new()])] };
        let b = table_in(Lang::Zh, &doc, Some("#5~ab12"), &p);
        assert_eq!(b.title.as_deref(), Some("书单 · 2 行"));
        assert_eq!(b.text, "《读书》中数据表「书单」的这些行：\n\n| 书名 | 作者 |\n| --- | --- |\n| 三体 | 刘\\|慈欣 |\n| 球状闪电 | |\n位置：生活/读书#5~ab12 · 表「书单」· 行 r12、r15");
        let en = table_in(Lang::En, &doc, None, &TablePick { rows: p.rows[..1].to_vec(), ..p.clone() });
        assert_eq!(en.title.as_deref(), Some("书单 · 1 row"));
        assert!(en.text.ends_with("Location: 生活/读书 · table “书单” · rows r12"), "{}", en.text);
        // a long selection: the first rows, and how many there were
        let many = TablePick { rows: (0..80).map(|i| (i, vec![format!("{i}"), String::new()])).collect(), ..p };
        let b = table_in(Lang::Zh, &doc, None, &many);
        assert_eq!(b.title.as_deref(), Some("书单 · 80 行"));
        assert!(b.text.contains("（共 80 行，这里只引用了前 50 行）") && b.text.ends_with("r49") && !b.text.contains("r50"));
    }

    #[test]
    fn a_board_quote() {
        let doc = Doc { title: "草图".into(), path: "工作/草图".into() };
        let items = vec![BoardItem { id: "a1".into(), kind: "text".into(), text: "第一\n第二".into() }, BoardItem { id: "b2".into(), kind: "rectangle".into(), text: String::new() }, BoardItem { id: "f3".into(), kind: "frame".into(), text: "流程".into() }];
        let b = board_in(Lang::Zh, &doc, None, &items);
        assert_eq!(b.title.as_deref(), Some("草图 · 3 个元素"));
        assert_eq!(b.text, "《草图》画板中选中的这些元素：\n\n> 第一\n> 第二\n>\n> 流程\n\n- text `a1`：第一 第二\n- rectangle `b2`\n- frame `f3`：流程\n位置：工作/草图 · 元素 a1、b2、f3");
        let en = board_in(Lang::En, &doc, Some("#2~cd34"), &items[1..2]);
        assert_eq!(en.title.as_deref(), Some("草图 · 1 element"));
        assert_eq!(en.text, "These elements of the board in “草图”:\n\n- rectangle `b2`\nLocation: 工作/草图#2~cd34 · elements b2");
    }

    fn p(key: &str) -> Option<Passage> { Some(Passage { key: key.into(), block: Block { title: Some(key.into()), text: String::new() }, mark: None }) }
    fn keys(a: &Attached) -> Vec<&str> { a.all().map(|p| p.key.as_str()).collect() }
    const fn g(n: u64, adding: bool) -> Gesture { Gesture { n, adding, escaped: false } }

    #[test]
    fn selecting_replaces_and_cmd_selecting_adds() {
        let mut a = Attached::default();
        // a drag: what is selected grows, one passage throughout
        assert!(a.see(p("a1"), g(1, false)));
        assert!(a.see(p("a2"), g(1, false)));
        assert!(!a.see(p("a2"), g(1, false)), "nothing new");
        assert_eq!(keys(&a), ["a2"]);
        // ⌘-drags add, in order
        a.see(p("b"), g(2, true));
        a.see(p("c1"), g(3, true));
        a.see(p("c2"), g(3, true));
        assert_eq!(keys(&a), ["a2", "b", "c2"]);
        // ⌘-selecting one again doesn't make two of it
        a.see(p("b"), g(4, true));
        assert_eq!(keys(&a), ["a2", "c2", "b"]);
        // a ⌘-click selecting nothing keeps them all
        assert!(a.see(None, g(5, true)));
        assert_eq!(keys(&a), ["a2", "c2", "b"]);
        // a plain selection replaces them all
        a.see(p("d"), g(6, false));
        assert_eq!(keys(&a), ["d"]);
        // a plain click elsewhere lets it go
        a.see(p("e"), g(7, true));
        assert!(a.see(None, g(8, false)));
        assert!(a.is_empty());
        assert!(!a.see(None, g(9, false)));
    }

    #[test]
    fn a_plain_press_on_the_same_selection_lets_the_others_go() {
        let mut a = Attached::default();
        a.see(p("a"), g(1, false));
        a.see(p("b"), g(2, true));
        // pressed again without ⌘ and the selection is still b (a click on it): b alone
        assert!(a.see(p("b"), g(3, false)));
        assert_eq!(keys(&a), ["b"]);
    }

    #[test]
    fn one_can_be_let_go_or_all() {
        let mut a = Attached::default();
        a.see(p("a"), g(1, false));
        a.see(p("b"), g(2, true));
        a.see(p("c"), g(3, true));
        assert!(a.remove("b"));
        assert_eq!(keys(&a), ["a", "c"]);
        assert!(a.remove("c"), "the selection now");
        assert_eq!(keys(&a), ["a"]);
        assert!(!a.remove("x"));
        // the selection now let go stays gone while it is still selected
        assert!(!a.see(None, g(3, true)) || a.len() == 1);
        assert!(a.clear());
        assert!(!a.clear());
    }

    #[test]
    fn esc_lets_it_all_go_until_the_next_gesture() {
        let mut a = Attached::default();
        a.see(p("a"), g(1, false));
        a.see(p("b"), g(2, true));
        // Esc: the editor then selects the block, which isn't taken
        let esc = Gesture { n: 3, adding: false, escaped: true };
        assert!(a.see(p("block"), esc));
        assert!(!a.see(p("block"), esc));
        assert!(a.is_empty());
        // the next gesture selects as ever
        a.see(p("c"), g(4, false));
        assert_eq!(keys(&a), ["c"]);
    }
}
