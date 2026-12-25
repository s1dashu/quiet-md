//! 设置: the settings view — a category list in the sidebar, one page per category,
//! each page a column of grouped rows. Only what a
//! user really needs to change lives here.

use crate::{theme, themes, ui};
use crate::design::{Button, ButtonSize, Field, FieldSize};
use crate::design::Pointer;
use gpui::{prelude::FluentBuilder, *};
use std::sync::{Arc, LazyLock};

use crate::l10n::{Lang, lang, tr};
use crate::prefs::{Preferences, prefs};

pub(crate) mod view;
mod shortcuts;
mod profile;
mod spelling;
mod sync;
mod agent;
mod own_server;
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
mod mirror;

/// What a change of preferences does in the window, after `prefs::apply` set the switches: the
/// names sorted again, the web's strings fetched, the phone's shortcuts, the document theme and fonts.
fn effects(p: &crate::prefs::Preferences, resorted: bool) {
    if resorted { crate::folder_page::names_resorted(); }
    // On the web a language's strings are a file of their own, here before the window opens and
    // before Settings switches (`pick_lang`); should one come up otherwise, it draws again once it's here.
    #[cfg(target_family = "wasm")]
    if !crate::l10n::ready(p.lang()) {
        let l = p.lang();
        wasm_bindgen_futures::spawn_local(async move { if crate::l10n::load(l).await && lang() == l { crate::prefs::apply(prefs()); crate::web_parts::refresh(); } });
    }
    // The Home Screen's long-press items, in this language (`home_shortcuts`; nothing off a phone).
    crate::home_shortcuts::install();
    // Before the themes are read (startup) the base comes from `feishu`.
    themes::select(&p.theme_id());
    themes::set_doc_font(&p.doc_family);
    themes::set_doc_size(&p.doc_size);
    themes::set_spacing(&p.line_height, &p.para_gap, p.first_line_indent);
    themes::set_code_font(&p.code_family);
    themes::set_fallback_font(&p.fallback_family);
    theme::set_ui_family(&p.ui_family);
    theme::set_window_prefs(p.opaque_window, &p.ui_font);
    theme::set_transparent_window(p.transparent_window);
}

/// Before anything reads the preferences (`main`, `web::main`, the tests): what a change of them does in the window.
pub fn install() { crate::prefs::on_apply(effects) }

pub(crate) static THEMES_DIR: std::sync::Mutex<std::path::PathBuf> = std::sync::Mutex::new(std::path::PathBuf::new());

/// Startup and each new window: with a font chosen, read the installed
/// families once so one that has been uninstalled since falls back to the
/// default face (`fonts::store`) instead of GPUI's last resort, and note which
/// punctuation it draws itself (`fonts::probe`). Without one, fonts stay
/// unenumerated; only whether the Chinese punctuation face is here is
/// looked up (`fonts::check_cjk_punct`).
pub fn check_fonts(cx: &App) {
    crate::fonts::check_cjk_punct(cx);
    let p = prefs();
    if p.ui_family.trim().is_empty() && p.doc_family.trim().is_empty() && p.code_family.trim().is_empty() && p.fallback_family.trim().is_empty() { return }
    crate::fonts::families(cx);
    load_downloaded(&p.doc_family, cx);
    crate::fonts::probe(&p.doc_family, cx);
    crate::fonts::probe(&p.ui_family, cx);
    crate::fonts::probe(&p.fallback_family, cx);
    themes::set_doc_font(&p.doc_family);
    themes::set_code_font(&p.code_family);
    themes::set_fallback_font(&p.fallback_family);
    theme::set_ui_family(&p.ui_family);
}

/// A document font from 设置's download list: registered if this run has
/// it, else read from the cache (`Mode::Cache`: a deleted or damaged copy is
/// not fetched behind the reader's back; the font row offers it again and
/// the default face stands in, as for an uninstalled font).
fn load_downloaded(family: &str, cx: &App) {
    use crate::font_downloads as fd;
    let Some(e) = fd::by_family(family) else { return };
    if fd::register(&e.id, cx.text_system()) { crate::fonts::added(&e.family); return }
    if fd::on_disk(&e.id) { fd::want(&e.id, fd::Mode::Cache); }
}

/// The download list's font picked while it was still on its way (its id):
/// it becomes the document font when it arrives.
pub(crate) static PENDING_DOC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Tell the OS which look the app wants (macOS: the window material, menus
/// and dialogs follow it); empty follows the system.
pub fn apply_appearance(pref: &str) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::{class, msg_send, sel, sel_impl};
        use objc::runtime::Object;
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let name = match pref { "light" => Some(c"NSAppearanceNameAqua"), "dark" => Some(c"NSAppearanceNameDarkAqua"), _ => None };
        let look: *mut Object = match name {
            Some(n) => { let s: *mut Object = msg_send![class!(NSString), stringWithUTF8String: n.as_ptr()]; msg_send![class!(NSAppearance), appearanceNamed: s] }
            None => std::ptr::null_mut(),
        };
        let _: () = msg_send![app, setAppearance: look];
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pref;
}

/// Draw light or dark as the preference and the system say; true when the look changed.
pub fn sync_dark(cx: &App) -> bool {
    let on = match prefs().appearance.as_str() {
        "light" => false,
        "dark" => true,
        _ => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    let changed = theme::set_dark(on);
    if changed { themes::touch(); }
    changed
}

/// A theme file in the user's editor; scripted runs only log it (they must
/// not start other apps).
pub(crate) fn open_in_editor(p: &std::path::Path, cx: &mut App) {
    if crate::devtools::scripted() { eprintln!("devtools: open {}", p.display()); return }
    cx.open_url(&format!("file://{}", p.display()));
}

// ---- the view

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page { #[default] General, Appearance, Editing, Shortcuts, Sync, Privacy, Agents, Changelog, About }

impl Page {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Page::General => tr("通用", "General"),
            Page::Appearance => tr("外观", "Appearance"),
            Page::Editing => tr("编辑", "Editing"),
            Page::Shortcuts => tr("快捷键", "Shortcuts"),
            Page::Sync => tr("同步", "Sync"),
            Page::Privacy => tr("网络与隐私", "Network & Privacy"),
            Page::Agents => tr("Agent", "Agent"),
            Page::Changelog => tr("更新日志", "Changelog"),
            Page::About => tr("关于", "About"),
        }
    }
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Page::General => "view-settings",
            Page::Appearance => "palette",
            Page::Editing => "pen-line",
            Page::Shortcuts => "keyboard",
            Page::Sync => "cloud",
            Page::Privacy => "lock",
            Page::Agents => "code",
            Page::Changelog => "list",
            Page::About => "info",
        }
    }
}

/// The sidebar list, one evenly spaced run (ten rows need no unlabelled
/// groups); `None` is 回收站 (its own view, shown with this sidebar). 更新日志
/// sits by 关于, which says where updates stand.
pub(crate) const NAV: [Option<Page>; 10] = [Some(Page::General), Some(Page::Appearance), Some(Page::Editing), Some(Page::Agents), Some(Page::Shortcuts), Some(Page::Sync), Some(Page::Privacy), None, Some(Page::Changelog), Some(Page::About)];

/// 外观 › 主题 CSS (duplicate, edit, restore a theme's stylesheet): hidden in
/// this release while editing themes by hand settles.
pub(crate) const THEME_CSS: bool = false;

/// Which family a font list picks: the note's text, its code (#495), what stands in for the
/// characters they lack (第二字体) or the interface's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FontTarget { Doc, Code, Fallback, Ui }

impl FontTarget {
    pub(crate) fn key(self) -> &'static str { match self { FontTarget::Doc => "doc", FontTarget::Code => "code", FontTarget::Fallback => "fallback", FontTarget::Ui => "ui" } }
    /// The family in use ("" follows the theme / the platform).
    pub(crate) fn current(self) -> String { let p = prefs(); match self { FontTarget::Doc => p.doc_family, FontTarget::Code => p.code_family, FontTarget::Fallback => p.fallback_family, FontTarget::Ui => p.ui_family } }
    /// Its 最近使用.
    fn recent(self, p: &Preferences) -> &Vec<String> { match self { FontTarget::Doc => &p.recent_doc_fonts, FontTarget::Code => &p.recent_code_fonts, FontTarget::Fallback => &p.recent_fallback_fonts, FontTarget::Ui => &p.recent_ui_fonts } }
    /// The first row of the list: put the setting back to the default.
    pub(crate) fn reset_label(self) -> &'static str {
        match self { FontTarget::Doc | FontTarget::Code => tr("跟随主题", "Theme default"), FontTarget::Fallback => tr("跟随系统", "System default"), FontTarget::Ui => tr("跟随系统字体", "System font") }
    }
    /// The family `family` is shown in for now (`Workspace::show_font`), or for good.
    pub(crate) fn show(self, family: &str) {
        match self { FontTarget::Doc => themes::set_doc_font(family), FontTarget::Code => themes::set_code_font(family), FontTarget::Fallback => themes::set_fallback_font(family), FontTarget::Ui => theme::set_ui_family(family) }
    }
}

/// 外观 › 文档字体 / 界面字体: the open font list. Its search field filters the
/// system's families (`crate::fonts`, read once per run); ↑ / ↓ walk the
/// list, ↩ picks.
pub struct FontMenu {
    pub field: Entity<crate::design::Input>,
    pub(crate) target: FontTarget,
    /// The row the arrow keys or the pointer are on (a font can be listed
    /// twice: in 收藏 and in its section). Reset when the rows change.
    pub(crate) focused: Option<usize>,
    /// 其他语言和符号 is open.
    pub(crate) others: bool,
    /// The family the page shows for now (hover / arrows), until the list
    /// closes: picked, it stays; else the saved one comes back.
    pub(crate) previewing: Option<String>,
    pub(crate) preview_task: Option<Task<()>>,
    /// The list is virtual (hundreds of families, each shaped in its own
    /// face) and follows the arrow keys.
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) _sub: Subscription,
}

/// A row of a font list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    /// 跟随主题 / 跟随系统字体.
    Reset,
    /// A section's caption (收藏, 最近使用, a class).
    Header(SharedString),
    /// An installed family, or (`dl`) one of `font_downloads`'s fonts.
    /// `flat`: outside its class's section (收藏, 最近使用, a search), so it
    /// says what it is.
    Font { family: String, dl: Option<&'static str>, flat: bool },
    /// 其他语言和符号 (how many), open or not.
    Others(usize, bool),
}

impl Choice {
    /// What focus and picking go by: "" for the reset, the family, or
    /// `DOWNLOAD` and the font's id.
    pub(crate) fn key(&self) -> Option<String> {
        match self {
            Choice::Reset => Some(String::new()),
            Choice::Font { dl: Some(id), .. } => Some(format!("{DOWNLOAD}{id}")),
            Choice::Font { family, .. } => Some(family.clone()),
            _ => None,
        }
    }
}

/// What marks a download row's key.
pub(crate) const DOWNLOAD: char = '\u{1}';

/// The family a key draws in, if it can be shown now ("" for the reset; a
/// download that isn't here yet: None).
pub(crate) fn key_family(key: &str, cx: &App) -> Option<String> {
    let Some(id) = key.strip_prefix(DOWNLOAD) else { return Some(key.to_string()) };
    let e = crate::font_downloads::entry(id)?;
    (crate::font_downloads::fonts(id).is_some() || crate::fonts::installed(&e.family, cx)).then(|| e.family.clone())
}

/// The sections in the interface language's order: the CJK classes first
/// for Chinese, Japanese and Korean, the Latin ones first otherwise.
fn class_order(lang: Lang) -> [crate::font_classes::Class; 8] {
    use crate::font_classes::Class::*;
    if matches!(lang, Lang::Zh | Lang::ZhTw | Lang::Ja | Lang::Ko) { [Hei, Song, Kai, Yuan, Mono, LatinSans, LatinSerif, Other] } else { [LatinSans, LatinSerif, Mono, Hei, Song, Kai, Yuan, Other] }
}

/// What a row's font is (a download's from the catalog).
pub(crate) fn font_info(family: &str, dl: Option<&crate::font_downloads::Entry>) -> crate::font_classes::Info {
    use crate::font_classes::{guess, info, Class, Info};
    if let Some(e) = dl {
        let cjk = e.group == crate::font_downloads::Group::Cjk || e.id == "maple-mono-cn";
        // a Chinese font in the catalog covers simplified Chinese (tools/fonts/stage.py checks)
        let han = if cjk { 1. } else { 0. };
        return Info { class: e.class(), latin: true, han, trad: cjk, kana: false, hangul: false, arabic: false, symbol: false, other_lang: false };
    }
    let mut i = info(family).unwrap_or_else(|| guess(family));
    if let Some(c) = crate::font_classes::known(family) { i.class = c; }
    if i.class == Class::Other && i.latin && !i.symbol { i.class = Class::LatinSans; }
    i
}

/// Folded under 其他语言和符号: symbol faces, and faces for another script
/// than the interface's (Arabic faces stay out for the Arabic interface).
pub(crate) fn folded(i: &crate::font_classes::Info, lang: Lang) -> bool {
    let own = match lang { Lang::Ar => i.arabic, Lang::Ko => i.hangul, Lang::Ja => i.kana, _ => false };
    i.symbol || i.other_lang && !own
}

/// Within a section, what suits the interface language first.
fn rank(i: &crate::font_classes::Info, lang: Lang) -> u8 {
    match lang {
        Lang::Zh => if i.simplified() { 0 } else if i.han > 0.2 { 1 } else { 2 },
        Lang::ZhTw => if i.trad { 0 } else { 1 },
        Lang::Ja => if i.kana { 0 } else { 1 },
        Lang::Ko => if i.hangul { 0 } else { 1 },
        _ => if i.latin { 0 } else { 1 },
    }
}

/// 外观's font list. Without a search: the reset, 收藏, 最近使用 (5 at most),
/// then a section per class (`font_classes`) in the interface language's
/// order, the installed families and (文档字体) the downloadable fonts, then
/// 其他语言和符号 folded. A search lists every match, flat.
pub(crate) fn font_choices(term: &str, target: FontTarget, others: bool, cx: &App) -> Vec<Choice> {
    let downloads: Vec<&'static crate::font_downloads::Entry> = if target == FontTarget::Doc { crate::font_downloads::listed().collect() } else { vec![] };
    let p = prefs();
    arrange(term, others, &crate::fonts::families(cx), &downloads, &p.font_favorites, target.recent(&p), lang(), target == FontTarget::Code)
}

/// `font_choices` from its inputs.
/// `mono_first`: 代码字体's list leads with the monospace faces.
#[allow(clippy::too_many_arguments)]
fn arrange(term: &str, others: bool, families: &[String], downloads: &[&'static crate::font_downloads::Entry], favorites: &[String], recent: &[String], lang: Lang, mono_first: bool) -> Vec<Choice> {
    use crate::font_downloads as fd;
    // installed families, minus those the download list holds
    let mut all: Vec<(String, Option<&'static fd::Entry>)> = families.iter().filter(|f| !downloads.iter().any(|d| d.family.eq_ignore_ascii_case(f))).map(|f| (f.clone(), None)).collect();
    all.extend(downloads.iter().map(|d| (d.family.clone(), Some(*d))));
    let name = |f: &str, d: Option<&fd::Entry>| d.map_or_else(|| f.to_string(), |d| d.name().to_string());
    let font = |f: &str, d: Option<&'static fd::Entry>, flat: bool| Choice::Font { family: f.to_string(), dl: d.map(|d| d.id.as_str()), flat };
    let mut order = class_order(lang);
    if mono_first && let Some(i) = order.iter().position(|c| *c == crate::font_classes::Class::Mono) { order[..=i].rotate_right(1); }
    let sort_key = |(f, d): &(String, Option<&'static fd::Entry>)| { let i = font_info(f, *d); (order.iter().position(|c| *c == i.class), rank(&i, lang), d.is_some(), crate::font_classes::known_rank(f), name(f, *d).to_lowercase()) };
    let term = term.trim().to_lowercase();
    if !term.is_empty() {
        let mut hits: Vec<_> = all.into_iter().filter(|(f, d)| f.to_lowercase().contains(&term) || fdl_core::spell::matches(f, &term) || d.is_some_and(|d| d.zh.to_lowercase().contains(&term) || fdl_core::spell::matches(&d.zh, &term) || d.en.to_lowercase().contains(&term))).collect();
        hits.sort_by_cached_key(sort_key);
        return hits.iter().map(|(f, d)| font(f, *d, true)).collect();
    }
    let find = |f: &String| all.iter().find(|(a, _)| a.eq_ignore_ascii_case(f)).cloned();
    let mut list = vec![Choice::Reset];
    for (label, picks) in [(tr("收藏", "Favorites"), favorites), (tr("最近使用", "Recent"), recent)] {
        let rows: Vec<_> = picks.iter().filter_map(find).take(5).collect();
        if rows.is_empty() { continue }
        list.push(Choice::Header(label.into()));
        list.extend(rows.iter().map(|(f, d)| font(f, *d, true)));
    }
    let (mut shown, mut hidden): (Vec<_>, Vec<_>) = all.into_iter().partition(|(f, d)| !folded(&font_info(f, *d), lang));
    shown.sort_by_cached_key(sort_key);
    hidden.sort_by_cached_key(|(f, _)| f.to_lowercase());
    let mut class = None;
    for (f, d) in &shown {
        let c = font_info(f, *d).class;
        if class != Some(c) { list.push(Choice::Header(c.label().into())); class = Some(c); }
        list.push(font(f, *d, false));
    }
    if !hidden.is_empty() {
        list.push(Choice::Others(hidden.len(), others));
        if others { list.extend(hidden.iter().map(|(f, d)| font(f, *d, true))); }
    }
    list
}

/// A row's sample, in the interface language.
pub(crate) fn font_sample() -> &'static str {
    match lang() {
        Lang::Zh | Lang::ZhTw => "永和九年 The quick brown fox",
        Lang::Ja => "いろはにほへと The quick brown fox",
        Lang::Ko => "다람쥐 헌 쳇바퀴 The quick brown fox",
        Lang::Ar => "أبجد هوز The quick brown fox",
        _ => "The quick brown fox jumps",
    }
}

thread_local! {
    /// 正文字号's 自定义 was picked this session: its stepper shows though the size may be a preset's.
    pub(crate) static DOC_CUSTOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Bumped at each step of 正文字号's stepper, so only the last of a burst is written.
    pub(crate) static DOC_SIZE_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// 行高's / 段间距's 自定义 was picked this session: its stepper shows though the value may be a preset's.
    pub(crate) static LINE_CUSTOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static GAP_CUSTOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A keyboard shortcut: its keys as `Kbd`s in a field, which a click puts in
/// recording (`recording`: focused, waiting for keys).
pub(crate) fn keycap(id: impl Into<ElementId>, key: &str, recording: bool) -> Field { keys_field(id, key, recording, tr("按下新的组合键…", "Press keys…")) }

/// `keycap` with its own words while waiting for keys.
pub(crate) fn keys_field(id: impl Into<ElementId>, key: &str, recording: bool, waiting: &'static str) -> Field {
    let muted = |t: &str| div().text_color(crate::design::color::muted_foreground()).child(t.to_string()).into_any_element();
    let body = if key.is_empty() { muted(if recording { waiting } else { tr("未设置", "Not set") }) } else { crate::design::KbdGroup::new(crate::shortcuts::strokes(key)).into_any_element() };
    Field::new(id).sized(FieldSize::Sm).focused(recording).min_w(px(144.)).justify_center().cursor_control().child(body)
}

/// A small text button (恢复默认 …): a ghost button.
pub(crate) fn link_button(id: impl Into<ElementId>, label: &'static str) -> Button {
    Button::ghost(id).label(label)
}

/// A row's button: an outline one at the panel size.
pub(crate) fn button(id: impl Into<ElementId>, label: &'static str) -> Button {
    Button::outline(id).sized(ButtonSize::Sm).label(label)
}

// ---- theme preview

/// Preview scale against the real document. GPUI clips to rectangles (its
/// masks have no radius), so the page rounds its own bottom corners to the
/// group's (`SAMPLE_RADIUS`) instead of being clipped.
pub(crate) const PAGE_S: f32 = 0.9;
/// The settings group's radius (the card's).
const SAMPLE_RADIUS: f32 = crate::design::G.card_r;

/// 外观's sample page: a document with most of what a theme styles (headings,
/// long paragraphs with bold and italics, mixed Chinese and Latin text, lists,
/// a task, quote, callout, table, divider, highlighted code), at scale `s`.
pub(crate) fn sample_page(t: &themes::Theme, s: f32) -> Div {
    let st = t.style;
    let sc = |v: f32| px((v * s).max(0.5));
    let text = st.color("page.color").unwrap_or_else(|| st.token("text"));
    // 正文字号 too, by the same ratio as the note (themes::doc_len).
    let dl = |n: f32| themes::doc_len_in(st, n);
    let body = dl(st.num("page.size"));
    // 行高 / 段间距 as the note has them (themes::body_line_for)
    let line = themes::body_line_for(body, dl(st.num("page.line")));
    // 文档字体 follows into the sample: what the page shows is what the note looks like.
    let (font, mono): (SharedString, SharedString) = (themes::doc_font_in(st, "page.font").into(), themes::doc_font_in(st, "pre.font").into());
    // the sample's own gap is the theme's held to 4–9pt; 段间距 scales it as it scales the note's
    let g0 = st.num("p.gap");
    let gap = if g0 > 0. { sc(g0).clamp(px(4.), px(9.)) * (themes::block_gap_for(g0, body) / g0) } else { sc(themes::block_gap_for(g0, body)) };
    let p = |c: Div| c.text_size(sc(body)).line_height(sc(line));
    let heading = |l: u8, s: &'static str| {
        let h = format!("h{l}");
        div().text_size(sc(dl(st.num(&format!("{h}.size"))))).line_height(sc(dl(st.num(&format!("{h}.line"))))).font_weight(FontWeight(st.num(&format!("{h}.weight"))))
            .text_color(st.color(&format!("{h}.color")).unwrap_or(text)).child(s)
    };
    let link = st.color("a.color").unwrap_or(text);
    let chip = |s: &'static str| div().px(sc(st.num("code.pad")).max(px(2.))).rounded(sc(st.num("code.radius"))).bg(st.color("code.bg").unwrap_or_else(|| st.token("code_chip")))
        .border_1().border_color(st.color("code.border").unwrap_or_else(|| st.token("code_chip_border"))).font_family(mono.clone()).text_color(st.color("code.color").unwrap_or(text)).child(s);
    let para = p(div().flex().flex_wrap().items_center())
        .child(tr("Quiet 是一款", "Quiet is a "))
        .child(div().font_weight(FontWeight(st.num("strong.weight"))).text_color(st.color("strong.color").unwrap_or(text)).child(tr("安静的本地笔记应用", "quiet, local notes app")))
        .child(tr("，", ", "))
        .child(tr("文档就是电脑上的文件。", "your notes are files. "))
        .child(tr("输入 ", "Type "))
        .child(chip("/"))
        .child(tr(" 插入内容，", " to insert, "))
        .child(tr("详见", "see "))
        // The full stop rides with the link, so it never wraps alone.
        .child(div().flex().child(div().text_color(link).when(st.flag("a.underline"), |d| d.underline()).child(tr("写作基础", "Writing basics"))).child(tr("。", ".")));
    // Long paragraphs wrap as one text (pieces in a flex row would break only
    // between pieces); `strong` and `em` are spans of it.
    let strong_c = st.color("strong.color").unwrap_or(text);
    let prose = |t: &'static str, strong: &'static str, em: &'static str| {
        let mut marks = vec![];
        if let Some(i) = t.find(strong).filter(|_| !strong.is_empty()) { marks.push((i..i + strong.len(), HighlightStyle { font_weight: Some(FontWeight(st.num("strong.weight"))), color: Some(strong_c), ..Default::default() })); }
        if let Some(i) = t.find(em).filter(|_| !em.is_empty()) { marks.push((i..i + em.len(), HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() })); }
        marks.sort_by_key(|m| m.0.start);
        p(div()).child(StyledText::new(t).with_highlights(marks))
    };
    let long = prose(tr("好的阅读字体让长文不累眼：字距匀称，标点端正，笔画在小字号下依然清楚。正文用文档字体排版，标题跟着一起变；代码块仍然用主题的等宽字体，不受影响。写得久了你会发现，安静的页面最适合思考，也最适合把一件事慢慢想清楚。",
        "A good reading face keeps long text easy on the eyes: even spacing, upright punctuation, strokes that stay clear at small sizes. Body text uses the document font and headings follow; code blocks keep the theme's monospace face. Write for a while and you'll find a quiet page is the best place to think a thing through."),
        tr("文档字体", "document font"), tr("代码块仍然用主题的等宽字体", "code blocks keep the theme's monospace face"));
    let mixed = prose(tr("笔记存成 Markdown（.md）和 DocxXML 文件，同步交给 iCloud、Git 或 Syncthing。中文与 English 混排时，引号写作“这样”，书名写作《瓦尔登湖》（Walden, 1854），数字 0123456789 也排得整齐。",
        "Notes are stored as Markdown (.md) and DocxXML files; syncing is left to iCloud, Git or Syncthing. Mixed text keeps its own punctuation — “quotes”, (parentheses), Walden (1854) — and the figures 0123456789 line up."),
        "", tr("Walden, 1854", "Walden"));
    let indent = sc(st.num("list.indent")).max(px(10.));
    let marker = |m: Div| div().flex_none().w(indent).flex().justify_center().child(m);
    let bullet_c = st.color("bullet.color").unwrap_or(text);
    let bullet = |s: &'static str| div().flex().items_center().child(marker(div().size(sc(6.).max(px(3.))).rounded_full().bg(bullet_c))).child(p(div()).child(s));
    let num_c = st.color("number.color").unwrap_or(text);
    let number = |n: &'static str, s: &'static str| div().flex().items_center().child(marker(p(div()).text_color(num_c).child(n))).child(p(div()).child(s));
    let task_size = st.num("task.size");
    let task = |done: bool, label: SharedString| div().flex().items_center().child(marker(
            div().size(sc(task_size)).rounded(sc(st.num("task.radius"))).flex().items_center().justify_center()
                .when(done, |d| d.bg(st.color("task.checked").unwrap_or_else(|| st.token("primary")))
                    .child(ui::icon("todo-check", (task_size * s * 0.75).round(), st.color("task.check").unwrap_or_else(gpui::white))))
                .when(!done, |d| d.border_1().border_color(st.color("task.border").unwrap_or_else(|| st.token("todo_box"))))))
        .child(p(div()).child(label).when(done, |d| d.text_color(st.color("done.color").unwrap_or_else(|| st.token("todo_done"))).when(st.flag("done.strike"), |d| d.line_through())));
    let quote = div().flex().gap(sc((st.num("quote.indent") - st.num("quote.bar")).max(4.)))
        .child(div().flex_none().w(sc(st.num("quote.bar")).max(px(1.))).rounded(px(1.)).bg(st.color("quote.bar-color").unwrap_or_else(|| st.token("quote_bar"))))
        .child(p(div()).text_color(st.color("quote.color").unwrap_or(text)).when(st.flag("quote.italic"), |d| d.italic()).child(tr("每一篇指南都是用 Quiet 写成的，放心修改。", "Every guide is written in Quiet. Edit them freely.")));
    let callout = div().px(sc(st.num("callout.pad-x"))).py(sc(st.num("callout.pad-y"))).rounded(sc(st.num("callout.radius")))
        .bg(st.named("callout", "light-yellow").unwrap_or_else(|| st.token("code_chip")))
        .when(st.num("callout.border") > 0., |d| d.border(sc(st.num("callout.border")).max(px(1.))).border_color(st.named("border", "yellow").unwrap_or_else(|| st.token("code_chip_border"))))
        .child(p(div().flex().gap(px(6.))).child("💡").child(tr("一边读一边动手试，记得最快。", "Try things as you read; it sticks faster.")));
    let line_c = st.color("table.line").unwrap_or_else(|| st.token("table_line"));
    let cell = |s: &'static str, head: bool| div().flex_1().px(px(6.)).py(px(3.)).when(head, |d| d.bg(st.color("th.bg").unwrap_or_else(|| st.token("table_header"))).font_weight(FontWeight::SEMIBOLD)).child(s);
    let row = |a: &'static str, b: &'static str, head: bool, last: bool| div().flex().when(!last, |d| d.border_b_1().border_color(line_c))
        .child(cell(a, head).border_r_1().border_color(line_c)).child(cell(b, head));
    let table = div().w_full().rounded(sc(st.num("table.radius"))).border_1().border_color(line_c).overflow_hidden()
        .text_size(sc(dl(st.num("table.size")))).line_height(sc(dl(st.num("table.line-height"))))
        .child(row(tr("按键", "Keys"), tr("作用", "Does"), true, false)).child(row(crate::shortcuts::hint("workspace::NewDoc", "⌘ N"), tr("新建文档", "New document"), false, false)).child(row(crate::shortcuts::keys("⌘ J"), tr("搜索所有文档", "Search documents"), false, true));
    let (hr_c, hr_w) = (st.color("hr.color").unwrap_or_else(|| st.token("separator_dots")), (st.num("hr.width") * s).max(0.6));
    // Painted to the column's width: a row of fixed-size dots would set the
    // column's minimum width and squeeze its neighbour.
    let hr_style = st.line("hr.style");
    let hr = canvas(|_, _, _| {}, move |b, _, window, _| {
        let (step, dash) = match hr_style { themes::LineStyle::Solid => return window.paint_quad(fill(Bounds::new(b.origin, size(b.size.width, px(hr_w))), hr_c)), themes::LineStyle::Dashed => (8., 4.), themes::LineStyle::Dotted => (hr_w + 2.5, hr_w) };
        let mut x = 0.;
        while x + dash <= f32::from(b.size.width) {
            window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x), b.origin.y), size(px(dash), px(hr_w))), hr_c).corner_radii(px(if hr_style == themes::LineStyle::Dotted { hr_w / 2. } else { 0. })));
            x += step;
        }
    }).w_full().h(px(hr_w));
    let syn = |k: &str| st.color(&format!("syntax.{k}")).unwrap_or(text);
    let tok = |s: &'static str, c: Hsla| div().text_color(c).child(s);
    let code_line = |n: &'static str, parts: Vec<Div>| div().flex()
        .when(st.flag("pre.numbers"), |d| d.child(div().flex_none().w(px(16.)).mr(px(8.)).text_color(st.color("pre.number-color").unwrap_or_else(|| st.token("code_line_number"))).child(n)))
        .children(parts);
    let code = div().w_full().overflow_hidden().px(px(10.)).py(px(7.)).rounded(sc(st.num("pre.radius"))).bg(st.color("pre.bg").unwrap_or_else(|| st.token("code_bg")))
        .border_1().border_color(st.color("pre.border").unwrap_or_else(|| st.token("code_border")))
        .font_family(mono.clone()).text_size(sc(dl(st.num("pre.size")))).line_height(sc(dl(st.num("pre.line")))).text_color(st.color("pre.color").unwrap_or_else(|| st.token("code_text")))
        .child(code_line("1", vec![tok("# ", syn("comment")), tok(tr("备份文档库", "back up your documents"), syn("comment"))]))
        .child(code_line("2", vec![tok("cd ", syn("function")), tok("~/Documents ", text), tok("&& ", syn("keyword")), tok("tar ", syn("function")), tok("-czf ", syn("attr")), tok("\"Quiet.tar.gz\" ", syn("string")), tok("\"Quiet Notes\"", syn("string"))]))
        .child(code_line("3", vec![tok("echo ", syn("function")), tok("\"done\"", syn("string"))]));
    // One column, like a page: a centred text column (the theme's width, scaled,
    // up to 880 so a wide frame isn't mostly margin) whose bottom fades into
    // the paper. Blocks come in the order the 开始指南 itself uses.
    let paper = st.color("page.bg").unwrap_or_else(|| st.token("bg_body"));
    // Its own bottom corners too: nothing clips it to the page's radius.
    let fade = div().absolute().left_0().right_0().bottom_0().h(px(56.)).rounded_b(px(SAMPLE_RADIUS)).bg(linear_gradient(180., linear_color_stop(paper.opacity(0.), 0.), linear_color_stop(paper, 1.)));
    // items_start: a column stretched to the frame would shrink its blocks to fit.
    div().relative().size_full().flex().justify_center().items_start().bg(paper).rounded_b(px(SAMPLE_RADIUS)).font_family(font).text_color(text).overflow_hidden()
        // min_w_0: the column follows the frame, not its widest unbreakable line.
        .child(div().w_full().min_w_0().overflow_hidden().max_w((sc(st.num("page.width")) * 1.5).min(px(880.))).px(px(40.)).pt(px(28.)).flex().flex_col().gap(gap)
            .child(div().text_size(sc(dl(st.num("title.size")))).line_height(sc(dl(st.num("title.size")) * 1.25)).font_weight(FontWeight(st.num("title.weight")))
                .font_family(SharedString::from(themes::doc_font_in(st, "title.font"))).text_color(st.color("title.color").unwrap_or(text)).child(tr("开始指南", "Getting started")))
            .child(para)
            .child(long)
            .child(callout)
            .child(heading(1, tr("五分钟上手", "Five minutes")))
            .child(div().flex().flex_col().child(task(true, tr("打开这份指南", "Open this guide").into())).child(task(false, crate::shortcuts::keys(tr("按 ⌘ N 新建一篇文档", "Press ⌘ N for a new document")).replace(crate::shortcuts::keys("⌘ N"), crate::shortcuts::hint("workspace::NewDoc", "⌘ N")).into())))
            .child(heading(2, tr("三种输入方式", "Three ways to write")))
            .child(div().flex().flex_col().child(bullet(tr("斜杠菜单：输入 / 插入任意内容块", "Slash menu: type / to insert any block"))).child(bullet(tr("Markdown：# 加空格变标题", "Markdown: # and a space make a heading"))))
            .child(div().flex().flex_col().child(number("1.", tr("先读「写作基础」", "Read Writing basics first"))).child(number("2.", tr("再看「内容块」", "Then Content blocks"))))
            .child(quote)
            .child(heading(2, tr("中英混排", "Mixed scripts")))
            .child(mixed)
            .child(heading(3, tr("最常用的快捷键", "Shortcuts to know")))
            .child(table)
            .child(div().w_full().py(px(2.)).child(hr))
            .child(code))
        .child(fade)
}

pub(crate) fn badge(t: &themes::Theme) -> Option<&'static str> {
    if t.customized() { Some(tr("已修改", "Edited")) } else if t.bundled.is_none() { Some(tr("自定义", "Custom")) } else { None }
}

/// A pop-up button: a select showing the current choice, open while its menu is.
pub(crate) fn popup_button(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Field {
    Field::select(id).sized(FieldSize::Sm).max_w(px(220.)).open(open).child(div().min_w_0().truncate().child(ui::ui_text(label.into())))
}

/// A short list of rows in a phone's sheet, scrolling when it runs long.
pub(crate) fn sheet_rows(id: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    // Rows keep their height: a short sheet scrolls rather than squeezing them.
    div().id(id).min_h_0().overflow_y_scroll().px(px(8.)).pb(px(8.)).flex().flex_col().children(rows.into_iter().map(|r| div().flex_none().child(r))).into_any_element()
}

/// The row a dropdown on 通用 / 文档库 belongs to, as its phone sheet's title.
pub(crate) fn pref_title(id: &str) -> &'static str {
    match id {
        "browser" => tr("打开链接", "Open links"),
        "quick-new" => tr("快捷新建默认类型", "Quick new"),
        "search-engine" => tr("网页搜索", "Web search"),
        "quick-note-folder" => tr("快速笔记保存到", "Quick notes go to"),
        _ => "",
    }
}

pub(crate) fn phone(window: &Window) -> bool { theme::compact(f32::from(window.viewport_size().width)) }

/// 关于 › 官网 and 项目主页: the website and the source repository, opened in the 打开链接 browser.
pub(crate) const SITE: &str = "https://quiet.md";
pub(crate) const REPO: &str = "https://github.com/s1dashu/quiet-md";

/// The app icon resampled once to 176px, its size at 88pt on a 2x screen.
/// GPUI samples images bilinearly without mipmaps, so a large file shrunk on the
/// GPU skips most of its pixels and the edges come out jagged. The embedded copy is
/// 352px (`sips -z 352 352` of the 1024px source, which only packaging reads).
/// On a 1x screen the 2:1 step is still an exact box filter.
pub(crate) fn about_icon() -> ImageSource {
    const PATH: &str = "branding/app-icon-352.png";
    static ICON: LazyLock<Option<Arc<RenderImage>>> = LazyLock::new(|| {
        let bytes = crate::assets::get(PATH)?;
        let mut buf = image::imageops::resize(&image::load_from_memory(bytes).ok()?.into_rgba8(), 176, 176, image::imageops::FilterType::Lanczos3);
        for px in buf.pixels_mut() {
            px.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
    });
    match &*ICON { Some(icon) => icon.clone().into(), None => PATH.into() }
}

/// A phone's picker, as iOS presents one: a sheet up from the bottom edge
/// over a scrim, its title centred and 完成 at the right; tapping the scrim
/// or 完成 closes it. `tall` sheets reach near the top (a long, searched
/// list), the rest are as tall as their rows.
pub(crate) fn phone_sheet<V: 'static>(id: &'static str, title: SharedString, tall: bool, body: AnyElement, close: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let vp = window.viewport_size();
    let insets = window.insets();
    let (top, bottom, ime) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom), f32::from(insets.ime.bottom));
    let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
    let r = crate::design::R + 6.;
    let done = close.clone();
    // As iOS keeps a sheet: a tall one rests at half the screen or all of it, its grabber
    // drags it between the two, and pulled down a sheet goes away (`phone.rs`).
    let f = crate::phone::sheet_frame(id, ime > 0., window);
    let half = if tall { ((vh - top - 12.) * 0.42).round() } else { 0. };
    let rest = if tall && !f.full { half } else { 0. };
    let height = vh - top - 12. - rest;
    if f.gone { let gone = close.clone(); cx.defer_in(window, move |w, window, cx| gone(w, window, cx)); }
    let grab = { let ws = cx.entity(); canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
        window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || (ev.touch_phase == TouchPhase::Started && !hitbox.is_hovered(window)) { return }
            if crate::phone::sheet_pan(id, ev, tall, half, height) { cx.stop_propagation(); ws.update(cx, |_, cx| cx.notify()); }
        });
    }).absolute().inset_0() };
    // To the window's bottom edge, behind the keyboard too: its round top
    // corners show the sheet, not the scrim.
    let panel = div().id(SharedString::from(format!("{id}-sheet"))).absolute().left_0().right_0().bottom(px(-f.pull.max(0.)))
        .when(tall, |d| d.top(px(top + 12. + rest + f.pull))).max_h(px(vh - top - 12.))
        .pb(px(if ime > 0. { ime } else { bottom })).flex().flex_col()
        .bg(crate::design::color::popover()).rounded_t(px(r)).shadow(crate::design::shadow::dialog()).occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(div().flex_none().h(px(56.)).relative().flex().items_center().justify_center()
            .child(grab)
            .child(div().absolute().top(px(6.)).left(px(vw / 2. - 18.)).w(px(36.)).h(px(5.)).rounded_full().bg(crate::design::color::border()))
            .child(div().max_w(px(vw - 160.)).truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::foreground()).child(title))
            .child(div().absolute().right(px(8.)).top_0().h_full().flex().items_center()
                .child(Button::ghost(SharedString::from(format!("{id}-done"))).label(tr("完成", "Done"))
                    .on_click(cx.listener(move |w, _, window, cx| { crate::phone::sheet_closed(id); done(w, window, cx) })))))
        .child(div().when(tall, |d| d.flex_1()).min_h_0().flex().flex_col().child(body));
    // The scrim clears as the sheet leaves.
    let dim = (1. - f.pull.max(0.) / 360.).clamp(0., 1.);
    deferred(anchored().position(point(px(0.), px(0.))).child(
        div().id(id).relative().w(px(vw)).h(px(vh))
            .child(div().id(SharedString::from(format!("{id}-scrim"))).absolute().inset_0().bg(crate::design::color::overlay()).opacity(dim).occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| { cx.stop_propagation(); crate::phone::sheet_closed(id); close(w, window, cx) })))
            .child(panel))).with_priority(crate::design::layer::MENU).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{arrange, Choice, Lang, Preferences};

    fn fonts(list: &[Choice]) -> Vec<String> { list.iter().filter_map(|c| match c { Choice::Font { .. } => c.key(), _ => None }).collect() }
    fn headers(list: &[Choice]) -> Vec<String> { list.iter().filter_map(|c| if let Choice::Header(h) = c { Some(h.to_string()) } else { None }).collect() }

    /// Sections by class in the interface language's order, the downloads in
    /// theirs (not listed twice), symbols folded, 收藏 / 最近使用 on top, and
    /// a search flat and without the reset.
    #[test]
    fn font_list_is_grouped_and_searched() {
        let all: Vec<String> = ["Georgia", "Helvetica", "Menlo", "PingFang SC", "Songti SC", "Kaiti SC", "Webdings", "LXGW WenKai"].map(String::from).to_vec();
        let dl: Vec<_> = ["lxgw-wenkai", "zhuque-fangsong"].iter().filter_map(|id| crate::font_downloads::entry(id)).collect();
        let zh = arrange("", false, &all, &dl, &[], &[], Lang::Zh, false);
        assert_eq!(zh[0], Choice::Reset);
        // English labels: tests read the interface in English (`load`)
        assert_eq!(headers(&zh), ["Chinese sans", "Chinese serif", "Kai & handwriting", "Monospace", "Sans serif", "Serif"]);
        assert_eq!(fonts(&zh), ["PingFang SC", "Songti SC", "\u{1}zhuque-fangsong", "Kaiti SC", "\u{1}lxgw-wenkai", "Menlo", "Helvetica", "Georgia"]);
        assert!(matches!(zh.last(), Some(Choice::Others(1, false))), "Webdings folded");
        assert!(fonts(&arrange("", true, &all, &dl, &[], &[], Lang::Zh, false)).contains(&"Webdings".to_string()));
        let en = arrange("", false, &all, &dl, &[], &[], Lang::En, false);
        assert_eq!(&fonts(&en)[..3], ["Helvetica", "Georgia", "Menlo"]);
        let top = arrange("", false, &all, &dl, &["Georgia".into()], &["Menlo".into(), "Gone".into()], Lang::Zh, false);
        assert_eq!(&headers(&top)[..2], ["Favorites", "Recent"]);
        assert_eq!(&fonts(&top)[..2], ["Georgia", "Menlo"]);
        let hits = arrange("song", false, &all, &dl, &[], &[], Lang::Zh, false);
        assert_eq!(fonts(&hits), ["Songti SC", "\u{1}zhuque-fangsong"], "Zhuque Fangsong matches too");
        assert!(!hits.contains(&Choice::Reset) && headers(&hits).is_empty());
        assert_eq!(fonts(&arrange("朱雀", false, &all, &dl, &[], &[], Lang::Zh, false)), ["\u{1}zhuque-fangsong"]);
        // 代码字体 (#495): the monospace faces first, the rest in the language's order
        let code = arrange("", false, &all, &[], &[], &[], Lang::Zh, true);
        assert_eq!(headers(&code), ["Monospace", "Chinese sans", "Chinese serif", "Kai & handwriting", "Sans serif", "Serif"]);
        assert_eq!(fonts(&code)[0], "Menlo");
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert!(old.code_family.is_empty() && old.recent_code_fonts.is_empty(), "older preferences follow the theme");
        assert!(old.fallback_family.is_empty() && old.recent_fallback_fonts.is_empty(), "older preferences leave fallbacks to the system");
    }

}
