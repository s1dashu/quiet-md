//! A PDF's own words and pictures, changed (编辑内容): a paragraph picked, moved, made wider, dressed
//! otherwise and typed in where it is; words and pictures added to the page; a picture moved, sized,
//! turned, cropped, replaced. What it does to the file is `quiet_pdf::edit`'s `Reword`, `Write` and
//! `Image`.

use super::edit::{INKS, Rgb, SIZES, Seen, boxed, handles, inside, sized};
use super::tools::{Frame, Menu, Pick};
use super::{PdfView, select};
use crate::design::tooltip::{TipExt, TipSide};
use crate::design::{Button, ButtonGroupSeparator, MenuItem, MenuSeparator, Pointer as _, Popover, Swatch, Toolbar};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::Rect;
use quiet_pdf::edit::{Align, Alter, Contents, Edit, Image, Paragraph, Pt, Type};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum What { Words(usize), Picture(usize) }
/// What is picked, and where it is (or is going, its change on its way).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Picked { pub page: usize, pub what: What, pub rect: Rect }
/// How to find, once the page is read again, what was changed or added.
enum Want { Words(String, Rect), Picture(Rect) }

pub(super) enum New { Words, /// Its bytes, and its height for its width.
    Picture(Arc<Vec<u8>>, f32) }

enum Act { Draw { page: usize, from: Pt, to: Pt }, Move { from: Pt, by: Pt }, Size { side: (i8, i8), to: Rect } }

/// A paragraph being typed in, or new words.
pub(super) struct Typing { pub page: usize, /// Its place, and the paragraph as it was; none for new words.
    of: Option<(usize, Paragraph)>, rect: Rect, pub set: Type, pub field: Entity<TextField>, /// What is behind it on the page.
    ground: Rgb, /// The family is one this computer has.
    has: bool, _sub: Subscription }

/// What was typed, standing on the page until the page's own picture has it.
pub(super) struct Typed { t: Typing }

#[derive(Default)]
pub(super) struct Content {
    pub on: bool,
    pub tool: Option<New>,
    pub pages: HashMap<usize, (u32, Arc<Contents>)>,
    pub picked: Option<Picked>,
    over: Option<Picked>,
    /// The handle under the pointer.
    grip: Option<(i8, i8)>,
    act: Option<Act>,
    pub typing: Option<Typing>,
    want: Option<(usize, Want)>,
    /// The part of the picture picked that is to stay.
    pub crop: Option<Rect>,
    pointer: Option<(usize, Pt)>,
    /// How new words look.
    look: Type,
}
impl Content {
    /// A change wasn't made: nothing new to find.
    pub(super) fn lost(&mut self) { self.want = None }
    pub(super) fn anew(on: bool) -> Self { Content { on, ..Default::default() } }
}

const BLUE: u32 = 0x0090ff;

/// The families offered: one name for all, and the system's own.
fn families() -> [(&'static str, &'static str); 6] {
    let (hei, song, kai) = if cfg!(target_os = "macos") { ("PingFang SC", "Songti SC", "Kaiti SC") } else if cfg!(windows) { ("Microsoft YaHei", "SimSun", "KaiTi") } else { ("Noto Sans CJK SC", "Noto Serif CJK SC", "AR PL UKai CN") };
    [(tr("黑体", "Hei (sans)"), hei), (tr("宋体", "Song (serif)"), song), (tr("楷体", "Kai"), kai), ("Arial", "Arial"), ("Times New Roman", "Times New Roman"), ("Courier New", "Courier New")]
}

/// Whether the change may leave a page's text other than it was.
pub(super) fn rewrites(e: &Edit) -> bool { matches!(e, Edit::Reword { .. } | Edit::Write { .. } | Edit::Redact(_)) }

/// Where in `p` the letter is that starts `rest` (the page's text from the pointer on), nearest to
/// `share` of the way through: the page's text and the paragraph's break and space their lines each its way.
fn caret_in(p: &str, rest: &str, share: f32) -> usize {
    let solid = |s: &str, n: usize| s.char_indices().filter(|(_, c)| !c.is_whitespace()).take(n).collect::<Vec<_>>();
    let (all, want) = (solid(p, usize::MAX), solid(rest, 10));
    let near = share * all.len() as f32;
    for n in (1..=want.len()).rev() {
        let best = (0..(all.len() + 1).saturating_sub(n)).filter(|i| (0..n).all(|k| all[i + k].1 == want[k].1)).min_by(|a, b| (*a as f32 - near).abs().total_cmp(&(*b as f32 - near).abs()));
        // one letter is anywhere
        if let Some(i) = best && (n >= 3 || n == want.len()) { return all[i].0 }
    }
    p.len()
}

impl PdfView {
    /// What page `n` holds, as it is now.
    fn contents(&self, n: usize) -> Option<&Arc<Contents>> { let rev = self.rev(n); self.content.pages.get(&n).filter(|c| c.0 == rev).map(|c| &c.1) }
    pub(super) fn contents_wanted(&self) -> Option<usize> { self.shown.clone().find(|n| self.content.on && self.contents(*n).is_none() && !self.cache.failed.contains_key(n)) }

    pub(super) fn contents_came(&mut self, n: usize, rev: u32, c: Contents) {
        self.content.pages.retain(|p, _| self.shown.contains(p));
        self.content.pages.insert(n, (rev, Arc::new(c)));
        if rev != self.rev(n) || !self.quiet_now() { return }
        let far = |a: &Rect, b: &Rect| (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs();
        if let Some((_, want)) = self.content.want.take_if(|w| w.0 == n) && let Some(c) = self.contents(n).cloned() {
            let found = match &want {
                Want::Words(t, r) => c.words.iter().enumerate().filter(|(_, w)| same_words(&w.text, t)).min_by(|a, b| far(&a.1.rect, r).total_cmp(&far(&b.1.rect, r))).map(|(i, w)| (What::Words(i), w.rect)),
                Want::Picture(r) => c.images.iter().enumerate().min_by(|a, b| far(&a.1.rect, r).total_cmp(&far(&b.1.rect, r))).map(|(i, w)| (What::Picture(i), w.rect)),
            };
            self.content.picked = found.map(|(what, rect)| Picked { page: n, what, rect });
        } else if let Some(p) = self.content.picked.filter(|p| p.page == n) {
            // still there and still it, or no longer picked
            let now = self.contents(n).and_then(|c| match p.what { What::Words(i) => c.words.get(i).map(|w| w.rect), What::Picture(i) => c.images.get(i).map(|w| w.rect) });
            if now.is_none_or(|r| far(&r, &p.rect) > 2.) { (self.content.picked, self.content.crop) = (None, None) }
        }
    }

    pub(super) fn paragraph(&self) -> Option<(usize, usize, &Paragraph)> { let p = self.content.picked?; let What::Words(i) = p.what else { return None }; Some((p.page, i, self.contents(p.page)?.words.get(i)?)) }
    pub(super) fn picture(&self) -> Option<(usize, &Image)> { let p = self.content.picked?; let What::Picture(i) = p.what else { return None }; Some((p.page, self.contents(p.page)?.images.get(i)?)) }

    pub(super) fn edit_content(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && !self.can_edit() { return self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx) }
        self.take_tool(None, cx);
        self.black.on = false;
        self.make_form(false, cx);
        self.finish_content(cx);
        self.content = Content { look: std::mem::take(&mut self.content.look), ..Content::anew(on) };
        cx.notify();
    }

    // ---- found under the pointer

    fn content_at(&self, p: Point<Pixels>) -> Option<Picked> {
        let (n, x, y) = self.on_page(p)?;
        let c = self.contents(n)?;
        let near = 2. / self.sheets.all.get(n)?.k;
        let size = |r: &Rect| r.width() * r.height();
        let words = c.words.iter().enumerate().filter(|(_, w)| inside(&w.rect, (x, y), near)).min_by(|a, b| size(&a.1.rect).total_cmp(&size(&b.1.rect))).map(|(i, w)| Picked { page: n, what: What::Words(i), rect: w.rect });
        // the picture on top; words over one come first
        words.or_else(|| c.images.iter().enumerate().rev().find(|(_, w)| inside(&w.rect, (x, y), 0.)).map(|(i, w)| Picked { page: n, what: What::Picture(i), rect: w.rect }))
    }

    /// The sides `p` can be taken by: words only made wider or narrower.
    fn grips(&self, p: &Picked) -> Vec<((i8, i8), Pt)> {
        let r = self.content.crop.unwrap_or(p.rect);
        handles(&r).into_iter().filter(|h| matches!(p.what, What::Picture(_)) || h.0.1 == 0).collect()
    }
    fn grip_at(&self, p: Point<Pixels>) -> Option<(i8, i8)> {
        let it = self.content.picked?;
        let (q, k) = (self.within(it.page, p)?, self.sheets.all.get(it.page)?.k);
        let near = |c: Pt| (c.0 - q.0).abs() * k <= super::edit::HANDLE && (c.1 - q.1).abs() * k <= super::edit::HANDLE;
        self.grips(&it).into_iter().find(|h| near(h.1)).map(|h| h.0)
    }

    pub(super) fn content_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.content.on { return false }
        cx.notify();
        self.edit.menu = None;
        let typed = self.content.typing.is_some();
        self.finish_content(cx);
        let Some((n, x, y)) = self.on_page(ev.position) else { return true };
        let Some(p) = self.within(n, ev.position) else { return true };
        if (x - p.0).abs() > 0.5 || (y - p.1).abs() > 0.5 { (self.content.picked, self.content.crop) = (None, None); return true }
        match self.content.tool.take() {
            Some(New::Words) => { self.content.tool = Some(New::Words); if !typed { self.content.act = Some(Act::Draw { page: n, from: p, to: p }) } return true }
            Some(New::Picture(bytes, tall)) => {
                let rect = self.picture_box(n, p, tall);
                self.content.want = Some((n, Want::Picture(rect)));
                self.ask(Edit::PutImage { page: n, rect }, bytes.to_vec(), None, false, cx);
                return true
            }
            None => {}
        }
        // places are about to shift while a change is on its way
        if !self.quiet_now() || self.contents(n).is_none() { return true }
        if let Some(side) = self.grip_at(ev.position) && let Some(it) = self.content.picked { self.content.act = Some(Act::Size { side, to: self.content.crop.unwrap_or(it.rect) }); return true }
        if self.content.crop.is_some() {
            // cropping goes on until it is done or put away
            if self.content.picked.is_some_and(|it| it.page == n && inside(&it.rect, p, 0.)) { return true }
            self.content.crop = None;
        }
        let was = self.content.picked;
        self.content.picked = self.content_at(ev.position);
        match self.content.picked {
            None => if self.contents(n).is_some_and(|c| c.words.is_empty() && c.images.is_empty()) { self.say(tr("这一页没有能改的文字和图片，文字可能是画出来的", "Nothing on this page can be edited. Its text may be drawn as shapes."), cx) },
            Some(it) if ev.click_count == 2 && matches!(it.what, What::Words(_)) && was == Some(it) => self.type_content(Some(ev.position), window, cx),
            Some(_) => self.content.act = Some(Act::Move { from: p, by: (0., 0.) }),
        }
        true
    }

    pub(super) fn content_drag(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some(act) = &self.content.act else { return false };
        let page = match act { Act::Draw { page, .. } => *page, _ => match self.content.picked { Some(it) => it.page, None => return true } };
        let Some(p) = self.within(page, p) else { return true };
        let (it, crop) = (self.content.picked, self.content.crop);
        match &mut self.content.act {
            Some(Act::Draw { to, .. }) => *to = p,
            Some(Act::Move { from, by }) => { *by = (p.0 - from.0, p.1 - from.1); if shift { if by.0.abs() > by.1.abs() { by.1 = 0. } else { by.0 = 0. } } }
            Some(Act::Size { side, to }) => if let Some(it) = it {
                *to = match crop {
                    // the part to stay is a part of the picture
                    Some(c) => { let r = sized(&c, *side, p, false); let w = it.rect; Rect { x0: r.x0.max(w.x0), y0: r.y0.max(w.y0), x1: r.x1.min(w.x1), y1: r.y1.min(w.y1) } }
                    None => sized(&it.rect, *side, p, matches!(it.what, What::Picture(_)) != shift),
                };
                if crop.is_some() { self.content.crop = Some(*to) }
            },
            None => {}
        }
        cx.notify();
        true
    }

    pub(super) fn content_release(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(act) = self.content.act.take() else { return self.content.on };
        cx.notify();
        match act {
            Act::Draw { page, from, to } => {
                let k = self.sheets.all.get(page).map_or(1., |s| s.k);
                let size = self.content.look.size.unwrap_or(12.);
                let wide = self.sheets.all.get(page).map_or(595., |s| s.w / s.k);
                let r = boxed(from, to);
                let r = if r.width() * k < 20. { Rect { x0: from.0, y0: from.1 - size * 0.6, x1: (from.0 + 260.).min(wide - 12.).max(from.0 + 40.), y1: from.1 + size } } else { r };
                self.content.tool = None;
                self.start_typing(page, None, r, self.content.look.clone(), "", window, cx);
            }
            Act::Move { by, .. } => { let k = self.content.picked.and_then(|it| self.sheets.all.get(it.page)).map_or(1., |s| s.k); if by.0.hypot(by.1) * k >= 3. { self.shift_content(by, cx) } }
            Act::Size { to, .. } => if self.content.crop.is_none() && let Some(it) = self.content.picked && it.rect != to { self.place_content(to, cx) },
        }
        true
    }

    fn shift_content(&mut self, by: Pt, cx: &mut Context<Self>) { if let Some(r) = self.content.picked.map(|it| it.rect) { self.place_content(Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 }, cx) } }

    /// What is picked, to another place or size.
    fn place_content(&mut self, to: Rect, cx: &mut Context<Self>) {
        let Some(it) = self.content.picked else { return };
        let same = (to.width() - it.rect.width()).abs() < 0.01;
        // narrower or wider, words break elsewhere: a stretched picture of them would lie
        let seen = (same || matches!(it.what, What::Picture(_))).then_some((it.page, Seen::Moved { from: it.rect, to }));
        let edit = if let Some((page, at, p)) = self.paragraph() {
            Edit::Reword { page, at, was: p.text.clone(), text: p.text.clone(), set: Type::default(), to: Some(to) }
        } else if let Some((page, i)) = self.picture() { Edit::Image { page, at: i.at, change: Alter::Place(to) } } else { return };
        let want = match &edit { Edit::Reword { text, .. } => Want::Words(text.clone(), to), _ => Want::Picture(to) };
        self.content.want = Some((it.page, want));
        if let Some(it) = &mut self.content.picked { it.rect = to }
        self.ask(edit, vec![], seen, false, cx);
    }

    pub(super) fn nudge_content(&mut self, by: Pt, cx: &mut Context<Self>) -> bool {
        if !self.content.on || self.content.picked.is_none() || self.content.crop.is_some() { return false }
        if self.quiet_now() { self.shift_content(by, cx) }
        true
    }

    pub(super) fn remove_content(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.content.on || !self.quiet_now() { return false }
        let edit = if let Some((page, at, p)) = self.paragraph() { Edit::Reword { page, at, was: p.text.clone(), text: String::new(), set: Type::default(), to: None } }
            else if let Some((page, i)) = self.picture() { Edit::Image { page, at: i.at, change: Alter::Delete } } else { return false };
        (self.content.picked, self.content.crop, self.content.want) = (None, None, None);
        self.ask(edit, vec![], None, false, cx);
        true
    }

    pub(super) fn alter(&mut self, change: Alter, with: Vec<u8>, cx: &mut Context<Self>) {
        self.edit.menu = None;
        cx.notify();
        if !self.quiet_now() { return }
        let Some((page, i)) = self.picture() else { return };
        let (at, r) = (i.at, i.rect);
        // turned about its middle
        let to = match change { Alter::Turn(n) if n % 2 != 0 => { let (cx, cy, w, h) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2., r.width() / 2., r.height() / 2.); Rect { x0: cx - h, y0: cy - w, x1: cx + h, y1: cy + w } } Alter::Crop(c) => c, _ => r };
        self.content.crop = None;
        self.content.want = Some((page, Want::Picture(to)));
        self.ask(Edit::Image { page, at, change }, with, None, false, cx);
    }

    pub(super) fn content_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if !self.content.on { return false }
        let still = self.content.tool.is_none() && self.quiet_now();
        let grip = self.grip_at(p).filter(|_| still);
        let over = if still && self.content.crop.is_none() { self.content_at(p) } else { None };
        let at = if matches!(self.content.tool, Some(New::Picture(..))) { self.on_page(p).map(|(n, x, y)| (n, (x, y))) } else { None };
        if (grip, over, at) != (self.content.grip, self.content.over, self.content.pointer) { (self.content.grip, self.content.over, self.content.pointer) = (grip, over, at); cx.notify() }
        true
    }
    pub(super) fn content_cursor(&self) -> Option<CursorStyle> {
        if !self.content.on { return None }
        Some(match (&self.content.act, &self.content.tool) {
            (Some(Act::Move { by, .. }), _) if by.0 != 0. || by.1 != 0. => CursorStyle::ClosedHand,
            (Some(Act::Size { side, .. }), _) => super::tools::side_cursor(*side),
            (_, Some(_)) => CursorStyle::Crosshair,
            _ => match (self.content.grip, self.content.over) { (Some(s), _) => super::tools::side_cursor(s), (_, Some(_)) => CursorStyle::PointingHand, _ => CursorStyle::Arrow },
        })
    }

    /// Esc: one thing at a time, the mode last.
    pub(super) fn close_content(&mut self, cx: &mut Context<Self>) -> bool {
        let c = &mut self.content;
        if !c.on { return false }
        let some = c.act.take().is_some() || self.edit.menu.take().is_some() || c.tool.take().is_some() || c.crop.take().is_some() || c.picked.take().is_some();
        if !some { self.edit_content(false, cx) }
        cx.notify();
        true
    }

    // ---- typed in

    pub(super) fn type_content(&mut self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, i, p)) = self.paragraph().map(|(a, b, p)| (a, b, p.clone())) else { return };
        let caret = at.and_then(|q| self.on_page(q)).and_then(|(n, x, y)| {
            let t = self.cache.texts.get(&n)?;
            Some(caret_in(&p.text, t.text.get(select::nearest(t, x, y)?..)?, (y - p.rect.y0) / p.rect.height().max(1.)))
        });
        let (rect, words) = (p.rect, p.text.clone());
        self.start_typing(page, Some((i, p)), rect, Type::default(), &words, window, cx);
        if let (Some(c), Some(t)) = (caret, &self.content.typing) { t.field.update(cx, |f, cx| f.select_range(c..c, cx)) }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_typing(&mut self, page: usize, of: Option<(usize, Paragraph)>, rect: Rect, set: Type, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut f = TextField::new("", cx);
            (f.wrap, f.multiline, f.max_len) = (true, true, Some(50_000));
            f.set_text(words, cx);
            f
        });
        let _sub = cx.subscribe_in(&field, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Cancel | TextFieldEvent::SecondarySubmit => { v.finish_content(cx); window.focus(&v.focus, cx); cx.notify() }
            _ => cx.notify(),
        });
        window.focus(&field.focus_handle(cx), cx);
        let has = of.as_ref().is_some_and(|(_, p)| !p.family.is_empty() && cx.text_system().all_font_names().contains(&p.family));
        let ground = self.ground(page, &rect);
        self.content.act = None;
        self.content.typing = Some(Typing { page, of, rect, set, field, ground, has, _sub });
        cx.notify();
    }

    /// The colour most of the paper around `r` is.
    fn ground(&self, page: usize, r: &Rect) -> Rgb {
        let Some(s) = self.sheets.all.get(page) else { return [1.; 3] };
        let (mut seen, mut spots) = (HashMap::<[u8; 3], usize>::new(), vec![]);
        for i in 0..=12 { let t = i as f32 / 12.; let x = r.x0 + (r.x1 - r.x0) * t; spots.extend([(x, r.y0 - 1.5), (x, r.y1 + 1.5)]) }
        for (k, p) in self.cache.sharp.iter().filter(|(k, _)| k.page == page) {
            let (f, z) = (k.w as f32 / s.w * s.k, p.im.size(0));
            let Some(px) = p.im.as_bytes(0) else { continue };
            for q in &spots {
                let (x, y) = (q.0 * f - (k.tile.0 * super::pages::TILE) as f32, q.1 * f - (k.tile.1 * super::pages::TILE) as f32);
                if x < 0. || y < 0. || x as i32 >= z.width.0 || y as i32 >= z.height.0 { continue }
                let i = (y as usize * z.width.0 as usize + x as usize) * 4;
                if let Some(c) = px.get(i..i + 3) { *seen.entry([c[2], c[1], c[0]]).or_insert(0) += 1 }
            }
        }
        seen.into_iter().max_by_key(|s| s.1).map_or([1.; 3], |(c, _)| c.map(|v| v as f32 / 255.))
    }

    /// What was typed and isn't in the file yet.
    pub(super) fn content_edit(&self, cx: &App) -> Option<Edit> {
        let t = self.content.typing.as_ref()?;
        let words = t.field.read(cx).text.trim_end().to_string();
        match &t.of {
            Some((at, p)) => (words != p.text.trim_end() || t.set != Type::default()).then(|| Edit::Reword { page: t.page, at: *at, was: p.text.clone(), text: if words == p.text.trim_end() { p.text.clone() } else { words }, set: t.set.clone(), to: None }),
            None => (!words.trim().is_empty()).then(|| Edit::Write { page: t.page, rect: t.rect, text: words, set: t.set.clone() }),
        }
    }

    pub(super) fn finish_content(&mut self, cx: &mut Context<Self>) {
        let e = self.content_edit(cx);
        let Some(t) = self.content.typing.take() else { return };
        let Some(e) = e else { return };
        let (page, rect) = (t.page, t.rect);
        let words = match &e { Edit::Reword { text, .. } | Edit::Write { text, .. } => text.clone(), _ => return };
        self.content.picked = None;
        self.content.want = (!words.is_empty()).then_some((page, Want::Words(words, rect)));
        self.ask(e, vec![], Some((page, Seen::Typed(Rc::new(Typed { t })))), false, cx);
    }

    /// The words picked, or being typed, or about to be, otherwise.
    pub(super) fn dress(&mut self, new: Type, cx: &mut Context<Self>) {
        self.edit.menu = None;
        cx.notify();
        let onto = |t: &mut Type| {
            macro_rules! over { ($($f:ident),*) => { $(if new.$f.is_some() { t.$f = new.$f.clone() })* } }
            over!(size, color, bold, italic, family, align, lead);
        };
        if let Some(t) = &mut self.content.typing { onto(&mut t.set); if t.of.is_some() { return } }
        if self.content.picked.is_none() { return onto(&mut self.content.look) }
        if !self.quiet_now() { return }
        let Some((page, at, p)) = self.paragraph() else { return };
        let (words, rect) = (p.text.clone(), p.rect);
        self.content.want = Some((page, Want::Words(words.clone(), rect)));
        self.ask(Edit::Reword { page, at, was: words.clone(), text: words, set: new, to: None }, vec![], None, false, cx);
    }

    // ---- as it looks

    /// The boxes of page `n`'s paragraphs and pictures.
    pub(super) fn content_boxes(&self, n: usize) -> Vec<(Rect, Option<Hsla>, Option<Hsla>)> {
        if !self.content.on { return vec![] }
        let blue: Hsla = rgb(BLUE).into();
        let mut out = vec![];
        if let Some(c) = self.contents(n) && self.content.crop.is_none() && self.content.typing.is_none() {
            let over = |w: What| self.content.over.is_some_and(|o| o.page == n && o.what == w);
            let edge = |on: bool| Some(blue.opacity(if on { 0.9 } else { 0.28 }));
            let wide = |r: &Rect| Rect { x0: r.x0 - 1.5, y0: r.y0 - 1.5, x1: r.x1 + 1.5, y1: r.y1 + 1.5 };
            out.extend(c.images.iter().enumerate().map(|(i, w)| (w.rect, None, edge(over(What::Picture(i))))));
            out.extend(c.words.iter().enumerate().map(|(i, w)| (wide(&w.rect), over(What::Words(i)).then_some(blue.opacity(0.06)), edge(over(What::Words(i))))));
        }
        // what a crop leaves out
        if let (Some(c), Some(it)) = (self.content.crop, self.content.picked) && it.page == n {
            let (w, dim) = (it.rect, Some(gpui::black().opacity(0.45)));
            out.extend([Rect { y1: c.y0, ..w }, Rect { y0: c.y1, ..w }, Rect { y0: c.y0, y1: c.y1, x1: c.x0, ..w }, Rect { y0: c.y0, y1: c.y1, x0: c.x1, ..w }].map(|r| (r, dim, None)));
        }
        if let Some(Act::Draw { page, from, to }) = &self.content.act && *page == n { out.push((boxed(*from, *to), Some(blue.opacity(0.08)), Some(blue))) }
        if let (Some((page, at)), Some(New::Picture(_, tall))) = (self.content.pointer, &self.content.tool) && page == n { out.push((self.picture_box(n, at, *tall), Some(blue.opacity(0.12)), Some(blue))) }
        out
    }

    pub(super) fn content_frame(&self, n: usize) -> Option<Frame> {
        let it = self.content.picked.filter(|p| p.page == n && self.content.typing.is_none())?;
        let r = self.content.crop.unwrap_or(it.rect);
        Some(match &self.content.act {
            Some(Act::Move { by, .. }) => Frame { boxes: vec![Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 }], dots: vec![] },
            Some(Act::Size { to, .. }) => Frame { boxes: vec![*to], dots: vec![] },
            _ => Frame { boxes: vec![r], dots: self.grips(&it).into_iter().map(|h| h.1).collect() },
        })
    }
    /// What is being moved or sized, there already.
    pub(super) fn content_moved(&self, n: usize) -> Option<Seen> {
        let it = self.content.picked.filter(|p| p.page == n && self.content.crop.is_none())?;
        let r = it.rect;
        match &self.content.act {
            Some(Act::Move { by, .. }) if *by != (0., 0.) => Some(Seen::Moved { from: r, to: Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 } }),
            Some(Act::Size { to, .. }) if matches!(it.what, What::Picture(_)) => Some(Seen::Moved { from: r, to: *to }),
            _ => None,
        }
    }

    /// The field over the page: the words as they will be, near enough, on the paper's own colour.
    fn typing_box(&self, t: &Typing, live: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = self.sheets.all.get(t.page)?.k;
        let p = t.of.as_ref().map(|o| &o.1);
        let size = t.set.size.or(p.map(|p| p.size)).unwrap_or(12.);
        let lead = t.set.lead.or(p.map(|p| p.lead)).filter(|l| (0.9..4.).contains(l)).unwrap_or(1.35);
        let align = t.set.align.or(p.map(|p| p.align)).unwrap_or_default();
        let ink = rgb_of(t.set.color.or(p.map(|p| p.color)).unwrap_or([0.; 3]));
        let family: SharedString = match (&t.set.family, p) {
            (Some(f), _) => f.clone().into(),
            (_, Some(p)) if t.has => p.family.clone().into(),
            (_, Some(p)) if p.mono => families()[5].1.into(),
            (_, Some(p)) if p.serif => families()[4].1.into(),
            _ => "Arial".into(),
        };
        let mut face = font(family);
        if t.set.bold.unwrap_or(p.is_some_and(|p| p.bold)) { face.weight = FontWeight::BOLD }
        if t.set.italic.unwrap_or(p.is_some_and(|p| p.italic)) { face.style = FontStyle::Italic }
        t.field.update(cx, |f, _| {
            (f.size, f.line_height, f.color, f.caret_color, f.hide_caret) = (size * k, size * lead * k, ink, Some(ink), !live);
            f.align = match align { Align::Center => crate::model::Align::Center, Align::Right => crate::model::Align::Right, _ => crate::model::Align::Left };
            f.font_runs = Some(Rc::new(move |s: &str| vec![(s.len(), face.clone())]));
        });
        // several lines say how wide they are; one alone may go as far as there is room, both ways from the middle
        let mut r = t.rect;
        if let Some(p) = p.filter(|p| p.rect.height() < p.size * 1.8) { match align { Align::Center => { let c = (r.x0 + r.x1) / 2.; let half = (p.room - c).min(c - 12.).max(r.width() / 2.); (r.x0, r.x1) = (c - half, c + half) } Align::Right => r.x0 = (r.x0 - 40.).max(12.), _ => r.x1 = p.room.max(r.x1) } }
        let b = self.in_pane(t.page, &r)?;
        // a line's words stand in the middle of its height, and the box starts at the words
        let up = if p.is_some() { (lead - 1.) / 2. * size * k } else { 0. };
        let pad = px(3.);
        Some(div().absolute().left(b.left() - pad).top(b.top() - px(up) - pad).w(b.size.width + pad * 2. + px(2.)).min_h(b.size.height + px(up * 2.) + pad * 2.).p(pad).bg(rgb_of(t.ground))
            .when(live, |d| d.occlude().cursor(CursorStyle::IBeam).shadow(vec![BoxShadow { color: rgb(BLUE).into(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false }]).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
            .child(t.field.clone()).into_any_element())
    }

    pub(super) fn content_view(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let typed: Vec<Rc<Typed>> = self.edit.ghosts.iter().filter_map(|g| match &g.what { Seen::Typed(t) => Some(t.clone()), _ => None }).collect();
        let mut out: Vec<AnyElement> = typed.iter().filter_map(|t| self.typing_box(&t.t, false, cx)).collect();
        if let Some(t) = &self.content.typing { out.extend(self.typing_box(t, true, cx)) }
        out.extend(self.content_picked_bar(cx));
        out
    }

    pub(super) fn content_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.content.on { return None }
        let sep = || ButtonGroupSeparator::new().my(px(6.));
        let (words, picture) = (matches!(self.content.tool, Some(New::Words)), matches!(self.content.tool, Some(New::Picture(..))));
        let undo = |id: &'static str, icon: &'static str, tip: &str, keys: &str, back: bool, n: usize, cx: &mut Context<Self>| Button::ghost(id).icon(icon).disabled(n == 0)
            .tip_label(crate::design::tooltip::doc_tip(tip, Some(keys), None), TipSide::Below).on_click(cx.listener(move |v, _, _, cx| v.step_edit(back, cx)));
        let bar = Toolbar::new("pdf-content-tools").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Button::ghost("pdf-c-select").icon("pointer").selected(!words && !picture).tip_label(tr("选择", "Select").into(), TipSide::Below).on_click(cx.listener(|v, _, _, cx| { v.content.tool = None; cx.notify() })))
            .child(sep())
            .child(Button::ghost("pdf-c-words").editor_icon("type").label(tr("加文字", "Add text")).selected(words).on_click(cx.listener(move |v, _, window, cx| {
                v.finish_content(cx);
                window.focus(&v.focus, cx);
                (v.content.tool, v.content.picked, v.content.crop) = (if words { None } else { Some(New::Words) }, None, None);
                cx.notify()
            })))
            .child(Button::ghost("pdf-c-picture").icon("excalidraw/image").label(tr("加图片", "Add picture")).selected(picture).on_click(cx.listener(|v, _, _, cx| { v.finish_content(cx); v.pick_file(Pick::OnPage, cx) })))
            .child(sep())
            .child(undo("pdf-c-undo", "arrow-undo", text("撤销"), "⌘ + Z", true, self.edit.undo, cx))
            .child(undo("pdf-c-redo", "arrow-redo", text("重做"), "⌘ + Shift + Z", false, self.edit.redo, cx))
            .child(sep())
            .child(Button::ghost("pdf-c-done").label(tr("完成", "Done")).on_click(cx.listener(|v, _, window, cx| { window.focus(&v.focus, cx); v.edit_content(false, cx) })));
        let top = if self.find.is_some() { 56. } else { 8. };
        let look = words.then(|| self.dress_bar(None, &self.content.look, cx));
        Some(div().absolute().top(px(top)).left_0().right_0().flex().flex_col().items_center().gap(px(6.)).child(bar).children(look).into_any_element())
    }

    /// How words look: face, size, weight, colour, where their lines stand.
    fn dress_bar(&self, p: Option<&Paragraph>, set: &Type, cx: &mut Context<Self>) -> Toolbar {
        let sep = || ButtonGroupSeparator::new().my(px(6.));
        let drop = |b: Button, m: Menu, cx: &mut Context<Self>| {
            let spots = self.spots.clone();
            b.icon_end("chevron-down").selected(self.edit.menu == Some(m)).has_popup().child(canvas(move |b, _, _| { spots.borrow_mut().insert(m, b); }, |_, _, _, _| {}).absolute().inset_0())
                // the field keeps the keys
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |v, _, _, cx| { v.edit.menu = if v.edit.menu == Some(m) { None } else { Some(m) }; cx.notify() }))
        };
        let family = set.family.clone().map(|f| families().iter().find(|n| n.1 == f).map_or(f, |n| n.0.to_string())).unwrap_or_else(|| if p.is_some() { tr("原字体", "Original") } else { "Arial" }.into());
        let size = set.size.or(p.map(|p| p.size)).unwrap_or(12.);
        let (bold, italic) = (set.bold.unwrap_or(p.is_some_and(|p| p.bold)), set.italic.unwrap_or(p.is_some_and(|p| p.italic)));
        let now = set.color.or(p.map(|p| p.color)).unwrap_or([0.; 3]);
        let align = set.align.or(p.map(|p| p.align)).unwrap_or_default();
        let near = |a: Rgb, b: Rgb| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02);
        let keep = |b: Button| b.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        let mut inks: Vec<Rgb> = INKS.to_vec();
        if !inks.iter().any(|c| near(*c, now)) { inks.insert(0, now) }
        Toolbar::new("pdf-dress").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(drop(Button::ghost("pdf-d-family").label(family), Menu::Family, cx))
            .child(drop(Button::ghost("pdf-d-size").label(points(size)), Menu::Size, cx))
            .child(sep())
            .child(keep(Button::ghost("pdf-d-bold").icon("bold").selected(bold).tip_label(text("粗体").into(), TipSide::Above).on_click(cx.listener(move |v, _, _, cx| v.dress(Type { bold: Some(!bold), ..Type::default() }, cx)))))
            .child(keep(Button::ghost("pdf-d-italic").icon("italic").selected(italic).tip_label(text("斜体").into(), TipSide::Above).on_click(cx.listener(move |v, _, _, cx| v.dress(Type { italic: Some(!italic), ..Type::default() }, cx)))))
            .child(drop(Button::ghost("pdf-d-align").editor_icon(match align { Align::Center => "align-center", Align::Right => "align-right", Align::Justify => "align-justify", _ => "align-left" }), Menu::Align, cx))
            .child(sep())
            .children(inks.into_iter().enumerate().map(|(i, c)| div().h(px(32.)).px(px(3.)).flex().items_center().on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(Swatch::new(("pdf-d-ink", i), rgb_of(c)).sized(20.).selected(near(c, now)).cursor_control().on_click(cx.listener(move |v, _, _, cx| v.dress(Type { color: Some(c), ..Type::default() }, cx))))))
    }

    /// By what is picked, or being typed in.
    fn content_picked_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.content.on || self.content.act.is_some() || self.content.tool.is_some() || self.moving != super::Moving::Still { return None }
        let sep = || ButtonGroupSeparator::new().my(px(6.));
        let tool = |id: &'static str, icon: &'static str, tip: &str| Button::ghost(id).icon(icon).tip_label(tip.to_string(), TipSide::Above);
        let (page, rect, bar) = if let Some(t) = &self.content.typing { (t.page, t.rect, self.dress_bar(t.of.as_ref().map(|o| &o.1), &t.set, cx)) }
            else if let Some((page, _, p)) = self.paragraph() {
                (page, p.rect, self.dress_bar(Some(p), &Type::default(), cx).child(sep())
                    .child(tool("pdf-c-type", "pen-line", tr("改文字", "Edit text")).on_click(cx.listener(|v, _, window, cx| v.type_content(None, window, cx))))
                    .child(tool("pdf-c-x", "bin", text("删除")).on_click(cx.listener(|v, _, _, cx| { v.remove_content(cx); }))))
            } else if let Some((page, i)) = self.picture() {
                let bar = Toolbar::new("pdf-picture-bar").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                (page, i.rect, match self.content.crop {
                    Some(c) => bar.child(Button::ghost("pdf-c-uncrop-no").label(text("取消")).on_click(cx.listener(|v, _, _, cx| { v.content.crop = None; cx.notify() })))
                        .child(Button::ghost("pdf-c-crop-yes").icon("check").label(tr("裁剪", "Crop")).on_click(cx.listener(move |v, _, _, cx| v.alter(Alter::Crop(c), vec![], cx)))),
                    None => {
                        let (whole, spots, opacity) = (i.rect, self.spots.clone(), i.opacity);
                        let more = { let spots = self.spots.clone(); canvas(move |b, _, _| { spots.borrow_mut().insert(Menu::Picture, b); }, |_, _, _, _| {}).absolute().inset_0() };
                        bar.child(Button::ghost("pdf-c-replace").editor_icon("replace").label(tr("替换", "Replace")).on_click(cx.listener(|v, _, _, cx| v.pick_file(Pick::Instead, cx))))
                            .child(tool("pdf-c-crop", "excalidraw/crop", tr("裁剪", "Crop")).on_click(cx.listener(move |v, _, _, cx| { v.content.crop = Some(whole); cx.notify() })))
                            .child(sep())
                            .child(tool("pdf-c-left", "pdf-turn-left", tr("向左转", "Rotate left")).on_click(cx.listener(|v, _, _, cx| v.alter(Alter::Turn(-1), vec![], cx))))
                            .child(tool("pdf-c-right", "pdf-turn-right", tr("向右转", "Rotate right")).on_click(cx.listener(|v, _, _, cx| v.alter(Alter::Turn(1), vec![], cx))))
                            .child(Button::ghost("pdf-c-opacity").label(format!("{}%", (opacity * 100.).round())).icon_end("chevron-down").has_popup().selected(self.edit.menu == Some(Menu::Opacity)).tip_label(tr("不透明度", "Opacity").into(), TipSide::Above)
                                .child(canvas(move |b, _, _| { spots.borrow_mut().insert(Menu::Opacity, b); }, |_, _, _, _| {}).absolute().inset_0())
                                .on_click(cx.listener(|v, _, _, cx| { v.edit.menu = if v.edit.menu == Some(Menu::Opacity) { None } else { Some(Menu::Opacity) }; cx.notify() })))
                            .child(sep())
                            .child(tool("pdf-c-more", "ellipsis", tr("更多", "More")).has_popup().selected(self.edit.menu == Some(Menu::Picture)).child(more)
                                .on_click(cx.listener(|v, _, _, cx| { v.edit.menu = if v.edit.menu == Some(Menu::Picture) { None } else { Some(Menu::Picture) }; cx.notify() })))
                            .child(tool("pdf-c-px", "bin", text("删除")).on_click(cx.listener(|v, _, _, cx| { v.remove_content(cx); })))
                    }
                })
            } else { return None };
        let b = self.in_pane(page, &rect)?;
        let (_, _, vw, vh) = self.window_on();
        if b.bottom() < px(0.) || b.top() > px(vh) { return None }
        let h = crate::design::toolbar::TOOLBAR_H;
        // typed in, it grows downwards: the bar stays above, or under the tools
        let above = f32::from(b.top()) - h - 14.;
        let y = if above >= 56. || self.content.typing.is_some() { above.max(56.) } else { (f32::from(b.bottom()) + 14.).clamp(56., (vh - h - 72.).max(56.)) };
        let x = f32::from(b.center().x).clamp(270_f32.min(vw / 2.), (vw - 270.).max(vw / 2.));
        Some(div().absolute().top(px(y)).left(px(x - 350.)).w(px(700.)).flex().justify_center().child(bar).into_any_element())
    }

    /// The rows of a menu of this mode's: the list, how many rows, how many lines between them.
    pub(super) fn content_menu(&self, m: Menu, list: Popover, cx: &mut Context<Self>) -> (Popover, usize, usize) {
        let list = list.w(px(crate::design::menu_w::SM));
        let t = self.content.typing.as_ref();
        let p = t.and_then(|t| t.of.as_ref().map(|o| &o.1)).or_else(|| self.paragraph().map(|p| p.2));
        let set = match t { Some(t) => t.set.clone(), None if p.is_some() => Type::default(), None => self.content.look.clone() };
        let row = |id: usize, label: String, on: bool, new: Type, cx: &mut Context<Self>| MenuItem::new(("pdf-dress-row", id)).label(label).checked(on)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |v, _, _, cx| v.dress(new.clone(), cx)));
        let alter = |id: &'static str, icon: &'static str, label: &str, a: Alter, cx: &mut Context<Self>| MenuItem::new(id).icon(icon).label(label.to_string()).on_click(cx.listener(move |v, _, _, cx| v.alter(a, vec![], cx)));
        match m {
            Menu::Family => (list.children(families().into_iter().enumerate().map(|(i, (name, f))| row(i, name.into(), set.family.as_deref().unwrap_or(if p.is_some() { "" } else { "Arial" }) == f, Type { family: Some(f.into()), ..Type::default() }, cx))), 6, 0),
            Menu::Align => (list.children([(tr("左对齐", "Left"), Align::Left), (tr("居中", "Center"), Align::Center), (tr("右对齐", "Right"), Align::Right), (tr("两端对齐", "Justify"), Align::Justify)].into_iter().enumerate()
                .map(|(i, (name, a))| row(i, name.into(), set.align.or(p.map(|p| p.align)).unwrap_or_default() == a, Type { align: Some(a), ..Type::default() }, cx))), 4, 0),
            Menu::Opacity => {
                let now = self.picture().map_or(1., |p| p.1.opacity);
                (list.children([100, 80, 60, 40, 20].into_iter().enumerate().map(|(i, n)| { let v = n as f32 / 100.; MenuItem::new(("pdf-opacity", i)).label(format!("{n}%")).checked((now - v).abs() < 0.01).on_click(cx.listener(move |me, _, _, cx| me.alter(Alter::Opacity(v), vec![], cx))) })), 5, 0)
            }
            Menu::Picture => {
                let cropped = self.picture().is_some_and(|p| p.1.cropped);
                (list.child(alter("pdf-i-across", "pdf-flip-across", tr("左右翻转", "Flip horizontally"), Alter::FlipAcross, cx)).child(alter("pdf-i-down", "pdf-flip-down", tr("上下翻转", "Flip vertically"), Alter::FlipDown, cx))
                    .child(MenuSeparator::new())
                    .child(alter("pdf-i-front", "excalidraw/bring-to-front", tr("移到最前", "Bring to front"), Alter::Front, cx)).child(alter("pdf-i-back", "excalidraw/send-to-back", tr("移到最后", "Send to back"), Alter::Back, cx))
                    .when(cropped, |l| l.child(MenuSeparator::new()).child(alter("pdf-i-uncrop", "restore", tr("还原裁剪", "Undo crop"), Alter::Uncrop, cx))), 4 + cropped as usize, 1 + cropped as usize)
            }
            _ => {
                let now = set.size.or(p.map(|p| p.size)).unwrap_or(12.);
                (list.children(SIZES.iter().enumerate().map(|(i, z)| row(i, points(*z), (now - z).abs() < 0.1, Type { size: Some(*z), ..Type::default() }, cx))), SIZES.len(), 0)
            }
        }
    }
}

fn points(z: f32) -> String { let z = (z * 10.).round() / 10.; format!("{z}") }
fn rgb_of(c: Rgb) -> Hsla { Rgba { r: c[0], g: c[1], b: c[2], a: 1. }.into() }
/// The same words, however their lines broke.
fn same_words(a: &str, b: &str) -> bool { a.chars().filter(|c| !c.is_whitespace()).eq(b.chars().filter(|c| !c.is_whitespace())) }

#[cfg(test)]
mod tests {
    #[test]
    fn the_caret_where_the_pointer_was() {
        let p = "one two three one two four";
        assert_eq!(super::caret_in(p, "two\nthree one", 0.), 4);
        // the second of two alike, further down
        assert_eq!(super::caret_in(p, "one two", 0.9), 14);
        assert_eq!(super::caret_in(p, "elsewhere", 0.5), p.len());
        assert!(super::same_words("a b\nc", "ab c") && !super::same_words("ab", "abc"));
    }
}
