//! What is asked before a change to many pages, or to the file: page numbers and headers, a
//! watermark, a background, another page size, a crop, the file split up, and what it says of itself.

use super::PdfView;
use super::edit::{INKS, Rgb};
use super::side::{ranges, written};
use crate::design::{Button, Dialog, DialogFocus, Field, FieldError, Label, Pointer as _, Segment, Segmented, Swatch, color};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::edit::{About, Crop, Edit, Header, Print, Watermark};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind { Header, Watermark, Background, Size, Crop, Split, Info, Password }

pub(super) struct Asking {
    pub kind: Kind,
    about: About,
    /// What is typed, in the order `labels` has it; the last is the pages, where it is asked.
    fields: Vec<Entity<TextField>>,
    _subs: Vec<Subscription>,
    /// What is chosen, by kind.
    pick: usize,
    turn: bool,
    behind: bool,
    strength: usize,
    color: Rgb,
    /// Of the lines of a header, the one last typed in.
    line: usize,
    wrong: Option<&'static str>,
    focus: DialogFocus,
    /// The page cropped, as drawn, and the side held.
    page: Rc<Cell<Bounds<Pixels>>>,
    side: Option<usize>,
}

const MM: f32 = 72. / 25.4;
/// Common sheets, in millimetres.
const SHEETS: [(&str, f32, f32); 5] = [("A3", 297., 420.), ("A4", 210., 297.), ("A5", 148., 210.), ("B5", 176., 250.), ("Letter", 215.9, 279.4)];
const STRENGTH: [f32; 3] = [0.15, 0.3, 0.6];
/// Radix Colors' step 3: a ground words are still read on.
const GROUNDS: [u32; 6] = [0xfff7c2, 0xffefd6, 0xffe9f0, 0xf4eefe, 0xe6f4fe, 0xe6f6eb];
fn ground(i: usize) -> Rgb { let h = GROUNDS[i]; [((h >> 16) & 255) as f32 / 255., ((h >> 8) & 255) as f32 / 255., (h & 255) as f32 / 255.] }

/// What stands for a number or a date while a header is written, and in the file.
fn tokens() -> [(&'static str, &'static str); 3] { [(tr("{页码}", "{page}"), "<<1>>"), (tr("{总页数}", "{pages}"), "<<n>>"), (tr("{日期}", "{date}"), "<<yyyy-mm-dd>>")] }
fn to_file(s: &str) -> String { tokens().iter().fold(s.to_string(), |s, (a, b)| s.replace(a, b)) }
fn from_file(s: &str) -> String { tokens().iter().fold(s.to_string(), |s, (a, b)| s.replace(b, a)) }

fn trimmed(v: f32) -> String { let s = format!("{v:.1}"); s.strip_suffix(".0").map(str::to_string).unwrap_or(s) }
fn number(s: &str) -> Option<f32> { let s = s.trim(); if s.is_empty() { Some(0.) } else { s.replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.) } }

/// `D:20261226093012+08'00'` as `2026-12-26 09:30`.
fn date(d: &str) -> Option<String> {
    let d = d.strip_prefix("D:").unwrap_or(d);
    let n = |a: usize, b: usize| d.get(a..b).filter(|s| s.bytes().all(|b| b.is_ascii_digit()));
    Some(match (n(8, 10), n(10, 12)) { (Some(h), Some(m)) => format!("{}-{}-{} {h}:{m}", n(0, 4)?, n(4, 6)?, n(6, 8)?), _ => format!("{}-{}-{}", n(0, 4)?, n(4, 6)?, n(6, 8)?) })
}

/// Where a file is cut: every `n` pages, at the places in `at`, or into `ranges`.
fn pieces(count: usize, every: usize) -> Vec<std::ops::Range<usize>> { (0..count).step_by(every.max(1)).map(|a| a..(a + every.max(1)).min(count)).collect() }
fn cut_at(count: usize, mut at: Vec<(usize, String)>) -> Vec<(std::ops::Range<usize>, String)> {
    at.retain(|a| a.0 < count);
    at.sort_by_key(|a| a.0);
    at.dedup_by_key(|a| a.0);
    if at.first().is_some_and(|a| a.0 > 0) { at.insert(0, (0, String::new())) }
    (0..at.len()).map(|i| (at[i].0..at.get(i + 1).map_or(count, |b| b.0), at[i].1.clone())).collect()
}

impl PdfView {
    pub(super) fn open_dialog(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        self.take_tool(None, cx);
        // a file of many pages may take a moment to be looked through
        let work = cx.background_executor().spawn(async move { doc.about() });
        cx.spawn_in(window, async move |this, cx| {
            let about = work.await.unwrap_or_default();
            let _ = this.update_in(cx, |v, window, cx| v.ask_for(kind, about, window, cx));
        }).detach();
    }

    fn ask_for(&mut self, kind: Kind, about: About, window: &mut Window, cx: &mut Context<Self>) {
        let some = !self.side.picked.is_empty() && self.side_open() && self.tab() == super::side::Tab::Pages && self.side.picked.len() < self.sheets.all.len();
        let pages = if some { written(&self.side.picked) } else { String::new() };
        let info = |k: &str| about.info.iter().find(|i| i.0 == k).map(|i| i.1.clone()).unwrap_or_default();
        let (all, eg) = (tr("全部", "All"), tr("例如 1-3, 5", "e.g. 1-3, 5"));
        let was = about.header.clone();
        let words: Vec<(String, &'static str)> = match kind {
            Kind::Header => {
                let h = was.clone().unwrap_or(Header { text: ["", "", "", "", "<<1>>", ""].map(String::from), size: 9., color: INKS[0], start: 1 });
                let hint = [tr("左", "Left"), tr("中", "Middle"), tr("右", "Right")];
                (0..6).map(|i| (from_file(&h.text[i]), hint[i % 3])).chain([(trimmed(h.size), "9"), (h.start.to_string(), "1"), (pages, all)]).collect()
            }
            Kind::Watermark => vec![(String::new(), tr("例如 机密、草稿", "e.g. Confidential")), (pages, all)],
            Kind::Background => vec![(pages, all)],
            Kind::Size => vec![("210".into(), tr("宽", "Width")), ("297".into(), tr("高", "Height")), (pages, all)],
            Kind::Crop => (0..4).map(|_| ("0".into(), "0")).chain([(pages, all)]).collect(),
            Kind::Split => vec![("10".into(), "10"), (String::new(), eg)],
            Kind::Password => vec![(String::new(), ""), (String::new(), "")],
            Kind::Info => vec![(info("Title"), tr("没有标题", "No title")), (info("Author"), ""), (info("Subject"), ""), (info("Keywords"), "")],
        };
        let mut fields = vec![];
        let mut _subs = vec![];
        for (i, (t, hint)) in words.into_iter().enumerate() {
            let f = cx.new(|cx| { let mut f = TextField::new(hint, cx); f.max_len = Some(if kind == Kind::Password { 127 } else { 2000 }); f.masked = kind == Kind::Password; f.set_text(&t, cx); f });
            _subs.push(cx.subscribe_in(&f, window, move |v, _, ev: &TextFieldEvent, window, cx| {
                match ev {
                    TextFieldEvent::Submit => v.answer(window, cx),
                    TextFieldEvent::Cancel => v.end_dialog(window, cx),
                    _ => if let Some(a) = &mut v.asking { a.wrong = None; if i < 6 { a.line = i } },
                }
                cx.notify();
            }));
            fields.push(f);
        }
        let mut focus = DialogFocus::new(cx);
        focus.sync(true, window, cx);
        // its first words typed at once, where there are any to type
        let first = match kind { Kind::Header => Some(4), Kind::Watermark | Kind::Info | Kind::Password => Some(0), _ => None };
        if let Some(f) = first.and_then(|i| fields.get(i)) { let h = f.focus_handle(cx); window.focus(&h, cx); }
        let color = match kind { Kind::Header => was.map_or(INKS[0], |h| h.color), Kind::Background => ground(0), _ => INKS[1] };
        self.asking = Some(Asking { kind, about, fields, _subs, pick: if kind == Kind::Size { 1 } else { 0 }, turn: true, behind: false, strength: 1, color, line: 4, wrong: None, focus, page: Default::default(), side: None });
        cx.notify();
    }

    pub(super) fn end_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut a) = self.asking.take() else { return };
        a.focus.sync(false, window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn fill_dialog(&mut self, all: &[(usize, &str)], cx: &mut Context<Self>) { for (i, t) in all { self.asking.as_ref().unwrap().fields[*i].update(cx, |f, cx| f.set_text(t, cx)) } }

    pub(super) fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.sheets.all.len();
        let outline = self.outline.top_level();
        let Some(a) = &mut self.asking else { return };
        let t: Vec<String> = a.fields.iter().map(|f| f.read(cx).text.trim().to_string()).collect();
        let bad = tr("页码写得不对，例如 1-3, 5", "Write pages like 1-3, 5");
        let pages: Option<Vec<usize>> = t.last().and_then(|t| ranges(t, n)).map(|r| { let mut v: Vec<usize> = r.into_iter().flatten().collect(); v.sort_unstable(); v.dedup(); v }).filter(|p| !p.is_empty());
        macro_rules! wrong { ($s:expr) => {{ a.wrong = Some($s); return cx.notify() }} }
        let edit = match a.kind {
            Kind::Header => {
                let Some(pages) = pages else { wrong!(bad) };
                let (Some(size), Ok(start)) = (number(&t[6]).filter(|v| (4. ..=72.).contains(v)), t[7].parse::<u32>()) else { wrong!(tr("字号要在 4 到 72 之间，起始页码要是整数", "The size goes from 4 to 72, and the first number is a whole one")) };
                let line = |i: usize| to_file(&t[i]);
                let header = Header { text: std::array::from_fn(line), size, color: a.color, start };
                if header.text.iter().all(|s| s.is_empty()) {
                    if !a.about.prints.contains(&Print::Header) { wrong!(tr("先写点什么", "Write something first")) }
                    Edit::RemovePrint { pages, what: Print::Header }
                } else { Edit::Header { pages, header } }
            }
            Kind::Watermark => {
                let Some(pages) = pages else { wrong!(bad) };
                if t[0].is_empty() { wrong!(tr("先写水印的文字", "Write the watermark’s words first")) }
                Edit::Watermark { pages, mark: Watermark { text: t[0].clone(), /* a word or two fitted to the page would cover it */ size: if t[0].chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() < 8 { 96. } else { 0. }, color: a.color, opacity: STRENGTH[a.strength], turn: if a.turn { 45. } else { 0. }, behind: a.behind } }
            }
            Kind::Background => { let Some(pages) = pages else { wrong!(bad) }; Edit::Background { pages, color: a.color } }
            Kind::Size => {
                let Some(pages) = pages else { wrong!(bad) };
                let (w, h) = match SHEETS.get(a.pick) { Some(s) => (s.1, s.2), None => match (number(&t[0]), number(&t[1])) { (Some(w), Some(h)) if (20. ..=5000.).contains(&w) && (20. ..=5000.).contains(&h) => (w, h), _ => wrong!(tr("宽和高要在 20 到 5000 毫米之间", "Width and height go from 20 to 5000 mm")) } };
                Edit::ResizePages { pages, width: w * MM, height: h * MM }
            }
            Kind::Crop => {
                let Some(pages) = pages else { wrong!(bad) };
                let m: Option<Vec<f32>> = t[..4].iter().map(|s| number(s)).collect();
                let Some(m) = m else { wrong!(tr("边距要是数字", "The margins are numbers")) };
                let m = Crop { left: m[0] * MM, top: m[1] * MM, right: m[2] * MM, bottom: m[3] * MM };
                let small = self.doc.as_ref().is_some_and(|d| pages.iter().filter_map(|p| d.pages().get(*p).cloned()).any(|p| p.width - m.left - m.right < 20. || p.height - m.top - m.bottom < 20.));
                if small { wrong!(tr("裁掉这么多，页面就没有了", "Nothing would be left of the page")) }
                Edit::CropPages { pages, margins: m }
            }
            Kind::Password => {
                // as typed: a space at an end is part of it
                let p: Vec<String> = a.fields.iter().map(|f| f.read(cx).text.to_string()).collect();
                if p[0].is_empty() { wrong!(tr("先输入密码", "Enter a password first")) }
                if p[0] != p[1] { wrong!(tr("两次输入的不一样", "The two don’t match")) }
                Edit::SetPassword(Some(p[0].clone()))
            }
            Kind::Info => {
                let all: Vec<(String, String)> = ["Title", "Author", "Subject", "Keywords"].into_iter().zip(&t).filter(|(k, v)| a.about.info.iter().find(|i| i.0 == **k).map_or("", |i| i.1.as_str()) != v.as_str()).map(|(k, v)| (k.to_string(), v.clone())).collect();
                if all.is_empty() { return self.end_dialog(window, cx) }
                Edit::SetInfo(all)
            }
            Kind::Split => {
                let parts: Vec<(std::ops::Range<usize>, String)> = match a.pick {
                    0 => { let Some(e) = t[0].parse::<usize>().ok().filter(|e| *e > 0) else { wrong!(tr("页数要是整数", "The number of pages is a whole one")) }; pieces(n, e).into_iter().map(|r| (r, String::new())).collect() }
                    1 => { let Some(r) = ranges(&t[1], n).filter(|_| !t[1].is_empty()) else { wrong!(bad) }; r.into_iter().map(|r| (r, String::new())).collect() }
                    _ => cut_at(n, outline),
                };
                if parts.len() < 2 && a.pick != 1 { wrong!(tr("这样拆只有一份", "That makes only one file")) }
                if parts.len() > 500 { wrong!(tr("这样拆会有 500 个以上的文件", "That makes more than 500 files")) }
                self.end_dialog(window, cx);
                return self.split(parts, cx)
            }
        };
        self.end_dialog(window, cx);
        self.ask(edit, vec![], None, false, cx);
    }

    /// Files of the pages in `parts`, in a folder chosen.
    fn split(&mut self, parts: Vec<(std::ops::Range<usize>, String)>, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let picked = crate::devtools::take_pick();
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("存到这里", "Save Here").into()), extensions: None }));
        cx.spawn(async move |this, cx| {
            let Some(dir) = (match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked }).and_then(|p| p.into_iter().next()) else { return };
            let n = parts.len();
            let done = cx.background_executor().spawn(async move {
                for (i, (r, title)) in parts.into_iter().enumerate() {
                    let title: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).take(60).collect();
                    let which = written(&r.clone().collect());
                    let name = if title.trim().is_empty() { crate::localized_format!("{} 第 {} 页", "{} p{}", stem, which) } else { format!("{stem} {:02} {}", i + 1, title.trim()) };
                    // nothing already there is written over
                    let to = (0..1000).map(|k| dir.join(if k == 0 { format!("{name}.pdf") } else { format!("{name} {}.pdf", k + 1) })).find(|p| !p.exists()).ok_or("no free name")?;
                    let b = doc.extract(&r.collect::<Vec<_>>()).map_err(|e| e.to_string())?;
                    std::fs::write(&to, b).map_err(|e| e.to_string())?;
                }
                Ok(())
            }).await;
            let _ = this.update(cx, |v, cx| v.wrote(done, crate::localized_format!("已拆成 {} 个文件", "Split into {} files", n), cx));
        }).detach();
    }

    /// A token at the caret of the line last typed in.
    fn put_token(&mut self, s: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.asking.as_ref().and_then(|a| a.fields.get(a.line)).cloned() else { return };
        f.update(cx, |f, cx| {
            let at = f.selection();
            let mut t = f.text.to_string();
            if at.end > t.len() { return }
            t.replace_range(at.clone(), s);
            f.set_text(&t, cx);
            f.select_range(at.start + s.len()..at.start + s.len(), cx);
        });
        let h = f.focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// The crop's sides, moved on the picture of the page.
    fn crop_to(&mut self, p: Point<Pixels>, press: bool, cx: &mut Context<Self>) {
        let Some(size) = self.crop_page().and_then(|n| self.doc.as_ref()?.pages().get(n).map(|p| (p.width, p.height))) else { return };
        let Some(a) = &mut self.asking else { return };
        let b = a.page.get();
        let (x, y) = (f32::from(p.x - b.left()) / f32::from(b.size.width).max(1.) * size.0, f32::from(p.y - b.top()) / f32::from(b.size.height).max(1.) * size.1);
        let m: Vec<f32> = a.fields[..4].iter().map(|f| number(&f.read(cx).text).unwrap_or(0.) * MM).collect();
        if press {
            let far = [(x - m[0]).abs(), (y - m[1]).abs(), (size.0 - m[2] - x).abs(), (size.1 - m[3] - y).abs()];
            a.side = (0..4).min_by(|i, j| far[*i].total_cmp(&far[*j]));
        }
        let Some(s) = a.side else { return };
        let most = [size.0 - m[2], size.1 - m[3], size.0 - m[0], size.1 - m[1]][s] - 24.;
        let v = [x, y, size.0 - x, size.1 - y][s].clamp(0., most.max(0.));
        a.fields[s].update(cx, |f, cx| f.set_text(&trimmed((v / MM).round()), cx));
        a.wrong = None;
        cx.notify();
    }
    fn crop_page(&self) -> Option<usize> { Some(self.picked_pages().first().copied().unwrap_or(0)) }

    pub(super) fn dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let crop = self.crop_page().and_then(|n| Some((n, self.doc.as_ref()?.pages().get(n).map(|p| (p.width, p.height))?, self.cache.previews.get(&n).or_else(|| self.cache.thumbs.get(&n)).map(|p| p.im.clone()))));
        let split_outline = !self.outline.top_level().is_empty();
        let (count, bytes) = (self.sheets.all.len(), self.stamp.map(|s| s.0));
        let paper = self.doc.as_ref().and_then(|d| d.pages().first().map(|p| (p.width / MM, p.height / MM)));
        let a = self.asking.as_ref()?;
        let me = cx.entity().downgrade();
        let small = |s: &str| div().text_size(px(12.)).line_height(px(18.)).text_color(color::muted_foreground()).child(crate::design::ui_text::ui_para(s.to_string()));
        let field = |i: usize, cx: &App| { let f = a.fields[i].clone(); let on = f.focus_handle(cx).is_focused(window); Field::new(("pdf-ask", i)).focused(on).child(f) };
        let group = |label: &str, body: AnyElement| div().flex().flex_col().gap(px(8.)).child(Label::new(label.to_string())).child(body).into_any_element();
        let swatches = |colors: Vec<Rgb>, cx: &mut Context<Self>| div().h(px(36.)).flex().items_center().gap(px(8.)).children(colors.into_iter().enumerate().map(|(i, c)| Swatch::new(("pdf-ask-ink", i), super::tools::hsla(c)).sized(22.).selected(c == a.color).cursor_control()
            .on_click(cx.listener(move |v, _, _, cx| { if let Some(a) = &mut v.asking { a.color = c } cx.notify() })))).into_any_element();
        let choose = |id: &'static str, names: Vec<&str>, on: usize, set: fn(&mut Asking, usize), cx: &mut Context<Self>| {
            let mut t = Segmented::new(id);
            for (i, n) in names.into_iter().enumerate() { t = t.child(Segment::new((id, i), n.to_string()).selected(i == on).on_click(cx.listener(move |v, _, _, cx| { if let Some(a) = &mut v.asking { set(a, i); a.wrong = None } cx.notify() }))) }
            div().flex().child(t).into_any_element()
        };
        let last = a.fields.len() - 1;
        let pages = |cx: &App| group(tr("页面", "Pages"), field(last, cx).into_any_element());
        let row = |all: Vec<AnyElement>| div().flex().items_start().gap(px(16.)).children(all.into_iter().map(|e| div().flex_1().min_w_0().child(e))).into_any_element();
        let mut wide = 480.;
        let (title, ok, body): (&str, &str, Vec<AnyElement>) = match a.kind {
            Kind::Header => {
                wide = 560.;
                let three = |from: usize, cx: &App| div().flex().gap(px(8.)).children((from..from + 3).map(|i| field(i, cx).flex_1().min_w_0())).into_any_element();
                let put = div().flex().items_center().gap(px(8.)).child(small(tr("插入", "Insert"))).children([(tr("页码", "Page number"), 0), (tr("总页数", "Page count"), 1), (tr("日期", "Date"), 2)].map(|(n, i)| Button::outline(("pdf-token", i)).sized(crate::design::ButtonSize::Xs).label(n)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |v, _, window, cx| v.put_token(tokens()[i].0, window, cx)))));
                (tr("页码和页眉页脚", "Page numbers and headers"), tr("应用", "Apply"), vec![
                    group(tr("页眉（左、中、右）", "Header (left, middle, right)"), three(0, cx)), group(tr("页脚（左、中、右）", "Footer (left, middle, right)"), three(3, cx)), put.into_any_element(),
                    row(vec![group(tr("字号", "Size"), field(6, cx).into_any_element()), group(tr("从几开始编号", "First number"), field(7, cx).into_any_element()), pages(cx)]),
                    group(tr("颜色", "Color"), swatches(INKS.to_vec(), cx)),
                ])
            }
            Kind::Watermark => (tr("水印", "Watermark"), tr("应用", "Apply"), vec![
                group(tr("文字", "Text"), field(0, cx).into_any_element()),
                row(vec![group(tr("方向", "Direction"), choose("pdf-wm-turn", vec![tr("斜着", "Slanted"), tr("横着", "Level")], !a.turn as usize, |a, i| a.turn = i == 0, cx)), group(tr("深浅", "Strength"), choose("pdf-wm-ink", vec![tr("浅", "Light"), tr("中", "Medium"), tr("深", "Strong")], a.strength, |a, i| a.strength = i, cx))]),
                row(vec![group(tr("位置", "Layer"), choose("pdf-wm-under", vec![tr("在内容上面", "Over"), tr("在内容下面", "Under")], a.behind as usize, |a, i| a.behind = i == 1, cx)), pages(cx)]),
                group(tr("颜色", "Color"), swatches(INKS.to_vec(), cx)),
            ]),
            Kind::Background => (tr("背景颜色", "Background"), tr("应用", "Apply"), vec![group(tr("颜色", "Color"), swatches((0..GROUNDS.len()).map(ground).collect(), cx)), pages(cx)]),
            Kind::Size => {
                let names = SHEETS.iter().map(|s| s.0).chain([tr("自定义", "Custom")]).collect();
                let mut b = vec![group(tr("尺寸", "Size"), choose("pdf-size-of", names, a.pick, |a, i| a.pick = i, cx))];
                if a.pick == SHEETS.len() { b.push(row(vec![group(tr("宽（毫米）", "Width (mm)"), field(0, cx).into_any_element()), group(tr("高（毫米）", "Height (mm)"), field(1, cx).into_any_element())])) }
                b.push(pages(cx));
                b.push(small(tr("内容会跟着缩放，横着的页保持横着。", "What is on a page scales with it. Pages on their side stay so.")).into_any_element());
                (tr("页面尺寸", "Page size"), tr("应用", "Apply"), b)
            }
            Kind::Crop => {
                let mut b = vec![];
                if let Some((_, (w, h), im)) = crop {
                    let k = (400. / w).min(300. / h);
                    let m: Vec<f32> = a.fields[..4].iter().map(|f| number(&f.read(cx).text).unwrap_or(0.) * MM * k).collect();
                    let (w, h) = (w * k, h * k);
                    let (m0, m1, m2, m3) = (m[0].min(w), m[1].min(h), m[2].min(w), m[3].min(h));
                    let shade = || div().absolute().bg(gpui::black().opacity(0.45));
                    let at = a.page.clone();
                    b.push(div().flex().justify_center().child(div().id("pdf-crop").relative().w(px(w)).h(px(h)).bg(gpui::white()).border_color(color::border()).cursor(CursorStyle::Crosshair)
                        .child(canvas(move |b, _, _| at.set(b), |_, _, _, _| {}).absolute().inset_0()).children(im.map(|im| img(im).size_full()))
                        .child(shade().left_0().top_0().bottom_0().w(px(m0))).child(shade().right_0().top_0().bottom_0().w(px(m2)))
                        .child(shade().left(px(m0)).right(px(m2)).top_0().h(px(m1))).child(shade().left(px(m0)).right(px(m2)).bottom_0().h(px(m3)))
                        .child(div().absolute().left(px(m0)).right(px(m2)).top(px(m1)).bottom(px(m3)).border_2().border_color(color::primary()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|v, ev: &MouseDownEvent, _, cx| v.crop_to(ev.position, true, cx)))
                        .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| if let Some(a) = &mut v.asking { a.side = None }))).into_any_element());
                }
                b.push(row([tr("左", "Left"), tr("上", "Top"), tr("右", "Right"), tr("下", "Bottom")].into_iter().enumerate().map(|(i, n)| group(n, field(i, cx).into_any_element())).collect()));
                b.push(pages(cx));
                b.push(small(tr("单位是毫米。在上面的页面上拖动边线，也可以直接填。四边都是 0 时恢复原来的大小。", "In millimetres. Drag the edges on the page above, or type. All zero gives the page back whole.")).into_any_element());
                (tr("裁剪", "Crop"), tr("应用", "Apply"), b)
            }
            Kind::Split => {
                let mut names = vec![tr("每几页一份", "Every few pages"), tr("按页码", "By pages")];
                if split_outline { names.push(tr("按目录", "By outline")) }
                let mut b = vec![choose("pdf-split-by", names, a.pick, |a, i| a.pick = i, cx)];
                match a.pick {
                    0 => b.push(group(tr("每份的页数", "Pages in each"), field(0, cx).into_any_element())),
                    1 => { b.push(group(tr("页码", "Pages"), field(1, cx).into_any_element())); b.push(small(tr("用逗号隔开，每一段存成一个文件。", "Separated by commas, each part becomes a file.")).into_any_element()) }
                    _ => b.push(small(tr("目录里每个最上层的标题存成一个文件。", "Each top-level heading of the outline becomes a file.")).into_any_element()),
                }
                (tr("拆成多个文件", "Split into files"), tr("选择文件夹", "Choose a folder"), b)
            }
            Kind::Password => {
                wide = 420.;
                let locked = a.about.locked;
                (if locked { tr("修改密码", "Change the password") } else { tr("设置密码", "Set a password") }, if locked { tr("修改", "Change") } else { tr("设置", "Set") }, vec![
                    group(if locked { tr("新密码", "New password") } else { tr("密码", "Password") }, field(0, cx).into_any_element()),
                    group(tr("再输入一次", "Again"), field(1, cx).into_any_element()),
                    small(tr("以后每次打开这个文件都要输入密码。Quiet 不保存密码，忘了就打不开了。", "The file asks for it every time it is opened. Quiet doesn’t keep it: without it the file can’t be opened.")).into_any_element(),
                ])
            }
            Kind::Info => {
                let info = |k: &str| a.about.info.iter().find(|i| i.0 == k).map(|i| i.1.clone());
                let mut facts: Vec<(&str, String)> = vec![(tr("页数", "Pages"), count.to_string())];
                if let Some((w, h)) = paper { facts.push((tr("第一页的尺寸", "First page"), format!("{} × {} mm", w.round(), h.round()))) }
                if let Some(b) = bytes { facts.push((tr("大小", "File size"), if b >= 1 << 20 { format!("{:.1} MB", b as f32 / 1048576.) } else { format!("{} KB", b.div_ceil(1024)) })) }
                if let Some(s) = info("Creator").or_else(|| info("Producer")) { facts.push((tr("生成程序", "Made with"), s)) }
                if let Some(s) = info("CreationDate").as_deref().and_then(date) { facts.push((tr("创建时间", "Created"), s)) }
                if let Some(s) = info("ModDate").as_deref().and_then(date) { facts.push((tr("修改时间", "Changed"), s)) }
                if !a.about.version.is_empty() { facts.push((tr("PDF 版本", "PDF version"), a.about.version.clone())) }
                let facts = div().flex().flex_col().gap(px(6.)).text_size(px(13.)).line_height(px(20.)).children(facts.into_iter().map(|(k, v)| div().flex().gap(px(16.)).child(div().flex_none().w(px(112.)).text_color(color::muted_foreground()).child(k.to_string())).child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::editor_ui::ui_text(v)))));
                (tr("文档信息", "Document info"), text("保存"), vec![
                    group(tr("标题", "Title"), field(0, cx).into_any_element()), row(vec![group(tr("作者", "Author"), field(1, cx).into_any_element()), group(tr("主题", "Subject"), field(2, cx).into_any_element())]),
                    group(tr("关键词", "Keywords"), field(3, cx).into_any_element()), facts.into_any_element(),
                ])
            }
        };
        let there = match a.kind { Kind::Header => Some(Print::Header), Kind::Watermark => Some(Print::Watermark), Kind::Background => Some(Print::Background), _ => None }.filter(|p| a.about.prints.contains(p));
        let mut buttons = vec![];
        if let Some(p) = there { buttons.push(Button::outline("pdf-ask-remove").label(tr("去掉现有的", "Remove the one there")).on_click(cx.listener(move |v, _, window, cx| { v.end_dialog(window, cx); v.remove_print(p, cx) })).into_any_element()) }
        if a.kind == Kind::Password && a.about.locked { buttons.push(Button::outline("pdf-ask-unlock").label(tr("去掉密码", "Remove the password")).on_click(cx.listener(|v, _, window, cx| { v.end_dialog(window, cx); v.ask(Edit::SetPassword(None), vec![], None, false, cx) })).into_any_element()) }
        buttons.push(Button::outline("pdf-ask-no").label(text("取消")).on_click(cx.listener(|v, _, window, cx| v.end_dialog(window, cx))).into_any_element());
        buttons.push(Button::primary("pdf-ask-yes").label(ok.to_string()).on_click(cx.listener(|v, _, window, cx| v.answer(window, cx))).into_any_element());
        let (esc, enter) = (me.clone(), me);
        let dialog = Dialog::new("pdf-dialog").title(title.to_string()).w(px(wide)).max_w_full()
            .keys(&a.focus, move |window, cx| { let _ = esc.update(cx, |v, cx| v.end_dialog(window, cx)); }, Some(move |window: &mut Window, cx: &mut App| { let _ = enter.update(cx, |v, cx| v.answer(window, cx)); }))
            .closable(cx.listener(|v, _, window, cx| v.end_dialog(window, cx)))
            .child(div().flex().flex_col().gap(px(16.)).children(body).when_some(a.wrong, |d, w| d.child(FieldError::new(w))))
            .footer(crate::design::dialog::footer_buttons(window, false, buttons));
        Some(crate::design::dialog::scrim().child(dialog).into_any_element())
    }

    pub(super) fn dialog_drag(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.asking.as_ref().is_none_or(|a| a.side.is_none()) { return false }
        self.crop_to(p, false, cx);
        true
    }
    pub(super) fn dialog_release(&mut self) -> bool { self.asking.as_mut().is_some_and(|a| a.side.take().is_some()) }
}

#[cfg(test)]
mod tests {
    use super::{cut_at, date, from_file, number, pieces, to_file};

    #[test]
    fn numbers_dates_and_parts() {
        assert_eq!((number(""), number("2,5"), number("x"), number("-1")), (Some(0.), Some(2.5), None, None));
        assert_eq!(date("D:20261226093012+08'00'").as_deref(), Some("2026-12-26 09:30"));
        assert_eq!(date("D:20261226").as_deref(), Some("2026-12-26"));
        assert_eq!(date("yesterday"), None);
        assert_eq!(pieces(7, 3), vec![0..3, 3..6, 6..7]);
        assert_eq!(cut_at(9, vec![(5, "b".into()), (2, "a".into()), (2, "c".into()), (40, "d".into())]), vec![(0..2, String::new()), (2..5, "a".into()), (5..9, "b".into())]);
        let s = to_file("第 {页码} 页 {page}");
        assert!(s.contains("<<1>>") && from_file(&s).matches(['{']).count() >= 1);
    }
}
