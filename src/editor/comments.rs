//! 评论 on the page (docs/design/comments.md 5): the low-key highlight on
//! commented text, the column of cards beside the page (飞书's: each card
//! level with its anchor, pushed apart so none overlap, the selected one
//! exactly level), the card for a new comment, replies, solve, delete. A
//! narrow pane (a phone, a split iPad) shows the selected thread, or the
//! list, in a sheet at the bottom instead.
//!
//! Threads change through `Core` (`add_comment`, `reply_comment`, …), which
//! keeps them out of the undo history; each change is saved as an edit is.
//! 阅读模式 lets them through: a comment is not an edit of the text.

use super::core::{Pos, Selection, TITLE};
use super::view::Editor;
use crate::design::{color, Avatar, Button, ButtonSize, MenuItem, Popover, Textarea};
use crate::editor_ui::ToastKind;
use crate::input::{TextField, TextFieldEvent};
use crate::model::*;
use crate::settings::tr;
use fdl_core::comments::{self, Reply, Span, Thread};
use crate::editor_ui::TipExt;
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The column: its cards' width and the room it takes from the page.
pub const CARD_W: f32 = 280.;
pub const COLUMN: f32 = CARD_W + 2. * 20.;
/// Between two cards pushed apart.
const CARD_GAP: f32 = 10.;
/// A card not measured yet.
const CARD_H: f32 = 96.;
/// A pane narrower than this has no column: the sheet instead.
pub const COLUMN_MIN_PANE: f32 = 900.;

pub struct CommentUi {
    /// The column closed from the top bar (it opens on its own for a new comment).
    pub hidden: bool,
    /// The selected thread: its card level with its anchor, its text deeper.
    pub active: Option<String>,
    /// 显示已解决.
    pub show_solved: bool,
    /// A new comment being written, on what was selected when 评论 was pressed.
    pub draft: Option<Draft>,
    pub new_field: Entity<TextField>,
    pub reply_field: Entity<TextField>,
    /// A reply being edited (thread, reply), in `edit_field`.
    pub editing: Option<(String, String)>,
    pub edit_field: Entity<TextField>,
    /// A card's 更多 menu: (thread, reply) — no reply for the thread's own.
    pub menu: Option<(String, Option<String>)>,
    /// Cards' heights last frame.
    heights: Rc<RefCell<HashMap<String, f32>>>,
    /// The selection the active thread was last picked from.
    sel_seen: Option<Selection>,
    /// Where each thread is anchored, for `generation`.
    spans: Rc<Vec<Span>>,
    pub live: Rc<HashSet<String>>,
    generation: Option<u64>,
    /// A narrow pane's sheet lists every thread (the top bar's button).
    pub sheet: bool,
}

#[derive(Clone)]
pub struct Draft {
    pub sel: Selection,
    pub block_sel: Option<super::core::BlockSel>,
    /// 全文评论: on the page itself.
    pub page: bool,
}

impl CommentUi {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> (Self, Vec<Subscription>) {
        let field = |hint: &'static str, cx: &mut Context<Editor>| cx.new(|cx| {
            let mut f = TextField::new(crate::settings::text(hint), cx);
            f.wrap = true;
            f.shift_newline = true;
            f.size = 14.;
            f.line_height = 22.;
            f.max_len = Some(20000);
            f
        });
        let (new_field, reply_field, edit_field) = (field("添加评论", cx), field("回复", cx), field("编辑回复", cx));
        let subs = vec![
            cx.subscribe_in(&new_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => e.send_comment(window, cx),
                TextFieldEvent::Cancel => e.cancel_comment(window, cx),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&reply_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => e.send_reply(window, cx),
                TextFieldEvent::Cancel => { e.cm.active = None; e.focus_page(window, cx) }
                _ => cx.notify(),
            }),
            cx.subscribe_in(&edit_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => e.send_edit(window, cx),
                TextFieldEvent::Cancel => { e.cm.editing = None; cx.notify() }
                _ => cx.notify(),
            }),
        ];
        (CommentUi {
            hidden: false, active: None, show_solved: false, draft: None, new_field, reply_field, editing: None, edit_field, menu: None,
            heights: Rc::default(), sel_seen: None, spans: Rc::default(), live: Rc::default(), generation: None, sheet: false,
        }, subs)
    }
}

/// Plain text typed in a card, as a reply's text: its lines kept.
fn rich(s: &str) -> RichText {
    RichText::plain(s.trim().to_string())
}

/// When a reply was written, as 搜索's results say it: 刚刚, N 分钟前, 今天 14:05, 12月6日 14:05, 2025年12月6日.
pub fn when(ms: u64) -> String { crate::ui::format_visit(ms / 1000) }

/// Who writes from this computer: 设置 › 通用 › 评论署名, else the account's name.
pub fn author() -> String {
    let n = crate::settings::prefs().comment_author.trim().to_string();
    if n.is_empty() { comments::system_author() } else { n }
}

impl Editor {
    /// Anchors and open threads, once per document change.
    pub(super) fn sync_comments(&mut self) {
        if self.cm.generation != Some(self.core.generation) { self.sync_anchors() }
        // The selection moved: the thread under the caret is the selected one (飞书: a click in the highlight picks its card).
        let sel = self.core.sel;
        if self.cm.sel_seen != Some(sel) {
            self.cm.sel_seen = Some(sel);
            if self.cm.draft.is_none() && sel.is_collapsed() && !self.core.in_block_mode() {
                self.cm.active = self.comment_at(sel.head);
            }
        }
    }

    fn sync_anchors(&mut self) {
        self.cm.generation = Some(self.core.generation);
        self.cm.spans = Rc::new(comments::spans(&self.core.doc));
        self.cm.live = Rc::new(self.core.doc.comments.iter().filter(|t| t.solved.is_none()).map(|t| t.id.clone()).collect());
        if self.cm.active.as_ref().is_some_and(|a| !self.core.doc.comments.iter().any(|t| &t.id == a)) { self.cm.active = None; }
        if self.cm.menu.as_ref().is_some_and(|(a, _)| !self.core.doc.comments.iter().any(|t| &t.id == a)) { self.cm.menu = None; }
    }

    /// The open thread on the character at `p` (or just before it), the innermost (shortest) first.
    fn comment_at(&self, p: Pos) -> Option<String> {
        let t = self.core.text_of(p.block)?;
        let mut best: Option<(usize, String)> = None;
        for (r, m) in t.spans() {
            if m.comments.is_empty() || p.offset < r.start || p.offset > r.end { continue }
            for id in &m.comments {
                if !self.cm.live.contains(id) && self.cm.active.as_ref() != Some(id) { continue }
                let len = self.cm.spans.iter().filter(|s| &s.id == id).filter_map(|s| s.range.as_ref().map(|r| r.len())).sum::<usize>();
                if best.as_ref().is_none_or(|(l, _)| len < *l) { best = Some((len, id.clone())) }
            }
        }
        best.map(|(_, id)| id)
    }

    /// This block's commented runs as (range, selected), for `RichTextElement::comments`.
    pub(super) fn comment_runs(&self, id: BlockId, text: &RichText) -> Vec<(std::ops::Range<usize>, bool)> {
        if self.core.doc.comments.is_empty() { return vec![] }
        let mut out: Vec<(std::ops::Range<usize>, bool)> = vec![];
        let draft = self.cm.draft.as_ref().filter(|d| !d.page && d.block_sel.is_none()).and_then(|d| self.core_range_of(d.sel, id));
        for (r, m) in text.spans() {
            if m.comments.is_empty() { continue }
            let active = self.cm.active.as_ref().is_some_and(|a| m.comments.contains(a));
            if !active && !m.comments.iter().any(|c| self.cm.live.contains(c)) { continue }
            match out.last_mut() { Some((p, a)) if p.end == r.start && *a == active => p.end = r.end, _ => out.push((r, active)) }
        }
        if let Some(r) = draft { out.push((r, true)) }
        out
    }

    /// The part of `sel` in block `id`.
    fn core_range_of(&self, sel: Selection, id: BlockId) -> Option<std::ops::Range<usize>> {
        let (s, e) = if pos_le(&self.core, sel.anchor, sel.head) { (sel.anchor, sel.head) } else { (sel.head, sel.anchor) };
        let units = self.core.units();
        let i = units.iter().position(|u| u.id == id)?;
        let si = units.iter().position(|u| u.id == s.block)?;
        let ei = units.iter().position(|u| u.id == e.block)?;
        if i < si || i > ei { return None }
        let len = self.core.text_of(id)?.len();
        let a = if i == si { s.offset } else { 0 };
        let b = if i == ei { e.offset } else { len };
        (a < b).then_some(a..b)
    }

    /// A block anchored as a whole to an open (or the selected) thread: the bar beside it.
    pub(super) fn block_commented(&self, id: BlockId) -> Option<bool> {
        let b = self.core.block(id)?;
        if b.comments.is_empty() { return None }
        let active = self.cm.active.as_ref().is_some_and(|a| b.comments.contains(a));
        (active || b.comments.iter().any(|c| self.cm.live.contains(c))).then_some(active)
    }

    /// The column shows: the pane has room for it and there is something to show.
    pub(super) fn comment_column(&self) -> bool {
        !self.cm.hidden && !crate::theme::compact(self.pane_size().width.as_f32()) && self.pane_size().width.as_f32() >= COLUMN_MIN_PANE
            && (self.cm.draft.is_some() || !self.cm.live.is_empty() || (self.cm.show_solved && !self.core.doc.comments.is_empty()))
    }

    /// Open threads, for the top bar's count.
    pub fn open_comments(&self) -> usize { self.core.doc.comments.iter().filter(|t| t.solved.is_none()).count() }

    /// The top bar's 评论: the column (or a narrow pane's sheet) shown or hidden.
    pub fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing to show yet: a comment on the page.
        if self.core.doc.comments.is_empty() && self.cm.draft.is_none() { return self.start_page_comment(window, cx) }
        if crate::theme::compact(self.pane_size().width.as_f32()) || self.pane_size().width.as_f32() < COLUMN_MIN_PANE {
            self.cm.sheet = !self.cm.sheet;
            if !self.cm.sheet { self.cm.active = None; }
        } else {
            self.cm.hidden = !self.cm.hidden;
            if !self.cm.hidden && self.cm.live.is_empty() && !self.core.doc.comments.is_empty() { self.cm.show_solved = true; }
        }
        cx.notify();
    }

    /// Whether the column is showing (the top bar's button, pressed).
    pub fn comments_shown(&self) -> bool {
        if crate::theme::compact(self.pane_size().width.as_f32()) || self.pane_size().width.as_f32() < COLUMN_MIN_PANE { self.cm.sheet } else { self.comment_column() }
    }

    /// 评论 (⌘⌥M, the toolbar, the menus): a card for a new comment on what is selected.
    pub fn start_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview { self.read_only_toast(cx); return }
        let block_sel = self.core.block_sel;
        if self.core.comment_targets().is_empty() {
            self.toast_with(crate::design::Toast::new(ToastKind::Info, tr("先选中文字或块", "Select some text or a block first")), cx);
            return;
        }
        self.menu = None;
        self.cm.draft = Some(Draft { sel: self.core.sel, block_sel, page: false });
        self.open_draft(window, cx);
    }

    /// 全文评论: a card for a comment on the whole page.
    pub fn start_page_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview { self.read_only_toast(cx); return }
        self.cm.draft = Some(Draft { sel: self.core.sel, block_sel: None, page: true });
        self.open_draft(window, cx);
    }

    fn open_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cm.hidden = false;
        self.cm.active = None;
        self.cm.editing = None;
        self.new_field_reset(cx);
        let f = self.cm.new_field.clone();
        window.focus(&f.focus_handle(cx), cx);
        cx.notify();
    }

    fn new_field_reset(&mut self, cx: &mut Context<Self>) {
        self.cm.new_field.update(cx, |f, cx| f.set_text("", cx));
    }

    fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.cm.draft.take() {
            if !d.page { self.core.sel = d.sel; self.core.block_sel = d.block_sel; }
        }
        self.focus_page(window, cx);
    }

    /// A thread or reply changed: saved as an edit is; 阅读模式 keeps it.
    fn comments_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.ro_doc { *d = self.core.doc.clone(); }
        self.cm.generation = None;
        self.changed_preserving_viewport(window, cx);
    }

    fn send_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.new_field.read(cx).text.trim().to_string();
        if text.is_empty() { return }
        let Some(d) = self.cm.draft.take() else { return };
        let who = author();
        let id = if d.page {
            Some(self.core.add_page_comment(&who, rich(&text)))
        } else {
            let (sel, bs) = (self.core.sel, self.core.block_sel);
            self.core.sel = clamp(&self.core, d.sel).unwrap_or(sel);
            self.core.block_sel = d.block_sel.filter(|b| self.core.block(b.anchor).is_some() && self.core.block(b.head).is_some());
            let id = self.core.add_comment(&who, rich(&text));
            if id.is_none() { (self.core.sel, self.core.block_sel) = (sel, bs); }
            id
        };
        self.new_field_reset(cx);
        match id {
            Some(id) => {
                // The commented text stays put: the caret goes to its end, so typing on doesn't replace it.
                if self.core.block_sel.is_none() { let (_, e) = self.core.ordered(); self.core.sel = Selection::caret(e); }
                self.cm.active = Some(id);
                self.cm.sel_seen = Some(self.core.sel);
                self.comments_saved(window, cx);
                let f = self.cm.reply_field.clone();
                f.update(cx, |f, cx| f.set_text("", cx));
                window.focus(&self.focus, cx);
            }
            None => self.toast_with(crate::design::Toast::new(ToastKind::Info, tr("评论的内容已经不在了", "What you were commenting on is gone")), cx),
        }
    }

    fn send_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.reply_field.read(cx).text.trim().to_string();
        let Some(id) = self.cm.active.clone() else { return };
        if text.is_empty() { return }
        if self.core.reply_comment(&id, &author(), rich(&text)).is_some() {
            self.cm.reply_field.update(cx, |f, cx| f.set_text("", cx));
            self.comments_saved(window, cx);
        }
    }

    fn send_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.edit_field.read(cx).text.trim().to_string();
        let Some((t, r)) = self.cm.editing.take() else { return };
        if text.is_empty() { return }
        if self.core.edit_reply(&t, &r, rich(&text)) { self.comments_saved(window, cx); }
    }

    pub fn solve_comment(&mut self, id: &str, solved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let who = author();
        if self.core.solve_comment(id, solved.then_some(who.as_str())) {
            if solved && self.cm.active.as_deref() == Some(id) && !self.cm.show_solved { self.cm.active = None; }
            self.comments_saved(window, cx);
        }
    }

    pub fn delete_thread(&mut self, id: &str, reply: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let done = match reply { Some(r) => self.core.delete_reply(id, r), None => self.core.delete_comment(id) };
        self.cm.menu = None;
        if done { self.comments_saved(window, cx); }
    }

    /// Pick a thread (a card clicked, 所有评论): selected, its anchor scrolled to.
    pub fn show_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.core.doc.comments.iter().any(|t| t.id == id) { return }
        self.cm.active = Some(id.to_string());
        self.cm.hidden = false;
        self.cm.sheet = false;
        self.sync_comments();
        // 飞书: a card picked brings its text into view, unless it is in view.
        if let Some(s) = self.cm.spans.iter().find(|s| s.id == id) && self.block_rect(s.block).is_none() { self.reveal = Some((super::render::Reveal::Block(s.block), 0)); }
        cx.notify();
    }

    /// Where a thread's card wants its top (page coordinates), from last frame's layout.
    fn anchor_y(&self, t: &Thread) -> Option<f32> {
        let s = self.cm.spans.iter().find(|s| s.id == t.id)?;
        Some(match &s.range {
            Some(r) => self.rel(self.point_of(Pos::new(s.block, r.start))?.0).y.as_f32(),
            None => self.rel(self.block_rect(s.block)?.origin).y.as_f32(),
        })
    }

    fn title_y(&self) -> Option<f32> { self.point_of(Pos::new(TITLE, 0)).map(|(p, _)| self.rel(p).y.as_f32()) }

    /// The column, or a narrow pane's sheet. Built from last frame's layout, with the overlays.
    pub(super) fn comment_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sync_comments();
        let pane = self.pane_size();
        let narrow = crate::theme::compact(pane.width.as_f32()) || pane.width.as_f32() < COLUMN_MIN_PANE;
        // Blocks commented as a whole: a bar in the margin beside them.
        let bars = self.block_bars();
        if narrow {
            let sheet = self.comment_sheet(window, cx);
            if bars.is_empty() && sheet.is_none() { return None }
            return Some(div().absolute().top_0().left_0().size_full().children(bars).children(sheet).into_any_element());
        }
        if !self.comment_column() { return (!bars.is_empty()).then(|| div().absolute().top_0().left_0().size_full().children(bars).into_any_element()) }
        let x = pane.width.as_f32() - COLUMN + 20.;
        // Cards in the order of their anchors; page comments and those whose text is gone after
        // them (飞书 keeps 全文评论 at the page's end), from the title down when nothing is above.
        let mut cards: Vec<(String, f32)> = vec![];
        let mut loose: Vec<String> = vec![];
        let title = self.title_y();
        for t in &self.core.doc.comments {
            if t.solved.is_some() && !self.cm.show_solved && self.cm.active.as_ref() != Some(&t.id) { continue }
            if t.whole || !self.cm.spans.iter().any(|s| s.id == t.id) { loose.push(t.id.clone()); continue }
            if let Some(y) = self.anchor_y(t) { cards.push((t.id.clone(), y)) }
        }
        let draft_y = self.cm.draft.as_ref().and_then(|d| if d.page { title } else {
            let p = if pos_le(&self.core, d.sel.anchor, d.sel.head) { d.sel.anchor } else { d.sel.head };
            match d.block_sel { Some(b) => self.block_rect(b.anchor.min(b.head)).map(|r| self.rel(r.origin).y.as_f32()), None => self.point_of(p).map(|(q, _)| self.rel(q).y.as_f32()) }
        });
        const DRAFT: &str = "\u{0}draft";
        if let Some(y) = draft_y { cards.push((DRAFT.to_string(), y)) }
        cards.sort_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(t) = title { cards.extend(loose.into_iter().map(|id| (id, t))); }
        // Pushed apart: the selected (or new) one level with its anchor, those above it up, below it down.
        let heights = self.cm.heights.borrow().clone();
        let h = |id: &str| heights.get(id).copied().unwrap_or(CARD_H);
        let pin = cards.iter().position(|(id, _)| id == DRAFT).or_else(|| self.cm.active.as_ref().and_then(|a| cards.iter().position(|(id, _)| id == a)));
        let mut ys: Vec<f32> = cards.iter().map(|c| c.1).collect();
        let start = pin.unwrap_or(0);
        for i in start + 1..ys.len() { ys[i] = ys[i].max(ys[i - 1] + h(&cards[i - 1].0) + CARD_GAP); }
        for i in (0..start).rev() { ys[i] = ys[i].min(ys[i + 1] - h(&cards[i].0) - CARD_GAP); }
        let view_h = pane.height.as_f32();
        let mut layer = div().absolute().top_0().left_0().size_full().children(bars);
        let heights_rc = self.cm.heights.clone();
        for ((id, _), y) in cards.iter().zip(ys) {
            if y > view_h + 40. || y + h(id) < -40. { continue }
            let card = if id == DRAFT { self.draft_card(window, cx) } else {
                let Some(t) = self.core.doc.comments.iter().find(|t| &t.id == id).cloned() else { continue };
                self.thread_card(&t, false, window, cx)
            };
            let (key, hs) = (id.clone(), heights_rc.clone());
            let measure = canvas(move |b, window, _| {
                let was = hs.borrow_mut().insert(key.clone(), b.size.height.as_f32());
                if was.is_none_or(|w| (w - b.size.height.as_f32()).abs() > 0.5) { window.refresh(); }
            }, |_, _, _, _| {}).absolute().size_full();
            layer = layer.child(div().absolute().left(px(x)).top(px(y)).w(px(CARD_W)).child(div().relative().child(card).child(measure)));
        }
        Some(layer.child(self.column_head(x, cx)).into_any_element())
    }

    /// The column's head, over its top: how many are open, 显示已解决, 全文评论, and closing it.
    fn column_head(&self, x: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div().absolute().top_0().left(px(x - 8.)).w(px(CARD_W + 16.)).h(px(40.)).px(px(8.)).flex().items_center().gap(px(2.))
            .bg(crate::theme::Theme::bg_body())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::muted_foreground())
                .child({ let n = self.open_comments(); crate::localized_count!(n, "{} 条评论", "{} comment", "{} comments", n) }))
            .child(Button::ghost("cm-page").sized(ButtonSize::Xs).icon("plus").label(tr("全文评论", "Page comment"))
                .on_click(cx.listener(|e, _, window, cx| e.start_page_comment(window, cx))))
            .child(Button::ghost("cm-solved").sized(ButtonSize::Xs).icon("check").selected(self.cm.show_solved)
                .tip(if self.cm.show_solved { tr("隐藏已解决", "Hide resolved") } else { tr("显示已解决", "Show resolved") }, None)
                .on_click(cx.listener(|e, _, _, cx| { e.cm.show_solved = !e.cm.show_solved; cx.notify() })))
            .child(Button::ghost("cm-hide").sized(ButtonSize::Xs).icon("x").tip(tr("收起评论", "Hide comments"), None)
                .on_click(cx.listener(|e, _, _, cx| { e.cm.hidden = true; e.cm.active = None; cx.notify() })))
    }

    /// A bar beside each block commented as a whole (an image, code, a 画板), in the right margin.
    fn block_bars(&self) -> Vec<AnyElement> {
        let x = self.layout.ml + self.layout.content + 10.;
        let mut out = vec![];
        let mut seen = HashSet::new();
        for s in self.cm.spans.iter().filter(|s| s.range.is_none()) {
            if !seen.insert(s.block) { continue }
            let Some(active) = self.block_commented(s.block) else { continue };
            let Some(r) = self.block_rect(s.block) else { continue };
            let o = self.rel(r.origin);
            out.push(div().absolute().left(px(x)).top(o.y).w(px(3.)).h(r.size.height).rounded(px(1.5))
                .bg(if active { crate::theme::Theme::comment_line() } else { crate::theme::Theme::comment_bg_active() }).into_any_element());
        }
        out
    }

    /// A narrow pane: the selected thread (or the new one, or the list) in a sheet at the bottom.
    fn comment_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let body: AnyElement = if self.cm.draft.is_some() {
            self.draft_card(window, cx)
        } else if let Some(t) = self.cm.active.as_ref().and_then(|a| self.core.doc.comments.iter().find(|t| &t.id == a)).cloned() {
            self.thread_card(&t, true, window, cx)
        } else if self.cm.sheet {
            let list: Vec<Thread> = self.core.doc.comments.iter().filter(|t| t.solved.is_none() || self.cm.show_solved).cloned().collect();
            let mut col = div().id("cm-sheet-list").flex().flex_col().gap(px(8.)).overflow_y_scroll().max_h(px(self.pane_size().height.as_f32() * 0.6));
            if list.is_empty() { col = col.child(div().p(px(16.)).text_color(color::muted_foreground()).child(tr("还没有评论", "No comments yet"))); }
            for t in &list { col = col.child(self.thread_card(t, false, window, cx)); }
            div().flex().flex_col().gap(px(8.)).child(self.sheet_head(cx)).child(col).into_any_element()
        } else { return None };
        Some(div().absolute().left_0().right_0().bottom_0().p(px(8.)).child(
            div().id("cm-sheet").max_h(px(self.pane_size().height.as_f32() * 0.7)).overflow_y_scroll()
                .when(self.cm.sheet && self.cm.draft.is_none() && self.cm.active.is_none(), |d| d.p(px(8.)).rounded(px(crate::design::R + 4.)).bg(color::background()).shadow(crate::design::shadow::popover()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(body),
        ).into_any_element())
    }

    fn sheet_head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().items_center().justify_between().px(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child({ let n = self.open_comments(); crate::localized_count!(n, "{} 条评论", "{} comment", "{} comments", n) }))
            .child(div().flex().gap(px(4.))
                .child(Button::ghost("cm-sheet-solved").sized(ButtonSize::Xs).label(tr("显示已解决", "Show resolved")).selected(self.cm.show_solved)
                    .on_click(cx.listener(|e, _, _, cx| { e.cm.show_solved = !e.cm.show_solved; cx.notify() })))
                .child(Button::ghost("cm-sheet-close").sized(ButtonSize::Xs).icon("x")
                    .on_click(cx.listener(|e, _, _, cx| { e.cm.sheet = false; e.cm.active = None; cx.notify() }))))
    }

    /// One line quoting what a thread is on.
    fn quote_line(&self, t: &Thread) -> AnyElement {
        let gone = !t.whole && !self.cm.spans.iter().any(|s| s.id == t.id);
        let (label, text) = if t.whole { (Some(tr("全文评论", "On the page")), String::new()) } else if gone { (Some(tr("原文已删除", "Text deleted")), t.quote.clone()) } else { (None, t.quote.clone()) };
        let text: String = text.replace('\n', " ");
        div().flex().items_center().gap(px(6.)).min_w_0().text_size(px(12.)).text_color(color::muted_foreground())
            .child(div().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(if gone || t.whole { color::border() } else { crate::theme::Theme::comment_line() }))
            .when_some(label, |d, l| d.child(div().flex_none().px(px(4.)).rounded(px(3.)).bg(color::muted()).child(l)))
            .when(!text.is_empty(), |d| d.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().when(gone, |d| d.line_through()).child(text)))
            .into_any_element()
    }

    fn draft_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = self.cm.draft.clone().unwrap();
        let quote = if d.page { String::new() } else { self.draft_quote(&d) };
        let f = self.cm.new_field.clone();
        let focused = f.read(cx).is_focused(window);
        let empty = f.read(cx).text.trim().is_empty();
        let who = author();
        card("cm-draft", true)
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(color::muted_foreground())
                .child(div().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(crate::theme::Theme::comment_line()))
                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(if d.page { tr("全文评论", "On the page").to_string() } else { quote })))
            .child(div().flex().items_center().gap(px(8.)).child(Avatar::new(&who).sized(22.)).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(who)))
            .child(crate::gallery::text_in(&f, Textarea::new("cm-new-box").focused(focused).min_h(px(60.)), cx))
            .child(div().flex().justify_end().gap(px(6.))
                .child(Button::ghost("cm-cancel").sized(ButtonSize::Xs).label(tr("取消", "Cancel")).on_click(cx.listener(|e, _, window, cx| e.cancel_comment(window, cx))))
                .child(Button::primary("cm-send").sized(ButtonSize::Xs).label(tr("发送", "Send")).disabled(empty).on_click(cx.listener(|e, _, window, cx| e.send_comment(window, cx)))))
            .into_any_element()
    }

    fn draft_quote(&self, d: &Draft) -> String {
        if let Some(b) = d.block_sel {
            return self.core.block(b.anchor).map(comments::block_label).unwrap_or_default();
        }
        let (s, e) = if pos_le(&self.core, d.sel.anchor, d.sel.head) { (d.sel.anchor, d.sel.head) } else { (d.sel.head, d.sel.anchor) };
        let mut out = String::new();
        for u in self.core.units() {
            let Some(r) = self.core_range_of(d.sel, u.id) else { continue };
            if let Some(t) = self.core.text_of(u.id) { if !out.is_empty() { out.push(' ') } out.push_str(&t.text[r]); }
            if u.id == e.block || out.chars().count() > 200 { break }
        }
        let _ = s;
        out
    }

    fn thread_card(&mut self, t: &Thread, sheet: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active = self.cm.active.as_ref() == Some(&t.id);
        let solved = t.solved.is_some();
        let tid = t.id.clone();
        let many = t.replies.len() > 3 && !active;
        let shown: Vec<&Reply> = if many { vec![&t.replies[0]] } else { t.replies.iter().collect() };
        let menu_open = self.cm.menu.as_ref().is_some_and(|(a, r)| a == &t.id && r.is_none());
        let head = div().flex().items_center().gap(px(4.))
            .child(div().flex_1().min_w_0().child(self.quote_line(t)))
            .when(solved, |d| d.child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(tr("已解决", "Resolved"))))
            .child({
                let id = tid.clone();
                Button::ghost(SharedString::from(format!("cm-solve-{}", t.id))).sized(ButtonSize::Xs).icon("check").selected(solved)
                    .tip(if solved { tr("重新打开", "Reopen") } else { tr("解决", "Resolve") }, None)
                    .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.solve_comment(&id, !solved, window, cx) }))
            })
            .child({
                let id = tid.clone();
                div().relative()
                    .child(Button::ghost(SharedString::from(format!("cm-more-{}", t.id))).sized(ButtonSize::Xs).icon("ellipsis").selected(menu_open)
                        .on_click(cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.cm.menu = if e.cm.menu.as_ref().is_some_and(|(a, r)| a == &id && r.is_none()) { None } else { Some((id.clone(), None)) }; cx.notify() })))
                    .when(menu_open, |d| d.child(self.card_menu(&tid, None, cx)))
            });
        let mut c = card(SharedString::from(format!("cm-{}", t.id)), active || sheet).child(head);
        for (i, r) in shown.iter().enumerate() { c = c.child(self.reply_row(t, r, i == 0, window, cx)); }
        if many {
            let id = tid.clone();
            c = c.child(div().id(SharedString::from(format!("cm-expand-{}", t.id))).text_size(px(12.)).text_color(color::muted_foreground()).cursor_pointer()
                .child({ let n = t.replies.len() - 1; crate::localized_count!(n, "展开 {} 条回复", "Show {} reply", "Show {} replies", n) })
                .on_click(cx.listener(move |e, _, _, cx| { e.cm.active = Some(id.clone()); cx.notify() })));
        }
        if active && !solved {
            let f = self.cm.reply_field.clone();
            let focused = f.read(cx).is_focused(window);
            c = c.child(crate::gallery::text_in(&f, Textarea::new("cm-reply-box").focused(focused).min_h(px(36.)), cx));
        }
        let id = tid.clone();
        c.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, _, cx| { if e.cm.active.as_ref() != Some(&id) { e.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); e.show_comment(&id, cx); } }))
            .into_any_element()
    }

    fn reply_row(&mut self, t: &Thread, r: &Reply, first: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.cm.editing.as_ref().is_some_and(|(a, b)| a == &t.id && b == &r.id);
        let menu_open = self.cm.menu.as_ref().is_some_and(|(a, b)| a == &t.id && b.as_ref() == Some(&r.id));
        let group = SharedString::from(format!("cm-r-{}", r.id));
        let (tid, rid) = (t.id.clone(), r.id.clone());
        let body: AnyElement = if editing {
            let f = self.cm.edit_field.clone();
            let focused = f.read(cx).is_focused(window);
            crate::gallery::text_in(&f, Textarea::new("cm-edit-box").focused(focused).min_h(px(36.)), cx).into_any_element()
        } else {
            div().text_size(px(14.)).line_height(px(22.)).text_color(color::foreground()).whitespace_normal().child(r.text.plain_text()).into_any_element()
        };
        div().group(group.clone()).flex().flex_col().gap(px(4.)).when(!first, |d| d.pt(px(4.)))
            .child(div().flex().items_center().gap(px(8.))
                .child(Avatar::new(&r.author).sized(22.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(r.author.clone()))
                .child(div().flex_1().text_size(px(12.)).text_color(color::muted_foreground())
                    .child(if r.edited.is_some() { format!("{} · {}", when(r.at), tr("已编辑", "edited")) } else { when(r.at) }))
                .child(div().relative().invisible().group_hover(group, |s| s.visible()).when(menu_open, |d| d.visible())
                    .child(Button::ghost(SharedString::from(format!("cm-rm-{}", r.id))).sized(ButtonSize::Xs).icon("ellipsis").selected(menu_open)
                        .on_click(cx.listener({ let (tid, rid) = (tid.clone(), rid.clone()); move |e, _, _, cx| {
                            cx.stop_propagation();
                            let k = (tid.clone(), Some(rid.clone()));
                            e.cm.menu = if e.cm.menu.as_ref() == Some(&k) { None } else { Some(k) };
                            cx.notify()
                        }})))
                    .when(menu_open, |d| d.child(self.card_menu(&tid, Some(&rid), cx)))))
            .child(div().pl(px(30.)).child(body))
            .into_any_element()
    }

    /// 更多: a reply's 编辑 / 删除, or the thread's 删除评论.
    fn card_menu(&self, thread: &str, reply: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let (t, r) = (thread.to_string(), reply.map(str::to_string));
        let mut p = Popover::new("cm-menu").menu().w(px(crate::design::menu_w::SM));
        if let Some(rid) = &r {
            let (t2, r2) = (t.clone(), rid.clone());
            p = p.child(MenuItem::new("cm-edit").icon("pen-line").label(tr("编辑", "Edit")).on_click(cx.listener(move |e, _, window, cx| {
                cx.stop_propagation();
                let text = e.core.doc.comments.iter().find(|x| x.id == t2).and_then(|x| x.replies.iter().find(|y| y.id == r2)).map(|y| y.text.plain_text()).unwrap_or_default();
                e.cm.menu = None;
                e.cm.editing = Some((t2.clone(), r2.clone()));
                e.cm.edit_field.update(cx, |f, cx| f.set_text(&text, cx));
                let f = e.cm.edit_field.clone();
                window.focus(&f.focus_handle(cx), cx);
                cx.notify();
            })));
        }
        let first = r.as_ref().is_none_or(|rid| self.core.doc.comments.iter().find(|x| x.id == t).is_some_and(|x| x.replies.first().is_some_and(|y| &y.id == rid)));
        let (t3, r3) = (t.clone(), r.clone());
        p = p.child(MenuItem::new("cm-delete").icon("bin").destructive(true).label(if first { tr("删除评论", "Delete comment") } else { tr("删除回复", "Delete reply") })
            .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.delete_thread(&t3, if first { None } else { r3.as_deref() }, window, cx) })));
        div().absolute().top_full().right_0().mt(px(4.)).child(deferred(p).with_priority(3)).into_any_element()
    }
}

/// A card of the column: the popover's surface, deeper ring when selected.
fn card(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div().id(id).flex().flex_col().gap(px(10.)).p(px(12.)).rounded(px(crate::design::R + 2.)).bg(color::popover())
        .shadow(if active { crate::design::shadow::popover() } else { crate::design::shadow::frame() })
        .text_color(color::foreground()).cursor_default()
}

/// `a` comes before `b` (or is `b`) in the page's order.
fn pos_le(core: &super::core::Core, a: Pos, b: Pos) -> bool {
    if a.block == b.block { return a.offset <= b.offset }
    let units = core.units();
    let at = |id| units.iter().position(|u| u.id == id);
    at(a.block) <= at(b.block)
}

/// `sel` if its ends are still in the page (the text may have changed under a card left open).
fn clamp(core: &super::core::Core, sel: Selection) -> Option<Selection> {
    let fit = |p: Pos| core.text_of(p.block).map(|t| Pos::new(p.block, t.text.floor_char_boundary(p.offset.min(t.len()))));
    Some(Selection { anchor: fit(sel.anchor)?, head: fit(sel.head)? })
}
