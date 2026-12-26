//! What a library file holds, by its name: a document (DocxXML or Markdown; an HTML page and an
//! Obsidian Base, read only), a 画板, a 数据表 or a 电子表格. The one list the store, a folder's list and sync go by.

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
    /// 电子表格: a `.sheet` file (`sheet`), one `SheetBlock` as JSON.
    Sheet,
}

impl DocKind {
    pub fn is_doc(&self) -> bool { *self == DocKind::Doc }

    /// The file extension (a document's is `md` when it is Markdown).
    pub fn ext(self, markdown: bool) -> &'static str {
        match self {
            DocKind::Doc => if markdown { "md" } else { "xml" },
            DocKind::Board => "excalidraw",
            DocKind::Table => "sqlite",
            DocKind::Sheet => "sheet",
        }
    }

    /// A library file's kind and whether it is Markdown, by its name, in any
    /// case (`LIBRARY_FILES`). `None`: not a library file (older builds
    /// skip `.excalidraw` the same way). By name only: `shown::ours` looks inside.
    pub fn of_name(name: &str) -> Option<(DocKind, bool)> { kind_of_name(name) }
}

/// A file name nothing here writes, only reads: an `.html` page, an Obsidian `.base`.
pub fn read_only_name(name: &str) -> bool {
    name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).is_some_and(|(_, e)| ["html", "htm", "base"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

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
    ("excalidraw", DocKind::Board, false),
    ("sqlite", DocKind::Table, false),
    ("sheet", DocKind::Sheet, false),
];

/// A file's kind and whether it is Markdown, by its name (`DocKind::of_name`).
pub fn kind_of_name(name: &str) -> Option<(DocKind, bool)> {
    let ext = name.rsplit_once('.').filter(|(s, _)| !s.is_empty())?.1;
    LIBRARY_FILES.iter().find(|(e, ..)| e.eq_ignore_ascii_case(ext)).map(|&(_, k, md)| (k, md))
}
