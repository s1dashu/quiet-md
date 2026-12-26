//! A PDF's form: filled where it is (typed in, ticked, chosen, signed; Tab goes from one to the
//! next), and, with 编辑表单 on, made: fields drawn, found, moved, sized, and what each is asked for.

use super::edit::{Seen, boxed, handles, inside, sized};
use super::tools::{Frame, Menu};
use super::PdfView;
use crate::design::tooltip::{TipExt, TipSide};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Dialog, DialogFocus, Field as Input, FieldError, Label, MenuItem, Pointer as _, Popover, Segment, Segmented, Switch, Textarea, Toolbar, menu};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::Rect;
use quiet_pdf::edit::{Calc, Edit, Field, FieldKind, Format, Kind, Op, Props, Pt, Value};
use std::sync::Arc;

/// A field's box: the field's name, and which of its boxes (a radio button's choices have one each).
pub(super) type Id = (String, usize);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum New { Text, Lines, Check, Radio, Combo, List, Date, Signature }
const NEW: [(New, &str); 8] = [(New::Text, "ft-text"), (New::Lines, "text-search"), (New::Check, "ft-check"), (New::Radio, "shape-circle"), (New::Combo, "ft-select"), (New::List, "view-list"), (New::Date, "ft-date"), (New::Signature, "pdf-sign")];
impl New {
    fn name(self) -> &'static str {
        match self {
            New::Text => tr("文本", "Text"), New::Lines => tr("多行文本", "Paragraph"), New::Check => tr("勾选框", "Checkbox"), New::Radio => tr("单选按钮", "Radio button"),
            New::Combo => tr("下拉选择", "Dropdown"), New::List => tr("列表", "List"), New::Date => tr("日期", "Date"), New::Signature => tr("签名处", "Signature"),
        }
    }
    /// How large one is that was only clicked, in points.
    fn size(self) -> (f32, f32) { match self { New::Text | New::Combo => (160., 22.), New::Lines => (240., 80.), New::Check | New::Radio => (14., 14.), New::List => (160., 66.), New::Date => (100., 22.), New::Signature => (180., 50.) } }
}

enum Act { Draw { page: usize, from: Pt, to: Pt }, Move { id: Id, page: usize, rect: Rect, from: Pt, by: Pt }, Size { id: Id, page: usize, rect: Rect, side: (i8, i8), to: Rect } }

struct Typing { id: Id, page: usize, rect: Rect, was: String, field: Entity<TextField>, _sub: Subscription }

#[derive(Default)]
pub(super) struct Forms {
    pub fields: Option<Arc<Vec<Field>>>,
    /// The form is being made, not filled.
    pub on: bool,
    pub tool: Option<New>,
    pub picked: Option<Id>,
    /// The field the keys go to.
    pub at: Option<Id>,
    over: Option<Id>,
    typing: Option<Typing>,
    /// The choices of a field, open.
    pub choosing: Option<Id>,
    act: Option<Act>,
    /// The choice radio buttons are being added to.
    group: Option<String>,
    /// The box a signature is about to go in.
    pub sign: Option<(usize, Rect)>,
    asked: Option<Asked>,
}

/// What a field is asked for, being changed.
struct Asked { was: Field, /// Name, hint, size, length, choices, and what it is worked out from.
    fields: Vec<Entity<TextField>>, _subs: Vec<Subscription>, required: bool, read_only: bool, lines: bool, format: usize, calc: usize, wrong: Option<&'static str>, focus: DialogFocus }

const BLUE: u32 = 0x0090ff;
const RED: u32 = 0xe5484d;
fn typed(k: Kind) -> bool { matches!(k, Kind::Text | Kind::Lines | Kind::Password | Kind::Editable) }
/// Something can be put in it here.
fn open(f: &Field) -> bool { !f.read_only && f.kind != Kind::Button }
fn blank(f: &Field) -> bool { match f.kind { Kind::Check | Kind::Radio => !f.boxes.iter().any(|b| b.2), Kind::Signature => false, _ => f.value.iter().all(|v| v.is_empty()) } }

/// The size of the words in a box, where the field leaves it to fit (`auto_text_size` in vendor/pdfcraft/forms).
fn word_size(f: &Field, r: &Rect) -> f32 { if f.size > 0. { f.size } else if f.kind == Kind::Lines { 12. } else { ((r.height() - 4.) / 1.15).clamp(4., 144.) } }

fn format_pick(f: &Format) -> usize { match f { Format::None => 0, Format::Number { .. } => 1, Format::Percent { .. } => 2, Format::Date => 3, Format::Other => 9 } }
fn calc_pick(c: &Calc) -> usize { match c { Calc::None => 0, Calc::Of(Op::Sum, _) => 1, Calc::Of(Op::Product, _) => 2, Calc::Of(Op::Average, _) => 3, Calc::Formula(_) => 4, Calc::Of(..) | Calc::Other => 9 } }
/// Names with commas between them, as they are typed.
fn names(s: &str) -> Vec<String> { s.split([',', '，', '、', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect() }

/// The changes after which the fields are read again.
pub(super) fn touches(e: &Edit) -> bool { matches!(e, Edit::Fill { .. } | Edit::ClearForm | Edit::AddField { .. } | Edit::SetField { .. } | Edit::DeleteField { .. } | Edit::FindFields(_) | Edit::Redact(_)) }

impl Forms { pub(super) fn anew(on: bool) -> Self { Forms { on, ..Default::default() } } }

impl PdfView {
    fn field(&self, id: &Id) -> Option<(&Field, usize, Rect, bool)> { let f = self.forms.fields.as_ref()?.iter().find(|f| f.name == id.0)?; let b = f.boxes.get(id.1)?; Some((f, b.0, b.1, b.2)) }
    pub(super) fn has_form(&self) -> bool { self.forms.fields.as_ref().is_some_and(|f| !f.is_empty()) }

    fn field_at(&self, p: Point<Pixels>, any: bool) -> Option<Id> {
        let (n, x, y) = self.on_page(p)?;
        // the smallest of those under it: one drawn inside another stays in reach
        self.forms.fields.as_ref()?.iter().filter(|f| any || open(f)).flat_map(|f| f.boxes.iter().enumerate().map(move |(i, b)| (f, i, b)))
            .filter(|(_, _, b)| b.0 == n && inside(&b.1, (x, y), 1.)).min_by(|a, b| (a.2.1.width() * a.2.1.height()).total_cmp(&(b.2.1.width() * b.2.1.height()))).map(|(f, i, _)| (f.name.clone(), i))
    }

    /// The fields as the file has them after a change.
    pub(super) fn fields_came(&mut self, new: Vec<Field>, edit: Option<&Edit>, cx: &mut Context<Self>) {
        let was = self.forms.fields.replace(Arc::new(new));
        let ids = |f: &[Field]| f.iter().flat_map(|f| (0..f.boxes.len()).map(|i| (f.name.clone(), i))).collect::<Vec<Id>>();
        let (old, now) = (ids(was.as_deref().map_or(&[], |v| v)), ids(self.forms.fields.as_deref().map_or(&[], |v| v)));
        match edit {
            Some(Edit::AddField { .. }) => {
                self.forms.picked = now.iter().find(|i| !old.contains(i)).cloned();
                if self.forms.tool == Some(New::Radio) { self.forms.group = self.forms.picked.as_ref().map(|p| p.0.clone()) }
            }
            Some(Edit::SetField { name, props: Props { name: Some(n), .. } }) => if let Some(p) = self.forms.picked.as_mut().filter(|p| p.0 == *name)
                && let Some(to) = now.iter().find(|i| i.0 == *n || i.0.ends_with(&format!(".{n}"))) { p.0 = to.0.clone() },
            Some(Edit::FindFields(_)) => { let n = now.len().saturating_sub(old.len()); let s = crate::localized_count!(n, "找到 {n} 处可以填写的地方", "Found {n} place to fill in", "Found {n} places to fill in"); self.tell(cx, move |e, cx| e.toast(&s, cx)) }
            _ => {}
        }
        for id in [&mut self.forms.picked, &mut self.forms.at, &mut self.forms.over, &mut self.forms.choosing] { if id.as_ref().is_some_and(|i| !now.contains(i)) { *id = None } }
    }

    // ---- filled in

    fn fill(&mut self, id: &Id, value: Value, cx: &mut Context<Self>) {
        let seen = match &value { Value::Text(t) => self.field(id).filter(|f| f.0.kind != Kind::Password).map(|(f, page, r, _)| (page, Seen::Words { rect: r, text: t.clone(), size: word_size(f, &r), lines: f.kind == Kind::Lines, align: f.align })), _ => None };
        self.ask(Edit::Fill { field: id.0.clone(), value }, vec![], seen, false, cx);
    }

    /// What a click, or space, does to a field.
    fn use_field(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some((f, page, r, on)) = self.field(&id).map(|(f, p, r, on)| (f.clone(), p, r, on)) else { return };
        self.forms.at = Some(id.clone());
        (self.sel, self.edit.picked) = (None, None);
        cx.notify();
        match f.kind {
            k if typed(k) => self.type_field(id, false, window, cx),
            Kind::Check => self.fill(&id, Value::Check(!on), cx),
            Kind::Radio => if !on { self.fill(&id, Value::Radio(id.1), cx) },
            Kind::Combo | Kind::List => self.forms.choosing = Some(id),
            Kind::Signature => { self.forms.sign = Some((page, r)); self.edit.menu = Some(Menu::Signs) }
            _ => {}
        }
    }

    fn type_field(&mut self, id: Id, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((f, page, rect, _)) = self.field(&id).map(|(f, p, r, b)| (f.clone(), p, r, b)) else { return };
        let was = f.value.first().cloned().unwrap_or_default();
        let field = cx.new(|cx| {
            let mut t = TextField::new(if f.format == Format::Date { "2026-01-31" } else { "" }, cx);
            (t.wrap, t.multiline, t.masked, t.tab_events) = (f.kind == Kind::Lines, f.kind == Kind::Lines, f.kind == Kind::Password, true);
            t.max_len = Some(f.max_len.unwrap_or(20_000));
            t.font = Some(if cfg!(target_os = "linux") { "DejaVu Sans" } else { "Arial" });
            t.align = match f.align { 1 => crate::model::Align::Center, 2 => crate::model::Align::Right, _ => crate::model::Align::Left };
            t.set_text(&was, cx);
            if all { t.select_all_text(cx) }
            t
        });
        let _sub = cx.subscribe_in(&field, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit | TextFieldEvent::SecondarySubmit => { v.end_typing(cx); window.focus(&v.focus, cx); cx.notify() }
            TextFieldEvent::Cancel => { v.forms.typing = None; window.focus(&v.focus, cx); cx.notify() }
            TextFieldEvent::Tab => { v.next_field(false, window, cx); }
            TextFieldEvent::ShiftTab => { v.next_field(true, window, cx); }
            _ => cx.notify(),
        });
        window.focus(&field.focus_handle(cx), cx);
        self.forms.at = Some(id.clone());
        self.forms.typing = Some(Typing { id, page, rect, was, field, _sub });
        cx.notify();
    }

    /// What was typed and isn't in the file yet.
    pub(super) fn typing_edit(&self, cx: &App) -> Option<Edit> {
        let t = self.forms.typing.as_ref()?;
        let now = t.field.read(cx).text.clone();
        (now != t.was).then(|| Edit::Fill { field: t.id.0.clone(), value: Value::Text(now) })
    }
    pub(super) fn end_typing(&mut self, cx: &mut Context<Self>) {
        let e = self.typing_edit(cx);
        let Some(t) = self.forms.typing.take() else { return };
        if let Some(Edit::Fill { value, .. }) = e { self.fill(&t.id, value, cx) }
    }

    /// Tab: to the next field to fill, in the file's order.
    pub(super) fn next_field(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.forms.on || self.edit.tool.is_some() { return false }
        self.end_typing(cx);
        let Some(all) = self.forms.fields.clone() else { return false };
        let mut stops: Vec<&Field> = all.iter().filter(|f| open(f) && !f.boxes.is_empty()).collect();
        stops.sort_by_key(|f| f.tab);
        if stops.is_empty() { return false }
        let n = stops.len();
        let here = self.forms.at.as_ref().and_then(|a| stops.iter().position(|f| f.name == a.0));
        // from nowhere: the first in sight
        let first = || stops.iter().position(|f| f.boxes[0].0 >= self.shown.start).unwrap_or(0);
        let to = match here { Some(i) if back => (i + n - 1) % n, Some(i) => (i + 1) % n, None if back => n - 1, None => first() };
        let f = stops[to];
        let i = f.boxes.iter().position(|b| b.2).unwrap_or(0);
        let id = (f.name.clone(), i);
        self.bring(f.boxes[i].0, f.boxes[i].1, cx);
        (self.sel, self.edit.picked, self.forms.choosing) = (None, None, None);
        if typed(f.kind) { self.type_field(id, true, window, cx) } else { self.forms.at = Some(id); window.focus(&self.focus, cx) }
        cx.notify();
        true
    }

    /// ↑ and ↓ on a choice.
    pub(super) fn turn_choice(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        if self.forms.on { return false }
        let Some(id) = self.forms.at.clone() else { return false };
        let Some((f, ..)) = self.field(&id) else { return false };
        match f.kind {
            Kind::Combo | Kind::List if !f.options.is_empty() => {
                let to = f.selected.first().map_or(0, |s| s.saturating_add_signed(by).min(f.options.len() - 1));
                if f.selected.first() != Some(&to) && self.quiet_now() { self.fill(&id, Value::Choice(vec![to]), cx) }
            }
            Kind::Radio => {
                let n = f.boxes.len() as isize;
                let to = (id.0.clone(), (id.1 as isize + by).rem_euclid(n) as usize);
                if self.quiet_now() { self.forms.at = Some(to.clone()); self.fill(&to, Value::Radio(to.1), cx) }
            }
            _ => return false,
        }
        true
    }

    /// Space and ↩ on the field the keys go to.
    pub(super) fn field_key(&mut self, key: &str, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "tab" => self.next_field(back, window, cx),
            "space" | "enter" => match self.forms.at.clone().filter(|_| !self.forms.on && self.edit.tool.is_none()) { Some(id) => { self.use_field(id, window, cx); true } None => false },
            _ => false,
        }
    }

    // ---- made

    pub(super) fn make_form(&mut self, on: bool, cx: &mut Context<Self>) {
        self.take_tool(None, cx);
        self.end_typing(cx);
        if on { self.black.on = false }
        if on && self.content.on { self.edit_content(false, cx) }
        self.forms.on = on;
        (self.forms.tool, self.forms.picked, self.forms.at, self.forms.choosing, self.forms.act, self.forms.group) = (None, None, None, None, None, None);
        cx.notify();
    }

    fn add_field(&mut self, page: usize, rect: Rect, k: New, cx: &mut Context<Self>) {
        // off the sheet, it is moved back onto it
        let (w, h) = self.sheets.all.get(page).map_or((595., 842.), |s| (s.w / s.k, s.h / s.k));
        let (dx, dy) = ((w - rect.x1).min(0.).max(-rect.x0), (h - rect.y1).min(0.).max(-rect.y0));
        let rect = Rect { x0: rect.x0 + dx, y0: rect.y0 + dy, x1: rect.x1 + dx, y1: rect.y1 + dy };
        let options = || [1, 2, 3].map(|n| crate::localized_format!("选项 {}", "Option {}", n)).to_vec();
        let kind = match k {
            New::Text => FieldKind::Text { lines: false }, New::Lines => FieldKind::Text { lines: true }, New::Check => FieldKind::CheckBox, New::Date => FieldKind::Date, New::Signature => FieldKind::Signature,
            New::Combo => FieldKind::Combo(options()), New::List => FieldKind::List(options()),
            New::Radio => {
                let group = self.forms.group.clone().filter(|g| self.forms.fields.iter().flat_map(|f| f.iter()).any(|f| f.name == *g));
                let n = group.as_ref().and_then(|g| self.field(&(g.clone(), 0))).map_or(0, |f| f.0.boxes.len()) + 1;
                FieldKind::Radio { group, name: n.to_string() }
            }
        };
        if !matches!(k, New::Check | New::Radio) { self.forms.tool = None }
        self.ask(Edit::AddField { page, rect, kind }, vec![], None, false, cx);
    }

    fn set_field(&mut self, name: String, props: Props, seen: Option<(usize, Seen)>, cx: &mut Context<Self>) { self.ask(Edit::SetField { name, props }, vec![], seen, false, cx) }

    pub(super) fn remove_field(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.forms.on { return false }
        let Some((name, at)) = self.forms.picked.take() else { return false };
        self.ask(Edit::DeleteField { name, at }, vec![], None, false, cx);
        true
    }

    pub(super) fn nudge_field(&mut self, by: Pt, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.forms.picked.clone().filter(|_| self.forms.on) else { return false };
        let Some((_, page, r, _)) = self.field(&id) else { return false };
        if self.quiet_now() { self.place_field(id, page, r, Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 }, cx) }
        true
    }
    fn place_field(&mut self, id: Id, page: usize, from: Rect, to: Rect, cx: &mut Context<Self>) {
        let landed = self.land(page, super::lift::Kind::Field, from, to);
        let seen = self.tried(page).unwrap_or(landed);
        self.set_field(id.0, Props { rect: Some((id.1, to)), ..Default::default() }, Some((page, seen)), cx)
    }

    pub(super) fn field_picked(&self) -> Option<(Id, usize, Rect)> { let id = self.forms.picked.clone().filter(|_| self.forms.on)?; let (_, page, r, _) = self.field(&id)?; Some((id, page, r)) }
    pub(super) fn field_held(&self) -> Option<(usize, super::lift::Kind, Rect)> { match &self.forms.act { Some(Act::Move { page, rect, .. } | Act::Size { page, rect, .. }) => Some((*page, super::lift::Kind::Field, *rect)), _ => None } }
    /// A field being dragged or drawn is let go of where it was.
    pub(super) fn drop_field(&mut self, _cx: &mut Context<Self>) -> bool { self.forms.act.take().is_some() }
    pub(super) fn field_carried(&self, n: usize) -> Option<Seen> {
        match &self.forms.act {
            Some(Act::Move { page, rect, by, .. }) if *page == n && *by != (0., 0.) => self.carried(n, super::lift::Kind::Field, *rect, super::lift::shifted(rect, *by)),
            Some(Act::Size { page, rect, to, .. }) if *page == n && rect != to => self.trying(n).map(|t| Seen::Sheet(t.piece.clone())).or_else(|| self.carried(n, super::lift::Kind::Field, *rect, *to)),
            _ => None,
        }
    }
    pub(super) fn sizing_field(&self) -> Option<(usize, Edit, Rect)> {
        let Some(Act::Size { id, page, rect, to, .. }) = &self.forms.act else { return None };
        (rect != to).then(|| (*page, Edit::SetField { name: id.0.clone(), props: Props { rect: Some((id.1, *to)), ..Default::default() } }, rect.union(to)))
    }

    pub(super) fn find_fields(&mut self, cx: &mut Context<Self>) {
        self.forms.tool = None;
        // a book isn't a form: from the page being read on
        let (_, top, _, vh) = self.window_on();
        let n = self.sheets.all.len();
        let from = if n <= 100 { 0 } else { self.sheets.reading(top, vh) };
        self.ask(Edit::FindFields((from..n.min(from + 100)).collect()), vec![], None, false, cx)
    }

    // ---- the pointer

    pub(super) fn form_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.end_typing(cx);
        (self.forms.at, self.forms.choosing, self.forms.sign) = (None, None, None);
        let Some((n, x, y)) = self.on_page(ev.position) else { return false };
        let Some(p) = self.within(n, ev.position) else { return false };
        let off = (x - p.0).abs() > 0.5 || (y - p.1).abs() > 0.5;
        if !self.forms.on {
            if off || self.edit.tool.is_some() || self.mark_at(ev.position).is_some_and(|m| !super::edit::is_markup(m)) { return false }
            let Some(id) = self.field_at(ev.position, false) else { return false };
            self.finish_words(cx);
            self.close_card(cx);
            self.use_field(id, window, cx);
            return true
        }
        cx.notify();
        if off { self.forms.picked = None; return true }
        if self.forms.tool.is_some() { self.forms.act = Some(Act::Draw { page: n, from: p, to: p }); return true }
        // places are about to shift while a change is on its way
        if !self.quiet_now() { return true }
        if let Some((id, side)) = self.field_handle(ev.position) && let Some((_, page, rect, _)) = self.field(&id) { self.forms.act = Some(Act::Size { id, page, rect, side, to: rect }); return true }
        self.forms.picked = self.field_at(ev.position, true);
        let Some(id) = self.forms.picked.clone() else { return true };
        if ev.click_count == 2 { self.ask_field(window, cx); return true }
        if let Some((_, page, rect, _)) = self.field(&id) { self.forms.act = Some(Act::Move { id, page, rect, from: p, by: (0., 0.) }) }
        true
    }

    fn field_handle(&self, p: Point<Pixels>) -> Option<(Id, (i8, i8))> {
        let id = self.forms.picked.clone()?;
        let (_, page, r, _) = self.field(&id)?;
        let (q, k) = (self.within(page, p)?, self.sheets.all.get(page)?.k);
        let near = |c: Pt| (c.0 - q.0).abs() * k <= super::edit::HANDLE && (c.1 - q.1).abs() * k <= super::edit::HANDLE;
        handles(&r).into_iter().find(|h| near(h.1)).map(|h| (id, h.0))
    }

    pub(super) fn form_drag(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) -> bool {
        let page = match &self.forms.act { None => return false, Some(Act::Draw { page, .. } | Act::Move { page, .. } | Act::Size { page, .. }) => *page };
        let Some(p) = self.within(page, p) else { return true };
        match &mut self.forms.act {
            Some(Act::Draw { to, .. }) => *to = p,
            Some(Act::Move { from, by, .. }) => { *by = (p.0 - from.0, p.1 - from.1); if shift { if by.0.abs() > by.1.abs() { by.1 = 0. } else { by.0 = 0. } } }
            Some(Act::Size { rect, side, to, .. }) => *to = sized(rect, *side, p, shift),
            None => {}
        }
        cx.notify();
        true
    }

    pub(super) fn form_release(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(act) = self.forms.act.take() else { return self.forms.on };
        let k = |v: &Self, page: usize| v.sheets.all.get(page).map_or(1., |s| s.k);
        match act {
            Act::Draw { page, from, to } => if let Some(new) = self.forms.tool {
                let (w, h) = new.size();
                let r = boxed(from, to);
                let r = if r.width().min(r.height()) < 5. { Rect { x0: from.0, y0: from.1 - h / 2., x1: from.0 + w, y1: from.1 + h / 2. } } else { r };
                self.add_field(page, r, new, cx)
            },
            Act::Move { id, page, rect: r, by, .. } => if by.0.hypot(by.1) * k(self, page) >= 2. { self.place_field(id, page, r, Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 }, cx) },
            Act::Size { id, page, rect, to, .. } => if rect != to { self.place_field(id, page, rect, to, cx) },
        }
        cx.notify();
        true
    }

    pub(super) fn form_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let over = if self.edit.tool.is_some() { None } else { self.field_at(p, self.forms.on) };
        if over != self.forms.over { self.forms.over = over; cx.notify() }
    }
    pub(super) fn form_cursor(&self) -> Option<CursorStyle> {
        match &self.forms.act { Some(Act::Move { .. }) => return Some(CursorStyle::ClosedHand), Some(Act::Size { side, .. }) => return Some(super::tools::side_cursor(*side)), _ => {} }
        if self.forms.on { return Some(if self.forms.tool.is_some() { CursorStyle::Crosshair } else if self.forms.over.is_some() { CursorStyle::PointingHand } else { CursorStyle::Arrow }) }
        let (f, ..) = self.field(self.forms.over.as_ref()?)?;
        Some(if typed(f.kind) { CursorStyle::IBeam } else { CursorStyle::PointingHand })
    }

    pub(super) fn close_form(&mut self, cx: &mut Context<Self>) -> bool {
        let f = &mut self.forms;
        let some = f.act.take().is_some() || f.choosing.take().is_some() || f.tool.take().is_some() || f.picked.take().is_some() || f.at.take().is_some() || std::mem::take(&mut f.on);
        if some { cx.notify() }
        some
    }

    // ---- as it looks

    /// Box `i` of `f`, or where the hand has it.
    fn box_now(&self, f: &Field, i: usize, r: Rect) -> Rect {
        match &self.forms.act {
            Some(Act::Move { id, by, .. }) if id.1 == i && id.0 == f.name => super::lift::shifted(&r, *by),
            Some(Act::Size { id, to, .. }) if id.1 == i && id.0 == f.name => *to,
            _ => r,
        }
    }

    /// The boxes of page `n`: what is under each, and its edge.
    pub(super) fn field_boxes(&self, n: usize) -> Vec<(Rect, Option<Hsla>, Option<Hsla>)> {
        let mut out = vec![];
        let blue: Hsla = rgb(BLUE).into();
        for f in self.forms.fields.iter().flat_map(|f| f.iter()) {
            for (i, b) in f.boxes.iter().enumerate().filter(|(_, b)| b.0 == n) {
                let is = |id: &Option<Id>| id.as_ref().is_some_and(|d| d.1 == i && d.0 == f.name);
                if self.forms.on { out.push((self.box_now(f, i, b.1), Some(blue.opacity(if is(&self.forms.over) { 0.14 } else { 0.07 })), Some(blue.opacity(0.7)))); continue }
                if !open(f) { continue }
                let edge = if is(&self.forms.at) { Some(blue) } else if f.required && blank(f) { Some(Hsla::from(rgb(RED)).opacity(0.7)) } else { None };
                out.push((b.1, Some(blue.opacity(if is(&self.forms.over) { 0.16 } else { 0.09 })), edge));
            }
        }
        match &self.forms.act {
            Some(Act::Draw { page, from, to }) if *page == n => out.push((boxed(*from, *to), Some(blue.opacity(0.1)), Some(blue))),
            _ => {}
        }
        out
    }

    pub(super) fn field_frame(&self, n: usize) -> Option<Frame> {
        let id = self.forms.picked.as_ref().filter(|_| self.forms.on)?;
        let (f, page, r, _) = self.field(id)?;
        if page != n { return None }
        let r = self.box_now(f, id.1, r);
        Some(Frame { boxes: vec![r], dots: handles(&r).map(|h| h.1).to_vec() })
    }

    /// What of the form goes over the pages: the field being typed in, names while it is made, a hint.
    pub(super) fn form_view(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if self.forms.on {
            for f in self.forms.fields.iter().flat_map(|f| f.iter()) {
                for (i, b) in f.boxes.iter().enumerate().filter(|(_, b)| self.shown.contains(&b.0) && !matches!(f.kind, Kind::Check | Kind::Radio) && blank(f)) {
                    let Some(at) = self.in_pane(b.0, &self.box_now(f, i, b.1)) else { continue };
                    if at.size.height < px(12.) { continue }
                    out.push(div().absolute().left(at.left()).top(at.top()).w(at.size.width).h(at.size.height).px(px(4.)).flex().items_center().overflow_hidden().whitespace_nowrap().text_size(px(11.)).text_color(rgb(0x0d74ce))
                        .child(f.name.rsplit('.').next().unwrap_or("").to_string()).into_any_element());
                }
            }
        }
        if let Some(t) = &self.forms.typing && let Some((f, ..)) = self.field(&t.id) && let (Some(s), Some(b)) = (self.sheets.all.get(t.page), self.in_pane(t.page, &t.rect)) {
            let z = word_size(f, &t.rect).min(if f.size > 0. { 200. } else { 144. }) * s.k;
            let ink = hsla(0., 0., 0.09, 1.);
            t.field.update(cx, |e, _| (e.size, e.line_height, e.color, e.caret_color) = (z, z * 1.15, ink, Some(ink)));
            let lines = f.kind == Kind::Lines;
            let id = t.id.clone();
            out.push(div().absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).px(px(2. * s.k)).when(lines, |d| d.pt(px(2. * s.k))).when(!lines, |d| d.items_center()).flex().overflow_hidden().occlude().cursor(CursorStyle::IBeam)
                .bg(gpui::white()).border_1().border_color(rgb(BLUE)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().flex_1().min_w_0().child(t.field.clone()))
                .when(f.kind == Kind::Editable && !f.options.is_empty(), |d| d.child(Button::ghost("pdf-field-list").sized(ButtonSize::Xs).icon("chevron-down").on_click(cx.listener(move |v, _, _, cx| { v.forms.choosing = Some(id.clone()); cx.notify() }))))
                .into_any_element());
        }
        // what the field is for
        if self.forms.typing.is_none() && self.forms.choosing.is_none() && let Some(id) = &self.forms.over && let Some((f, page, r, _)) = self.field(id) && let Some(tip) = f.tip.clone().filter(|t| !t.trim().is_empty()) && let Some(b) = self.in_pane(page, &r) {
            out.push(div().id("pdf-field-tip").absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).tip_label(tip.chars().take(200).collect::<String>(), TipSide::Above).into_any_element());
        }
        out.extend(self.field_bar(cx));
        out
    }

    pub(super) fn form_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.forms.on { return None }
        let sep = || ButtonGroupSeparator::new().my(px(6.));
        let some = self.has_form();
        let bar = Toolbar::new("pdf-form-tools").wraps().occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Button::ghost("pdf-f-select").icon("pointer").selected(self.forms.tool.is_none()).tip_label(tr("选择", "Select").into(), TipSide::Below).on_click(cx.listener(|v, _, _, cx| { v.forms.tool = None; cx.notify() })))
            .child(sep())
            .children(NEW.into_iter().enumerate().map(|(i, (k, icon))| {
                let on = self.forms.tool == Some(k);
                Button::ghost(("pdf-f-new", i)).icon(icon).selected(on).tip_label(k.name().into(), TipSide::Below).on_click(cx.listener(move |v, _, window, cx| {
                    window.focus(&v.focus, cx);
                    (v.forms.tool, v.forms.picked, v.forms.group) = (if on { None } else { Some(k) }, None, None);
                    cx.notify()
                }))
            }))
            .child(sep())
            .child(Button::ghost("pdf-f-find").label(tr("自动识别", "Find fields")).tip_label(tr("在有横线和方框的地方加上表单项", "Adds fields where the page has lines and boxes to fill in").into(), TipSide::Below).on_click(cx.listener(|v, _, _, cx| v.find_fields(cx))))
            .child(Button::ghost("pdf-f-clear").label(tr("清空填写", "Clear")).disabled(!some).on_click(cx.listener(|v, _, _, cx| v.ask(Edit::ClearForm, vec![], None, false, cx))))
            .child(sep())
            .child(Button::ghost("pdf-f-undo").icon("arrow-undo").disabled(self.edit.undo == 0).tip_label(crate::design::tooltip::doc_tip(text("撤销"), Some("⌘ + Z"), None), TipSide::Below).on_click(cx.listener(|v, _, _, cx| v.step_edit(true, cx))))
            .child(Button::ghost("pdf-f-redo").icon("arrow-redo").disabled(self.edit.redo == 0).tip_label(crate::design::tooltip::doc_tip(text("重做"), Some("⌘ + Shift + Z"), None), TipSide::Below).on_click(cx.listener(|v, _, _, cx| v.step_edit(false, cx))))
            .child(sep())
            .child(Button::ghost("pdf-f-done").label(tr("完成", "Done")).on_click(cx.listener(|v, _, window, cx| { window.focus(&v.focus, cx); v.make_form(false, cx) })));
        let top = if self.find.is_some() { 56. } else { 8. };
        Some(div().absolute().top(px(top)).left_0().right_0().px(px(8.)).flex().justify_center().child(bar).into_any_element())
    }

    /// By the field picked: what it is called, its settings, and taking it away.
    fn field_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.forms.on || self.forms.act.is_some() || self.forms.tool.is_some() || self.forms.asked.is_some() || self.moving != super::Moving::Still { return None }
        let (_, page, r, _) = self.field(self.forms.picked.as_ref()?)?;
        let b = self.in_pane(page, &r)?;
        let (_, _, vw, vh) = self.window_on();
        if b.bottom() < px(0.) || b.top() > px(vh) { return None }
        let h = crate::design::toolbar::TOOLBAR_H;
        let y = if f32::from(b.top()) >= h + 12. + 56. { f32::from(b.top()) - h - 12. } else { (f32::from(b.bottom()) + 12.).clamp(56., (vh - h - 72.).max(56.)) };
        let x = f32::from(b.center().x).clamp(160_f32.min(vw / 2.), (vw - 160.).max(vw / 2.));
        let bar = Toolbar::new("pdf-field-bar").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Button::ghost("pdf-field-set").icon("settings-gear").label(tr("设置", "Settings")).on_click(cx.listener(|v, _, window, cx| v.ask_field(window, cx))))
            .child(Button::ghost("pdf-field-x").icon("bin").tip_label(text("删除").into(), TipSide::Above).on_click(cx.listener(|v, _, _, cx| { v.remove_field(cx); })));
        Some(div().absolute().top(px(y)).left(px(x - 200.)).w(px(400.)).flex().justify_center().child(bar).into_any_element())
    }

    /// The choices of a field.
    pub(super) fn field_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.forms.choosing.clone()?;
        let (f, page, r, _) = self.field(&id)?;
        let at = self.in_window(page, &r)?;
        let me = cx.entity().downgrade();
        let several = f.multi;
        let list = Popover::new("pdf-choices").menu().w(at.size.width.max(px(crate::design::menu_w::SM)))
            .modal(move |_, cx| { let _ = me.update(cx, |v, cx| { v.forms.choosing = None; cx.notify() }); })
            .children(f.options.iter().enumerate().map(|(i, o)| {
                let (on, id, was, typing) = (f.selected.contains(&i), id.clone(), f.selected.clone(), f.kind == Kind::Editable);
                let word = o.clone();
                MenuItem::new(("pdf-choice", i)).label(if o.is_empty() { " ".into() } else { o.clone() }).checked(on).on_click(cx.listener(move |v, _, window, cx| {
                    if !several { v.forms.choosing = None; window.focus(&v.focus, cx) }
                    if typing { v.forms.typing = None; v.fill(&id, Value::Text(word.clone()), cx); return cx.notify() }
                    // one of several goes in and out; the one chosen, clicked again, leaves none
                    let mut to = if several { was.clone() } else { vec![] };
                    if on { to.retain(|s| *s != i) } else { to.push(i); to.sort_unstable() }
                    v.fill(&id, Value::Choice(to), cx);
                    cx.notify()
                }))
            }));
        let (p, corner) = menu::hang(at, menu::Align::Start, Some(2. * menu::PAD + f.options.len().min(12) as f32 * menu::ROW_H));
        Some(deferred(anchored().position(p).anchor(corner).snap_to_window_with_margin(menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list.fit(menu::room(p, corner))))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    // ---- what a field is asked for

    fn ask_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.forms.picked.clone().and_then(|id| self.field(&id).map(|f| f.0.clone())) else { return };
        let from = match &f.calc { Calc::Of(_, n) => n.join(", "), Calc::Formula(s) => s.clone(), _ => String::new() };
        let size = if f.size > 0. { f.size.to_string() } else { String::new() };
        let words = [(f.name.clone(), ""), (f.tip.clone().unwrap_or_default(), tr("鼠标停在上面时显示", "Shown when the pointer rests on it")), (size, tr("自动", "Automatic")), (f.max_len.map(|n| n.to_string()).unwrap_or_default(), tr("不限", "Any")), (f.options.join("\n"), ""), (from, "")];
        let (mut fields, mut _subs) = (vec![], vec![]);
        for (i, (t, hint)) in words.into_iter().enumerate() {
            let e = cx.new(|cx| { let mut e = TextField::new(hint, cx); e.max_len = Some(20_000); if i == 4 { (e.wrap, e.multiline) = (true, true) } e.set_text(&t, cx); e });
            _subs.push(cx.subscribe_in(&e, window, |v, _, ev: &TextFieldEvent, window, cx| {
                match ev { TextFieldEvent::Submit | TextFieldEvent::SecondarySubmit => v.set_asked(window, cx), TextFieldEvent::Cancel => v.end_asked(window, cx), _ => if let Some(a) = &mut v.forms.asked { a.wrong = None } }
                cx.notify();
            }));
            fields.push(e);
        }
        let mut focus = DialogFocus::new(cx);
        focus.sync(true, window, cx);
        fields[0].update(cx, |f, cx| f.select_all_text(cx));
        window.focus(&fields[0].focus_handle(cx), cx);
        self.forms.asked = Some(Asked { required: f.required, read_only: f.read_only, lines: f.kind == Kind::Lines, format: format_pick(&f.format), calc: calc_pick(&f.calc), was: f, fields, _subs, wrong: None, focus });
        cx.notify();
    }
    fn end_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut a) = self.forms.asked.take() else { return };
        a.focus.sync(false, window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn set_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let there: Vec<String> = self.forms.fields.iter().flat_map(|f| f.iter()).map(|f| f.name.clone()).collect();
        let Some(a) = &mut self.forms.asked else { return };
        let t: Vec<String> = a.fields.iter().map(|f| f.read(cx).text.trim().to_string()).collect();
        let w = &a.was;
        macro_rules! wrong { ($s:expr) => {{ a.wrong = Some($s); return cx.notify() }} }
        if t[0].is_empty() { wrong!(tr("要有名称", "It needs a name")) }
        if t[0] != w.name && there.contains(&t[0]) { wrong!(tr("已经有同名的表单项", "Another field has that name")) }
        let size = if t[2].is_empty() { Some(0.) } else { t[2].parse::<f32>().ok().filter(|v| (0. ..=200.).contains(v)) };
        let len = if t[3].is_empty() { Some(None) } else { t[3].parse::<usize>().ok().filter(|n| *n > 0).map(Some) };
        let (Some(size), Some(len)) = (size, len) else { wrong!(tr("字号和字数要是数字", "Size and length are numbers")) };
        let options: Vec<String> = t[4].lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
        if matches!(w.kind, Kind::Combo | Kind::List | Kind::Editable) && options.is_empty() { wrong!(tr("至少写一个选项", "Write at least one choice")) }
        let from = names(&t[5]);
        let calc = match a.calc {
            0 => Calc::None,
            4 if t[5].is_empty() => wrong!(tr("先写公式", "Write the formula first")),
            4 => Calc::Formula(t[5].clone()),
            i @ 1..=3 => {
                if from.is_empty() { wrong!(tr("先写用哪些表单项来算", "Say which fields it is worked out from")) }
                if from.iter().any(|n| !there.contains(n) || *n == w.name) { wrong!(tr("有的名称不是别的表单项", "Some of these names aren’t other fields")) }
                Calc::Of([Op::Sum, Op::Product, Op::Average][i - 1], from)
            }
            _ => w.calc.clone(),
        };
        let format = match a.format { i if i == format_pick(&w.format) => w.format.clone(), 1 => Format::Number { decimals: 2 }, 2 => Format::Percent { decimals: 0 }, 3 => Format::Date, _ => Format::None };
        let props = Props {
            name: (t[0] != w.name).then(|| t[0].clone()), tip: (t[1] != w.tip.as_deref().unwrap_or("")).then(|| t[1].clone()), required: (a.required != w.required).then_some(a.required), read_only: (a.read_only != w.read_only).then_some(a.read_only),
            lines: (matches!(w.kind, Kind::Text | Kind::Lines) && a.lines != (w.kind == Kind::Lines)).then_some(a.lines), max_len: (len != w.max_len).then_some(len), options: (options != w.options).then_some(options),
            size: (size != w.size).then_some(size), format: (format != w.format).then_some(format), calc: (calc != w.calc).then_some(calc), rect: None,
        };
        let name = w.name.clone();
        self.end_asked(window, cx);
        if props != Props::default() { self.set_field(name, props, None, cx) }
    }

    pub(super) fn field_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.forms.asked.as_ref()?;
        let me = cx.entity().downgrade();
        let group = |label: &str, body: AnyElement| div().flex().flex_col().gap(px(8.)).child(Label::new(label.to_string())).child(body).into_any_element();
        let field = |i: usize, cx: &App| { let f = a.fields[i].clone(); let on = f.focus_handle(cx).is_focused(window); Input::new(("pdf-fa", i)).focused(on).child(f).into_any_element() };
        let row = |all: Vec<AnyElement>| div().flex().items_start().gap(px(16.)).children(all.into_iter().map(|e| div().flex_1().min_w_0().child(e))).into_any_element();
        let choose = |id: &'static str, names: Vec<&str>, on: usize, set: fn(&mut Asked, usize), cx: &mut Context<Self>| {
            let mut t = Segmented::new(id);
            for (i, n) in names.into_iter().enumerate() { t = t.child(Segment::new((id, i), n.to_string()).selected(i == on).on_click(cx.listener(move |v, _, _, cx| { if let Some(a) = &mut v.forms.asked { set(a, i); a.wrong = None } cx.notify() }))) }
            div().flex().child(t).into_any_element()
        };
        let switch = |id: &'static str, label: &str, on: bool, set: fn(&mut Asked), cx: &mut Context<Self>| div().id(id).flex().items_center().gap(px(8.)).cursor_control().child(Switch::new((id, 1usize), on)).child(Label::new(label.to_string()))
            .on_click(cx.listener(move |v, _, _, cx| { if let Some(a) = &mut v.forms.asked { set(a) } cx.notify() })).into_any_element();
        let words = matches!(a.was.kind, Kind::Text | Kind::Lines);
        let mut body = vec![group(tr("名称", "Name"), field(0, cx)), group(tr("提示", "Hint"), field(1, cx))];
        if matches!(a.was.kind, Kind::Combo | Kind::List | Kind::Editable) {
            let on = a.fields[4].focus_handle(cx).is_focused(window);
            body.push(group(tr("选项（一行一个）", "Choices (one a line)"), Textarea::new("pdf-fa-options").focused(on).min_h(px(88.)).child(a.fields[4].clone()).into_any_element()));
        }
        if words {
            body.push(row(vec![group(tr("字号", "Size"), field(2, cx)), group(tr("最多字数", "Longest"), field(3, cx))]));
            body.push(group(tr("格式", "Format"), choose("pdf-fa-format", vec![tr("不限", "Any"), tr("数字", "Number"), tr("百分比", "Percent"), tr("日期", "Date")], a.format, |a, i| a.format = i, cx)));
            body.push(group(tr("自动计算", "Worked out"), choose("pdf-fa-calc", vec![tr("不计算", "No"), tr("求和", "Sum"), tr("相乘", "Product"), tr("平均", "Average"), tr("公式", "Formula")], a.calc, |a, i| a.calc = i, cx)));
            if (1..=4).contains(&a.calc) {
                let formula = a.calc == 4;
                let others: Vec<String> = self.forms.fields.iter().flat_map(|f| f.iter()).filter(|f| f.name != a.was.name && matches!(f.kind, Kind::Text | Kind::Combo | Kind::Editable)).map(|f| f.name.clone()).take(12).collect();
                body.push(group(if formula { tr("公式，例如 单价 * 数量", "Formula, e.g. Price * Count") } else { tr("用这些表单项来算", "From these fields") }, div().flex().flex_col().gap(px(8.)).child(field(5, cx))
                    .child(div().flex().flex_wrap().gap(px(6.)).children(others.into_iter().enumerate().map(|(i, n)| {
                        let put = n.clone();
                        Button::outline(("pdf-fa-name", i)).sized(ButtonSize::Xs).label(n).on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |v, _, _, cx| {
                            let Some(f) = v.forms.asked.as_ref().map(|a| a.fields[5].clone()) else { return };
                            f.update(cx, |f, cx| { let was = f.text.trim_end().trim_end_matches([',', '，']).to_string(); let t = if was.is_empty() { put.clone() } else if formula { format!("{was} {put}") } else { format!("{was}, {put}") }; f.set_text(&t, cx) });
                            cx.notify()
                        }))
                    }))).into_any_element()));
            }
        }
        let mut turns = vec![switch("pdf-fa-must", tr("必填", "Required"), a.required, |a| a.required = !a.required, cx), switch("pdf-fa-fixed", tr("只读", "Read-only"), a.read_only, |a| a.read_only = !a.read_only, cx)];
        if words { turns.push(switch("pdf-fa-lines", tr("多行", "Several lines"), a.lines, |a| a.lines = !a.lines, cx)) }
        body.push(div().flex().gap(px(24.)).children(turns).into_any_element());
        let (esc, enter) = (me.clone(), me);
        let dialog = Dialog::new("pdf-field-dialog").title(tr("表单项", "Field")).w(px(480.)).max_w_full()
            .keys(&a.focus, move |window, cx| { let _ = esc.update(cx, |v, cx| v.end_asked(window, cx)); }, Some(move |window: &mut Window, cx: &mut App| { let _ = enter.update(cx, |v, cx| v.set_asked(window, cx)); }))
            .closable(cx.listener(|v, _, window, cx| v.end_asked(window, cx)))
            .child(div().flex().flex_col().gap(px(16.)).children(body).when_some(a.wrong, |d, w| d.child(FieldError::new(w))))
            .footer(crate::design::dialog::footer_buttons(window, false, vec![
                Button::outline("pdf-fa-no").label(text("取消")).on_click(cx.listener(|v, _, window, cx| v.end_asked(window, cx))).into_any_element(),
                Button::primary("pdf-fa-yes").label(text("保存")).on_click(cx.listener(|v, _, window, cx| v.set_asked(window, cx))).into_any_element(),
            ]));
        Some(crate::design::dialog::scrim().child(dialog).into_any_element())
    }

    #[cfg(test)]
    pub(super) fn answer_field(&mut self, all: &[(usize, &str)], format: usize, calc: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_field(window, cx);
        let a = self.forms.asked.as_mut().unwrap();
        (a.format, a.calc) = (format, calc);
        for (i, t) in all { a.fields[*i].update(cx, |f, cx| f.set_text(t, cx)) }
        self.set_asked(window, cx);
        assert!(self.forms.asked.is_none(), "{:?}", self.forms.asked.as_ref().and_then(|a| a.wrong));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_as_they_are_typed() { assert_eq!(super::names(" 单价，数量 、a.b,\n"), ["单价", "数量", "a.b"]) }
}
