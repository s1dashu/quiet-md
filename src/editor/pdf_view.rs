//! A PDF opened from a folder: its pages one under another over the whole pane (`Editor::pdf_page`), turned by the
//! wheel and by the keys that move in a page. Only the pages in view and the ones after them are drawn
//! (`crate::pdf`); a file that can't be read here shows as the attachment it is.

use super::keymap as k;
use super::view::Editor;
use crate::design::color;
use crate::design::scroll::{BAR, MIN, PAD, THUMB, Thumb};
use crate::editor_theme::{self as theme, Theme, craft};
use crate::pdf::{self, Layout, Size};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The most pages one helper draws: the first ones show while the others wait.
const BATCH: usize = 4;

/// What is known of a PDF.
struct Doc {
    dir: PathBuf,
    pages: Pages,
    /// The pages asked for so far: the picture of each, None for one that can't be drawn.
    drawn: HashMap<usize, Option<PathBuf>>,
    /// The pages the last frame wanted.
    want: Option<Range<usize>>,
    /// A helper is at work on it.
    busy: bool,
}

#[derive(Clone)]
enum Pages { Opening, Open(Rc<Vec<Size>>), Unreadable }

/// Where the pages are scrolled to.
#[derive(Default)]
struct Place {
    /// In widths of the page, so a narrower window stays on the same line.
    at: Cell<f32>,
    /// The thumb held: the pointer and the place at the press, and how far a point of it goes.
    held: Cell<Option<(f32, f32, f32)>>,
    thumb: Rc<Thumb>,
}

#[derive(Default)]
pub(super) struct Pdfs {
    docs: RefCell<HashMap<PathBuf, Doc>>,
    place: Rc<Place>,
    /// The pane a PDF is read over, as last painted.
    pane: Rc<Cell<Size>>,
}

/// Where the pages show: `w` is a page's width, `view` the box they scroll in, `pad` the room above the
/// first page and under the last.
struct Frame { w: f32, view: Size, pad: f32 }

impl Frame {
    /// How far `all` scrolls.
    fn most(&self, all: &Layout) -> f32 { (all.height + 2. * self.pad - self.view.1).max(0.) }
}

/// The widest a page is shown over the pane: what a page is drawn for on a 2x screen (`pdf::WIDTH`).
const PAGE_W: f32 = 818.;
/// Around the pages over the pane.
const MARGIN: f32 = 24.;
/// An arrow key's step.
const LINE: f32 = 60.;

impl Pdfs {
    fn open(&self, p: &Path) -> Pages {
        self.docs.borrow_mut().entry(p.to_path_buf()).or_insert_with(|| {
            let dir = pdf::folder(&super::file::stamp(p));
            let pages = pdf::known_sizes(&dir).map_or(Pages::Opening, |s| Pages::Open(Rc::new(s)));
            Doc { dir, pages, drawn: HashMap::new(), want: None, busy: false }
        }).pages.clone()
    }

    /// The files may have changed: those that did are read again.
    pub(super) fn files_changed(&self) {
        self.docs.borrow_mut().retain(|p, d| d.busy || d.dir == pdf::folder(&super::file::stamp(p)));
    }
}

/// The first run of pages in `want` nothing is known of, `BATCH` at most.
fn next_batch(want: Range<usize>, known: impl Fn(usize) -> bool) -> Option<Range<usize>> {
    let from = want.clone().find(|n| !known(*n))?;
    let to = (from..want.end.min(from + BATCH)).find(|n| known(*n)).unwrap_or(want.end.min(from + BATCH));
    Some(from..to)
}

fn opening() -> Div {
    div().flex().items_center().justify_center().child(super::image::spinning("file-thumb-loading", 32., theme::c(craft::N400), 2.))
}

impl Editor {
    /// The pages of `p` that show in `f`, scrolled to where they were left, and which one is being read.
    fn pdf_sheets(&self, p: &Path, all: &Layout, f: Frame, cx: &mut Context<Editor>) -> Option<(AnyElement, Option<String>)> {
        let ui = &self.file.pdfs;
        let (w, (vw, h), most, count) = (f.w, f.view, f.most(all), all.pages.len());
        let place = ui.place.clone();
        let y = (place.at.get() * w).clamp(0., most);
        let shown = all.within(y - f.pad, y - f.pad + h);
        let mut docs = ui.docs.borrow_mut();
        let doc = docs.get_mut(p)?;
        doc.want = Some(shown.start..(shown.end + 2).min(count));
        let pages: Vec<AnyElement> = shown.map(|n| {
            let (top, ph) = all.pages[n];
            let sheet = div().absolute().left(px((vw - w) / 2.)).top(px(f.pad + top - y)).w(px(w)).h(px(ph)).bg(gpui::white());
            if !doc.drawn.contains_key(&n) && let Some(f) = pdf::page_file(&doc.dir, n) { doc.drawn.insert(n, Some(f)); }
            match doc.drawn.get(&n) {
                Some(Some(f)) => sheet.child(super::image::picture(f, w.max(ph)).object_fit(ObjectFit::Fill).id(("pdf-page", n)).size_full()),
                // a page that can't be drawn: the file's icon on an empty sheet
                Some(None) => sheet.flex().items_center().justify_center().child(super::file::type_icon(crate::rich_text::file_kind::Kind::Pdf, 64.)),
                None => sheet,
            }.into_any_element()
        }).collect();
        drop(docs);
        let mut view = div().id("pdf-pages").relative().w(px(vw)).h(px(h)).overflow_hidden().bg(Theme::bg_overlay()).children(pages);
        if most > 0. {
            let at = place.clone();
            view = view.on_scroll(cx.listener(move |_, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
                let to = (y - dy).clamp(0., most);
                if to == y { return }
                at.at.set(to / w);
                cx.stop_propagation();
                cx.notify();
            })).child(bar(place, y, most, h, w, cx));
        }
        Some((view.into_any_element(), (count > 1).then(|| format!("{} / {}", all.at(y - f.pad + h / 2.) + 1, count))))
    }

    /// The pages over the pane, as wide as it allows, and how they lie in it.
    fn pdf_pane(&self, p: &Path) -> Option<(Layout, Frame)> {
        let Pages::Open(sizes) = self.file.pdfs.open(p) else { return None };
        let view = self.file.pdfs.pane.get();
        let w = (view.0 - 2. * MARGIN).clamp(1., PAGE_W);
        Some((Layout::new(&sizes, w), Frame { w, view, pad: MARGIN }))
    }

    /// A PDF opened from a folder (`pdf_file`): its pages over the whole pane. None: not one, or one that can't be
    /// read here, whose page shows it as the attachment it is.
    pub(super) fn pdf_page(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.pdf_file.clone().filter(|_| !self.preview)?;
        if matches!(self.file.pdfs.open(&p), Pages::Unreadable) { return None }
        let (pane, me) = (self.file.pdfs.pane.clone(), cx.entity().downgrade());
        let known = pane.get().0 > 0.;
        let shown = self.pdf_pane(&p).filter(|_| known).and_then(|(all, f)| self.pdf_sheets(&p, &all, f, cx));
        let (pages, no) = shown.map_or((None, None), |(el, no)| (Some(el), no));
        self.start_pdfs(cx);
        Some(div().relative().size_full().overflow_hidden().bg(Theme::bg_overlay()).track_focus(&self.focus).key_context("EditorRO")
            .on_mouse_down(MouseButton::Left, cx.listener(|e, _, window, cx| window.focus(&e.focus, cx)))
            .on_action(cx.listener(|e, _: &k::MoveUp, _, cx| e.turn_pdf(|y, _, _| y - LINE, cx)))
            .on_action(cx.listener(|e, _: &k::MoveDown, _, cx| e.turn_pdf(|y, _, _| y + LINE, cx)))
            .on_action(cx.listener(|e, _: &k::PageUp, _, cx| e.turn_pdf(|y, h, _| y - h, cx)))
            .on_action(cx.listener(|e, _: &k::PageDown, _, cx| e.turn_pdf(|y, h, _| y + h, cx)))
            .on_action(cx.listener(|e, _: &k::LineStart, _, cx| e.turn_pdf(|_, _, _| 0., cx)))
            .on_action(cx.listener(|e, _: &k::LineEnd, _, cx| e.turn_pdf(|_, _, most| most, cx)))
            .on_action(cx.listener(|e, _: &k::DocStart, _, cx| e.turn_pdf(|_, _, _| 0., cx)))
            .on_action(cx.listener(|e, _: &k::DocEnd, _, cx| e.turn_pdf(|_, _, most| most, cx)))
            // space, as a browser's page
            .on_key_down(cx.listener(|e, ev: &KeyDownEvent, _, cx| {
                let m = ev.keystroke.modifiers;
                if ev.keystroke.key != "space" || m.platform || m.control || m.alt { return }
                e.turn_pdf(|y, h, _| if m.shift { y - h } else { y + h }, cx);
                cx.stop_propagation();
            }))
            .child(canvas(move |b, _, cx| {
                let now = (f32::from(b.size.width), f32::from(b.size.height));
                if pane.replace(now) == now { return }
                // a notify during the draw is dropped: sent once the frame is done
                cx.spawn(async move |cx| { let _ = me.update(cx, |_, cx| cx.notify()); }).detach();
            }, |_, _, _, _| {}).absolute().inset_0())
            .child(match pages { Some(el) => el, None => opening().size_full().into_any_element() })
            .children(no.map(|n| div().absolute().bottom(px(12.)).left_0().right_0().flex().justify_center()
                .child(div().px(px(10.)).py(px(3.)).rounded(px(crate::design::R)).bg(color::popover()).text_size(px(12.)).line_height(px(18.)).text_color(color::muted_foreground())
                    .shadow(crate::design::shadow::popover()).child(n))))
            .into_any_element())
    }

    /// Scrolls the PDF over the pane to what `to` makes of where it is, the pane's height and how far it goes.
    fn turn_pdf(&mut self, to: impl Fn(f32, f32, f32) -> f32, cx: &mut Context<Self>) {
        let Some((all, f)) = self.pdf_file.clone().and_then(|p| self.pdf_pane(&p)) else { return };
        let (at, most) = (self.file.pdfs.place.clone(), f.most(&all));
        // a line of the page before stays in sight
        let y = (at.at.get() * f.w).clamp(0., most);
        at.at.set(to(y, f.view.1 - LINE, most).clamp(0., most) / f.w);
        cx.notify();
    }
}

/// The scroll thumb over the pages' right edge (`design::scroll`), dragged to go through a long file.
fn bar(place: Rc<Place>, y: f32, most: f32, h: f32, w: f32, cx: &mut Context<Editor>) -> AnyElement {
    let track = h - 2. * PAD;
    let len = (track * h / (h + most)).max(MIN).min(track);
    let (top, per) = (PAD + (track - len) * y / most, most / (track - len).max(1.));
    let press = place.clone();
    let editor = cx.entity().downgrade();
    div().absolute().inset_0()
        .child(canvas(|_, _, _| {}, move |b, _, window, cx| {
            let held = place.held.get().is_some();
            // the pages are white whatever the look
            place.thumb.solid.set(true);
            let lane = |wide: f32, inset: f32| Bounds::new(point(b.right() - px(wide + inset), b.top() + px(top)), size(px(wide), px(len)));
            place.thumb.paint(lane(THUMB, PAD), lane(BAR, 0.), held || b.contains(&window.mouse_position()), held, y, window, cx);
            if !held { return }
            let (moved, up) = (place.clone(), place.clone());
            let (e, end) = (editor.clone(), editor.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && let Some((from, start, per)) = moved.held.get() {
                    moved.at.set((start + (f32::from(ev.position.y) - from) * per).clamp(0., most) / w);
                    let _ = e.update(cx, |_, cx| cx.notify());
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                if up.held.take().is_some() { let _ = end.update(cx, |_, cx| cx.notify()); }
            });
        }).absolute().inset_0())
        .child(div().id("pdf-thumb").absolute().right_0().top(px(top)).w(px(BAR)).h(px(len)).cursor_default()
            .on_mouse_down(MouseButton::Left, cx.listener(move |_, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                press.held.set(Some((f32::from(ev.position.y), y, per)));
                cx.notify();
            })))
        .into_any_element()
}

impl Editor {
    /// Opens the PDFs the frame showed first and draws the pages it wanted, off the main thread, one helper a file.
    pub(super) fn start_pdfs(&mut self, cx: &mut Context<Self>) {
        let mut jobs = vec![];
        for (p, d) in self.file.pdfs.docs.borrow_mut().iter_mut().filter(|(_, d)| !d.busy) {
            let batch = match &d.pages {
                Pages::Opening => None,
                Pages::Unreadable => continue,
                Pages::Open(_) => match d.want.take().and_then(|w| next_batch(w, |n| d.drawn.contains_key(&n))) { Some(b) => Some(b), None => continue },
            };
            d.busy = true;
            jobs.push((p.clone(), d.dir.clone(), batch));
        }
        for (p, dir, batch) in jobs {
            let file = p.clone();
            let task = cx.background_executor().spawn(async move {
                match batch {
                    None => (Some(pdf::sizes(&file, &dir)), vec![]),
                    Some(b) => (None, pdf::draw(&file, &dir, b)),
                }
            });
            cx.spawn(async move |this, cx| {
                let (sizes, drawn) = task.await;
                let _ = this.update(cx, |e, cx| {
                    if let Some(d) = e.file.pdfs.docs.borrow_mut().get_mut(&p) {
                        d.busy = false;
                        if let Some(s) = sizes { d.pages = s.map_or(Pages::Unreadable, |s| Pages::Open(Rc::new(s))); }
                        d.drawn.extend(drawn);
                    }
                    cx.notify();
                });
            }).detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::next_batch;

    #[test]
    fn batches_take_what_is_not_drawn() {
        assert_eq!(next_batch(0..3, |_| false), Some(0..3));
        assert_eq!(next_batch(0..9, |_| false), Some(0..4));
        // drawn ones before are left out, and end a batch
        assert_eq!(next_batch(2..6, |n| n < 4), Some(4..6));
        assert_eq!(next_batch(2..6, |n| n == 3), Some(2..3));
        assert_eq!(next_batch(2..6, |_| true), None);
        assert_eq!(next_batch(3..3, |_| false), None);
    }
}
