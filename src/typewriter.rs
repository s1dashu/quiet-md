//! 打字机模式: the caret's line stays in the middle of the page while one
//! writes, as in iA Writer, Typora and Scrivener (docs/design/typewriter.md).
//! A switch in the "…" menu and ⌘⇧T (Ctrl+Shift+T), remembered for every
//! document. The scrolling itself is the editor's caret reveal
//! (`Editor::apply_reveal`); this holds the switch.
//!
//! 段落聚焦 is its own switch beside it (⌘⇧F, Ctrl+Shift+F), off by default: the paragraph being
//! written (every one a selection spans) stays clear and the others fade
//! (`Editor::item_opacity`), as iA Writer's and Typora's focus do.
use gpui::*;

actions!(workspace, [ToggleTypewriter, ToggleParagraphFocus]);

/// The "…" menu's switch and the shortcut: on or off for every document; the shortcut says what it
/// did (`toast`), the menu shows it on its switch. The document in front follows (`prefs::Changed`).
pub fn set(on: bool, toast: bool, window: &Window, cx: &mut App) {
    if set_pref(|p| p.typewriter = on, window, cx) && toast {
        crate::ui::toast(window, crate::ui::ToastKind::Success, if on { crate::l10n::tr("打字机模式已打开", "Typewriter mode on") } else { crate::l10n::tr("打字机模式已关闭", "Typewriter mode off") }, cx);
    }
}

/// The "…" menu's 段落聚焦 switch and its shortcut; the shortcut says what it did.
pub fn set_paragraph_focus(on: bool, toast: bool, window: &Window, cx: &mut App) {
    if set_pref(|p| p.paragraph_focus = on, window, cx) && toast {
        crate::ui::toast(window, crate::ui::ToastKind::Success, if on { crate::l10n::tr("段落聚焦已打开", "Paragraph focus on") } else { crate::l10n::tr("段落聚焦已关闭", "Paragraph focus off") }, cx);
    }
}

/// An editing switch (these two, Vim 编辑模式) saved with `prefs::set`, saying so in `window` when it
/// could not save. Here, not in the design system's `ui`: what a switch keeps is the editor's.
pub(crate) fn set_pref(f: impl FnOnce(&mut crate::prefs::Preferences), window: &Window, cx: &mut App) -> bool {
    match crate::prefs::set(f, cx) {
        Ok(()) => true,
        Err(e) => { crate::ui::toast(window, crate::ui::ToastKind::Error, &format!("{}: {e}", crate::l10n::tr("设置保存失败", "Saving settings failed")), cx); false }
    }
}

/// The "…" menu row's glyph: a line held between two arrows.
pub const ICON: &str = "valign-middle";

/// ⌃⌘T, Bear's and Scrivener's (⇧⌘T is 重新打开关闭的标签页, as in browsers); Alt+Shift+T elsewhere,
/// where Ctrl+T is 新建标签页 and Ctrl+Alt reads as AltGr (#290).
const KEYS: &str = if cfg!(target_os = "macos") { "ctrl-cmd-t" } else { "alt-shift-t" };
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(KEYS, ToggleTypewriter, None), KeyBinding::new("cmd-shift-f", ToggleParagraphFocus, None)]);
}
