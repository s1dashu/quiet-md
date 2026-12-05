//! 问 Codex / 问 Claude, the selection toolbar's last button in an agent's panel (`crate::agent_panel`;
//! the desktop's toolbar has none). It quotes the selection into the agent's conversation: in
//! Codex's composer as a draft the user sends, in Claude as a titled quote attached to what the
//! model sees. Nothing is stored in the document.

use super::view::Editor;
use crate::agent_panel as panel;
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::*;

impl Editor {
    /// The button shows: a host answered and this is a page of the library.
    pub(super) fn agent_buttons(&self) -> bool { !self.read_only && panel::available() }

    /// The selection, quoted, into the conversation.
    pub(super) fn ask_agent(&mut self, cx: &mut Context<Self>) {
        let Some(p) = panel::picked(&self.core) else { return };
        self.menu = None;
        let me = cx.entity();
        panel::with_doc(me.clone(), cx, move |doc, cx| {
            let ok = panel::draft(&panel::ask_blocks(&doc, &p));
            me.update(cx, |e, cx| e.drafted(ok, cx));
        });
        cx.notify();
    }

    fn drafted(&mut self, ok: bool, cx: &mut Context<Self>) {
        let claude = panel::host_name() == "Claude";
        match (ok, claude) {
            (true, false) => self.toast_kind(ToastKind::Success, tr("已放到 Codex 的输入框", "Put in Codex's composer"), cx),
            (true, true) => self.toast_kind(ToastKind::Success, tr("已引用到 Claude 的对话", "Quoted into the Claude conversation"), cx),
            (false, false) => self.toast(tr("Codex 没有接收：这里不能写入它的输入框", "Codex didn't take it: its composer can't be written to from here"), cx),
            (false, true) => self.toast(tr("Claude 没有接收这段引用", "Claude didn't take the quote"), cx),
        }
    }
}
