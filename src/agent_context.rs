//! What an agent is told of a selection (`agent_panel`, the side panel's model context): the open
//! document as the quiet CLI names it, and text, a 数据表's rows or a 画板's elements quoted under a
//! label of their own. Plain data and words: the views make their picks into these, the panel
//! sends them.

#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]

use crate::l10n::Lang;
use fdl_core::editor::core::Core;

/// A quote put in the composer is cut here.
const QUOTE_CHARS: usize = 1200;

/// A text content block of `ui/message` or `ui/update-model-context`. A titled one is an item of
/// its own (OpenAI's `openai/title`): one label in the composer, removed as a whole; untitled text
/// is the message's own words.
#[derive(Clone, Debug, PartialEq)]
pub struct Block { pub title: Option<String>, pub text: String }

/// The open document as the agent names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub title: String,
    /// Its path as the `quiet` CLI takes it: the top-level folder's name, then the path in it
    /// without the extension (`工作/周报`).
    pub path: String,
}

/// What is selected: its text and the refs of the blocks it is in (`#3~k7f2`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    pub text: String,
    pub refs: Vec<String>,
}

/// The selection of `core`: text in the page (not the title), else whole blocks; None when nothing is.
pub fn picked(core: &Core) -> Option<Picked> {
    let blocks = core.selected_blocks();
    let text = if core.block_sel.is_some() {
        let items = fdl_core::block_ref::items(&core.doc);
        blocks.iter().filter_map(|id| items.iter().find(|it| it.block.id == *id).map(|it| fdl_core::block_ref::text_of(it.block))).collect::<Vec<_>>().join("\n")
    } else if core.sel.is_collapsed() { return None } else { core.selected_text() };
    let refs: Vec<String> = blocks.iter().filter_map(|id| fdl_core::block_ref::pin_of(&core.doc, *id)).collect();
    if text.trim().is_empty() && refs.is_empty() { return None }
    Some(Picked { text, refs })
}

/// `path` in top-level folder `top`, as the CLI names it (session.rs `full_path`, the extension off:
/// the CLI finds a document by its path without it).
pub fn cli_path(top: &str, rel: &str) -> String {
    let rel = rel.trim_matches('/');
    let rel = match rel.rsplit_once('.') { Some((stem, ext)) if !ext.contains('/') && !stem.is_empty() && !stem.ends_with('/') => stem, _ => rel };
    if top.is_empty() { rel.to_string() } else if rel.is_empty() { top.to_string() } else { format!("{top}/{rel}") }
}

/// Where a quote is: `工作/周报#3~k7f2`, more blocks after `、`.
pub(crate) fn place(path: &str, refs: &[String]) -> String {
    match refs { [] => path.to_string(), [one] => format!("{path}{one}"), [first, rest @ ..] => format!("{path}{first}、{}", rest.join("、")) }
}

/// At most `n` characters of `s`, `…` when cut.
pub(crate) fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) { Some((i, _)) => format!("{}…", &s[..i]), None => s.to_string() }
}

/// `s` as a Markdown blockquote.
pub(crate) fn quote(s: &str) -> String { s.trim_end().lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n") }

/// `localized_format!` in language `l` (the tests pick one).
macro_rules! say {
    ($l:expr, $zh:literal, $en:literal $(, $arg:expr)* $(,)?) => { crate::l10n::localized($l, $zh, || format!($zh $(, $arg)*), || format!($en $(, $arg)*)) };
}
pub(crate) use say;

/// How much of a selection its label shows; the host cuts it shorter to fit.
const LABEL_CHARS: usize = 40;

/// The quote's label (the host's chip over the composer): the selection's start on one line, as the
/// comment box's quote shows it (user, 2026-12-16); words-less blocks (a picture) by number.
pub(crate) fn label(doc: &Doc, p: &Picked) -> String {
    let line = p.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !line.is_empty() { return cut(&line, LABEL_CHARS) }
    let refs: Vec<&str> = p.refs.iter().map(|r| r.split('~').next().unwrap_or(r)).collect();
    if refs.is_empty() { doc.title.clone() } else { format!("{} {}", doc.title, refs.join(" ")) }
}

/// The selection as one titled item: the quote and where it is.
pub(crate) fn quoted(l: Lang, doc: &Doc, p: &Picked) -> Block {
    let (at, q) = (place(&doc.path, &p.refs), quote(&cut(&p.text, QUOTE_CHARS)));
    Block { title: Some(label(doc, p)), text: say!(l, "《{}》中的这段：\n\n{}\n\n位置：{}", "This passage of “{}”:\n\n{}\n\nLocation: {}", doc.title, q, at) }
}

/// Selected text, as the model context carries it: the quote and where it is.
pub fn text_block(doc: &Doc, p: &Picked) -> Block { quoted(crate::l10n::lang(), doc, p) }

/// A 数据表's selection, as the context quotes it: the table's name, the columns picked (their names) and
/// each row picked, by id, with those columns' text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TablePick { pub table: String, pub header: Vec<String>, pub rows: Vec<(u64, Vec<String>)> }

/// A quote of a 数据表 or 画板 holds this many rows or elements at most.
const PICK_MAX: usize = 50;
/// A cell's or an element's text is cut here.
const CELL_CHARS: usize = 200;

/// `工作/书单#5~ab12`: the document, and the block when the table or board is one in a page.
pub(crate) fn at(doc: &Doc, block: Option<&str>) -> String { format!("{}{}", doc.path, block.unwrap_or("")) }

/// A 数据表's selection (`block`: its block's ref in a page; None for a table file): the rows as a
/// Markdown table, titled `书单 · 2 行`, with where they are, row ids as the CLI takes them (`r12`).
pub fn table_block(doc: &Doc, block: Option<&str>, p: &TablePick) -> Block { table_in(crate::l10n::lang(), doc, block, p) }
pub(crate) fn table_in(l: Lang, doc: &Doc, block: Option<&str>, p: &TablePick) -> Block {
    let n = p.rows.len();
    let rows = &p.rows[..n.min(PICK_MAX)];
    let grid: Vec<Vec<String>> = std::iter::once(p.header.clone()).chain(rows.iter().map(|(_, r)| r.iter().map(|c| cut(c, CELL_CHARS)).collect())).collect();
    let ids = rows.iter().map(|(id, _)| format!("r{id}")).collect::<Vec<_>>().join(if l == Lang::Zh { "、" } else { ", " });
    let title = if l == Lang::Zh { format!("{} · {n} 行", p.table) } else { format!("{} · {n} {}", p.table, if n == 1 { "row" } else { "rows" }) };
    let more = if n > rows.len() { say!(l, "\n（共 {} 行，这里只引用了前 {} 行）", "\n({} rows; only the first {} are quoted)", n, rows.len()) } else { String::new() };
    let table = fdl_core::table::csv::markdown_grid(&grid);
    let text = say!(l, "《{}》中数据表「{}」的这些行：\n\n{}{}\n位置：{} · 表「{}」· 行 {}", "These rows of the table “{}” in “{}”:\n\n{}{}\nLocation: {} · table “{}” · rows {}",
        doc.title, p.table, table.trim_end(), more, at(doc, block), p.table, ids);
    Block { title: Some(title), text }
}

/// A 画板's selection, as the context quotes it: each element's id, kind (`rectangle`, `text`…) and
/// words (a text's, a shape's label, a frame's name; empty when it has none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoardItem { pub id: String, pub kind: String, pub text: String }

/// A 画板's selection (`block`: its block's ref in a page; None for a board file): the elements'
/// words first, then each element by kind and id, titled `草图 · 3 个元素`.
pub fn board_block(doc: &Doc, block: Option<&str>, items: &[BoardItem]) -> Block { board_in(crate::l10n::lang(), doc, block, items) }
pub(crate) fn board_in(l: Lang, doc: &Doc, block: Option<&str>, items: &[BoardItem]) -> Block {
    let n = items.len();
    let shown = &items[..n.min(PICK_MAX)];
    let one_line = |s: &str| cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), CELL_CHARS);
    let words: Vec<String> = shown.iter().filter(|e| !e.text.trim().is_empty()).map(|e| cut(e.text.trim(), CELL_CHARS)).collect();
    let colon = if l == Lang::Zh { "：" } else { ": " };
    let list = shown.iter().map(|e| if e.text.trim().is_empty() { format!("- {} `{}`", e.kind, e.id) } else { format!("- {} `{}`{colon}{}", e.kind, e.id, one_line(&e.text)) }).collect::<Vec<_>>().join("\n");
    let title = if l == Lang::Zh { format!("{} · {n} 个元素", doc.title) } else { format!("{} · {n} {}", doc.title, if n == 1 { "element" } else { "elements" }) };
    let quote_words = if words.is_empty() { String::new() } else { format!("{}\n\n", quote(&words.join("\n\n"))) };
    let more = if n > shown.len() { say!(l, "\n（共 {} 个，这里只列了前 {} 个）", "\n({} in all; only the first {} are listed)", n, shown.len()) } else { String::new() };
    let ids = shown.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(if l == Lang::Zh { "、" } else { ", " });
    let text = say!(l, "《{}》画板中选中的这些元素：\n\n{}{}{}\n位置：{} · 元素 {}", "These elements of the board in “{}”:\n\n{}{}{}\nLocation: {} · elements {}",
        doc.title, quote_words, list, more, at(doc, block), ids);
    Block { title: Some(title), text }
}

/// The model context's first block: which document is open, under a label naming it.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn context_block(doc: Option<&Doc>) -> Block { context_in(crate::l10n::lang(), doc) }
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub(crate) fn context_in(l: Lang, doc: Option<&Doc>) -> Block {
    match doc {
        None => Block { title: Some("Quiet".into()), text: say!(l, "Quiet：没有打开文档", "Quiet: no document open") },
        Some(doc) => Block { title: Some(say!(l, "Quiet：{}", "Quiet: {}", doc.title)), text: say!(l, "正在 Quiet 里看《{}》\n文档（quiet CLI 路径）：{}", "Open in Quiet: “{}”\nDocument (quiet CLI path): {}", doc.title, doc.path) },
    }
}

/// One selection the context carries: its block for the host, a key that tells it from others
/// (where it is), and, for text, the selection to mark in the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage { pub key: String, pub block: Block, pub mark: Option<fdl_core::editor::core::Selection> }
