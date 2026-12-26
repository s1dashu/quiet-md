//! A PDF's own words and pictures, changed (编辑内容): a paragraph picked, moved, made wider, dressed
//! otherwise and typed in where it is; words and pictures added to the page; a picture moved, sized,
//! turned, cropped, replaced. What it does to the file is `quiet_pdf::edit`'s `Reword`, `Write` and
//! `Image`.

use super::edit::{INKS, Rgb, SIZES, Seen, boxed, handles, inside, sized};
use super::clip::{More, around, meets};
use super::lift::{Kind, shifted};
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
#[derive(Clone)]
enum Want { Words(String, Rect), Picture(Rect) }
impl Want {
    fn rect(&self) -> Rect { match self { Want::Words(_, r) | Want::Picture(r) => *r } }
    /// Each of `all`, no two of them the same.
    fn find_all(all: &[Want], c: &Contents) -> Vec<Option<(What, Rect)>> {
        let mut taken = vec![];
        all.iter().map(|w| { let f = w.find(c, &taken)?; taken.push(f.0); Some(f) }).collect()
    }
    fn find(&self, c: &Contents, taken: &[What]) -> Option<(What, Rect)> {
        let far = |a: &Rect, b: &Rect| (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs();
        match self {
            Want::Words(t, r) => c.words.iter().enumerate().filter(|(i, w)| same_words(&w.text, t) && !taken.contains(&What::Words(*i))).min_by(|a, b| far(&a.1.rect, r).total_cmp(&far(&b.1.rect, r))).map(|(i, w)| (What::Words(i), w.rect)),
            Want::Picture(r) => c.images.iter().enumerate().filter(|(i, _)| !taken.contains(&What::Picture(*i))).min_by(|a, b| far(&a.1.rect, r).total_cmp(&far(&b.1.rect, r))).map(|(i, w)| (What::Picture(i), w.rect)),
        }
    }
}

/// A change to a paragraph or a picture; a move or taking away, to several.
enum Do { Place(Rect), Shift(Pt), Alter(Alter, Vec<u8>), Dress(Type), Remove }
struct Due { page: usize, who: Vec<Want>, /// Their places in the page as last read, when that is still so.
    at: Option<Vec<What>>, what: Do, ghost: Option<u64> }
impl Do {
    /// A move by itself, without what is added to it from one not made yet.
    fn now(&self) -> Option<Do> { if let Do::Shift(by) = self { Some(Do::Shift(*by)) } else { None } }
    /// What it makes of what was read of the page, before the page is read again.
    fn ahead(&self, c: &mut Contents, w: What) {
        match (self, w) {
            (Do::Place(to), What::Words(i)) => if let Some(w) = c.words.get_mut(i) { let h = w.rect.height(); w.rect = Rect { y1: to.y0 + h, ..*to } },
            (Do::Place(to) | Do::Alter(Alter::Crop(to), _), What::Picture(i)) => if let Some(w) = c.images.get_mut(i) { w.rect = *to },
            (Do::Alter(Alter::Turn(n), _), What::Picture(i)) => if let Some(w) = c.images.get_mut(i) { w.rect = turned(&w.rect, *n) },
            (Do::Alter(Alter::Opacity(o), _), What::Picture(i)) => if let Some(w) = c.images.get_mut(i) { w.opacity = *o },
            (Do::Shift(by), What::Words(i)) => if let Some(w) = c.words.get_mut(i) { w.rect = shifted(&w.rect, *by) },
            (Do::Shift(by), What::Picture(i)) => if let Some(w) = c.images.get_mut(i) { w.rect = shifted(&w.rect, *by) },
            // nowhere, but the others keep their places
            (Do::Remove, What::Words(i)) => if let Some(w) = c.words.get_mut(i) { w.rect = Rect::default() },
            (Do::Remove, What::Picture(i)) => if let Some(w) = c.images.get_mut(i) { w.rect = Rect::default() },
            _ => {}
        }
    }
}
/// `what` done to those at `at` on a page that is as `c` says.
fn edit_of(page: usize, c: &Contents, at: &[What], what: &Do) -> Option<Edit> {
    let one = |w: &What| Some(match w {
        What::Words(i) => {
            let p = c.words.get(*i)?;
            let t = || p.text.clone();
            let (text, set, to) = match what { Do::Place(to) => (t(), Type::default(), Some(*to)), Do::Shift(by) => (t(), Type::default(), Some(shifted(&p.rect, *by))), Do::Dress(s) => (t(), s.clone(), None), _ => (String::new(), Type::default(), None) };
            Edit::Reword { page, at: *i, was: t(), text, set, to }
        }
        What::Picture(i) => { let p = c.images.get(*i)?; Edit::Image { page, at: p.at, change: match what { Do::Place(to) => Alter::Place(*to), Do::Shift(by) => Alter::Place(shifted(&p.rect, *by)), Do::Alter(a, _) => *a, _ => Alter::Delete } } }
    });
    if let [w] = at { return one(w) }
    // the pictures from the last: one changed, those after it are at other places; paragraphs are found by what they say
    let mut all = at.iter().map(one).collect::<Option<Vec<_>>>()?;
    all.sort_by_key(|e| if let Edit::Image { at, .. } = e { usize::MAX - at } else { usize::MAX });
    Some(Edit::Together(all))
}
/// A box turned about its middle.
fn turned(r: &Rect, n: i32) -> Rect {
    if n % 2 == 0 { return *r }
    let (cx, cy, w, h) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2., r.width() / 2., r.height() / 2.);
    Rect { x0: cx - h, y0: cy - w, x1: cx + h, y1: cy + w }
}

pub(super) enum New { Words, /// Its bytes, and its height for its width.
    Picture(Arc<Vec<u8>>, f32, Option<Arc<RenderImage>>) }

enum Act { Draw { page: usize, from: Pt, to: Pt }, /// A box around what is to be picked, along with what was.
    Band { page: usize, from: Pt, to: Pt, base: Vec<Picked> }, Move { from: Pt, by: Pt }, Size { side: (i8, i8), to: Rect } }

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
    pub more: More<(usize, What), Picked>,
    over: Option<Picked>,
    /// The handle under the pointer.
    grip: Option<(i8, i8)>,
    act: Option<Act>,
    pub typing: Option<Typing>,
    /// Where in the window the pointer last was.
    at: Option<Point<Pixels>>,
    /// Who is picked, to be found again when the page has been read again.
    want: Option<(usize, Vec<Want>)>,
    /// Changes asked for while the page was changing: made once what they are about is found on it.
    due: std::collections::VecDeque<Due>,
    /// The part of the picture picked that is to stay.
    pub crop: Option<Rect>,
    pointer: Option<(usize, Pt)>,
    /// How new words look.
    look: Type,
}
impl Content {
    /// A change wasn't made: nothing new to find, and what was read is to be read again.
    pub(super) fn lost(&mut self) { self.want = None; for p in self.pages.values_mut() { p.0 = u32::MAX } }
    pub(super) fn anew(on: bool) -> Self { Content { on, ..Default::default() } }
}

const BLUE: u32 = 0x0090ff;

/// The families offered: one name for all, and the system's own.
fn families() -> [(&'static str, &'static str); 6] {
    let (hei, song, kai) = if cfg!(target_os = "macos") { ("PingFang SC", "Songti SC", "Kaiti SC") } else if cfg!(windows) { ("Microsoft YaHei", "SimSun", "KaiTi") } else { ("Noto Sans CJK SC", "Noto Serif CJK SC", "AR PL UKai CN") };
    [(tr("黑体", "Hei (sans)"), hei), (tr("宋体", "Song (serif)"), song), (tr("楷体", "Kai"), kai), ("Arial", "Arial"), ("Times New Roman", "Times New Roman"), ("Courier New", "Courier New")]
}

/// Whether the change may leave a page's text other than it was.
pub(super) fn rewrites(e: &Edit) -> bool { if let Edit::Together(all) = e { return all.iter().any(rewrites) } matches!(e, Edit::Paste { .. } | Edit::Reword { .. } | Edit::Write { .. } | Edit::Redact(_)) }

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
    /// What page `n` holds, as last read, with what has been asked for since.
    fn contents(&self, n: usize) -> Option<&Arc<Contents>> { self.content.pages.get(&n).map(|c| &c.1) }
    /// The same, when that is how the file has it: places among it are good for a change.
    pub(super) fn contents_fresh(&self, n: usize) -> Option<&Arc<Contents>> { let rev = self.rev(n); self.content.pages.get(&n).filter(|c| c.0 == rev && self.quiet_now()).map(|c| &c.1) }
    pub(super) fn contents_wanted(&self) -> Option<usize> {
        if !self.content.on { return None }
        let due = self.content.due.front().map(|d| d.page);
        due.into_iter().chain(self.shown.clone()).find(|n| self.content.pages.get(n).is_none_or(|c| c.0 != self.rev(*n)) && !self.cache.failed.contains_key(n))
    }

    fn who(&self, p: &Picked) -> Option<Want> { match p.what { What::Words(i) => self.contents(p.page)?.words.get(i).map(|w| Want::Words(w.text.clone(), w.rect)), What::Picture(i) => self.contents(p.page)?.images.get(i).map(|w| Want::Picture(w.rect)) } }
    fn place_of(&self, page: usize, w: What) -> Option<Rect> { let c = self.contents(page)?; match w { What::Words(i) => c.words.get(i).map(|w| w.rect), What::Picture(i) => c.images.get(i).map(|w| w.rect) } }

    /// All that is picked, the one picked first ahead.
    pub(super) fn content_picked(&self) -> Vec<Picked> { self.content.picked.into_iter().flat_map(|p| std::iter::once(p).chain(self.content.more.with(&(p.page, p.what)).iter().copied())).collect() }
    fn pick_these(&mut self, all: Vec<Picked>) {
        let mut all = all.into_iter();
        self.content.picked = all.next();
        self.content.more = self.content.picked.map_or_else(Default::default, |p| More::new((p.page, p.what), all.collect()));
        self.content.want = self.content.picked.map(|p| (p.page, self.content_picked().iter().filter_map(|p| self.who(p)).collect()));
    }
    /// To be picked once page `n` has them.
    pub(super) fn content_wanted(&mut self, n: usize, words: Vec<(String, Rect)>, pictures: Vec<Rect>) {
        self.pick_these(vec![]);
        self.content.crop = None;
        self.content.want = Some((n, words.into_iter().map(|w| Want::Words(w.0, w.1)).chain(pictures.into_iter().map(Want::Picture)).collect()));
    }
    /// Put on page `n`, as they were read elsewhere: there and picked from now on.
    pub(super) fn put_ahead(&mut self, n: usize, words: Vec<Paragraph>, pictures: Vec<Image>) {
        self.content_wanted(n, words.iter().map(|w| (w.text.clone(), w.rect)).collect(), pictures.iter().map(|i| i.rect).collect());
        if !self.can_edit() { return }
        let Some(c) = self.content.pages.get_mut(&n) else { return };
        let c = Arc::make_mut(&mut c.1);
        let (w, i) = (c.words.len(), c.images.len());
        c.words.extend(words);
        c.images.extend(pictures);
        let all = c.words.iter().enumerate().skip(w).map(|(i, w)| (What::Words(i), w.rect)).chain(c.images.iter().enumerate().skip(i).map(|(i, w)| (What::Picture(i), w.rect))).map(|(what, rect)| Picked { page: n, what, rect }).collect();
        self.pick_these(all);
    }
    /// All of a page's: of the one something is picked on, or the one being read.
    pub(super) fn pick_contents(&mut self, cx: &mut Context<Self>) {
        let (_, top, _, vh) = self.window_on();
        let n = self.content.picked.map_or_else(|| self.sheets.reading(top, vh), |p| p.page);
        (self.content.tool, self.content.crop) = (None, None);
        let all = self.contents_in(n, None);
        self.pick_these(all);
        cx.notify();
    }
    fn contents_in(&self, n: usize, r: Option<&Rect>) -> Vec<Picked> {
        let Some(c) = self.contents(n) else { return vec![] };
        let all = c.words.iter().enumerate().map(|(i, w)| (What::Words(i), w.rect)).chain(c.images.iter().enumerate().map(|(i, w)| (What::Picture(i), w.rect)));
        all.filter(|(_, b)| b.width() > 0. && r.is_none_or(|r| meets(b, r))).map(|(what, rect)| Picked { page: n, what, rect }).collect()
    }
    /// The change that takes all that is picked off its page.
    pub(super) fn content_off(&self) -> Option<Edit> {
        let all = self.content_picked();
        let page = all.first()?.page;
        edit_of(page, self.contents_fresh(page)?, &all.iter().map(|p| p.what).collect::<Vec<_>>(), &Do::Remove)
    }

    /// Something is done to what is picked: seen at once, and made as soon as it can be.
    fn change(&mut self, what: Do, seen: Option<Seen>, cx: &mut Context<Self>) {
        cx.notify();
        if !self.can_edit() { return self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx) }
        let all = self.content_picked();
        let Some(page) = all.first().map(|p| p.page) else { return };
        let Some(mut who) = all.iter().map(|p| self.who(p)).collect::<Option<Vec<_>>>() else { return };
        let ghost = self.show_ahead(seen.map(|s| (page, s)).into_iter().collect());
        let mut what = what;
        // moved again before it was: only where it ends counts
        let near = |a: &Rect, b: &Rect| (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs() < 0.1;
        let again = self.content.due.back().is_some_and(|d| d.page == page && d.who.len() == who.len() && match (&what, &d.what) {
            (Do::Place(_), Do::Place(to)) => near(to, &all[0].rect),
            (Do::Shift(_), Do::Shift(by)) => d.who.iter().zip(&all).all(|(w, p)| near(&shifted(&w.rect(), *by), &p.rect)),
            _ => false,
        });
        let now = what.now();
        if again && let Some(d) = self.content.due.pop_back() {
            if let Some(g) = d.ghost { self.edit.ghosts.retain(|x| x.id != g) }
            who = d.who;
            if let (Do::Shift(by), Do::Shift(was)) = (&mut what, d.what) { *by = (by.0 + was.0, by.1 + was.1) }
        }
        let fresh = self.contents_fresh(page).is_some();
        // the paragraph's or the picture's own place is said as it was read, so what is asked for is made of that
        let at: Vec<What> = all.iter().map(|p| p.what).collect();
        if let Some(c) = self.content.pages.get_mut(&page) { let c = Arc::make_mut(&mut c.1); for w in &at { now.as_ref().unwrap_or(&what).ahead(c, *w) } }
        if matches!(what, Do::Remove) { self.pick_these(vec![]) }
        else { let all = all.iter().map(|p| Picked { rect: self.place_of(page, p.what).unwrap_or(p.rect), ..*p }).collect(); self.pick_these(all) }
        self.content.over = self.content.at.filter(|_| self.content.tool.is_none()).and_then(|p| self.content_at(p));
        let at = if fresh { Some(at) } else { None };
        self.content.due.push_back(Due { page, who, at, what, ghost });
        self.run_due(cx);
    }

    /// The next change waiting, if nothing is on its way and the page it is on has been read since.
    pub(super) fn run_due(&mut self, cx: &mut Context<Self>) {
        while self.quiet_now() {
            let Some(d) = self.content.due.front() else { return };
            let page = d.page;
            if self.content.pages.get(&page).is_none_or(|c| c.0 != self.rev(page)) { return }
            let Some(d) = self.content.due.pop_front() else { return };
            let edit = d.at.as_ref().and_then(|at| {
                // what was read has it where it is going already: it is said from where it was
                let mut c = (**self.contents(page)?).clone();
                for (w, who) in at.iter().zip(&d.who) { match (*w, who) {
                    (What::Words(i), Want::Words(t, r)) => { let p = c.words.get_mut(i)?; (p.text, p.rect) = (t.clone(), *r) }
                    (What::Picture(i), Want::Picture(r)) => c.images.get_mut(i)?.rect = *r,
                    _ => return None,
                } }
                edit_of(page, &c, at, &d.what)
            });
            // it isn't there any more
            let Some(edit) = edit else { if let Some(g) = d.ghost { self.edit.ghosts.retain(|x| x.id != g) } continue };
            let with = if let Do::Alter(_, w) = d.what { w } else { vec![] };
            for o in &mut self.content.due { o.at = None }
            self.ask_shown(edit, with, d.ghost, false, cx);
            return
        }
    }
    /// What was asked for and not made yet won't be.
    pub(super) fn drop_due(&mut self) {
        for d in std::mem::take(&mut self.content.due) { if let Some(g) = d.ghost { self.edit.ghosts.retain(|x| x.id != g) } }
    }

    /// What is picked, and under the pointer.
    pub(super) fn content_near(&self) -> Vec<Picked> { self.content.picked.into_iter().chain(self.content.over).collect() }
    pub(super) fn content_drawn(&self) -> Option<usize> { if let Some(Act::Draw { page, .. } | Act::Band { page, .. }) = &self.content.act { Some(*page) } else { None } }
    pub(super) fn content_held(&self) -> Option<(usize, Kind, Rect)> {
        let it = self.content.picked.filter(|_| matches!(self.content.act, Some(Act::Move { .. } | Act::Size { .. })))?;
        Some(match self.several() { Some((page, all)) => (page, Kind::Group, around(&all)?), None => (it.page, kind_of(it.what), it.rect) })
    }
    /// The change a paragraph's side being dragged comes to, and what of the page it may move.
    pub(super) fn sizing_words(&self) -> Option<(usize, Edit, Rect)> {
        let (Some(Act::Size { to, .. }), Some(it)) = (&self.content.act, self.content.picked) else { return None };
        let What::Words(at) = it.what else { return None };
        let p = self.contents_fresh(it.page)?.words.get(at)?;
        let s = self.sheets.all.get(it.page)?;
        let (_, vy, _, vh) = self.window_on();
        let end = ((vy + vh - s.y) / s.k).min(s.h / s.k);
        (it.rect != *to).then(|| (it.page, Edit::Reword { page: it.page, at, was: p.text.clone(), text: p.text.clone(), set: Type::default(), to: Some(*to) }, Rect { x0: 0., y0: p.rect.y0.min(to.y0), x1: s.w / s.k, y1: end.max(p.rect.y1) }))
    }

    pub(super) fn contents_came(&mut self, n: usize, rev: u32, c: Contents) {
        // changed again since: what is known of it is as good
        if (rev != self.rev(n) || !self.quiet_now()) && self.content.pages.contains_key(&n) { return }
        let due: Vec<usize> = self.content.due.iter().map(|d| d.page).collect();
        self.content.pages.retain(|p, _| self.shown.contains(p) || due.contains(p));
        let mut c = c;
        for d in self.content.due.iter_mut().filter(|d| d.page == n) {
            d.at = Want::find_all(&d.who, &c).into_iter().map(|f| f.map(|f| f.0)).collect();
            for w in d.at.iter().flatten() { d.what.ahead(&mut c, *w) }
        }
        let had = self.content.pages.insert(n, (rev, Arc::new(c))).map_or(0, |p| p.1.images.len());
        if self.content.act.is_none() { self.content.over = self.content.at.filter(|_| self.content.tool.is_none() && self.content.crop.is_none()).and_then(|p| self.content_at(p)) }
        let far = |a: &Rect, b: &Rect| (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs();
        if let Some((_, want)) = self.content.want.as_ref().filter(|w| w.0 == n) && let Some(c) = self.contents(n) {
            // one picture less, and none where it was: it is the one that went
            let gone = matches!((&want[..], self.content.picked), ([Want::Picture(r)], Some(_)) if c.images.len() < had && !c.images.iter().any(|i| far(&i.rect, r) < 1.));
            let found: Vec<Picked> = if gone { vec![] } else { Want::find_all(want, c).into_iter().flatten().map(|(what, rect)| Picked { page: n, what, rect }).collect() };
            // held: it stays the one it was
            if !found.is_empty() { self.pick_these(found) } else { if self.content.act.is_none() { self.pick_these(vec![]) } self.content.want = None }
        } else if let Some(p) = self.content.picked.filter(|p| p.page == n) {
            // still there and still it, or no longer picked
            let now = self.place_of(n, p.what);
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
        let words = c.words.iter().enumerate().filter(|(_, w)| w.rect.width() > 0. && inside(&w.rect, (x, y), near)).min_by(|a, b| size(&a.1.rect).total_cmp(&size(&b.1.rect))).map(|(i, w)| Picked { page: n, what: What::Words(i), rect: w.rect });
        // the picture on top; of it and words, the one that covers the other. One to be seen through covers
        // nothing: a drawing, a faint one, one laid over the whole page
        let picture = c.images.iter().enumerate().rev().find(|(_, w)| inside(&w.rect, (x, y), 0.));
        let page = self.sheets.all.get(n).map_or(f32::MAX, |s| s.w * s.h / (s.k * s.k));
        let covers = |w: &Image, words: &Picked| w.pixels.is_some() && w.opacity > 0.99 && size(&w.rect) < page * 0.8 && matches!(words.what, What::Words(i) if c.words[i].z < w.z);
        words.filter(|t| !picture.is_some_and(|p| covers(p.1, t))).or_else(|| picture.map(|(i, w)| Picked { page: n, what: What::Picture(i), rect: w.rect }))
    }

    /// The sides `p` can be taken by: words only made wider or narrower.
    fn grips(&self, p: &Picked) -> Vec<((i8, i8), Pt)> {
        let r = self.content.crop.unwrap_or(p.rect);
        handles(&r).into_iter().filter(|h| matches!(p.what, What::Picture(_)) || h.0.1 == 0).collect()
    }
    fn grip_at(&self, p: Point<Pixels>) -> Option<(i8, i8)> {
        let it = self.content.picked.filter(|_| self.several().is_none())?;
        let (q, k) = (self.within(it.page, p)?, self.sheets.all.get(it.page)?.k);
        let near = |c: Pt| (c.0 - q.0).abs() * k <= super::edit::HANDLE && (c.1 - q.1).abs() * k <= super::edit::HANDLE;
        self.grips(&it).into_iter().find(|h| near(h.1)).map(|h| h.0)
    }

    pub(super) fn content_press(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.content.on { return false }
        cx.notify();
        self.edit.menu = None;
        self.content.at = Some(ev.position);
        let typed = self.content.typing.is_some();
        self.finish_content(cx);
        let Some((n, x, y)) = self.on_page(ev.position) else { return true };
        let Some(p) = self.within(n, ev.position) else { return true };
        if (x - p.0).abs() > 0.5 || (y - p.1).abs() > 0.5 {
            // a handle may stand out past the page's edge
            if let Some(side) = self.grip_at(ev.position) && let Some(it) = self.content.picked { self.content.act = Some(Act::Size { side, to: self.content.crop.unwrap_or(it.rect) }); return true }
            (self.content.picked, self.content.crop, self.content.want) = (None, None, None);
            return true
        }
        match self.content.tool.take() {
            Some(New::Words) => { self.content.tool = Some(New::Words); if !typed { self.content.act = Some(Act::Draw { page: n, from: p, to: p }) } return true }
            Some(New::Picture(bytes, tall, im)) => { self.put_on_page(n, self.picture_box(n, p, tall), bytes, im, cx); return true }
            None => {}
        }
        if self.contents(n).is_none() { return true }
        if let Some(side) = self.grip_at(ev.position) && let Some(it) = self.content.picked { self.content.act = Some(Act::Size { side, to: self.content.crop.unwrap_or(it.rect) }); return true }
        if self.content.crop.is_some() {
            // cropping goes on until it is done or put away
            if self.content.picked.is_some_and(|it| it.page == n && inside(&it.rect, p, 0.)) { return true }
            self.content.crop = None;
        }
        let hit = self.content_at(ev.position);
        let mut all = self.content_picked();
        if ev.modifiers.shift || ev.modifiers.secondary(cx) {
            // one more, or one less; those of one page at a time
            all.retain(|q| q.page == n);
            match hit {
                Some(h) => { match all.iter().position(|q| q.what == h.what) { Some(i) => { all.remove(i); } None => all.push(h) } self.pick_these(all) }
                None => self.content.act = Some(Act::Band { page: n, from: p, to: p, base: all }),
            }
            return true
        }
        let Some(h) = hit else {
            self.pick_these(vec![]);
            if self.contents(n).is_some_and(|c| c.words.is_empty() && c.images.is_empty()) { self.say(tr("这一页没有能改的文字和图片，文字可能是画出来的", "Nothing on this page can be edited. Its text may be drawn as shapes."), cx) }
            else { self.content.act = Some(Act::Band { page: n, from: p, to: p, base: vec![] }) }
            return true
        };
        // one of several: they go together
        if all.len() < 2 || !all.iter().any(|q| q.page == n && q.what == h.what) { self.pick_these(vec![h]) }
        self.content.act = Some(Act::Move { from: p, by: (0., 0.) });
        true
    }

    /// A picture new on page `n`: there from now on, to be dragged before the file has it.
    pub(super) fn put_on_page(&mut self, n: usize, rect: Rect, bytes: Arc<Vec<u8>>, im: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let seen = im.map(|im| (n, self.laid_on(n, Kind::Picture, rect, im)));
        self.content.tool = None;
        self.pick_these(vec![]);
        if self.can_edit() && let Some(c) = self.content.pages.get_mut(&n) {
            let c = Arc::make_mut(&mut c.1);
            c.images.push(Image { at: usize::MAX, rect, opacity: 1., pixels: Some((1, 1)), cropped: false, z: usize::MAX });
            self.content.picked = Some(Picked { page: n, what: What::Picture(c.images.len() - 1), rect });
        }
        self.content.want = Some((n, vec![Want::Picture(rect)]));
        self.ask(Edit::PutImage { page: n, rect }, bytes.to_vec(), seen, false, cx);
    }

    /// The right button: what is under it is picked, unless it is already.
    pub(super) fn content_right(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        self.finish_content(cx);
        (self.content.tool, self.content.crop, self.edit.menu) = (None, None, None);
        match self.content_at(p) {
            Some(h) => if !self.content_picked().iter().any(|q| q.page == h.page && q.what == h.what) { self.pick_these(vec![h]) },
            None => self.pick_these(vec![]),
        }
        cx.notify();
    }

    pub(super) fn content_drag(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some(act) = &self.content.act else { return false };
        self.content.at = Some(p);
        let page = match act { Act::Draw { page, .. } | Act::Band { page, .. } => *page, _ => match self.content.picked { Some(it) => it.page, None => return true } };
        let Some(p) = self.within(page, p) else { return true };
        let (it, crop) = (self.content.picked, self.content.crop);
        if let Some(Act::Band { from, to, base, .. }) = &mut self.content.act {
            *to = p;
            let (r, mut all) = (boxed(*from, p), base.clone());
            all.extend(self.contents_in(page, Some(&r)).into_iter().filter(|q| !all.iter().any(|b| b.what == q.what)).collect::<Vec<_>>());
            self.pick_these(all);
            cx.notify();
            return true
        }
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
            Some(Act::Band { .. }) | None => {}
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
            Act::Band { .. } => {}
            Act::Move { by, .. } => {
                let Some(it) = self.content.picked else { return true };
                let k = self.sheets.all.get(it.page).map_or(1., |s| s.k);
                if by.0.hypot(by.1) * k >= 3. { self.shift_content(by, cx); return true }
                // clicked, not dragged: that one alone, and words are typed in
                let Some(h) = self.content.at.and_then(|p| self.content_at(p)).filter(|h| self.content_picked().iter().any(|q| q.what == h.what)) else { return true };
                let alone = self.several().is_none();
                self.pick_these(vec![h]);
                if alone && let Some(text) = self.paragraph().map(|p| p.2.text.clone()) && self.can_edit() {
                    let at = self.content.at;
                    self.once_read(h.page, window, cx, move |v, window, cx| {
                        let still = v.content.act.is_none() && v.content.typing.is_none() && v.content.tool.is_none() && v.menu.is_none() && v.several().is_none();
                        if still && v.paragraph().is_some_and(|p| same_words(&p.2.text, &text)) { v.type_content(at, window, cx) }
                    })
                }
            }
            Act::Size { to, .. } => if self.content.crop.is_none() && let Some(it) = self.content.picked && it.rect != to { self.place_content(to, cx) },
        }
        true
    }

    fn shift_content(&mut self, by: Pt, cx: &mut Context<Self>) {
        if let Some((page, all)) = self.several() {
            let Some(r) = around(&all) else { return };
            let seen = self.land(page, Kind::Group, r, shifted(&r, by));
            return self.change(Do::Shift(by), Some(seen), cx)
        }
        if let Some(r) = self.content.picked.map(|it| it.rect) { self.place_content(shifted(&r, by), cx) }
    }

    /// What is picked, to another place or size.
    fn place_content(&mut self, to: Rect, cx: &mut Context<Self>) {
        let Some(it) = self.content.picked else { return };
        let same = (to.width() - it.rect.width()).abs() < 0.01;
        // narrower or wider, words break elsewhere: a stretched picture of them would lie
        let seen = if same || matches!(it.what, What::Picture(_)) { Some(self.land(it.page, kind_of(it.what), it.rect, to)) } else { self.tried(it.page) };
        self.change(Do::Place(to), seen, cx);
    }

    pub(super) fn nudge_content(&mut self, by: Pt, cx: &mut Context<Self>) -> bool {
        if !self.content.on || self.content.picked.is_none() || self.content.crop.is_some() { return false }
        self.shift_content(by, cx);
        true
    }

    pub(super) fn remove_content(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(it) = self.content.picked.filter(|_| self.content.on) else { return false };
        self.content.crop = None;
        let (kind, r) = match self.several() { Some((_, all)) => (Kind::Group, around(&all).unwrap_or(it.rect)), None => (kind_of(it.what), it.rect) };
        let seen = self.cut(it.page, kind, &r, None);
        self.change(Do::Remove, seen, cx);
        true
    }

    /// Another picture in the frame of the one picked, as large as fits in it.
    pub(super) fn replace_picture(&mut self, c: super::edit::Carried, cx: &mut Context<Self>) {
        self.edit.menu = None;
        self.content.crop = None;
        let Some(r) = self.picture().map(|p| p.1.rect) else { return };
        let (w, h) = if r.height() > r.width() * c.tall { (r.width(), r.width() * c.tall) } else { (r.height() / c.tall.max(1e-3), r.height()) };
        let (mx, my) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.);
        let to = Rect { x0: mx - w / 2., y0: my - h / 2., x1: mx + w / 2., y1: my + h / 2. };
        let seen = match (self.content.picked, c.im) { (Some(it), Some(im)) => self.swapped(it.page, &r, to, im), _ => None };
        self.change(Do::Alter(Alter::Replace, c.bytes.to_vec()), seen, cx);
        // its own shape from now on
        let Some(it) = self.content.picked else { return };
        if let (What::Picture(i), Some(p)) = (it.what, self.content.pages.get_mut(&it.page)) && let Some(w) = Arc::make_mut(&mut p.1).images.get_mut(i) { w.rect = to }
        self.content.picked = Some(Picked { rect: to, ..it });
        self.content.want = Some((it.page, vec![Want::Picture(to)]));
    }

    pub(super) fn alter(&mut self, change: Alter, with: Vec<u8>, cx: &mut Context<Self>) {
        self.edit.menu = None;
        cx.notify();
        let Some((page, i)) = self.picture() else { return };
        let r = i.rect;
        self.content.crop = None;
        let seen = if let Alter::Crop(c) = change { self.cut(page, Kind::Picture, &r, Some(c)) } else { None };
        self.change(Do::Alter(change, with), seen, cx);
    }

    pub(super) fn content_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if !self.content.on { return false }
        self.content.at = Some(p);
        let still = self.content.tool.is_none();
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
            _ => match (self.content.grip, self.content.over) { (Some(s), _) => super::tools::side_cursor(s), (_, Some(Picked { what: What::Words(_), .. })) => CursorStyle::IBeam, (_, Some(_)) => CursorStyle::PointingHand, _ => CursorStyle::Arrow },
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
    pub(super) fn ground(&self, page: usize, r: &Rect) -> Rgb {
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
        self.content.want = (!words.is_empty()).then_some((page, vec![Want::Words(words, rect)]));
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
        if self.paragraph().is_some() { self.change(Do::Dress(new), None, cx) }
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
            // a paragraph being set narrower pushes those under it down
            let still = !matches!((&self.content.act, self.content.picked), (Some(Act::Size { .. }), Some(p)) if p.page == n && matches!(p.what, What::Words(_)));
            let held = if matches!(self.content.act, Some(Act::Move { .. } | Act::Size { .. })) { self.content_picked() } else { vec![] };
            let moving = |w: What| held.iter().any(|p| p.page == n && p.what == w);
            out.extend(c.images.iter().enumerate().filter(|(i, w)| still && w.rect.width() > 0. && !moving(What::Picture(*i))).map(|(i, w)| (w.rect, None, edge(over(What::Picture(i))))));
            out.extend(c.words.iter().enumerate().filter(|(i, w)| still && w.rect.width() > 0. && !moving(What::Words(*i))).map(|(i, w)| (wide(&w.rect), over(What::Words(i)).then_some(blue.opacity(0.06)), edge(over(What::Words(i))))));
        }
        // what a crop leaves out
        if let (Some(c), Some(it)) = (self.content.crop, self.content.picked) && it.page == n {
            let (w, dim) = (it.rect, Some(gpui::black().opacity(0.45)));
            out.extend([Rect { y1: c.y0, ..w }, Rect { y0: c.y1, ..w }, Rect { y0: c.y0, y1: c.y1, x1: c.x0, ..w }, Rect { y0: c.y0, y1: c.y1, x0: c.x1, ..w }].map(|r| (r, dim, None)));
        }
        if let Some(Act::Draw { page, from, to } | Act::Band { page, from, to, .. }) = &self.content.act && *page == n { out.push((boxed(*from, *to), Some(blue.opacity(0.08)), Some(blue))) }
        if let (Some((page, at)), Some(New::Picture(_, tall, None))) = (self.content.pointer, &self.content.tool) && page == n { out.push((self.picture_box(n, at, *tall), Some(blue.opacity(0.12)), Some(blue))) }
        out
    }

    pub(super) fn content_frame(&self, n: usize) -> Option<Frame> {
        let it = self.content.picked.filter(|p| p.page == n && self.content.typing.is_none())?;
        if let Some((_, mut all)) = self.several() {
            if let Some(Act::Move { by, .. }) = &self.content.act { for r in &mut all { *r = shifted(r, *by) } }
            return Some(Frame { boxes: all, dots: vec![] })
        }
        let r = self.content.crop.unwrap_or(it.rect);
        Some(match &self.content.act {
            Some(Act::Move { by, .. }) => Frame { boxes: vec![Rect { x0: r.x0 + by.0, y0: r.y0 + by.1, x1: r.x1 + by.0, y1: r.y1 + by.1 }], dots: vec![] },
            Some(Act::Size { to, .. }) => {
                // as tall as its words are at that width
                let high = self.trying(n).filter(|_| matches!(it.what, What::Words(_))).and_then(|t| t.words).map(|w| w.y1);
                Frame { boxes: vec![Rect { y1: high.unwrap_or(to.y1), ..*to }], dots: vec![] }
            }
            _ => Frame { boxes: vec![r], dots: self.grips(&it).into_iter().map(|h| h.1).collect() },
        })
    }
    /// What is being moved or sized, there already.
    pub(super) fn content_moved(&self, n: usize) -> Option<Seen> {
        // a picture in the hand, not put down yet
        if let (Some((page, at)), Some(New::Picture(_, tall, Some(im)))) = (self.content.pointer, &self.content.tool) && page == n { return Some(Seen::Sheet(super::lift::Piece { at: self.picture_box(n, at, *tall), im: im.clone() })) }
        let it = self.content.picked.filter(|p| p.page == n && self.content.crop.is_none())?;
        let r = it.rect;
        if let Some((_, all)) = self.several() {
            let Some(Act::Move { by, .. }) = &self.content.act else { return None };
            let r = around(&all)?;
            return if *by == (0., 0.) { None } else { self.carried(n, Kind::Group, r, shifted(&r, *by)) }
        }
        match &self.content.act {
            Some(Act::Move { by, .. }) if *by != (0., 0.) => self.carried(n, kind_of(it.what), r, shifted(&r, *by)),
            Some(Act::Size { to, .. }) if matches!(it.what, What::Picture(_)) => self.carried(n, Kind::Picture, r, *to),
            Some(Act::Size { .. }) => self.trying(n).map(|t| Seen::Sheet(t.piece.clone())),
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
            // on the page's own baseline, whatever the face says of itself
            f.metrics = Some((size * k * 0.8, size * k * 0.2));
            f.align = match align { Align::Center => crate::model::Align::Center, Align::Right => crate::model::Align::Right, _ => crate::model::Align::Left };
            f.font_runs = Some(Rc::new(move |s: &str| vec![(s.len(), face.clone())]));
        });
        // several lines say how wide they are; one alone may go as far as there is room, both ways from the middle
        let mut r = t.rect;
        if let Some(p) = p.filter(|p| p.rect.height() < p.size * 1.8) { match align { Align::Center => { let c = (r.x0 + r.x1) / 2.; let half = (p.room - c).min(c - 12.).max(r.width() / 2.); (r.x0, r.x1) = (c - half, c + half) } Align::Right => r.x0 = (r.x0 - 40.).max(12.), _ => r.x1 = p.room.max(r.x1) } }
        let b = self.in_pane(t.page, &r)?;
        // a line's words stand in the middle of its height, and the box starts at the words
        let up = (lead - 1.) / 2. * size * k;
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
        let bar = Toolbar::new("pdf-content-tools").wraps().occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
        Some(div().absolute().top(px(top)).left_0().right_0().px(px(8.)).flex().flex_col().items_center().gap(px(6.)).child(bar).children(look).into_any_element())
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
        let (page, rect, bar) = if let Some((page, all)) = self.several() { (page, around(&all)?, self.several_bar(cx)) }
            else if let Some(t) = &self.content.typing { (t.page, t.rect, self.dress_bar(t.of.as_ref().map(|o| &o.1), &t.set, cx)) }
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
        // all of it in sight
        let half = if self.picture().is_some() && self.content.typing.is_none() { 180_f32 } else { 310. };
        let x = f32::from(b.center().x).clamp(half.min(vw / 2.), (vw - half).max(vw / 2.));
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

fn kind_of(w: What) -> Kind { match w { What::Words(_) => Kind::Words, What::Picture(_) => Kind::Picture } }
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
