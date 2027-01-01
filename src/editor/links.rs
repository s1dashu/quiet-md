//! 双向链接: the @文档 panel and the 子文档 / 反向引用 / 本文引用 list at the
//! end of the document. The library side (titles, who links here) comes from the
//! workspace (`Editor::set_links`).

use std::collections::HashSet;
use std::rc::Rc;

use super::core::{Pos, Selection};
use super::overlays::at;
use super::view::{Editor, EditorEvent};
use crate::l10n::display_title;
use crate::markdown::{WikiPage, wiki_name, wiki_page};
use crate::model::{BlockId, DocLink};
use crate::shared_store::SharedStore;
use std::ops::Range;
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, icon, ui_text};
use crate::design::{Button, ButtonSize, MenuItem, Popover, color};
use gpui::{prelude::FluentBuilder, *};
use crate::design::Pointer;

#[derive(Clone, Debug, PartialEq)]
pub struct DocRef {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    /// A folder rather than a document (the library's `meta.folder`).
    pub folder: bool,
    /// A file titled by its name (a 数据表, a 画板, Markdown): its glyph (`search::file_glyph`).
    pub glyph: Option<&'static str>,
    pub modified: u64,
    pub opened: u64,
    /// Its 属性 aliases: @ finds it by them too.
    pub aliases: Vec<String>,
    /// The folders it is in, as one line ("工作 › 招商", `entries::path_line`); empty for a top-level folder.
    pub path: String,
    /// A top-level folder: @ lists it after the rest, seldom what is mentioned.
    pub top: bool,
    /// The top-level folder it is in and its file's path there: how a `[[…]]` link names it.
    pub home: String,
    pub rel: String,
}

impl DocRef {
    fn wiki(&self) -> WikiPage<'_> { WikiPage { id: &self.id, home: &self.home, rel: &self.rel, aliases: &self.aliases } }
}

/// A row of the panel a `[[` opens (the @ panel has documents only).
#[derive(Clone)]
enum Pick {
    Doc(DocRef),
    /// After `[[page#`: a heading of that page.
    Heading(String),
    /// No page by the name typed: a new one beside this page, linked to.
    New(String),
}

/// A document linking here, with the paragraphs that do.
#[derive(Clone, Debug, PartialEq)]
pub struct Backlink {
    pub id: String,
    pub lines: Vec<DocLink>,
}

/// A child page under the open document (子文档), as its sidebar row shows it.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Child {
    pub id: String,
    pub title: String,
    pub glyph: Glyph,
}

/// The sidebar row's icon.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Glyph {
    Folder,
    /// A file named by its file (an image, a PDF…): `search::file_glyph`.
    File(&'static str),
    Emoji(String),
    Doc,
}

/// The reference list's tabs, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Children,
    Back,
    Refs,
}

impl Tab {
    /// The tab shown: the chosen one while it still has a reason to be there,
    /// else 子文档 when there are any, else 反向引用 unless only 本文引用 has
    /// something; `None` when there is nothing in any of them.
    pub fn shown(chosen: Option<Tab>, children: usize, back: usize, refs: usize) -> Option<Tab> {
        if children + back + refs == 0 {
            return None;
        }
        match chosen {
            Some(Tab::Children) if children == 0 => {}
            Some(t) => return Some(t),
            None => {}
        }
        Some(if children > 0 { Tab::Children } else if back == 0 && refs != 0 { Tab::Refs } else { Tab::Back })
    }
}

#[derive(Default)]
pub struct Links {
    /// The library, the open document included.
    pub docs: Rc<Vec<DocRef>>,
    pub me: String,
    pub backlinks: Vec<Backlink>,
    /// 子文档: the pages under this one in the sidebar, in its order.
    pub children: Vec<Child>,
    /// 显示引用列表 off.
    pub hidden: bool,
    /// The chosen tab; unset follows the counts (`Tab::shown`).
    pub tab: Option<Tab>,
    pub collapsed: HashSet<String>,
    /// 查看更多 clicked, per tab (`Tab as usize`).
    pub more: [bool; 3],
    /// Bumped when a title changes (links re-shape).
    pub generation: u64,
    /// 本文引用, cached against `core.generation`.
    refs: (Option<u64>, Vec<String>),
}

/// The open @ panel: `trigger` is the byte offset of the "@", the query is
/// `text[start..caret]`.
#[derive(Clone, Debug)]
pub struct Mention {
    pub block: BlockId,
    pub trigger: usize,
    pub start: usize,
    pub selected: usize,
    /// Opened by 嵌入文档: the page picked is shown as a preview, not mentioned.
    pub embed: bool,
    /// Opened by `[[`: what is picked is written as `[[…]]` in a Markdown file. Holds the headings
    /// of the page named before a `#`, once one is typed.
    pub wiki: Option<Wiki>,
}

/// What a panel opened by `[[` keeps: whether a new page can go beside this one, and a page's
/// headings with the name (before the `#`) they were read for.
#[derive(Clone, Debug, Default)]
pub struct Wiki { create: bool, of: String, headings: Rc<Vec<String>> }

const INIT_RENDER: usize = 10;
/// The reference list sits in the page with crisp corners: the box at 5,
/// hover backgrounds inside it at 4.
const CARD: f32 = 5.;
const ROW: f32 = 4.;

/// Whether the panel's trigger is still before its query: the "@" typed, or nothing at all when
/// 嵌入文档 opened it (#831: it asked for an "@" there too, so the panel shut as it opened).
fn trigger_holds(text: &str, m: &Mention) -> bool {
    let typed = text.get(m.trigger..m.start);
    if m.wiki.is_some() { return matches!(typed, Some("[[" | "【【" | "![[" | "！【【")) }
    (m.embed && m.trigger == m.start) || matches!(typed, Some("@") | Some("＠"))
}

/// Folders and documents share the @ panel and the reference list; a folder
/// gets the outline folder glyph on a blue tile, drawn in the page glyph's line color.
fn folder_avatar(size: f32) -> Div { glyph_tile("folder", size) }

/// A glyph on the blue tile: folders, and files titled by their names.
fn glyph_tile(glyph: &str, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size / 5.))
        .bg(Theme::primary_500())
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::icon(glyph, size * 0.625, Theme::bg_body()))
}

/// A document's glyph in the @ panels, as the sidebar draws it: its emoji, else the grey
/// outline glyph of a folder, a page or a file titled by its name (画板, 数据表, Markdown).
pub(super) fn doc_avatar(d: &DocRef, size: f32) -> AnyElement {
    let slot = div().flex_none().size(px(size)).flex().items_center().justify_center();
    let grey = crate::design::color::muted_foreground();
    match (&d.icon, d.glyph) {
        _ if d.folder => slot.child(crate::ui::icon("folder", size, grey)),
        (_, Some(g)) => slot.child(crate::ui::icon(g, size, grey)),
        (Some(e), None) => slot.text_size(px(size * 0.875)).child(e.clone()),
        (None, None) => slot.child(crate::ui::icon("doc", size, grey)),
    }
    .into_any_element()
}

impl Links {
    fn doc(&self, id: &str) -> Option<&DocRef> {
        self.docs.iter().find(|d| d.id == id)
    }
}

impl Editor {
    pub fn set_links(&mut self, me: String, docs: Vec<DocRef>, backlinks: Vec<Backlink>, children: Vec<Child>, hidden: bool, cx: &mut Context<Self>) {
        let l = &mut self.links;
        if l.me != me {
            *l = Links { generation: l.generation, ..Links::default() };
            l.me = me;
        }
        if *l.docs != docs {
            let titles = docs.iter().map(|d| (d.id.clone(), (d.title.clone(), d.icon.clone()))).collect();
            crate::rich_text::text::DOC_TITLES.with(|t| *t.borrow_mut() = titles);
            l.docs = Rc::new(docs);
            l.generation += 1;
        }
        l.backlinks = backlinks;
        l.children = children;
        l.hidden = hidden;
        cx.notify();
    }

    /// Distinct link targets of the open document, in order.
    pub(super) fn doc_refs(&mut self) -> &[String] {
        if self.links.refs.0 != Some(self.core.generation) && self.plain_since(self.links.refs.0) {
            self.links.refs.0 = Some(self.core.generation);
        }
        if self.links.refs.0 != Some(self.core.generation) {
            let mut seen = HashSet::new();
            let refs = self.core.doc.page_links().into_iter().filter_map(|l| match l.target.strip_prefix("quiet-wiki:") {
                Some(raw) => self.wiki_doc(raw).map(|d| d.id.clone()).filter(|id| *id != self.links.me),
                None => Some(l.target),
            }).filter(|t| seen.insert(t.clone())).collect();
            self.links.refs = (Some(self.core.generation), refs);
        }
        &self.links.refs.1
    }

    /// The bottom list's state, for the row key.
    pub(super) fn links_key(&mut self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.doc_refs().hash(&mut h);
        let l = &self.links;
        (l.generation, l.hidden, l.tab, l.more, l.backlinks.len(), &l.children).hash(&mut h);
        for b in &l.backlinks {
            (&b.id, b.lines.len(), l.collapsed.contains(&b.id)).hash(&mut h);
            for d in &b.lines {
                (d.block, &d.line).hash(&mut h);
            }
        }
        h.finish() | 1
    }

    // ---- @ panel

    pub(super) fn maybe_open_mention(&mut self, trigger_len: usize) {
        let h = self.core.sel.head;
        if h.block == fdl_core::editor::core::TITLE || self.core.is_code(h.block) || h.offset < trigger_len {
            return;
        }
        if !self.core.kind_of(h.block).is_some_and(|k| k.has_text()) {
            return;
        }
        self.mention = Some(Mention { block: h.block, trigger: h.offset - trigger_len, start: h.offset, selected: 0, embed: false, wiki: None });
        self.mention_scroll.set_offset(Point::default());
    }

    /// `[[` (or `【【`) typed: the @ panel, for a link to the page picked. After a `!`, in a Markdown
    /// file, the page picked is shown (`![[page]]`).
    pub(super) fn maybe_open_wiki(&mut self, cx: &App) {
        let h = self.core.sel.head;
        let Some(before) = self.core.text_of(h.block).and_then(|t| t.text.get(..h.offset)) else { return };
        let Some(mark) = ["![[", "！【【", "[[", "【【"].into_iter().find(|m| before.ends_with(m)).map(|m| if self.markdown { m } else { m.trim_start_matches(['!', '！']) }) else { return };
        // (`[[[`: no link's start)
        if before[..before.len() - mark.len()].ends_with(['[', '【']) { return }
        self.maybe_open_mention(mark.len());
        let wiki = Wiki { create: self.beside(cx).is_some(), ..Default::default() };
        if let Some(m) = &mut self.mention { (m.wiki, m.embed) = (Some(wiki), mark.starts_with(['!', '！'])); }
    }

    /// `Core::wiki_on_leave`, the link made a mention where it can be.
    pub(super) fn wiki_on_leave(&mut self) -> bool {
        let at = self.core.wiki_on_leave();
        let left = at.is_some();
        if let Some(at) = at { self.name_wiki(at); }
        left
    }

    /// The `[[…]]` just closed by hand before the caret.
    pub(super) fn wiki_to_mention(&mut self) {
        let h = self.core.sel.head;
        let at = self.core.text_of(h.block).and_then(|t| super::link::link_at(t, h.offset.checked_sub(1)?));
        if let Some((r, url)) = at && url.starts_with("quiet-wiki:") { self.name_wiki((h.block, r)); }
        self.mention = None;
    }

    /// In a Quiet document the `[[page]]` at `at` becomes a mention of that page, as one picked is:
    /// it follows the page wherever it goes. One of a heading, by an alias or of no page stays a link.
    fn name_wiki(&mut self, (block, r): (BlockId, Range<usize>)) {
        if self.markdown { return }
        let Some(raw) = self.core.text_of(block).and_then(|t| super::link::link_at(t, r.start)).and_then(|(_, u)| u.strip_prefix("quiet-wiki:").map(str::to_string)) else { return };
        if raw.contains(['#', '|']) { return }
        let Some(d) = self.wiki_doc(&raw).cloned() else { return };
        let sel = self.core.sel;
        self.core.sel = Selection { anchor: Pos::new(block, r.start), head: Pos::new(block, r.end) };
        let link = crate::model::InlineDocLink { id: d.id, title: display_title(&d.title).to_string() };
        if self.core.insert_doc_link(&link).is_none() { self.core.sel = sel; return }
        let end = self.core.sel.head.offset;
        self.core.sel = sel;
        for p in [&mut self.core.sel.anchor, &mut self.core.sel.head] {
            if p.block == block && p.offset >= r.end { p.offset = p.offset - r.end + end; }
            else if p.block == block && p.offset > r.start { p.offset = end; }
        }
    }

    /// The page `[[raw]]` here means, among the library's.
    fn wiki_doc(&self, raw: &str) -> Option<&DocRef> {
        let docs = || self.links.docs.iter().filter(|d| !d.folder);
        // (a blank card or a file elsewhere is no page of the library: its links are looked up from nowhere)
        let me = docs().find(|d| d.id == self.links.me)?;
        let pages: Vec<WikiPage> = docs().map(|d| d.wiki()).collect();
        self.links.doc(wiki_page(raw, &me.wiki(), pages.iter().copied())?)
    }

    pub(super) fn sync_mention(&mut self, cx: &App) {
        let Some(m) = self.mention.clone() else { return };
        let sel = self.core.sel;
        let text = self.core.text_of(m.block).map(|t| t.text.clone()).unwrap_or_default();
        let query = text.get(m.start..sel.head.offset.max(m.start)).unwrap_or("");
        let close = !sel.is_collapsed()
            || self.core.in_block_mode()
            || sel.head.block != m.block
            || sel.head.offset < m.start
            || sel.head.offset > text.len()
            || !trigger_holds(&text, &m)
            || query.contains('\n')
            || query.chars().count() > if m.wiki.is_some() { 120 } else { 40 }
            // `[[page|`: an alias follows, typed; the closing `]]` makes the link
            || (m.wiki.is_some() && query.contains(['|', '[', ']', '【', '】']))
            || (query.ends_with(' ') && self.mention_picks().is_empty());
        if close {
            self.mention = None;
            return;
        }
        self.read_headings(cx);
        let n = self.mention_picks().len();
        if let Some(m) = &mut self.mention {
            m.selected = m.selected.min(n.saturating_sub(1));
        }
    }

    fn mention_query(&self) -> String {
        let Some(m) = &self.mention else { return String::new() };
        let text = self.core.text_of(m.block).map(|t| t.text.as_str()).unwrap_or("");
        text.get(m.start..self.core.sel.head.offset).unwrap_or("").trim().to_string()
    }

    /// The panel's rows: matching documents, the most recently opened first or title matches; for
    /// `[[`, the headings of a page after its `#`, and last a new page of the name typed.
    fn mention_picks(&self) -> Vec<Pick> {
        let q = self.mention_query();
        let wiki = self.mention.as_ref().and_then(|m| m.wiki.as_ref());
        if let Some(h) = wiki && let Some((_, head)) = q.split_once('#') {
            let head = head.trim().to_lowercase();
            return h.headings.iter().filter(|t| t.to_lowercase().contains(&head)).take(50).cloned().map(Pick::Heading).collect();
        }
        let mut out: Vec<Pick> = self.doc_matches(&q).into_iter().filter(|d| wiki.is_none() || !d.folder).map(Pick::Doc).collect();
        if wiki.is_some_and(|w| w.create) && !q.is_empty() && !q.contains(['/', '^']) && self.wiki_doc(&q).is_none() { out.push(Pick::New(q)); }
        out
    }

    /// The headings of the page named before the `#`, read when that name changes.
    fn read_headings(&mut self, cx: &App) {
        let q = self.mention_query();
        let Some((name, _)) = q.split_once('#') else { return };
        let name = name.trim().to_string();
        // (this page's own, `[[#`, are as they are now)
        if self.mention.as_ref().and_then(|m| m.wiki.as_ref()).is_none_or(|w| w.of == name && !name.is_empty()) { return }
        let of = |doc: &crate::model::Document| crate::markdown::heading_anchors(doc).into_iter().map(|h| h.1).filter(|t| !t.is_empty()).collect::<Vec<_>>();
        let list = if name.is_empty() { of(&self.core.doc) } else {
            self.wiki_doc(&name).and_then(|d| cx.try_global::<SharedStore>()?.preview_load(&d.id)).and_then(|p| p.run().ok()).map(|r| of(r.doc())).unwrap_or_default()
        };
        if let Some(w) = self.mention.as_mut().and_then(|m| m.wiki.as_mut()) { (w.of, w.headings) = (name, Rc::new(list)); }
    }

    /// Documents for an @ query (the panel here and in a comment's box).
    pub(super) fn doc_matches(&self, q: &str) -> Vec<DocRef> {
        let q = q.to_lowercase();
        let mut out: Vec<DocRef> = self.links.docs.iter().filter(|d| d.id != self.links.me).cloned().collect();
        if q.is_empty() {
            out.sort_by(|a, b| a.top.cmp(&b.top).then(b.opened.cmp(&a.opened)).then(b.modified.cmp(&a.modified)));
        } else {
            out.retain(|d| { let t = display_title(&d.title); t.to_lowercase().contains(&q) || fdl_core::spell::matches(&t, &q) || d.aliases.iter().any(|a| a.to_lowercase().contains(&q)) });
            out.sort_by_key(|e| (e.top, std::cmp::Reverse(e.modified)));
        }
        out.truncate(20);
        out
    }

    /// Keys while the @ panel is open. Returns true when consumed.
    pub(super) fn mention_key(&mut self, up: Option<bool>, enter: bool, close: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mention.clone() else { return false };
        if close {
            self.mention = None;
            cx.notify();
            return true;
        }
        let results = self.mention_picks();
        if let Some(up) = up {
            let n = results.len().max(1);
            let v = if up { (m.selected + n - 1) % n } else { (m.selected + 1) % n };
            if let Some(m) = &mut self.mention {
                m.selected = v;
            }
            self.mention_scroll.scroll_to_item(v);
            cx.notify();
            return true;
        }
        if enter {
            match results.get(m.selected) {
                Some(d) => self.pick(d.clone(), window, cx),
                None => self.mention = None,
            }
            cx.notify();
            return true;
        }
        false
    }

    /// The folder a page made here for a `[[name]]` goes in, this page's own (None: the library's top);
    /// no page can where this one is no page of the library, or its folder is locked.
    fn beside(&self, cx: &App) -> Option<(Option<String>, bool)> {
        let store = cx.try_global::<SharedStore>()?;
        let (parent, markdown) = store.listed(|tops| tops.iter().flat_map(|t| &t.1).find(|e| e.id == self.doc_id && !e.meta.local()).map(|e| (e.meta.parent.clone(), e.meta.markdown)))?;
        parent.as_deref().is_none_or(|p| store.lock_of(p).is_none()).then_some((parent, markdown))
    }

    fn pick(&mut self, p: Pick, window: &mut Window, cx: &mut Context<Self>) {
        match p {
            Pick::Doc(d) => self.pick_mention(d, window, cx),
            Pick::Heading(h) => {
                let name = self.mention_query().split_once('#').map(|(n, _)| n.trim().to_string()).unwrap_or_default();
                // (a mark of the link's own can't be in it: Obsidian leaves them out too)
                let h = h.replace(['[', ']', '|', '#', '^'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
                self.insert_picked_wiki(&format!("{name}#{h}"), window, cx);
            }
            Pick::New(title) => {
                let Some((parent, markdown)) = self.beside(cx) else { return };
                let mut store = cx.global::<SharedStore>().clone();
                let doc = crate::model::Document { title: crate::model::RichText::plain(&title), ..Default::default() };
                let made = if markdown { store.create_markdown_in(&doc, "", parent.as_deref()) } else { store.create_from_in(&doc, parent.as_deref()) };
                let id = match made {
                    Ok(id) => id,
                    Err(e) => {
                        self.mention = None;
                        let why = crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()));
                        return self.toast(&why, cx);
                    }
                };
                // (listed by the window next: until then it is linked to by what is known of it here)
                let me = self.links.doc(&self.links.me).cloned();
                let file = store.file_path(&id).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                let rel = me.as_ref().and_then(|m| m.rel.rsplit_once('/')).map_or(file.clone(), |(dir, _)| format!("{dir}/{file}"));
                let new = DocRef { id, title, icon: None, folder: false, glyph: None, modified: 0, opened: 0, aliases: vec![], path: String::new(), top: false, home: me.map(|m| m.home).unwrap_or_default(), rel };
                self.pick_mention(new, window, cx);
                cx.emit(EditorEvent::LibraryChanged);
            }
        }
    }

    /// The `[[` typed, with what follows it up to the caret and the closing brackets 自动配对 put after.
    fn wiki_typed(&self, m: &Mention) -> Selection {
        let head = self.core.sel.head;
        let after = self.core.text_of(m.block).and_then(|t| t.text.get(head.offset..)).unwrap_or("");
        let close = ["]]", "】】", "]", "】"].into_iter().find(|c| after.starts_with(c)).map_or(0, str::len);
        Selection { anchor: Pos::new(m.block, m.trigger), head: Pos::new(m.block, head.offset + close) }
    }

    fn insert_picked_wiki(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mention.take() else { return };
        self.core.sel = self.wiki_typed(&m);
        self.core.insert_wiki(raw);
        self.changed(window, cx);
    }

    /// How a `[[…]]` in this Markdown file names `d`; None where it is written as a mention instead
    /// (a page elsewhere, a vault set to write Markdown links).
    fn wiki_raw(&self, d: &DocRef, cx: &App) -> Option<String> {
        if !self.markdown || d.folder { return None }
        let me = self.links.doc(&self.links.me)?;
        let file = cx.try_global::<SharedStore>()?.file_path(&self.doc_id)?;
        let vault = file.ancestors().find(|a| a.join(".obsidian").is_dir());
        if vault.and_then(|v| crate::markdown::obsidian_setting(v, "useMarkdownLinks")).and_then(|v| v.as_bool()) == Some(true) { return None }
        let pages: Vec<WikiPage> = self.links.docs.iter().filter(|p| !p.folder && p.id != d.id).chain([d]).map(|p| p.wiki()).collect();
        let name = wiki_name(&d.wiki(), &me.wiki(), pages.iter().copied())?;
        // Shown by its title where its file could not have that name.
        let title = display_title(&d.title);
        let leaf = crate::markdown::page_stem(d.rel.rsplit('/').next()?);
        Some(if d.glyph.is_some() || title == leaf || title.contains(['[', ']', '|', '\n']) { name } else { format!("{name}|{title}") })
    }

    fn pick_mention(&mut self, d: DocRef, window: &mut Window, cx: &mut Context<Self>) {
        if self.mention.as_ref().is_some_and(|m| m.wiki.is_some() && !m.embed) && let Some(raw) = self.wiki_raw(&d, cx) { return self.insert_picked_wiki(&raw, window, cx) }
        let Some(m) = self.mention.take() else { return };
        if m.wiki.is_some() { self.core.sel = self.wiki_typed(&m); }
        let head = self.core.sel.head;
        self.core.sel = Selection { anchor: Pos::new(m.block, m.trigger), head };
        let link = crate::model::InlineDocLink { id: d.id, title: display_title(&d.title).to_string() };
        match self.core.insert_doc_link(&link) {
            None => self.core.sel = Selection::caret(head),
            Some(at) if m.embed => { self.core.inline_to_embed(at, crate::model::FileView::Preview); }
            Some(_) => {}
        }
        self.changed(window, cx);
    }

    /// 320 wide, one compact row per document (feishu's and Notion's @ menus): the grey glyph,
    /// the title and, faint at the right, the folders it is in.
    pub(super) fn mention_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.mention.as_ref()?;
        let (p, lh) = self.point_of(Pos::new(m.block, m.trigger))?;
        let q = self.mention_query();
        let results = self.mention_picks();
        let pad = crate::design::menu::PAD;
        let mut list = crate::design::scroll::make_room(div().id("mention-list").max_h(px(366.)).overflow_y_scroll().track_scroll(&self.mention_scroll).py(px(pad)).flex().flex_col(), "mention-list", pad).child(crate::design::scroll::bar("mention-list", &self.mention_scroll, crate::design::geo().menu_r));
        if results.is_empty() {
            list = list.child(div().p(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(ui_text(crate::l10n::text("没有匹配结果，换个关键词试试吧"))));
        }
        // What the rows are matched by: after a `#`, the heading's words.
        let q = if m.wiki.is_some() { q.split_once('#').map_or(q.clone(), |(_, h)| h.trim().to_string()) } else { q };
        for (k, p) in results.into_iter().enumerate() {
            let grey = color::muted_foreground();
            let (title, avatar, path) = match &p {
                Pick::Doc(d) => (display_title(&d.title).to_string(), doc_avatar(d, 16.), d.path.clone()),
                Pick::Heading(h) => (h.clone(), icon("heading-1", 16., grey).into_any_element(), String::new()),
                Pick::New(t) => (crate::localized_format!("新建「{}」", "Create “{}”", t), icon("plus", 16., grey).into_any_element(), String::new()),
            };
            let new = matches!(p, Pick::New(_));
            let mut runs = vec![];
            let lower = title.to_lowercase();
            if let Some(at) = (!q.is_empty() && !new).then(|| lower.find(&q.to_lowercase())).flatten().filter(|&a| title.is_char_boundary(a) && title.is_char_boundary(a + q.len())) {
                runs.push((0..at, Theme::text()));
                runs.push((at..at + q.len(), Theme::primary_500()));
                runs.push((at + q.len()..title.len(), Theme::text()));
            } else {
                runs.push((0..title.len(), Theme::text()));
            }
            let font = window.text_style().font();
            let hl: Vec<TextRun> = runs
                .into_iter()
                .filter(|(r, _)| !r.is_empty())
                .map(|(r, c)| TextRun { len: r.len(), font: font.clone(), color: c, background_color: None, underline: None, strikethrough: None })
                .collect();
            list = list.child(
                MenuItem::new(("mention", k))
                    .selected(k == m.selected)
                    .leading(avatar)
                    .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| {
                        if let Some(m) = &mut e.mention
                            && m.selected != k
                        {
                            m.selected = k;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.pick(p.clone(), window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink_0()
                                    .max_w(px(if path.is_empty() { 260. } else { 200. }))
                                    .text_size(px(13.))
                                    .line_height(px(20.))
                                    .text_color(Theme::text())
                                    .truncate()
                                    .child(StyledText::new(title).with_runs(hl)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .justify_end()
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .text_color(crate::design::color::muted_foreground())
                                    .child(div().min_w_0().truncate().child(ui_text(path))),
                            ),
                    ),
            );
        }
        let el = Popover::new("mention-box")
            .w(px(320.) + crate::design::scroll::room("mention-list", pad))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        let vh = f32::from(window.viewport_size().height);
        let below = point(p.x, p.y + lh);
        Some(if vh - f32::from(below.y) < 380. { at(self.rel(p), Anchor::BottomLeft, el) } else { at(self.rel(below), Anchor::TopLeft, el) })
    }

    // ---- 子文档 / 反向引用 / 本文引用

    /// The list, or nothing when there are no links either way (or the list
    /// is hidden).
    pub(super) fn refs_list(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Refreshed by `links_key` in `sync_items`.
        let refs = self.links.refs.1.clone();
        let l = &self.links;
        let (nc, nb, nr) = (l.children.len(), l.backlinks.len(), refs.len());
        if l.hidden {
            return None;
        }
        let shown_tab = Tab::shown(l.tab, nc, nb, nr)?;
        // The tabs: the chosen one in the accent and semibold over a
        // 2pt accent bar, the other secondary.
        let tab = |id: &'static str, name: &str, n: usize, t: Tab| {
            let active = t == shown_tab;
            div()
                .id(id)
                .mr(px(32.))
                .relative()
                .flex()
                .items_center()
                .py(px(10.))
                .px(px(2.))
                .text_size(px(13.))
                .line_height(px(20.))
                .cursor_control()
                .text_color(if active { crate::design::color::foreground() } else { Theme::text_caption() })
                .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(!active, |d| d.hover(|s| s.text_color(Theme::text())))
                .on_click(cx.listener(move |e, _, _, cx| {
                    e.links.tab = Some(t);
                    cx.notify();
                }))
                .child(ui_text(format!("{name} ({n})")))
                .when(active, |d| d.child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(2.)).rounded(px(1.)).bg(crate::design::color::foreground())))
        };
        let help = div()
            .id("refs-help")
            .ml(px(4.))
            .child(icon("circle-help", 14., Theme::icon()))
            .tip_above(crate::l10n::text("本文被以下文档所引用"), None);
        let close = Button::ghost("refs-hide")
            .sized(ButtonSize::Xs)
            .icon("x")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::HideRefs)))
            .tip_above(crate::l10n::text("隐藏引用列表"), None);
        let tabs = div()
            .flex()
            .items_center()
            .justify_between()
            .mr(px(20.))
            .border_b_1()
            .border_color(Theme::line_divider())
            .child(
                div()
                    .flex()
                    .items_center()
                    // 子文档 only when there are any: a page without children keeps the two tabs it had.
                    .when(nc > 0, |d| d.child(tab("refs-tab-children", crate::l10n::text("子文档"), nc, Tab::Children)))
                    .child(tab("refs-tab-back", crate::l10n::text("反向引用"), nb, Tab::Back).child(help))
                    .child(tab("refs-tab-refs", crate::l10n::text("本文引用"), nr, Tab::Refs)),
            )
            .child(close);
        let mut list = div().py(px(12.)).pr(px(20.)).flex().flex_col();
        let docs = self.links.docs.clone();
        let font = window.text_style().font();
        let title_row = |id: String, row: usize, chevron: Option<bool>, cx: &mut Context<Self>| {
            let d = docs.iter().find(|d| d.id == id);
            let name = d.map(|d| display_title(&d.title).to_string()).unwrap_or_else(|| crate::l10n::text("此文档已被删除").into());
            let glyph = if d.is_some_and(|d| d.folder) {
                folder_avatar(16.).mr(px(4.)).into_any_element()
            } else {
                match d.and_then(|d| d.icon.clone()) {
                    Some(e) => div().mr(px(4.)).text_size(px(16.)).child(e).into_any_element(),
                    None => div()
                        .relative()
                        .mr(px(4.))
                        .flex_none()
                        .size(px(16.))
                        .child(icon("doc-blue", 16., Theme::primary_500()).absolute())
                        .child(icon("doc-blue-lines", 16., Theme::bg_body()).absolute())
                        .into_any_element(),
                }
            };
            let open = id.clone();
            // A long title ends in "…" at the panel's edge (narrow panes, a phone).
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .py(px(3.))
                .when_some(chevron, |d, expanded| {
                    let key = id.clone();
                    d.child(
                        Button::ghost(("refs-fold", row))
                            .sized(ButtonSize::Xs)
                            .size(px(20.))
                            .on_click(cx.listener(move |e, _, _, cx| {
                                if !e.links.collapsed.remove(&key) {
                                    e.links.collapsed.insert(key.clone());
                                }
                                cx.notify();
                            }))
                            .child(icon(if expanded { "triangle-down" } else { "triangle-right" }, 12., color::muted_foreground()))
                            .tip_above(if expanded { crate::l10n::text("收起") } else { crate::l10n::text("展开") }, None),
                    )
                })
                .child(
                    // The document is a link: the link colour, a grey hover.
                    div()
                        .id(("refs-doc", row))
                        .min_w_0()
                        .flex_shrink(1.)
                        .h(px(26.))
                        .px(px(4.))
                        .rounded(px(ROW))
                        .flex()
                        .items_center()
                        .cursor_control()
                        .hover(|s| s.bg(Theme::fill_hover_strong()))
                        .active(|s| s.bg(Theme::fill_pressed()))
                        .on_click(cx.listener({ let open = open.clone(); move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(open.clone(), crate::shell::OpenIn::click(&ev.modifiers(), cx))) }))
                        .map(|d| super::link::page_link(d, super::link::LinkTo::Doc(open.clone()), cx))
                        .child(glyph)
                        .child(div().min_w_0().truncate().text_size(px(15.)).text_color(Theme::link()).child(ui_text(name))),
                )
        };
        let back = shown_tab == Tab::Back;
        let (count, more_ix) = match shown_tab { Tab::Children => (nc, 0), Tab::Back => (nb, 1), Tab::Refs => (nr, 2) };
        let shown = if count > INIT_RENDER + 2 && !self.links.more[more_ix] { INIT_RENDER } else { count };
        if count == 0 {
            list = list.child(
                div()
                    .min_h(px(172.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(Theme::text_caption())
                    .child(ui_text(if back { crate::l10n::text("本文暂未被其它文档引用") } else { crate::l10n::text("本文暂未引用其它文档") })),
            );
        } else if shown_tab == Tab::Children {
            // The sidebar row's glyph and name, in the reference rows' link style.
            for (row, c) in self.links.children.clone().into_iter().take(shown).enumerate() {
                let glyph = div().mr(px(4.)).size(px(16.)).flex_none().flex().items_center().justify_center().map(|d| match &c.glyph {
                    Glyph::Folder => d.child(crate::ui::icon("folder", 16., crate::theme::Theme::icon())),
                    Glyph::File(g) => d.child(crate::ui::icon(g, 16., crate::theme::Theme::icon())),
                    Glyph::Emoji(e) => d.text_size(px(14.)).child(e.clone()),
                    Glyph::Doc => d.child(crate::ui::icon("doc", 16., crate::theme::Theme::icon())),
                });
                let open = c.id.clone();
                list = list.child(
                    div().h(px(32.)).flex().items_center().child(
                        div()
                            .id(("refs-child", row))
                            .min_w_0()
                            .h(px(26.))
                            .px(px(4.))
                            .rounded(px(ROW))
                            .flex()
                            .items_center()
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .active(|s| s.bg(Theme::fill_pressed()))
                            .on_click(cx.listener({ let open = open.clone(); move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(open.clone(), crate::shell::OpenIn::click(&ev.modifiers(), cx))) }))
                            .map(|d| super::link::page_link(d, super::link::LinkTo::Doc(open.clone()), cx))
                            .child(glyph)
                            .child(div().min_w_0().truncate().text_size(px(15.)).text_color(Theme::link()).child(ui_text(display_title(&c.title).to_string()))),
                    ),
                );
            }
        } else if back {
            let backlinks = self.links.backlinks.clone();
            for (row, b) in backlinks.into_iter().take(shown).enumerate() {
                let expanded = !self.links.collapsed.contains(&b.id);
                list = list.child(title_row(b.id.clone(), row, Some(expanded), cx));
                if !expanded {
                    continue;
                }
                let mut lines = div().ml(px(18.)).my(px(2.)).flex().flex_col();
                for (k, d) in b.lines.iter().enumerate() {
                    let (target, ordinal) = (b.id.clone(), d.block);
                    let mut text = String::new();
                    let mut hl = vec![];
                    for (seg, link) in &d.line {
                        let s = match link {
                            Some(id) => self.links.doc(id).map(|d| display_title(&d.title).to_string()).unwrap_or_else(|| seg.clone()),
                            None => seg.clone(),
                        };
                        let color = if link.is_some() { Theme::link() } else { Theme::text() };
                        hl.push((text.len()..text.len() + s.len(), color));
                        text.push_str(&s);
                    }
                    let runs: Vec<TextRun> = hl
                        .into_iter()
                        .filter(|(r, _)| !r.is_empty())
                        .map(|(r, color)| TextRun { len: r.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None })
                        .collect();
                    lines = lines.child(
                        div()
                            .id(SharedString::from(format!("refs-line-{row}-{k}")))
                            .relative()
                            .text_size(px(13.))
                            .line_height(px(22.))
                            .pt(px(3.))
                            .pb(px(3.))
                            .pl(px(24.))
                            .pr(px(6.))
                            .rounded(px(ROW))
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .active(|s| s.bg(Theme::fill_pressed()))
                            .on_click(cx.listener({ let target = target.clone(); move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDocAt(target.clone(), ordinal, crate::shell::OpenIn::click(&ev.modifiers(), cx))) }))
                            .map(|d| super::link::page_link(d, super::link::LinkTo::DocAt(target.clone(), ordinal), cx))
                            .child(div().absolute().left(px(8.)).top(px(3.)).text_color(Theme::text_placeholder()).child("•"))
                            .child(StyledText::new(text).with_runs(runs)),
                    );
                }
                list = list.child(lines);
            }
        } else {
            for (row, id) in refs.into_iter().take(shown).enumerate() {
                list = list.child(div().h(px(32.)).flex().items_center().child(title_row(id, 1000 + row, None, cx)));
            }
        }
        if shown < count {
            list = list.child(
                div()
                    .id("refs-more")
                    .mt(px(4.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(crate::design::color::foreground())
                    .cursor_control()
                    .on_click(cx.listener(move |e, _, _, cx| {
                        e.links.more[more_ix] = true;
                        cx.notify();
                    }))
                    .child(ui_text(crate::l10n::text("查看更多"))),
            );
        }
        // A quiet box: the light fill inside the note, crisp corners.
        Some(
            div()
                .id("refs")
                .mt(px(40.))
                .mb(px(40.))
                .pl(px(20.))
                .pt(px(8.))
                .rounded(px(CARD))
                .bg(Theme::bg_overlay())
                // the caret stays where it is; the keys, though, come back to the page (from the sidebar, say)
                .on_mouse_down(MouseButton::Left, cx.listener(|e, _, window, cx| {
                    cx.stop_propagation();
                    if !e.holds_focus(window, cx) { window.focus(&e.focus, cx); }
                }))
                .child(tabs)
                .child(list)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Mention, Tab, trigger_holds};

    /// 「/」 嵌入文档 opens the @ panel with no "@" before the query; one typed still needs its "@".
    #[test]
    fn the_embed_panel_needs_no_at_sign() {
        let m = |trigger, start, embed| Mention { block: crate::model::BlockId(1), trigger, start, selected: 0, embed, wiki: None };
        assert!(trigger_holds("插入目标", &m(6, 6, true)));
        assert!(trigger_holds("插入@目标", &m(6, 7, false)));
        assert!(!trigger_holds("插入目标", &m(6, 6, false)), "an @ panel whose @ is gone shuts");
        assert!(!trigger_holds("插入x目标", &m(6, 7, true)));
    }

    /// 子文档 comes first and is chosen when the page has children; without
    /// them it is not there and the old choice (反向引用 unless only 本文引用) holds.
    #[test]
    fn children_tab_leads_when_there_are_children() {
        assert_eq!(Tab::shown(None, 3, 2, 1), Some(Tab::Children));
        assert_eq!(Tab::shown(None, 1, 0, 0), Some(Tab::Children));
        assert_eq!(Tab::shown(None, 0, 2, 1), Some(Tab::Back));
        assert_eq!(Tab::shown(None, 0, 0, 1), Some(Tab::Refs));
        assert_eq!(Tab::shown(None, 0, 0, 0), None);
        // A choice holds…
        assert_eq!(Tab::shown(Some(Tab::Back), 3, 0, 0), Some(Tab::Back));
        assert_eq!(Tab::shown(Some(Tab::Refs), 3, 2, 0), Some(Tab::Refs));
        // …except 子文档 once the last child is gone.
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 2, 1), Some(Tab::Back));
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 0, 1), Some(Tab::Refs));
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 0, 0), None);
    }
}
