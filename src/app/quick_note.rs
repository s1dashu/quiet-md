//! The window's side of `quick_note` (its `impl Workspace`): moved here from src/quick_note.rs,
//! which keeps the feature's own types and logic.
use gpui::*;
use crate::quick_note::{Frame, HOTKEY_ERROR, Opener, QuickNew, Sizes, main_window_size, new_window_size, persist, sane};
#[cfg(target_os = "macos")]
use crate::quick_note::LastDocument;
#[cfg(target_os = "macos")]
use crate::quick_note::hotkey;

#[derive(Default)]
struct QuickWindows(Vec<crate::app::Win>);

impl Global for QuickWindows {}

pub fn open(cx: &mut App) { open_document(None, None, cx); }

#[cfg(target_os = "macos")]
pub fn open_last(cx: &mut App) {
    let Some(mut store) = cx.try_global::<crate::shared_store::SharedStore>().cloned() else { return };
    let all = store.list();
    let entries: Vec<_> = all.iter().filter(|e| e.meta.folder.is_none()).collect();
    let id = cx.try_global::<LastDocument>().and_then(|s| s.0.clone()).filter(|id| entries.iter().any(|e| &e.id == id))
        .or_else(|| entries.iter().max_by_key(|e| e.meta.opened).map(|e| e.id.clone()));
    let Some(id) = id else { return };
    show_document(id, None, cx);
}

/// The window showing document `id` comes forward; none does: a window of its own,
/// sized after the main window it was asked from (`opener`).
pub fn show_document(id: String, opener: Option<Opener>, cx: &mut App) {
    for handle in cx.windows() {
        if let Some(handle) = crate::app::Win::of(handle, cx)
            && handle.update(cx, |w, window, _| {
                if w.current.as_ref() != Some(&id) { return false; }
                // A scripted run never takes the keyboard.
                if !crate::devtools::scripted() { window.activate_window(); }
                true
            }).unwrap_or(false)
        { if !crate::devtools::scripted() { cx.activate(true); } return; }
    }
    open_document(Some(id), opener, cx);
}

impl crate::app::Workspace {
    /// What a window this one opens takes from it; only a main window passes anything on.
    pub(crate) fn opener(&self, window: &Window) -> Option<Opener> {
        if self.frame != Frame::Main { return None }
        let s = window.window_bounds().get_bounds().size;
        // In 专注模式 or too narrow, the sidebar is only away for now: as it will be again.
        let open = self.focus_mode.sidebar_before().unwrap_or(self.sidebar_open || self.sidebar_auto_hidden);
        Some(Opener { size: [f32::from(s.width), f32::from(s.height)], sidebar: open.then_some(self.sidebar_width) })
    }

    /// A row menu's 在新窗口中打开 (a page's, a folder's, a top-level folder's): `id` in a window of
    /// its own, sized and with the sidebar as this one (`opener`); a folder's shows its page.
    pub(crate) fn open_in_new_window(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let opener = self.opener(window);
        cx.defer(move |cx| open_document(Some(id), opener, cx));
        cx.notify();
    }
}

/// `document` in a window of its own (`None`: a new quick note).
pub fn open_document(document: Option<String>, opener: Option<Opener>, cx: &mut App) {
    let stored = cx.try_global::<crate::shared_store::SharedStore>().and_then(|s| s.settings().quick_note_size).and_then(sane);
    let main = cx.try_global::<Sizes>().and_then(|s| s.main).and_then(sane).unwrap_or_else(|| { let s = main_window_size(cx); [f32::from(s.width), f32::from(s.height)] });
    let remembered = new_window_size(document.is_some(), opener, main, cx.try_global::<Sizes>().and_then(|s| s.quick).or(stored));
    let mut previous = None;
    let handles = cx.try_global::<QuickWindows>().map(|w| w.0.clone()).unwrap_or_default();
    let mut alive = Vec::new();
    for handle in handles {
        if let Ok(b) = handle.update(cx, |_, window, cx| (window.bounds(), window.display(cx))) {
            previous = Some(b);
            alive.push(handle);
        }
    }
    cx.set_global(QuickWindows(alive));
    let wanted = size(px(remembered[0].max(480.)), px(remembered[1].max(480.)));
    // A scripted window opens parked (`devtools::parked`): the display a parked window is on says
    // nothing about the size this one gets (it would be fitted to it), nor where to cascade it.
    let parked = crate::devtools::parks();
    let display = if parked { cx.primary_display() } else { previous.as_ref().and_then(|(_, d)| d.clone()).or_else(|| cx.primary_display()) };
    let mut bounds = Bounds::centered(display.as_ref().map(|d| d.id()), wanted, cx);
    if let Some(display) = display.filter(|_| !parked) {
        let screen = display.visible_bounds();
        bounds.size.width = bounds.size.width.min(screen.size.width - px(32.));
        bounds.size.height = bounds.size.height.min(screen.size.height - px(64.));
        bounds.origin = screen.origin + point((screen.size.width - bounds.size.width) / 2., (screen.size.height - bounds.size.height) / 2.);
        if let Some((last, _)) = previous {
            let next = last.origin + point(px(28.), px(28.));
            if next.x + bounds.size.width <= screen.right() - px(8.) && next.y + bounds.size.height <= screen.bottom() - px(8.) { bounds.origin = next; }
        }
    }
    // Whole points: see `main_window_options`.
    bounds.origin = bounds.origin.map(|v| v.round());
    persist(cx);
    let open = crate::app::open_workspace(crate::devtools::parked(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_background: crate::theme::window_background(),
        app_id: Some(crate::APP_ID.into()),
        window_decorations: if cfg!(target_os = "linux") { Some(WindowDecorations::Client) } else { None },
        titlebar: Some(TitlebarOptions {
            title: Some(crate::l10n::text("Quiet · 快速笔记").into()),
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: Some(crate::focus::lights_at()),
        }),
        window_min_size: Some(size(px(480.), px(480.))),
        app_owns_titlebar_drag: true,
        // Smooth in Low Power Mode too: see `main_window_options` (#655).
        low_power_frame_interval: None,
        focus: !crate::devtools::scripted(),
        ..Default::default()
    }, cx), move |window, cx| { crate::app::devtools::opened(window, cx); cx.new(|cx| crate::app::Workspace::new_document_window(document, opener, window, cx)) }, cx);
    cx.spawn(async move |cx| match open.await {
        Ok(handle) => cx.update(|cx| { cx.global_mut::<QuickWindows>().0.push(handle); if !crate::devtools::scripted() { cx.activate(true); } }),
        Err(e) => eprintln!("无法打开快速笔记：{e}"),
    }).detach();
}

pub fn install(cx: &mut App, hotkey: bool) -> bool {
    cx.on_action(|_: &QuickNew, cx| open(cx));
    #[cfg(target_os = "macos")]
    let _ = crate::quick_note::PRESSED.set(|id, cx| match id { 2 => open_last(cx), 3 => toggle_app(cx), _ => open(cx) });
    // Settings › 快捷键 shows a failure under its row; no alert on every launch.
    hotkey && register(cx)
}

/// Register the global hotkeys from the shortcuts file, each on its own: a cleared one is let go.
/// Whether 快速笔记's went through.
pub fn register(cx: &mut App) -> bool {
    // A phone or tablet has no system-wide shortcuts: nothing to register, nothing to report.
    if cfg!(mobile) { return false }
    let r = set_hotkey(&crate::shortcuts::global_key(), cx);
    if let Err(e) = &r { eprintln!("全局快捷键注册失败：{e}"); }
    if let Err(e) = set_last_hotkey(&crate::shortcuts::last_key(), cx) { eprintln!("全局快捷键注册失败：{e}"); }
    if let Err(e) = set_toggle_hotkey(&crate::shortcuts::toggle_key(), cx) { eprintln!("全局快捷键注册失败：{e}"); }
    r.is_ok()
}

pub fn set_hotkey(combo: &str, cx: &mut App) -> anyhow::Result<()> { set(1, combo, cx) }

/// 打开上次使用的文档; empty: off.
pub fn set_last_hotkey(combo: &str, cx: &mut App) -> anyhow::Result<()> { set(2, combo, cx) }

/// 显示 / 隐藏 Quiet (#408); empty: off.
pub fn set_toggle_hotkey(combo: &str, cx: &mut App) -> anyhow::Result<()> { set(3, combo, cx) }

/// 显示 / 隐藏 Quiet: in front, the app hides (macOS's ⌘H); hidden or behind another app, it comes
/// forward, with a main window if every window was closed.
#[cfg(target_os = "macos")]
pub(crate) fn toggle_app(cx: &mut App) {
    if cx.active_window().is_some() { return cx.hide() }
    if !cx.windows().iter().any(|w| crate::app::Win::of(*w, cx).is_some()) { return crate::open_main_window(false, None, cx) }
    cx.activate(true);
}

#[cfg(target_os = "macos")]
fn set(id: u32, combo: &str, cx: &mut App) -> anyhow::Result<()> {
    if combo.is_empty() { let _ = hotkey::install(cx, id, 0, 0, ""); HOTKEY_ERROR.lock().unwrap()[id as usize - 1] = None; return Ok(()); }
    let key = crate::shortcuts::parse_key(combo)?;
    let keys = [("a",0),("s",1),("d",2),("f",3),("h",4),("g",5),("z",6),("x",7),("c",8),("v",9),("b",11),("q",12),("w",13),("e",14),("r",15),("y",16),("t",17),("1",18),("2",19),("3",20),("4",21),("6",22),("5",23),("9",25),("7",26),("8",28),("0",29),("o",31),("u",32),("i",34),("p",35),("l",37),("j",38),("k",40),("n",45),("m",46),("space",49)];
    let code = keys.iter().find(|(k,_)| *k == key.key).map(|(_,v)| *v).ok_or_else(|| anyhow::anyhow!(crate::l10n::tr("全局快捷键请使用字母、数字或空格", "Use a letter, digit or Space for the global shortcut")))?;
    let m = key.modifiers;
    let modifiers = (if m.platform { 1 << 8 } else { 0 }) | (if m.shift { 1 << 9 } else { 0 }) | (if m.alt { 1 << 11 } else { 0 }) | (if m.control { 1 << 12 } else { 0 });
    #[cfg(target_os = "macos")]
    let r = hotkey::install(cx, id, code, modifiers, combo).map_err(|e| anyhow::anyhow!("{}（{e}）", crate::l10n::tr("无法注册这个组合键，可能已被系统或其他应用占用", "This shortcut is taken by macOS or another app")));
    HOTKEY_ERROR.lock().unwrap()[id as usize - 1] = r.as_ref().err().map(|e| e.to_string());
    r
}

#[cfg(not(target_os = "macos"))]
fn set(id: u32, combo: &str, _: &mut App) -> anyhow::Result<()> {
    if combo.is_empty() { HOTKEY_ERROR.lock().unwrap()[id as usize - 1] = None; return Ok(()); }
    let error = crate::l10n::tr("当前系统暂不支持全局快捷键", "Global shortcuts are not supported on this platform yet");
    HOTKEY_ERROR.lock().unwrap()[id as usize - 1] = Some(error.into());
    Err(anyhow::anyhow!(error))
}
