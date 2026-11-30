//! 问 Codex and 批注, the selection toolbar's last two buttons in an agent's panel
//! (`crate::agent_panel`; the desktop's toolbar has neither). 问 Codex puts the selection in the
//! composer; 批注 opens a small box under the selection whose note goes there as an instruction
//! for the agent (drafted, not sent: the user sends it). Nothing is stored in the document.

use super::core::Pos;
use super::overlays::{Probe, at};
use super::view::{Editor, Menu};
use crate::agent_panel::{self as panel, Picked};
use crate::design::{Field, FieldSize};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::*;

pub(super) struct NoteUi {
    field: Entity<TextField>,
    /// What the box was opened on.
    picked: Option<Picked>,
}

impl NoteUi {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Editor>) -> (Self, Vec<Subscription>) {
        let field = cx.new(|cx| { let mut f = TextField::new("", cx); f.size = 13.; f.line_height = 20.; f.max_len = Some(4000); f });
        let sub = cx.subscribe_in(&field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| {
            if !matches!(e.menu, Some(Menu::AgentNote { .. })) { return }
            match ev {
                TextFieldEvent::Submit => e.submit_agent_note(window, cx),
                TextFieldEvent::Cancel => e.close_agent_note(window, cx),
                _ => cx.notify(),
            }
        });
        (NoteUi { field, picked: None }, vec![sub])
    }
}

impl Editor {
    /// The two buttons show: a host answered and this is a page of the library.
    pub(super) fn agent_buttons(&self) -> bool { !self.read_only && panel::available() }

    /// 问 Codex: the selection, quoted, into the composer.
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
        if ok { self.toast_kind(ToastKind::Success, tr("已放到 Codex 的输入框", "Put in Codex's composer"), cx) }
        else { self.toast(tr("Codex 没有接收：这里不能写入它的输入框", "Codex didn't take it: its composer can't be written to from here"), cx) }
    }

    /// 批注: the box under the selection's end.
    pub(super) fn open_agent_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = panel::picked(&self.core) else { return };
        let end = self.core.ordered().1;
        self.agent_note.picked = Some(p);
        self.agent_note.field.update(cx, |f, cx| { f.set_text("", cx); f.set_placeholder(tr("写下要 Codex 做的修改", "What should Codex change here?"), cx) });
        self.menu = Some(Menu::AgentNote { at: end });
        let fh = self.agent_note.field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    fn submit_agent_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.agent_note.field.read(cx).text.trim().to_string();
        let Some(p) = self.agent_note.picked.clone().filter(|_| !note.is_empty()) else { return };
        self.close_agent_note(window, cx);
        let me = cx.entity();
        panel::with_doc(me.clone(), cx, move |doc, cx| {
            let ok = panel::draft(&panel::note_blocks(&doc, &p, &note));
            me.update(cx, |e, cx| e.drafted(ok, cx));
        });
    }

    fn close_agent_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.menu, Some(Menu::AgentNote { .. })) { self.menu = None }
        self.agent_note.picked = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The box, 6pt under the line the selection ends on, kept inside the pane.
    pub(super) fn agent_note_box(&self, end: Pos, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.agent_note.picked.as_ref()?;
        let (pt, lh) = self.point_of(end)?;
        self.probed(Probe::Point(end));
        let viewport = self.list.viewport_bounds();
        let (left, right) = (viewport.left() + px(8.), viewport.right() - px(8.));
        let x = (pt.x - px(24.)).min(right - px(panel::NOTE_W)).max(left);
        let field = self.agent_note.field.clone();
        let can_send = !field.read(cx).text.trim().is_empty();
        let input = Field::new("agent-note-input").sized(FieldSize::Sm).focused(field.read(cx).is_focused(window)).w_full().child(field);
        let el = panel::note_box("agent-note", &p.text, input, can_send, cx.listener(|e, _, window, cx| e.submit_agent_note(window, cx)), cx.listener(|e, _, window, cx| e.close_agent_note(window, cx)));
        Some(at(self.rel(point(x, pt.y + lh + px(6.))), Anchor::TopLeft, el))
    }
}
