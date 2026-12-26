//! Quiet's document ⇄ what a Feishu document can hold (feishu-sync.md §5.2).
//!
//! - [`down`]: a document as it goes to Feishu. What Feishu can't hold is rewritten into what it
//!   can (a table out of a callout, a footnote reference as `[^1]`, a board as its picture) or
//!   left out (the property bar), and listed ([`Loss`]). Fixed rules, idempotent.
//! - [`from_feishu`]: Feishu's XML read back, block ids taken off ([`BlockIds`]) and Feishu's own
//!   spellings (`rgb(…)` colours, a caption's trailing newline, a natural image size and scale…)
//!   put back in Quiet's.
//! - [`equivalent`] / [`block_equivalent`]: two versions on Feishu's side differ only in what
//!   Feishu normalizes on its own. A pull compares what it fetched with `down` of the base.
//! - [`lift`]: the rule that keeps local originals. Feishu's version, with every block Feishu
//!   left as it was pushed replaced by the local block it came from (the board, the callout with
//!   its table inside), and inside a block Feishu did change, the parts it didn't.
//! - [`to_feishu`] / [`blocks_xml`] / [`text_xml`]: compact XML for `docs_ai` (no indentation:
//!   Feishu takes it for text).
//!
//! What was measured, and how, is in feishu-sync.md §8.2 and [`super::enums`].

use super::enums::{self, Palette};
use crate::docxml;
pub use crate::docxml::{BlockIds, BlockPath};
use crate::model::*;
use std::collections::BTreeSet;

/// What a document loses on Feishu, listed once when it is first linked. The local file keeps all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Loss {
    /// 属性栏: not pushed (Feishu flattens it into a line of text).
    Properties,
    /// 文档图标、封面: Feishu's XML takes neither.
    IconCover,
    /// 块背景色 of paragraphs, headings, list items and quotes: Feishu's XML drops them all.
    BlockColors,
    /// A text colour, highlight or fill Feishu's palette has no swatch for.
    Colors,
    /// 两端对齐: Feishu aligns left, centre or right only.
    Align,
    /// Links to a heading, a file or another page here (not `http(s):`/`mailto:`): their text stays, the link goes.
    Links,
    /// 脚注引用: written as `[^1]`.
    Footnotes,
    /// @文档 to a page that doesn't sync to Feishu: written as its title.
    DocLinks,
    /// Inline elements Feishu has no tag for: written as their text.
    Objects,
    /// Tables and callouts inside a callout, and all but text and code inside a quote, go right after it.
    Moved,
    /// A callout emoji outside Feishu's set: 💡.
    CalloutEmoji,
    /// A callout read from Markdown remembers its type (`> [!tip]+`); Feishu doesn't.
    CalloutType,
    /// 分栏 inside 分栏: the inner one's columns go one after another.
    NestedGrid,
    /// More than [`MAX_COLUMNS`] columns: the rest go into the last.
    WideGrid,
    /// A code language Feishu doesn't have: plain text.
    CodeLanguage,
    /// 表注.
    TableCaption,
    /// An image from a web address: a link to it (Feishu fetches it or drops it).
    ExternalImage,
    /// 画板 (Excalidraw): its picture, or a line saying where to edit it.
    Board,
    /// 数据表: a snapshot table, or a line saying where to see it.
    DataTable,
    /// 倒计时: as text.
    Countdown,
    /// 子页面列表 outside a wiki: a line of text.
    SubPages,
    /// 电子表格 (leaf-sheet): an empty line on Feishu.
    Sheet,
}

/// The most columns a grid is pushed with (Feishu took ten in a test; the published limit is five
/// but more are kept).
pub const MAX_COLUMNS: usize = 10;

/// What `down` asks of the sync around it. The defaults need nothing: placeholders and plain text.
pub trait Env {
    /// The document is in a wiki (Feishu keeps `<sub-page-list/>` only there).
    fn wiki(&self) -> bool { true }
    /// A board as it goes to Feishu (an image block of its picture, uploaded by the sync); None: a line of text.
    fn board(&self, _: &crate::whiteboard::Board) -> Option<Block> { None }
    /// A data table as it goes (a snapshot table); None: a line of text.
    fn data_table(&self, _: &crate::table::TableRef) -> Option<Block> { None }
    /// An @文档 whose page syncs to Feishu: the `<cite type="doc" …>` for it; None: its title as text.
    /// (`xml` is the mention as read: one Feishu wrote comes back here as it was.)
    fn doc_link(&self, _: &InlineDocLink, _xml: &str) -> Option<String> { None }
    /// A link that isn't a web address (another page here, a heading in one): where it goes on
    /// Feishu (that page's address); None: its text stays, the link goes.
    fn link(&self, _: &str) -> Option<String> { None }
    /// An image from a web address, once fetched and uploaded: the `<img>` source (`src`, the media
    /// token); None: a link to it.
    fn external_image(&self, _: &str) -> Option<String> { None }
    /// A placeholder's words.
    fn label(&self, p: Placeholder) -> String { p.zh() }
}

/// The defaults of [`Env`].
pub struct Plain;
impl Env for Plain {}

/// Lines written in place of a block Feishu can't show.
pub enum Placeholder<'a> {
    Board,
    DataTable(&'a crate::table::TableRef),
    Countdown(&'a Countdown),
    SubPages,
}

impl Placeholder<'_> {
    pub fn zh(&self) -> String {
        match self {
            Placeholder::Board => "画板（在 Quiet 中编辑）".into(),
            Placeholder::DataTable(t) => match &t.table { Some(n) => format!("数据表「{n}」（在 Quiet 中查看）"), None => "数据表（在 Quiet 中查看）".into() },
            Placeholder::Countdown(c) if c.by_date && !c.date.is_empty() => format!("⏳ 截止 {} {}", c.date, c.time).trim_end().to_string(),
            Placeholder::Countdown(c) => {
                let [d, h, m, s] = c.dhms;
                let parts: Vec<String> = [(d, "天"), (h, "小时"), (m, "分"), (s, "秒")].iter().filter(|(n, _)| *n > 0).map(|(n, u)| format!("{n} {u}")).collect();
                if parts.is_empty() { "⏳ 倒计时".into() } else { format!("⏳ 倒计时 {}", parts.join(" ")) }
            }
            Placeholder::SubPages => "子页面".into(),
        }
    }
}

// ------------------------------------------------------------------ down

/// `doc` as it goes to Feishu, and what it lost on the way (sorted, each once).
pub fn down(doc: &Document) -> (Document, Vec<Loss>) { down_with(doc, &Plain) }

/// What a document will lose once it syncs, for the list shown before it does: [`down`]'s, less
/// 画板 and 数据表, which go as Feishu's own whiteboards and bases.
pub fn losses(doc: &Document) -> Vec<Loss> {
    let (_, mut l) = down(doc);
    l.retain(|x| !matches!(x, Loss::Board | Loss::DataTable));
    l.sort();
    l.dedup();
    l
}

pub fn down_with(doc: &Document, env: &dyn Env) -> (Document, Vec<Loss>) {
    let mut cx = Cx { env, losses: BTreeSet::new() };
    if doc.props.as_deref().is_some_and(|p| !crate::props::parse(p).is_empty()) { cx.losses.insert(Loss::Properties); }
    if doc.icon.is_some() || doc.cover.is_some() { cx.losses.insert(Loss::IconCover); }
    // 评论 stay here (comments.md 7): Feishu's comments are a separate API, its XML has no anchors.
    let stripped;
    let src = if crate::comments::spans(doc).is_empty() { &doc.blocks } else {
        let mut bs = doc.blocks.clone();
        crate::comments::strip_blocks(&mut bs, &|_| true);
        stripped = bs;
        &stripped
    };
    let mut blocks = cx.blocks(src, Ctx::Top);
    if blocks.is_empty() { blocks.push(Block::text("")) }
    (Document { title: plain_title(&doc.title), icon: None, cover: None, blocks, props: None, comments: vec![] }, cx.losses.into_iter().collect())
}

/// A title as Feishu keeps it: plain, on one line.
fn plain_title(t: &RichText) -> RichText { RichText::plain(t.plain_text().replace('\n', " ")) }

/// Where a list of blocks sits: what may go in it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx { Top, Nested, Quote, Callout, Grid, Column, Cell }

struct Cx<'a> {
    env: &'a dyn Env,
    losses: BTreeSet<Loss>,
}

/// What a callout keeps inside (Feishu moves a table out after it and unwraps a callout in it).
fn fits_callout(b: &Block) -> bool { !matches!(b.kind, BlockKind::Table(_) | BlockKind::Callout { .. } | BlockKind::File(_) | BlockKind::Raw { .. } | BlockKind::SubPageList) }

/// What a quote keeps inside (Feishu moves tables, images, callouts and grids out after it).
fn fits_quote(b: &Block) -> bool { b.kind.nests() || matches!(b.kind, BlockKind::Code { .. }) }

/// A link Feishu keeps.
fn link_ok(l: &str) -> bool { ["http://", "https://", "mailto:"].iter().any(|p| l.len() > p.len() && l.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))) }

/// Inline elements Feishu has tags for (the rest are written as their text).
const INLINE_TAGS: &[&str] = &["cite", "a", "button", "time", "latex", "source"];

/// Feishu's spelling of a reminder: no label inside (it writes the label after the element as text).
fn reminder_xml(r: &InlineReminder) -> String {
    format!("<time expire-time=\"{}\" notify-time=\"{}\" should-notify=\"{}\" is-whole-day=\"{}\"/>", r.expire, r.notify, r.should_notify, r.whole_day)
}

fn line(text: &str) -> Block { Block::text(text) }

fn trim_end(t: &mut RichText) {
    let end = t.text.trim_end_matches([' ', '\t']).len();
    if end < t.text.len() { *t = t.slice(0..end) }
}

impl Cx<'_> {
    fn lose(&mut self, l: Loss) { self.losses.insert(l); }

    fn blocks(&mut self, bs: &[Block], ctx: Ctx) -> Vec<Block> {
        let mut out = vec![];
        for b in bs { self.block(b, ctx, &mut out) }
        out
    }

    /// `b` as one or more blocks Feishu can hold, onto `out`.
    fn block(&mut self, b: &Block, ctx: Ctx, out: &mut Vec<Block>) {
        let children = &b.children;
        let mut b = Block { children: vec![], ..b.clone() };
        if b.bg.take().is_some() { self.lose(Loss::BlockColors) }
        if b.align == Align::Justify { b.align = Align::Left; self.lose(Loss::Align) }
        // 嵌入: Feishu keeps the mention it shows, its 链接视图
        if matches!(b.kind, BlockKind::Embed { .. }) { b.kind = BlockKind::Text }
        match &mut b.kind {
            BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                b.text = self.rich(&b.text);
                if b.text.text.chars().all(|c| c == ' ' || c == '\t') { b.text = RichText::default() }
                b.children = self.blocks(children, Ctx::Nested);
                // `<li><p></p><p>x</p></li>` reads on Feishu as the item `x`.
                while matches!(b.kind, BlockKind::Bullet | BlockKind::Ordered { .. }) && b.text.is_empty() && b.children.first().is_some_and(|c| matches!(c.kind, BlockKind::Text)) {
                    let first = b.children.remove(0);
                    b.text = first.text;
                    b.children.splice(0..0, first.children);
                }
                // (in the compact form spaces right before a nested block are the reader's to drop)
                if !b.children.is_empty() { trim_end(&mut b.text) }
            }
            BlockKind::Code { lang, caption, show_code, lines, raw, .. } => {
                if !enums::language_ok(&crate::lang::to_token(lang)) { *lang = crate::lang::PLAIN.into(); self.lose(Loss::CodeLanguage) }
                if caption.as_deref() == Some("") { *caption = None }
                // (which way a Mermaid block shows, whether line numbers do and whether it is a
                // Markdown file's raw HTML are Quiet's to remember; Feishu has a code block only)
                (*show_code, *lines, *raw) = (false, true, false);
                b.align = Align::Left;
                b.text = RichText::plain(b.text.text.clone());
            }
            BlockKind::Quote | BlockKind::Callout { .. } => {
                let quote = matches!(b.kind, BlockKind::Quote);
                if let BlockKind::Callout { emoji, bg, border, text_color, md } = &mut b.kind {
                    if enums::emoji_id(emoji).is_none() { *emoji = enums::DEFAULT_EMOJI.into(); self.lose(Loss::CalloutEmoji) }
                    if md.take().is_some() { self.lose(Loss::CalloutType) }
                    let fill = self.colour(Palette::Fill, bg.as_ref()).unwrap_or(enums::CALLOUT_FILL);
                    let edge = self.colour(Palette::Border, border.as_ref()).unwrap_or(enums::callout_border_for(fill));
                    (*bg, *border) = (Some(ColorName(fill.into())), Some(ColorName(edge.into())));
                    *text_color = self.colour(Palette::Text, text_color.as_ref()).map(|c| ColorName(c.into()));
                }
                b.align = Align::Left;
                let inside = self.blocks(children, if quote { Ctx::Quote } else { Ctx::Callout });
                let (keep, moved): (Vec<Block>, Vec<Block>) = inside.into_iter().partition(|c| if quote { fits_quote(c) } else { fits_callout(c) });
                if !moved.is_empty() { self.lose(Loss::Moved) }
                b.children = if keep.is_empty() { vec![line("")] } else { keep };
                out.push(b);
                for m in moved { self.place(m, ctx, out) }
                return;
            }
            BlockKind::Grid => {
                let mut cols = vec![];
                for c in children {
                    if matches!(c.kind, BlockKind::Column { .. }) { self.block(c, Ctx::Grid, &mut cols) } else { cols.extend(self.blocks(std::slice::from_ref(c), Ctx::Column)) }
                }
                if cols.len() > MAX_COLUMNS {
                    self.lose(Loss::WideGrid);
                    let rest: Vec<Block> = cols.split_off(MAX_COLUMNS);
                    let last = cols.last_mut().unwrap();
                    for c in rest {
                        if let (BlockKind::Column { ratio }, BlockKind::Column { ratio: r }) = (&mut last.kind, &c.kind) { *ratio += r }
                        last.children.extend(c.children);
                    }
                }
                b.align = Align::Left;
                b.children = cols;
            }
            BlockKind::Column { .. } => {
                b.align = Align::Left;
                b.children = self.blocks(children, Ctx::Column);
                if b.children.is_empty() { b.children.push(line("")) }
            }
            BlockKind::Table(t) => {
                if t.caption.take().is_some() { self.lose(Loss::TableCaption) }
                // 自动换行 is how this side draws a column: Feishu's cells always wrap, nothing to report
                t.nowrap.clear();
                // Feishu's XML keeps one header row and no header column (it reads them back as plain
                // cells, so sending them would change the table every round); lifting puts them back
                (t.header_rows, t.header_col) = (t.header_rows.min(1), false);
                let mut rows = std::mem::take(&mut t.rows);
                for cell in rows.iter_mut().flatten().filter(|c| !c.is_covered()) {
                    cell.bg = self.colour(Palette::Cell, cell.bg.as_ref()).map(|c| ColorName(c.into()));
                    if cell.valign.as_deref() == Some("center") { cell.valign = Some("middle".into()) }
                    if cell.valign.as_deref() == Some("top") { cell.valign = None }
                    cell.blocks = self.blocks(&cell.blocks, Ctx::Cell);
                    if cell.blocks.is_empty() { cell.blocks.push(line("")) }
                }
                if let BlockKind::Table(t) = &mut b.kind { t.rows = rows }
                b.align = Align::Left;
            }
            BlockKind::Image { src_kind, src, caption, crop, share, .. } => {
                // (the sync uploads it cropped; Feishu sizes an image in pixels, not by its share of the line)
                (*crop, *share) = (None, None);
                if caption.as_deref() == Some("") { *caption = None }
                if src_kind == "href" || src.starts_with("http://") || src.starts_with("https://") {
                    self.lose(Loss::ExternalImage);
                    match self.env.external_image(src) {
                        Some(token) => (*src_kind, *src) = ("src".into(), token),
                        None => {
                            let mut t = RichText::default();
                            t.push(caption.as_deref().filter(|c| !c.trim().is_empty()).unwrap_or(src.as_str()), Marks { link: link_ok(src).then(|| src.clone()), ..Default::default() });
                            let mut p = Block::new(BlockKind::Text, t);
                            p.align = if b.align == Align::Center { Align::Center } else { b.align };
                            out.push(p);
                            return;
                        }
                    }
                }
            }
            BlockKind::Board(bd) => {
                self.lose(Loss::Board);
                match self.env.board(bd) {
                    Some(img) => self.block(&img, ctx, out),
                    None => out.push(line(&self.env.label(Placeholder::Board))),
                }
                return;
            }
            BlockKind::DataTable(t) => {
                self.lose(Loss::DataTable);
                match self.env.data_table(t) {
                    Some(snap) => self.block(&snap, ctx, out),
                    None => out.push(line(&self.env.label(Placeholder::DataTable(t)))),
                }
                return;
            }
            BlockKind::Sheet(_) => {
                // Feishu has no inline leaf-sheet spreadsheet: keep an empty line.
                self.lose(Loss::Sheet);
                out.push(line(""));
                return;
            }
            BlockKind::Html(HtmlBlock { source, .. }) => {
                self.lose(Loss::Objects);
                out.push(Block::new(BlockKind::code("HTML"), RichText::plain(source.as_ref())));
                return;
            }
            BlockKind::Countdown(c) => {
                self.lose(Loss::Countdown);
                out.push(line(&self.env.label(Placeholder::Countdown(c))));
                return;
            }
            BlockKind::SubPageList if !self.env.wiki() => {
                self.lose(Loss::SubPages);
                out.push(line(&self.env.label(Placeholder::SubPages)));
                return;
            }
            BlockKind::SubPageList | BlockKind::Divider | BlockKind::File(_) => b.align = if matches!(b.kind, BlockKind::File(_)) { b.align } else { Align::Left },
            BlockKind::Raw { .. } | BlockKind::Embed { .. } => {}
        }
        self.place(b, ctx, out)
    }

    /// A finished block onto `out`; a grid in a column as its columns' blocks, one after another.
    fn place(&mut self, b: Block, ctx: Ctx, out: &mut Vec<Block>) {
        if ctx == Ctx::Column && matches!(b.kind, BlockKind::Grid) {
            self.lose(Loss::NestedGrid);
            out.extend(b.children.into_iter().flat_map(|c| c.children));
        } else { out.push(b) }
    }

    /// A colour as Feishu keeps it in `p` (None, and noted, when it has no such swatch).
    fn colour(&mut self, p: Palette, c: Option<&ColorName>) -> Option<&'static str> {
        let c = c?;
        let n = enums::canon(p, &c.0).or_else(|| enums::name_of(p, &c.0));
        if n.is_none() { self.lose(Loss::Colors) }
        n
    }

    fn rich(&mut self, t: &RichText) -> RichText {
        let mut out = RichText::default();
        for (r, m) in t.spans() {
            let mut m = m.clone();
            m.text_color = self.colour(Palette::Text, m.text_color.as_ref()).map(|c| ColorName(c.into()));
            m.bg_color = self.colour(Palette::Highlight, m.bg_color.as_ref()).map(|c| ColorName(c.into()));
            if let Some(l) = m.link.as_deref().filter(|l| !link_ok(l)) {
                m.link = self.env.link(l);
                if m.link.is_none() { self.lose(Loss::Links) }
            }
            let Some(obj) = m.inline.take() else { out.push(&t.text[r], m); continue };
            for _ in t.text[r].chars() {
                match &obj.kind {
                    InlineKind::Footnote(id) => { self.lose(Loss::Footnotes); out.push(&format!("[^{id}]"), m.clone()) }
                    InlineKind::DocLink(l) => match self.env.doc_link(l, &obj.xml) {
                        // As Feishu reads it (the hook may point it at the page's document there).
                        Some(xml) => { let i = reread(&xml).unwrap_or(Inline { kind: obj.kind.clone(), xml }); out.push("\u{fffc}", Marks { inline: Some(i), ..m.clone() }) }
                        None => { self.lose(Loss::DocLinks); out.push(&l.title, m.clone()) }
                    },
                    InlineKind::Reminder(rm) => out.push("\u{fffc}", Marks { inline: Some(Inline { kind: obj.kind.clone(), xml: reminder_xml(rm) }), ..m.clone() }),
                    InlineKind::Button(bt) => {
                        let mut bt = bt.clone();
                        bt.color = self.colour(Palette::Highlight, Some(&ColorName(bt.color.clone()))).unwrap_or(BUTTON_DEFAULT_COLOR).into();
                        out.push("\u{fffc}", Marks { inline: Some(docxml::to_inline(InlineKind::Button(bt))), ..m.clone() })
                    }
                    InlineKind::Other { tag } if !INLINE_TAGS.contains(&tag.as_str()) => {
                        self.lose(Loss::Objects);
                        out.push(&docxml::raw_summary(&obj.xml).0, m.clone())
                    }
                    _ => out.push("\u{fffc}", Marks { inline: Some(obj.clone()), ..m.clone() }),
                }
            }
        }
        out
    }
}

// ------------------------------------------------------------------ from Feishu

/// Feishu's XML (a `docs_ai` fetch with block ids) as a document and its ids. Feishu's spellings
/// are read back as Quiet's: colours by name, a cell's default `vertical-align="top"` dropped, a
/// list's first item numbered `seq="1"` as one that just starts at 1. Nothing moves, so the
/// [`BlockPath`]s hold.
pub fn from_feishu(xml: &str) -> anyhow::Result<(Document, BlockIds)> {
    let (mut d, ids) = docxml::parse_with_ids(xml)?;
    named(&mut d.blocks);
    d.title = plain_title(&d.title);
    Ok((d, ids))
}

/// Colours by name in `p`, kept as written when the palette has none such.
fn by_name(p: Palette, c: &mut Option<ColorName>) {
    if let Some(n) = c.as_ref().and_then(|c| enums::name_of(p, &c.0)) { *c = Some(ColorName(n.into())) }
}

fn named(bs: &mut [Block]) {
    let mut prev_ordered = false;
    for b in bs.iter_mut() {
        b.text = named_rich(&b.text);
        by_name(Palette::Fill, &mut b.bg);
        match &mut b.kind {
            BlockKind::Ordered { seq } if !prev_ordered && *seq == Some(1) => *seq = None,
            BlockKind::Callout { bg, border, text_color, .. } => {
                by_name(Palette::Fill, bg);
                by_name(Palette::Border, border);
                by_name(Palette::Text, text_color);
            }
            BlockKind::Table(t) => for c in t.rows.iter_mut().flatten() {
                by_name(Palette::Cell, &mut c.bg);
                if c.valign.as_deref() == Some("top") { c.valign = None }
                named(&mut c.blocks);
            },
            _ => {}
        }
        prev_ordered = matches!(b.kind, BlockKind::Ordered { .. });
        named(&mut b.children);
    }
}

fn named_rich(t: &RichText) -> RichText {
    if !t.runs.iter().any(|r| r.marks.text_color.is_some() || r.marks.bg_color.is_some() || r.marks.inline.as_ref().is_some_and(|i| i.button().is_some())) { return t.clone() }
    let mut out = RichText::default();
    for (r, m) in t.spans() {
        let mut m = m.clone();
        by_name(Palette::Text, &mut m.text_color);
        by_name(Palette::Highlight, &mut m.bg_color);
        if let Some(bt) = m.inline.as_ref().and_then(|i| i.button())
            && let Some(n) = enums::name_of(Palette::Highlight, &bt.color) {
            m.inline = Some(docxml::to_inline(InlineKind::Button(InlineButton { color: n.into(), ..bt.clone() })));
        }
        out.push(&t.text[r], m);
    }
    out
}

// ------------------------------------------------------------------ comparing

/// Whether `a` and `b`, both on Feishu's side (`down` of a document, or fetched), differ only in
/// what Feishu normalizes: colour spellings, a list's `seq="1"`, a cell's default alignment, a
/// space-only line, a column ratio's last digits, a reminder's or button's extra attributes, a
/// link preview turned into a link. Images compare by source: map Feishu's media tokens to local
/// files first (Feishu copies an image written by token into a new one).
pub fn equivalent(a: &Document, b: &Document) -> bool { canon_doc(a) == canon_doc(b) }

pub fn block_equivalent(a: &Block, b: &Block) -> bool { canon_block(a) == canon_block(b) }

/// The form two equivalent versions share, as compact XML.
pub fn canon_doc(d: &Document) -> String {
    let mut d = Document { comments: vec![], title: RichText::plain(d.title.plain_text().replace('\n', " ").trim()), icon: None, cover: None, props: None, blocks: d.blocks.clone() };
    canon(&mut d.blocks);
    docxml::serialize_compact(&d)
}

pub fn canon_block(b: &Block) -> String {
    let mut bs = vec![b.clone()];
    canon(&mut bs);
    let x = docxml::serialize_compact(&Document { comments: vec![], title: RichText::default(), icon: None, cover: None, props: None, blocks: bs });
    x.strip_prefix("<title></title>").map(str::to_string).unwrap_or(x)
}

fn canon(bs: &mut [Block]) {
    named(bs);
    let mut prev_ordered = false;
    for b in bs.iter_mut() {
        b.bg = None;
        if b.align == Align::Justify { b.align = Align::Left }
        if b.kind.nests() && b.text.text.chars().all(|c| c == ' ' || c == '\t') { b.text = RichText::default() }
        b.text = canon_rich(&b.text);
        while matches!(b.kind, BlockKind::Bullet | BlockKind::Ordered { .. }) && b.text.is_empty() && b.children.first().is_some_and(|c| matches!(c.kind, BlockKind::Text)) {
            let first = b.children.remove(0);
            b.text = canon_rich(&first.text);
            b.children.splice(0..0, first.children);
        }
        if b.kind.nests() && !b.children.is_empty() { trim_end(&mut b.text) }
        match &mut b.kind {
            BlockKind::Ordered { seq } if !prev_ordered && *seq == Some(1) => *seq = None,
            // (Feishu's block ids, which a block Quiet keeps as it is may carry from where it came)
            BlockKind::Raw { xml, .. } => if let Ok((d, _)) = docxml::parse_with_ids(&format!("<title></title>{xml}")) && let [Block { kind: BlockKind::Raw { xml: x, .. }, .. }] = &d.blocks[..] { *xml = x.clone() },
            BlockKind::Code { caption, show_code, lines, raw, .. } => {
                if caption.as_deref() == Some("") { *caption = None }
                (*show_code, *lines, *raw) = (false, true, false);
            }
            BlockKind::Callout { emoji, bg, border, md, .. } => {
                if enums::emoji_id(emoji).is_none() { *emoji = enums::DEFAULT_EMOJI.into() }
                *md = None;
                let fill = bg.as_ref().and_then(|c| enums::canon(Palette::Fill, &c.0)).unwrap_or(enums::CALLOUT_FILL);
                let edge = border.as_ref().and_then(|c| enums::canon(Palette::Border, &c.0)).unwrap_or(enums::callout_border_for(fill));
                (*bg, *border) = (Some(ColorName(fill.into())), Some(ColorName(edge.into())));
            }
            // (whole percent, cut as block JSON's `width_ratio` cuts it)
            BlockKind::Column { ratio } => *ratio = (*ratio * 100. + 1e-3).floor() / 100.,
            BlockKind::Table(t) => {
                t.caption = None;
                for c in t.rows.iter_mut().flatten() {
                    if c.valign.as_deref() == Some("center") { c.valign = Some("middle".into()) }
                    canon(&mut c.blocks);
                }
            }
            BlockKind::Image { crop, caption, width, height, share, .. } => {
                (*crop, *share) = (None, None);
                if caption.as_deref() == Some("") { *caption = None }
                *width = width.map(f32::round);
                *height = height.map(f32::round);
            }
            _ => {}
        }
        prev_ordered = matches!(b.kind, BlockKind::Ordered { .. });
        canon(&mut b.children);
    }
}

/// Text with objects in the form both sides write: a reminder by its time alone, a button
/// rewritten, a link preview as the link it becomes.
/// A Feishu document's web address (`https://x.feishu.cn/docx/<token>#<block>`) as one key for
/// the document (and block) it opens, whichever host and kind of address.
pub fn feishu_doc(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if !["feishu.cn", "larksuite.com", "larkoffice.com", "feishu.net"].iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) { return None }
    let (path, frag) = path.split_once('#').map_or((path, None), |(p, f)| (p, Some(f)));
    let path = path.split('?').next().unwrap_or(path);
    let mut it = path.split('/');
    let (kind, token) = (it.next()?, it.next()?);
    if !matches!(kind, "docx" | "docs" | "wiki") || token.is_empty() || it.any(|x| !x.is_empty()) { return None }
    Some(match frag.filter(|f| !f.is_empty()) { Some(f) => format!("feishu-doc:{token}#{f}"), None => format!("feishu-doc:{token}") })
}

fn canon_rich(t: &RichText) -> RichText {
    if !t.text.contains('\u{fffc}') && !t.runs.iter().any(|r| r.marks.link.as_deref().is_some_and(|l| feishu_doc(l).is_some())) { return t.clone() }
    let mut out = RichText::default();
    for (r, m) in t.spans() {
        let mut m = m.clone();
        // A mention of a Feishu document and a link to its address are one (a document outside
        // the folder comes down as a link to it).
        if let Some(k) = m.link.as_deref().and_then(feishu_doc) { m.link = Some(k) }
        let Some(obj) = m.inline.take() else { out.push(&t.text[r], m); continue };
        for _ in t.text[r].chars() {
            match &obj.kind {
                InlineKind::Reminder(rm) => out.push("\u{fffc}", Marks { inline: Some(Inline { kind: obj.kind.clone(), xml: reminder_xml(rm) }), ..m.clone() }),
                InlineKind::Button(bt) => out.push("\u{fffc}", Marks { inline: Some(docxml::to_inline(InlineKind::Button(bt.clone()))), ..m.clone() }),
                InlineKind::DocLink(l) => out.push(&l.title, Marks { link: Some(format!("feishu-doc:{}", l.id)), ..m.clone() }),
                InlineKind::Other { tag } if tag == "a" => {
                    let (text, link) = docxml::raw_summary(&obj.xml);
                    out.push(&text, Marks { link: link.map(|l| feishu_doc(&l).unwrap_or(l)), ..m.clone() })
                }
                _ => out.push("\u{fffc}", Marks { inline: Some(obj.clone()), ..m.clone() }),
            }
        }
    }
    out
}

// ------------------------------------------------------------------ keeping local originals

/// Feishu's version (`theirs`, read with [`from_feishu`]) with the local originals put back
/// wherever Feishu left `down(local)` as it was: a block whose pushed form Feishu didn't touch is
/// the local block again (its board, its callout's table, its colours); a block Feishu did change
/// is Feishu's, with the untouched blocks inside it local again and what Feishu can't show
/// (a background, `justify`, a callout's Markdown type) kept from the local one. What Feishu
/// can't hold at all (properties, icon, cover) is the local document's.
///
/// So a merge done on lifted versions only sees what was really changed on Feishu.
pub fn lift(theirs: &Document, local: &Document) -> Document { lift_with(theirs, local, &Plain) }

pub fn lift_with(theirs: &Document, local: &Document, env: &dyn Env) -> Document {
    let mut cx = Cx { env, losses: BTreeSet::new() };
    let title = if plain_title(&theirs.title).text.trim() == plain_title(&local.title).text.trim() { local.title.clone() } else { theirs.title.clone() };
    Document { title, icon: local.icon.clone(), cover: local.cover.clone(), props: local.props.clone(), blocks: cx.lift_list(&theirs.blocks, &local.blocks, Ctx::Top), comments: local.comments.clone() }
}

/// Character-bigram overlap of two texts (Dice), 1 for two empty ones.
fn similar(a: &str, b: &str) -> f32 {
    let grams = |s: &str| { let c: Vec<char> = s.chars().collect(); c.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>() };
    let (x, mut y) = (grams(a), grams(b));
    if x.is_empty() && y.is_empty() { return if a == b { 1. } else { 0. } }
    let total = x.len() + y.len();
    let mut hit = 0;
    for g in x { if let Some(i) = y.iter().position(|h| *h == g) { y.swap_remove(i); hit += 1 } }
    2. * hit as f32 / total as f32
}

impl Cx<'_> {
    fn lift_list(&mut self, theirs: &[Block], local: &[Block], ctx: Ctx) -> Vec<Block> {
        // Each local block's pushed form (a callout with a table in it is two blocks on Feishu).
        let groups: Vec<Vec<String>> = local.iter().map(|l| { let mut v = vec![]; self.block(l, ctx, &mut v); v.iter().map(canon_block).collect() }).collect();
        let keys: Vec<String> = theirs.iter().map(canon_block).collect();
        let at = |i: usize, j: usize| !groups[i].is_empty() && keys[j..].starts_with(&groups[i]);
        let found = |i: usize, from: usize| (from..keys.len()).any(|j| at(i, j));
        let (mut out, mut j, mut next, mut used) = (vec![], 0, 0, vec![false; local.len()]);
        while j < theirs.len() {
            // As pushed: in order first, then one Feishu moved.
            if let Some(i) = (next..local.len()).chain(0..next.min(local.len())).find(|&i| !used[i] && at(i, j)) {
                out.push(local[i].clone());
                (used[i], j) = (true, j + groups[i].len());
                if i >= next { next = i + 1 }
                continue;
            }
            // Changed on Feishu: paired with the next local block of its shape, unless that one is still to come as it was.
            let f = &theirs[j];
            match local.get(next).filter(|l| !used[next] && !found(next, j + 1) && self.pairs(f, l)) {
                Some(l) => { out.push(self.lift_block(f, l, ctx)); used[next] = true; next += 1 }
                None => out.push(f.clone()),
            }
            j += 1;
        }
        out
    }

    /// `f` (changed on Feishu) and `l` are the same block, edited.
    fn pairs(&mut self, f: &Block, l: &Block) -> bool {
        if std::mem::discriminant(&f.kind) != std::mem::discriminant(&l.kind) { return false }
        match (&f.kind, &l.kind) {
            (BlockKind::Table(a), BlockKind::Table(b)) => a.rows.len() == b.rows.len() && a.ncols() == b.ncols(),
            // the same file: what Feishu doesn't keep of it (a caption, the size shown) differs
            (BlockKind::Image { src: a, .. }, BlockKind::Image { src: b, .. }) => a == b,
            (BlockKind::File(a), BlockKind::File(b)) => a.src == b.src,
            (BlockKind::Quote | BlockKind::Callout { .. } | BlockKind::Grid | BlockKind::Column { .. }, _) => true,
            _ if f.kind.has_text() => similar(&f.text.plain_text(), &l.text.plain_text()) >= 0.5 || !f.children.is_empty() && !l.children.is_empty(),
            _ => false,
        }
    }

    fn lift_block(&mut self, f: &Block, l: &Block, ctx: Ctx) -> Block {
        let mut b = f.clone();
        let inner = match f.kind { BlockKind::Quote => Ctx::Quote, BlockKind::Callout { .. } => Ctx::Callout, BlockKind::Grid => Ctx::Grid, BlockKind::Column { .. } => Ctx::Column, _ => Ctx::Nested };
        if !f.children.is_empty() || !l.children.is_empty() { b.children = self.lift_list(&f.children, &l.children, inner) }
        // What Feishu can't show stays as it was here.
        if l.bg.is_some() { b.bg = l.bg.clone() }
        if l.align == Align::Justify && f.align == Align::Left { b.align = Align::Justify }
        match (&mut b.kind, &l.kind) {
            (BlockKind::Callout { emoji, md, .. }, BlockKind::Callout { emoji: le, md: lmd, .. }) => {
                if *emoji == enums::DEFAULT_EMOJI && enums::emoji_id(le).is_none() { *emoji = le.clone() }
                *md = lmd.clone();
            }
            (BlockKind::Code { lang, show_code, lines, raw, .. }, BlockKind::Code { lang: ll, show_code: ls, lines: ln, raw: lr, .. }) => {
                if *lang == crate::lang::PLAIN && !enums::language_ok(&crate::lang::to_token(ll)) { *lang = ll.clone() }
                (*show_code, *lines, *raw) = (*ls, *ln, *lr);
            }
            // Feishu shows an image at its own size and keeps no caption or crop: the file's stay
            (BlockKind::Image { src, crop, caption, width, height, share, .. }, BlockKind::Image { src: ls, crop: lc, caption: lcap, width: lw, height: lh, share: lsh, .. }) if src == ls => {
                (*crop, *width, *height, *share) = (*lc, *lw, *lh, *lsh);
                if caption.as_deref().is_none_or(str::is_empty) { *caption = lcap.clone() }
            }
            (BlockKind::File(f), BlockKind::File(lf)) if f.src == lf.src => f.view = lf.view,
            (BlockKind::Table(t), BlockKind::Table(lt)) => {
                t.caption = lt.caption.clone();
                // header rows and column as the file has them where Feishu's table shows none
                if t.header_rows == lt.header_rows.min(1) { t.header_rows = lt.header_rows }
                t.header_col |= lt.header_col;
                for (r, row) in t.rows.iter_mut().enumerate() {
                    for (c, cell) in row.iter_mut().enumerate() {
                        let lc = &lt.rows[r][c];
                        if !cell.is_covered() && !lc.is_covered() { cell.blocks = self.lift_list(&cell.blocks.clone(), &lc.blocks, Ctx::Cell) }
                    }
                }
            }
            _ => {}
        }
        let _ = ctx;
        b
    }
}

// ------------------------------------------------------------------ writing

/// A document (`down` of one) as `docs_ai` takes it: compact, the title plain.
pub fn to_feishu(doc: &Document) -> String { docxml::serialize_compact(&Document { comments: vec![], title: plain_title(&doc.title), icon: None, cover: None, props: None, blocks: doc.blocks.clone() }) }

/// Blocks as one run of Feishu XML (an insert's or replace's payload).
pub fn blocks_xml(blocks: &[Block]) -> String {
    let x = docxml::serialize_compact(&Document { comments: vec![], title: RichText::default(), icon: None, cover: None, props: None, blocks: blocks.to_vec() });
    x.strip_prefix("<title></title>").map(str::to_string).unwrap_or(x)
}

/// A text's inline XML, what goes between a block's tags (an [`super::Op::EditText`]'s payload).
pub fn text_xml(t: &RichText) -> String {
    let x = blocks_xml(&[Block::new(BlockKind::Text, t.clone())]);
    x.strip_prefix("<p>").and_then(|x| x.strip_suffix("</p>")).map(str::to_string).unwrap_or(x)
}

/// The block at `path` ([`BlockPath`]).
pub fn block_at<'a>(doc: &'a Document, path: &[usize]) -> Option<&'a Block> {
    let (&first, rest) = path.split_first()?;
    let mut b = doc.blocks.get(first)?;
    let mut rest = rest;
    while let Some((&i, r)) = rest.split_first() {
        b = match &b.kind {
            BlockKind::Table(t) => { let (&k, r2) = r.split_first()?; rest = r2; t.rows.iter().flatten().nth(i)?.blocks.get(k)? }
            _ => { rest = r; b.children.get(i)? }
        };
    }
    Some(b)
}

// ------------------------------------------------------------------ Feishu, simulated

/// What Feishu stores for a pushed document (`down` of one), as `docs_ai` reads it back with
/// block ids: the normalizations measured in §8.2 (colours as `rgb(…)`, a caption's newline, a
/// cell's `vertical-align="top"`, a callout's colours spelled out, a list's `seq="1"` and
/// `seq-marker`, a reminder's creator, an image's `align` left out when left, ids on every block).
/// For tests here and for the in-memory Feishu (`fake`).
pub fn simulate(doc: &Document, doc_id: &str) -> String {
    let mut d = doc.clone();
    fn walk(bs: &mut [Block]) {
        let mut prev_ordered = false;
        for b in bs.iter_mut() {
            b.text = sim_rich(&b.text);
            match &mut b.kind {
                BlockKind::Ordered { seq } if !prev_ordered && seq.is_none() => *seq = Some(1),
                BlockKind::Code { caption, .. } | BlockKind::Image { caption, .. } => *caption = Some(format!("{}\n", caption.as_deref().unwrap_or(""))),
                BlockKind::Callout { bg, border, text_color, .. } => {
                    let fill = bg.as_ref().map_or(enums::CALLOUT_FILL.to_string(), |c| c.0.clone());
                    let edge = border.as_ref().map_or(enums::callout_border_for(&fill).to_string(), |c| c.0.clone());
                    *bg = enums::css(Palette::Fill, &fill).map(ColorName);
                    *border = enums::css(Palette::Border, &edge).map(ColorName);
                    if let Some(c) = text_color { *c = ColorName(enums::css(Palette::Text, &c.0).unwrap_or(c.0.clone())) }
                }
                BlockKind::Table(t) => for c in t.rows.iter_mut().flatten().filter(|c| !c.is_covered()) {
                    if c.valign.is_none() { c.valign = Some("top".into()) }
                    if let Some(bg) = &mut c.bg { *bg = ColorName(enums::css(Palette::Cell, &bg.0).unwrap_or(bg.0.clone())) }
                    walk(&mut c.blocks);
                },
                _ => {}
            }
            prev_ordered = matches!(b.kind, BlockKind::Ordered { .. });
            walk(&mut b.children);
        }
    }
    walk(&mut d.blocks);
    let x = docxml::serialize_compact(&d);
    // ids on every block element, the title's being the document's; an image's left alignment unsaid
    const TAGS: &[&str] = &["title", "p", "h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9", "li", "checkbox", "blockquote", "pre", "hr", "img", "table", "grid", "column",
        "callout", "figure", "whiteboard", "sheet", "bookmark", "sub-page-list", "okr", "task", "chat_card", "html5-block"];
    let (mut out, mut rest, mut n) = (String::with_capacity(x.len() * 2), x.as_str(), 0);
    while let Some(k) = rest.find('<') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let name_len = rest[1..].find([' ', '>', '/']).unwrap_or(rest.len() - 1);
        let name = &rest[1..1 + name_len];
        let tag_end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let mut tag = rest[..tag_end].to_string();
        if TAGS.contains(&name) && !tag.contains(" id=\"") {
            let id = if name == "title" { doc_id.to_string() } else { n += 1; format!("doxcnSIM{n:06}") };
            tag.insert_str(1 + name_len, &format!(" id=\"{id}\""));
        }
        if name == "img" { tag = tag.replace(" align=\"left\"", "") }
        out.push_str(&tag);
        rest = &rest[tag_end..];
    }
    out.push_str(rest);
    out
}

fn sim_rich(t: &RichText) -> RichText {
    let mut out = RichText::default();
    for (r, m) in t.spans() {
        let mut m = m.clone();
        if let Some(c) = &mut m.text_color { *c = ColorName(enums::css(Palette::Text, &c.0).unwrap_or(c.0.clone())) }
        if let Some(c) = &mut m.bg_color { *c = ColorName(enums::css(Palette::Highlight, &c.0).unwrap_or(c.0.clone())) }
        match m.inline.as_ref().map(|i| &i.kind) {
            Some(InlineKind::Reminder(rm)) => {
                let xml = format!("<time creator-id=\"ou_sim\" expire-time=\"{}\" is-whole-day=\"{}\" notify-time=\"{}\" should-notify=\"{}\"/>", rm.expire, rm.whole_day, rm.notify, rm.should_notify);
                m.inline = Some(Inline { kind: InlineKind::Reminder(*rm), xml });
            }
            Some(InlineKind::Button(bt)) => {
                let color = enums::css(Palette::Highlight, &bt.color).unwrap_or(bt.color.clone());
                let mut xml = format!("<button action=\"{}\" background-color=\"{}\"", bt.action.name(), color);
                if !bt.src.is_empty() { xml.push_str(&format!(" src=\"{}\"", docxml::esc_attr(&bt.src))) }
                xml.push_str(&format!(">{}</button>", docxml::esc_attr(&bt.text)));
                m.inline = Some(Inline { kind: InlineKind::Button(InlineButton { color, ..bt.clone() }), xml });
            }
            _ => {}
        }
        out.push(&t.text[r], m);
    }
    out
}

#[cfg(test)]
#[path = "lens_tests.rs"]
pub(crate) mod tests;

/// An inline element's XML read back as the object it is.
fn reread(xml: &str) -> Option<Inline> {
    let d = docxml::parse(&format!("<title>{xml}</title>")).ok()?;
    d.title.runs.into_iter().find_map(|r| r.marks.inline)
}
