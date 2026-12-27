//! What a library file holds, by its name: a document (DocxXML or Markdown; an HTML page, a PDF and an
//! Obsidian Base, read only), a 画板 or a 数据表. The one list the store, a folder's list and sync go by.

use serde::{Deserialize, Serialize};

/// What a library file holds. Whatever is not a document still lives in the
/// tree like one (index, folders, moves, 回收站); it has its own file format
/// and editor. The kind follows from the extension, the one place below.
#[derive(Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    #[default]
    Doc,
    /// 画板: a `.excalidraw` file (Excalidraw's own JSON).
    Board,
    /// 数据表: a `.sqlite` file (`table::sqlite`). Read and written by the
    /// table itself; the store only knows it as a page holding one 数据表 block.
    Table,
}

impl DocKind {
    pub fn is_doc(&self) -> bool { *self == DocKind::Doc }

    /// The file extension (a document's is `md` when it is Markdown).
    pub fn ext(self, markdown: bool) -> &'static str {
        match self {
            DocKind::Doc => if markdown { "md" } else { "xml" },
            DocKind::Board => "excalidraw",
            DocKind::Table => "sqlite",
        }
    }

    /// A library file's kind and whether it is Markdown, by its name, in any
    /// case (`LIBRARY_FILES`). `None`: not a library file (older builds
    /// skip `.excalidraw` the same way). By name only: `shown::ours` looks inside.
    pub fn of_name(name: &str) -> Option<(DocKind, bool)> { kind_of_name(name) }
}

/// A file name nothing here writes, only reads: an `.html` page, an Obsidian `.base`, a `.pdf`.
pub fn read_only_name(name: &str) -> bool {
    name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).is_some_and(|(_, e)| ["html", "htm", "base", "pdf"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A PDF by its file name: a page of its own in a folder, its bytes never read as text (#715).
pub fn is_pdf_name(name: &str) -> bool { name.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && e.eq_ignore_ascii_case("pdf")) }

/// The files a folder lists, by extension in any case: their kind, and whether Markdown.
pub const LIBRARY_FILES: [(&str, DocKind, bool); 11] = [
    ("xml", DocKind::Doc, false),
    ("md", DocKind::Doc, true), ("markdown", DocKind::Doc, true), ("mdown", DocKind::Doc, true),
    // MDX (Mintlify, Docusaurus, Nextra docs): Markdown whose JSX and `import` lines are kept as they are.
    ("mdx", DocKind::Doc, true),
    // An HTML page, read and never written (`html_page`, #438).
    ("html", DocKind::Doc, false), ("htm", DocKind::Doc, false),
    // An Obsidian Base: a folder's pages as a table, its views read and never written (`table::obsidian_base`, #498).
    ("base", DocKind::Doc, false),
    // A PDF, read and never written (`pdf_doc`, #715).
    ("pdf", DocKind::Doc, false),
    ("excalidraw", DocKind::Board, false),
    ("sqlite", DocKind::Table, false),
];

/// A file's kind and whether it is Markdown, by its name (`DocKind::of_name`).
pub fn kind_of_name(name: &str) -> Option<(DocKind, bool)> {
    let ext = name.rsplit_once('.').filter(|(s, _)| !s.is_empty())?.1;
    LIBRARY_FILES.iter().find(|(e, ..)| e.eq_ignore_ascii_case(ext)).map(|&(_, k, md)| (k, md))
}

/// A PDF's page: the file as an attachment, which the app shows as its pages over the pane where it can read them.
pub fn pdf_doc(title: &str, file: &std::path::Path) -> crate::model::Document {
    use crate::model::{Block, BlockKind, Document, FileBlock, FileView, RichText};
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let block = FileBlock { src_kind: "path".into(), src: file.to_string_lossy().into_owned(), name, view: FileView::Card };
    Document { title: RichText::plain(title), blocks: vec![Block::new(BlockKind::File(block), RichText::default())], ..Default::default() }
}
