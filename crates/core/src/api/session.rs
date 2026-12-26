//! Editing a document: `editor::Core` takes every change to its structure (checkpoint, a Core
//! method, then changed), finding and replacing.

pub use crate::editor::core::{Core, Pos, Selection};

pub mod editor {
    pub mod core { pub use crate::editor::core::{Core, DropPlace, Pos, Selection, TITLE, word_at}; }
    pub mod table_ops { pub use crate::editor::table_ops::{CellSel, CellSelKind}; }
    pub mod vim { pub use crate::editor::vim::{FlashKeyResult, InsertKey, VimKey, VimMode, VimViewCmd}; }
    pub mod find { pub use crate::editor::find::replace_all; }
}

use crate::editor::core::{DropPlace, EditKind, TITLE};
use crate::editor::table_ops::{CellSel, CellSelKind};
use crate::editor::vim::{FlashKeyResult, VimKey, VimOutcome, VimState};
use crate::model::{Align, Block, BlockId, BlockKind, ColorName, Cover, Document, FileView, InlineKind, Marks, RichText, Table};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// What a page's file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind { Xml, Markdown }

/// A page's bytes as a document: DocxXML, or a Markdown file named `name`.
pub fn parse(bytes: &[u8], kind: FileKind, name: &str) -> anyhow::Result<Document> {
    let text = std::str::from_utf8(bytes)?;
    Ok(match kind {
        FileKind::Xml => crate::docxml::parse(text)?,
        FileKind::Markdown => crate::markdown::parse_file(text, name, None),
    })
}

/// What an edit changed, for a view that draws blocks by id: the blocks to draw again, those gone,
/// whether the tree's shape moved (`structure`), the title row (title, icon, cover) and the 属性, and a
/// message from the core to show (当前位置不支持粘贴表格…, in Chinese: the caller translates it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change { pub blocks: Vec<BlockId>, pub removed: Vec<BlockId>, pub structure: bool, pub title: bool, pub props: bool, pub notice: Option<String> }

/// A block as the view last drew it, without its children's contents: what tells a changed block from
/// one left alone.
struct Shallow {
    kind: BlockKind,
    text: RichText,
    align: Align,
    bg: Option<ColorName>,
    folded: bool,
    comments: Vec<String>,
    children: Vec<BlockId>,
    /// A table's cells' blocks, row by row (`kind` keeps its cells empty).
    cells: Vec<Vec<Vec<BlockId>>>,
}

fn ids(bs: &[Block]) -> impl Iterator<Item = BlockId> + '_ { bs.iter().map(|b| b.id) }

fn cell_ids(t: &Table) -> Vec<Vec<Vec<BlockId>>> { t.rows.iter().map(|r| r.iter().map(|c| ids(&c.blocks).collect()).collect()).collect() }

fn hollow(k: &BlockKind) -> BlockKind {
    match k {
        BlockKind::Table(t) => BlockKind::Table(Table { rows: t.rows.iter().map(|r| r.iter().map(|c| crate::model::TableCell { blocks: vec![], bg: c.bg.clone(), valign: c.valign.clone(), colspan: c.colspan, rowspan: c.rowspan }).collect()).collect(), ..t.clone() }),
        k => k.clone(),
    }
}

impl Shallow {
    fn of(b: &Block) -> Shallow {
        Shallow {
            kind: hollow(&b.kind), text: b.text.clone(), align: b.align, bg: b.bg.clone(), folded: b.folded, comments: b.comments.clone(),
            children: ids(&b.children).collect(),
            cells: match &b.kind { BlockKind::Table(t) => cell_ids(t), _ => vec![] },
        }
    }

    /// Whether `b` draws as this did; `layout`: whether its children (or cells) are the same ones.
    fn same(&self, b: &Block) -> (bool, bool) {
        let layout = self.children.iter().copied().eq(ids(&b.children)) && match &b.kind {
            BlockKind::Table(t) => self.cells.len() == t.rows.len() && self.cells.iter().zip(&t.rows).all(|(a, r)| a.len() == r.len() && a.iter().zip(r).all(|(a, c)| a.iter().copied().eq(ids(&c.blocks)))),
            _ => self.cells.is_empty(),
        };
        let kind = match (&self.kind, &b.kind) {
            (BlockKind::Table(a), BlockKind::Table(t)) => a.col_widths == t.col_widths && a.header_rows == t.header_rows && a.header_col == t.header_col
                && a.caption == t.caption && a.nowrap == t.nowrap && a.rows.len() == t.rows.len()
                && a.rows.iter().zip(&t.rows).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.bg == q.bg && p.valign == q.valign && p.colspan == q.colspan && p.rowspan == q.rowspan)),
            (BlockKind::Board(a), BlockKind::Board(z)) => std::sync::Arc::ptr_eq(a, z) || a == z,
            (a, z) => a == z,
        };
        (layout && kind && self.text == b.text && self.align == b.align && self.bg == b.bg && self.folded == b.folded && self.comments == b.comments, layout)
    }
}

#[derive(Default)]
struct Shadow {
    blocks: HashMap<BlockId, Shallow>,
    roots: Vec<BlockId>,
    title: RichText,
    icon: Option<String>,
    cover: Option<Cover>,
    props: Option<String>,
}

fn each(blocks: &[Block], f: &mut impl FnMut(&Block)) {
    for b in blocks {
        f(b);
        each(&b.children, f);
        if let BlockKind::Table(t) = &b.kind { t.rows.iter().flatten().for_each(|c| each(&c.blocks, f)) }
    }
}

/// Which delete key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delete { Backspace, Forward, WordBack, ToStart }

/// Where `move_blocks` puts what it moves, beside `target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovePlace { Before, After, Inside, Left, Right }

/// A mark the toolbar toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark { Bold, Italic, Underline, Strike, Code }

/// What the clipboard holds, each as it came (left out: none): `plain` pastes the text only (⇧⌘V).
#[derive(Clone, Copy, Debug, Default)]
pub struct Paste<'a> { pub plain: bool, pub text: Option<&'a str>, pub docxml: Option<&'a str>, pub markdown: Option<&'a str>, pub html: Option<&'a str> }

/// What the clipboard is given for the selection: plain text, HTML for other programs, the blocks for Quiet.
pub struct Copied { pub text: String, pub html: String, pub blocks: Vec<Block> }

/// 格式化 / 压缩 JSON's outcome (`format_json`).
#[derive(Clone, Debug, PartialEq)]
pub enum JsonOutcome { Done { changed: bool }, NoSelection, Syntax { line: usize, column: usize, whole: bool }, TooLarge }

/// 设置 › 编辑's typing options, each left out kept as it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Typing { pub md_shortcuts: Option<bool>, pub auto_pair: Option<bool>, pub smart_punct: Option<bool>, pub calc: Option<bool>, pub code_indent: Option<u8>,
    pub backspace_to_title: Option<bool>, pub cjk_spacing: Option<bool>, pub vim: Option<bool>, pub code_wrap: Option<bool> }

/// A key for Vim, and what came of it: not on, Flash's answer, or Normal's.
pub enum VimKeyResult { Off, Flash(FlashKeyResult), Key(VimOutcome) }

/// One open page (see the module): `core` is its `Core`, for the calls that are only that.
pub struct DocSession {
    pub core: Core,
    kind: FileKind,
    name: String,
    /// A Markdown file's text as last read or written: its front matter and link definitions.
    original: String,
    /// The version `receive` merges against: as last opened, saved or received.
    base: Document,
    shadow: Shadow,
    /// 设置 › 编辑 › 中英文之间自动加空格.
    pub cjk_spacing: bool,
    /// Vim 编辑模式 (the desktop's src/editor/vim.rs): its state machine, one per page, and whether it is on.
    pub vim: VimState,
    pub vim_on: bool,
}

impl DocSession {
    pub fn open(bytes: &[u8], kind: FileKind, name: &str) -> anyhow::Result<DocSession> {
        let doc = parse(bytes, kind, name)?;
        let mut core = Core::new(doc.clone());
        core.markdown = kind == FileKind::Markdown;
        let mut s = DocSession { core, kind, name: name.into(), original: String::from_utf8_lossy(bytes).into(), base: doc, shadow: Shadow::default(), cjk_spacing: false, vim: Default::default(), vim_on: false };
        s.change();
        Ok(s)
    }

    pub fn kind(&self) -> FileKind { self.kind }

    /// The blocks that differ from what the view was last told, which it is now told.
    pub fn change(&mut self) -> Change {
        let doc = &self.core.doc;
        let (mut blocks, mut seen, mut structure) = (vec![], HashSet::new(), false);
        let old = &mut self.shadow.blocks;
        each(&doc.blocks, &mut |b| {
            seen.insert(b.id);
            match old.get(&b.id) {
                Some(s) => {
                    let (same, layout) = s.same(b);
                    if !same { blocks.push(b.id); old.insert(b.id, Shallow::of(b)); }
                    structure |= !layout;
                }
                None => { blocks.push(b.id); old.insert(b.id, Shallow::of(b)); structure = true; }
            }
        });
        let removed: Vec<BlockId> = old.keys().filter(|id| !seen.contains(id)).copied().collect();
        for id in &removed { old.remove(id); }
        structure |= !removed.is_empty() || !self.shadow.roots.iter().copied().eq(ids(&doc.blocks));
        if structure { self.shadow.roots = ids(&doc.blocks).collect(); }
        let title = self.shadow.title != doc.title || self.shadow.icon != doc.icon || self.shadow.cover != doc.cover;
        if title { self.shadow.title = doc.title.clone(); self.shadow.icon = doc.icon.clone(); self.shadow.cover = doc.cover.clone(); }
        let props = self.shadow.props != doc.props;
        if props { self.shadow.props = doc.props.clone(); }
        Change { blocks, removed, structure, title, props, notice: self.core.notice.take().map(str::to_string) }
    }

    /// The blocks a block-level edit acts on: those formatted as a whole, else the selection's.
    pub fn targets(&self) -> Vec<BlockId> { self.whole().unwrap_or_else(|| self.core.selected_blocks()) }

    /// Blocks formatted as a whole (src/editor/view.rs `whole_blocks`): the text in the selected table cells,
    /// or the selected blocks in block mode; None for a text selection.
    pub fn whole(&self) -> Option<Vec<BlockId>> {
        if self.core.cell_sel.is_some() { Some(self.core.cell_text_blocks()) } else if self.core.in_block_mode() { Some(self.core.block_sel_ids()) } else { None }
    }

    // ---- the selection

    /// A text selection, then the blocks (`blocks`: first and last) or table cells selected as a whole.
    pub fn select(&mut self, sel: Selection, blocks: Option<(BlockId, BlockId)>, cells: Option<CellSel>) {
        let c = &mut self.core;
        c.sel = sel;
        c.block_sel = None;
        c.cell_sel = None;
        c.fix_selection();
        if let Some((f, l)) = blocks { c.select_blocks(f, l) } else if let Some(cs) = cells { c.select_cells(cs) }
        c.break_coalescing();
    }

    /// The table cells selected: the table, rows and columns (inclusive), and whether a bar chose them.
    pub fn cells(&self) -> Option<(BlockId, (usize, usize), (usize, usize), CellSelKind)> {
        let c = self.core.cell_sel.as_ref()?;
        let Some(BlockKind::Table(t)) = self.core.kind_of(c.table) else { return None };
        let r = c.raw(t);
        Some((c.table, (r.top, r.bottom), (r.left, r.right), c.kind))
    }

    // ---- typing

    /// Text typed (an IME's too): with the shortcuts the desktop runs after it (Markdown, pairs, smart
    /// punctuation, 计算, 中英文空格). "" deletes the selection; a lone newline is Enter's.
    pub fn type_text(&mut self, s: &str) {
        let c = &mut self.core;
        c.cell_sel = None;
        if s.is_empty() { return c.delete_selection() }
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        if s == "\n" { return }
        // A dead key's mark (` and ~ on AZERTY keyboards) goes in on its own first (#666).
        if let Some(first) = s.chars().next().filter(|c| matches!(c, '`' | '~')) && s.len() > first.len_utf8() && !s.contains('\n') {
            let (mark, rest) = s.split_at(first.len_utf8());
            let rest = rest.to_string();
            self.type_text(mark);
            return self.type_text(&rest);
        }
        if c.pair_before(&s) { c.markdown_inline_shortcut(); return }
        c.insert_text(&s);
        if self.cjk_spacing { c.space_typed(s.len()); }
        c.smart_typed(&s);
        c.calc_typed(&s);
        c.pair_typed(&s);
        if s == " " { let _ = c.markdown_block_shortcut() || c.markdown_divider() || c.autolink(); } else if s == "-" { c.markdown_divider(); }
        c.markdown_inline_shortcut();
    }

    /// ⇧↩: a line break in the block.
    pub fn soft_break(&mut self) {
        let c = &mut self.core;
        if !c.in_block_mode() && c.sel.head.block != TITLE { c.break_coalescing(); c.insert_text("\n"); c.break_coalescing(); }
    }

    /// ↩: a code block's new line keeps the current one's indentation; else a Markdown shortcut, else a new block.
    pub fn enter(&mut self) {
        let c = &mut self.core;
        if c.in_block_mode() { return c.enter_from_block_sel() }
        let h = c.sel.head;
        if c.is_code(h.block) && c.sel.is_collapsed() {
            let text = c.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let line = text[..h.offset].rfind('\n').map_or(0, |i| i + 1);
            let indent: String = text[line..h.offset].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            c.break_coalescing();
            c.insert_text(&format!("\n{indent}"));
            c.break_coalescing();
        } else if !c.markdown_enter_shortcut() {
            c.enter();
        }
    }

    /// Tab (`out`: ⇧Tab): in a code block its line's indentation, in a table the next cell, else the blocks' level.
    pub fn indent(&mut self, out: bool) {
        let c = &mut self.core;
        if !c.in_block_mode() && c.is_code(c.sel.head.block) {
            let h = c.sel.head;
            if !out { let unit = c.typing.indent(); return c.insert_text(unit) }
            let w = if c.typing.code_indent == 2 { 2 } else { 4 };
            let text = c.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let ls = text[..h.offset].rfind('\n').map_or(0, |i| i + 1);
            let n = if text[ls..].starts_with('\t') { 1 } else { text[ls..].chars().take(w).take_while(|c| *c == ' ').count() };
            if n > 0 {
                c.checkpoint(EditKind::Other);
                if let Some(t) = c.text_mut(h.block) { t.replace(ls..ls + n, &RichText::default()); }
                c.sel = Selection::caret(Pos::new(h.block, h.offset.saturating_sub(n).max(ls)));
            }
        } else if c.in_block_mode() || !c.cell_step(!out) {
            if out { c.outdent() } else { c.indent() }
        }
    }

    /// A delete key: the selected cells cleared, the selected blocks gone, else the key's own.
    pub fn delete(&mut self, how: Delete) {
        let c = &mut self.core;
        if c.cell_sel.is_some() { return c.table_clear_cells() }
        if c.in_block_mode() { return c.delete_selected_blocks() }
        match how {
            Delete::Backspace => if !c.unpair_backspace() { c.backspace() },
            Delete::Forward => c.delete_forward(),
            Delete::WordBack => c.delete_word_back(),
            Delete::ToStart => c.delete_to_start(),
        }
    }

    // ---- formatting

    /// A mark on or off: over blocks formatted as a whole, on when any is off (code takes none, so has no
    /// say), as view.rs; else the selection's.
    pub fn toggle_mark(&mut self, mark: Mark) {
        let (get, set): (fn(&Marks) -> bool, fn(&mut Marks, bool)) = match mark {
            Mark::Bold => (|m| m.bold, |m, v| m.bold = v),
            Mark::Italic => (|m| m.italic, |m, v| m.italic = v),
            Mark::Underline => (|m| m.underline, |m, v| m.underline = v),
            Mark::Strike => (|m| m.strike, |m, v| m.strike = v),
            Mark::Code => (|m| m.code, |m, v| m.code = v),
        };
        match self.whole() {
            Some(ids) => {
                let c = &mut self.core;
                let all = ids.iter().filter(|id| !c.is_code(**id)).all(|id| c.text_of(*id).is_none_or(|t| t.all_marks(0..t.len(), get)));
                c.apply_marks_to_blocks(&ids, move |m| set(m, !all));
            }
            None => self.core.toggle_mark(get, set),
        }
    }

    /// Text and highlight colours: `Some(None)` takes one off, `None` keeps it.
    pub fn set_color(&mut self, fg: Option<Option<ColorName>>, bg: Option<Option<ColorName>>) {
        let f = |m: &mut Marks| {
            if let Some(c) = &fg { m.text_color = c.clone() }
            if let Some(c) = &bg { m.bg_color = c.clone() }
        };
        match self.whole() { Some(ids) => self.core.apply_marks_to_blocks(&ids, f), None => self.core.apply_marks(f) }
    }

    pub fn set_block_bg(&mut self, bg: Option<ColorName>) { let ids = self.targets(); self.core.set_block_bg(&ids, bg) }
    pub fn set_align(&mut self, align: Align) { let ids = self.targets(); self.core.set_align(&ids, align) }

    /// 转换为: the targets become `kind`. A callout's own menu acts on its content; 高亮块 again unwraps it.
    pub fn turn_into(&mut self, kind: BlockKind) {
        let targets = self.targets();
        let Some(&first) = targets.first() else { return };
        let c = &mut self.core;
        let children: Option<Vec<BlockId>> = (targets.len() == 1).then(|| c.block(first).filter(|b| matches!(b.kind, BlockKind::Callout { .. })).map(|b| ids(&b.children).collect())).flatten();
        match children {
            Some(kids) if matches!(kind, BlockKind::Callout { .. }) => c.unwrap_container(&kids),
            Some(kids) => c.turn_into(&kids, kind),
            None => c.turn_into(&targets, kind),
        }
    }

    /// Blocks dragged beside, into or next to `target`.
    pub fn move_blocks(&mut self, ids: &[BlockId], target: BlockId, place: MovePlace) {
        let c = &mut self.core;
        match place {
            MovePlace::Left => { c.move_beside(ids, target, true); }
            MovePlace::Right => { c.move_beside(ids, target, false); }
            MovePlace::Inside => { c.move_blocks(ids, target, DropPlace::FirstChild); }
            MovePlace::Before => { c.move_blocks(ids, target, DropPlace::Before); }
            MovePlace::After => { c.move_blocks(ids, target, DropPlace::After); }
        }
    }

    /// A block's kind set from its own menu or toolbar. A board's edits join one step while drawing goes on, as on the desktop.
    pub fn set_block(&mut self, id: BlockId, kind: BlockKind) {
        if self.core.kind_of(id) == Some(&kind) { return }
        if let BlockKind::Board(bd) = kind { self.core.set_board(id, (*bd).clone(), false); return }
        if let BlockKind::DataTable(t) = kind { self.core.set_table_ref(id, t); return }
        if let BlockKind::Sheet(sh) = kind { self.core.set_sheet(id, sh, false); return }
        self.core.checkpoint(EditKind::Other);
        if let Some(b) = self.core.block_mut(id) { b.kind = kind; }
    }

    // ---- inserting

    /// The clipboard pasted, its best form for where the caret is: Quiet's own blocks, a board, Markdown,
    /// HTML (unless it only restates the text, so Markdown in it still converts), the text.
    pub fn paste(&mut self, p: Paste) {
        let c = &mut self.core;
        let over = c.in_block_mode();
        if over { c.begin_group(); c.paste_over_block_sel(); }
        let head = c.sel.head.block;
        let rich = head != TITLE && !c.is_code(head);
        let md = self.kind == FileKind::Markdown;
        let keep = |b: Vec<Block>| if md { crate::markdown::keepable(b) } else { b };
        let text = p.text.filter(|s| !s.is_empty());
        let internal = p.docxml.and_then(|x| crate::docxml::parse(x).ok()).map(|d| keep(d.blocks)).filter(|b| !b.is_empty() && rich);
        if p.plain {
            if let Some(s) = text { c.paste_text(s) }
        } else if let Some(b) = internal {
            c.paste_blocks(b);
        } else if let Some(bd) = text.filter(|_| rich && !md).and_then(crate::whiteboard::Board::from_clipboard) {
            c.paste_blocks(vec![Block::new(BlockKind::Board(std::sync::Arc::new(bd)), RichText::default()), Block::text("")]);
        } else if let Some(md_text) = p.markdown.filter(|s| !s.is_empty()) {
            if rich { c.paste_markdown(md_text) } else { c.paste_text(md_text) }
        } else {
            let html = p.html.filter(|_| rich).map(|h| keep(crate::paste::html_to_blocks(h)));
            let html = crate::paste::rich_paste(html, text, false).map(keep).filter(|b| !b.is_empty());
            let restates = |b: &Vec<Block>| match (b.as_slice(), text) {
                ([one], Some(t)) => matches!(one.kind, BlockKind::Text) && one.children.is_empty() && one.text.text == t.trim()
                    && one.text.spans().all(|(_, m)| m.link.as_deref().is_none_or(|l| l == t.trim()) && Marks { link: None, ..m.clone() } == Marks::default()),
                _ => false,
            };
            match (html.filter(|b| !restates(b)), text) {
                (Some(b), _) => c.paste_blocks(b),
                (None, Some(s)) => if rich { c.paste_markdown(s) } else { c.paste_text(s) },
                (None, None) => {}
            }
        }
        if over { c.end_group(); }
    }

    /// Blocks given as DocxXML put in at the caret (a Markdown page keeps only what Markdown can).
    pub fn insert_blocks(&mut self, docxml: &str) -> anyhow::Result<()> {
        let doc = crate::docxml::parse(docxml)?;
        self.core.paste_blocks(if self.kind == FileKind::Markdown { crate::markdown::keepable(doc.blocks) } else { doc.blocks });
        Ok(())
    }

    /// An inline object put in at the caret; a file as a card first, then into the line (one undo step).
    pub fn insert_inline(&mut self, k: InlineKind) -> anyhow::Result<()> {
        let c = &mut self.core;
        match k {
            InlineKind::Equation(src) => { c.insert_equation(&src); }
            InlineKind::Button(b) => { c.insert_button(&b); }
            InlineKind::Reminder(r) => { c.insert_reminder(&r); }
            InlineKind::DocLink(l) => { c.insert_doc_link(&l); }
            InlineKind::File(f) => {
                c.begin_group();
                if let Some(id) = c.insert_blocks(vec![Block::new(BlockKind::File(crate::model::FileBlock { view: FileView::Card, ..f }), RichText::default())]) { c.file_to_inline(id); }
                c.end_group();
            }
            _ => anyhow::bail!("this inline object can't be inserted"),
        }
        Ok(())
    }

    /// An equation, button or reminder edited in place at `at`, its marks kept (one undo step).
    pub fn set_inline(&mut self, at: Pos, k: InlineKind) -> anyhow::Result<()> {
        match k {
            InlineKind::Equation(src) => self.core.set_equation_source(at, &src),
            InlineKind::Button(b) => self.core.set_button(at, &b),
            InlineKind::Reminder(r) => self.core.set_reminder(at, &r),
            _ => anyhow::bail!("set_inline takes an equation, a button or a reminder"),
        }
        Ok(())
    }

    // ---- the page's own: title, icon, 属性, cover

    pub fn set_title(&mut self, t: &str) {
        if self.core.doc.title.text != t { self.core.checkpoint(EditKind::Other); self.core.doc.title = RichText::plain(t); self.core.fix_selection(); }
    }
    /// The icon is outside the edit history, as the desktop's (core.rs `keep_outside_history`).
    pub fn set_icon(&mut self, icon: Option<String>) { self.core.doc.icon = icon.filter(|i| !i.is_empty()); self.touched() }
    /// 文档属性: the front matter becomes `yaml` (made with `props::set` and kin), one undo step.
    pub fn set_props(&mut self, yaml: String) {
        let was = self.core.doc.props.clone();
        self.core.set_props(yaml);
        if self.core.doc.props != was { self.touched() }
    }
    /// 封面: set, changed (another picture, or moved) or removed (None), one undo step (editor/cover.rs).
    pub fn set_cover(&mut self, cover: Option<Cover>) {
        if self.core.doc.cover != cover { self.core.checkpoint(EditKind::Other); self.core.doc.cover = cover; self.touched() }
    }
    fn touched(&mut self) { self.core.generation += 1; self.core.dirty = true; }

    // ---- whole-page edits

    /// 格式化 / 压缩 JSON: the selection (across paragraphs, in one code block, in a table's cells), or with
    /// only the caret in a code block the whole block (editor/view.rs `format_json`).
    pub fn format_json(&mut self, compact: bool) -> JsonOutcome {
        use crate::editor::json::{JsonFormat, JsonFormatError as E};
        let whole = self.core.sel.is_collapsed();
        match self.core.format_json_selection(if compact { JsonFormat::Compact } else { JsonFormat::Pretty }) {
            Ok(changed) => {
                // a whole block isn't left selected (that would raise the text toolbar): the caret at its start
                if changed && whole { self.core.sel = Selection::caret(self.core.ordered().0); }
                JsonOutcome::Done { changed }
            }
            Err(E::Selection) => JsonOutcome::NoSelection,
            Err(E::Syntax(e)) => JsonOutcome::Syntax { line: e.line(), column: e.column().max(1), whole },
            Err(E::OutputTooLarge) => JsonOutcome::TooLarge,
        }
    }

    /// 页面设置 › 全文首行缩进 (view.rs `indent_all_paragraphs`): every plain paragraph, one undo step; how
    /// many it indented, and how many are indented now.
    pub fn indent_all(&mut self) -> (usize, usize) { let n = self.core.indent_all_paragraphs(); (n, self.core.para_indent_count()) }

    pub fn undo(&mut self) { self.core.undo(); if self.vim_on { self.vim.after_undo(&mut self.core) } }
    pub fn redo(&mut self) { self.core.redo(); if self.vim_on { self.vim.after_undo(&mut self.core) } }

    // ---- reading out

    /// The selection for the clipboard. None: nothing selected.
    pub fn copy(&self) -> Option<Copied> {
        let (text, blocks) = self.core.copied()?;
        Some(Copied { text, html: crate::clip_html::blocks_to_html(&blocks, std::path::Path::new("")), blocks })
    }

    /// 文档信息 as the page stands, unsaved edits too (docinfo.rs counts the open editor's): 字数, 字符数, and
    /// the creation time its front matter gives (seconds; None: the library's record).
    pub fn stats(&self) -> (usize, usize, Option<u64>) {
        let text = crate::doc_stats::doc_text(&self.core.doc);
        let made = crate::doc_stats::created(0, self.core.doc.props.as_deref());
        (crate::doc_stats::word_count(&text), crate::doc_stats::char_count(&text), (made > 0).then_some(made))
    }

    /// A 搜索 hit opened (the editor's `reveal_body_hit`): where `term` is in the body, the `nth` on the lines
    /// reading `line` when given (a hit's anchor), else the first. None: not in the text (a 画板, a 数据库).
    pub fn body_hit(&self, term: &str, line: Option<&str>, nth: usize) -> Option<(BlockId, Range<usize>)> {
        match line { Some(l) => crate::search::body_hit_on(&self.core, term, l, nth), None => crate::search::first_body_hit(&self.core, term) }
    }

    // ---- the file

    /// The document as its file holds it (a Markdown file keeps its front matter and link definitions).
    /// Becomes the base a later `receive` merges against.
    pub fn serialize(&mut self) -> String {
        let doc = &self.core.doc;
        let out = match self.kind {
            FileKind::Xml => crate::docxml::serialize(doc),
            FileKind::Markdown => {
                let disk = crate::markdown::front_matter(self.original.trim_start_matches('\u{feff}')).0;
                let front = match &doc.props { Some(yaml) => crate::markdown::framed_front(yaml, disk), None => disk.to_string() };
                crate::markdown::write_file_with(doc, &front, &crate::markdown::Options { original: Some(&self.original), ..Default::default() }).text
            }
        };
        self.base = self.core.doc.clone();
        if self.kind == FileKind::Markdown { self.original = out.clone(); }
        out
    }

    /// `xml` (this page as DocxXML) is now the file: the base a later `receive` merges against. Without it a
    /// page saved as DocxXML kept the base it was opened with, and another device's change to a paragraph
    /// saved here since merged as a clash.
    pub fn saved(&mut self, xml: &str) -> anyhow::Result<()> { self.base = crate::docxml::parse(xml)?; Ok(()) }

    /// Another version of the file arrived: merged with the edits made since the base, as one undo step.
    pub fn receive(&mut self, bytes: &[u8]) -> anyhow::Result<Change> {
        let theirs = parse(bytes, self.kind, &self.name)?;
        let merged = crate::merge::merge3(&self.base, &self.core.doc, &theirs).document().clone();
        self.core.take_revision(merged);
        self.base = theirs;
        if self.kind == FileKind::Markdown { self.original = String::from_utf8_lossy(bytes).into(); }
        Ok(self.change())
    }

    /// 设置 › 编辑's typing options. Vim on or off starts in Normal, or drops what was pending
    /// (vim.rs `vim_pref_changed`); 代码块自动换行 is read process-wide, as the desktop's settings set it.
    pub fn set_typing(&mut self, o: Typing) {
        let t = &mut self.core.typing;
        if let Some(v) = o.md_shortcuts { t.md_shortcuts = v }
        if let Some(v) = o.auto_pair { t.auto_pair = v }
        if let Some(v) = o.smart_punct { t.smart_punct = v }
        if let Some(v) = o.calc { t.calc = v }
        if let Some(n) = o.code_indent { t.code_indent = n }
        if let Some(v) = o.backspace_to_title { self.core.backspace_to_title = v }
        if let Some(v) = o.cjk_spacing { self.cjk_spacing = v }
        if let Some(on) = o.vim && on != self.vim_on { self.vim_on = on; self.vim_reset(); }
        if let Some(w) = o.code_wrap { crate::model::set_code_wrap(w) }
    }

    // ---- Vim 编辑模式 (src/editor/vim.rs): the view hands it its keys outside Insert; what it edits goes
    // through `Core` as every edit's. The view does what only it can (rows, half pages, find, Flash).

    /// An Insert left open ends as one undo step; the state starts again, in Normal when on.
    pub fn vim_reset(&mut self) {
        self.core.end_group();
        self.vim = Default::default();
        if self.vim_on { self.vim.enter_normal(&mut self.core); }
    }

    /// A key outside Insert: Flash's while it is up, else Normal's or Visual's.
    pub fn vim_key(&mut self, key: VimKey) -> VimKeyResult {
        if !self.vim_on { VimKeyResult::Off }
        else if self.vim.flash.active { VimKeyResult::Flash(self.vim.handle_flash_key(&mut self.core, &key)) }
        else { VimKeyResult::Key(self.vim.handle_key(&mut self.core, key)) }
    }

    /// Flash: the text in view (byte ranges of blocks); its targets, labelled, are `vim.flash.targets`.
    pub fn vim_flash(&mut self, visible: &[(BlockId, Range<usize>)]) {
        let visible: Vec<(BlockId, &RichText, Range<usize>)> = visible.iter().filter_map(|(b, r)| Some((*b, self.core.text_of(*b)?, r.clone()))).filter(|(_, _, r)| r.start <= r.end).collect();
        let caret = self.core.sel.head;
        let mut vim = std::mem::take(&mut self.vim);
        vim.update_flash(&visible, caret);
        self.vim = vim;
    }

    /// The Visual selection's part of block `id` (vim.rs `visual_range_in`); None outside Visual.
    pub fn vim_visual_range(&self, id: BlockId) -> Option<Range<usize>> {
        if !self.vim_on || self.vim.flash.active { return None }
        self.vim.visual_range_in(&self.core, id, &self.core.units())
    }
}
