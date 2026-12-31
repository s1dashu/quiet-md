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
    /// 思维导图: a `.mindmap` file (MindMap JSON).
    MindMap,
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
            DocKind::MindMap => "mindmap",
            DocKind::Table => "sqlite",
        }
    }

    /// A library file's kind and whether it is Markdown, by its name, in any
    /// case (`LIBRARY_FILES`). `None`: not a library file (older builds
    /// skip `.excalidraw` the same way). By name only: `shown::ours` looks inside.
    pub fn of_name(name: &str) -> Option<(DocKind, bool)> { kind_of_name(name) }
}

/// A file name the store never writes, only lists: an `.html` page, an Obsidian `.base`, a `.pdf`, a code or
/// text file (`is_code_name`: its page is a code editor, which writes it itself: `text_file`).
pub fn read_only_name(name: &str) -> bool {
    is_code_name(name) || name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).is_some_and(|(_, e)| ["html", "htm", "base", "pdf"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A PDF by its file name: a page of its own in a folder, its bytes never read as text (#715).
pub fn is_pdf_name(name: &str) -> bool { name.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && e.eq_ignore_ascii_case("pdf")) }

/// Code and plain text (T68), by extension: listed in their folders under their whole name, never read by a
/// listing or as a document, not synced. Not here: what holds secrets by its name (`.pem`, `.key`), `.svg`
/// (a picture), and what is in `LIBRARY_FILES`. The packages declare them: run scripts/file-types.py after a change.
pub const CODE_EXTS: &[&str] = &[
    // text, data and settings
    "txt", "text", "log", "csv", "tsv", "json", "jsonc", "json5", "jsonl", "ndjson", "geojson", "webmanifest", "yaml", "yml", "toml", "ini", "cfg", "conf", "config", "properties", "plist", "strings", "xcconfig",
    "entitlements", "editorconfig", "lock", "diff", "patch", "rst", "adoc", "asciidoc", "org", "tex", "bib", "sty", "cls", "srt", "vtt", "ics", "vcf", "po", "pot", "xsd", "xsl", "xslt", "dtd", "wsdl", "rss", "atom", "opml",
    // the web
    "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "vue", "svelte", "astro", "css", "scss", "sass", "less", "styl", "pcss", "graphql", "gql", "hbs", "ejs", "pug", "haml", "liquid", "twig", "njk", "wxml", "wxss", "wxs", "ets",
    // languages
    "rs", "go", "py", "pyi", "pyw", "rb", "erb", "rake", "gemspec", "php", "java", "kt", "kts", "scala", "sbt", "groovy", "gradle", "clj", "cljs", "cljc", "edn", "swift", "m", "mm", "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx", "ino",
    "cs", "csx", "csproj", "sln", "fs", "fsi", "fsx", "fsproj", "vb", "vbproj", "xaml", "dart", "lua", "luau", "pl", "pm", "r", "rmd", "jl", "hs", "lhs", "elm", "purs", "ml", "mli", "ex", "exs", "eex", "heex", "erl", "hrl", "zig", "nim", "cr", "d", "pas", "f90", "f95",
    "f03", "for", "cob", "cbl", "lisp", "el", "scm", "rkt", "tcl", "hx", "gd", "gdshader", "sol", "move", "cairo", "vy", "typ", "coffee", "applescript", "asm", "s", "wat", "ll", "v", "sv", "vhd", "vhdl", "cu", "cuh", "metal", "glsl", "vert", "frag", "comp", "hlsl", "wgsl", "shader",
    // shells, builds, queries, infrastructure
    "sh", "bash", "zsh", "fish", "ksh", "nu", "ps1", "psm1", "psd1", "bat", "cmd", "awk", "sed", "vim", "mk", "mak", "cmake", "ninja", "bazel", "bzl", "nix", "tf", "hcl", "proto", "thrift", "avsc", "prisma", "sql", "cypher", "sparql", "dockerfile", "service", "desktop", "just", "http", "rest",
];

/// Code and text files known by their whole name, in any case.
const CODE_NAMES: &[&str] = &["makefile", "gnumakefile", "dockerfile", "containerfile", "justfile", "rakefile", "gemfile", "podfile", "brewfile", "fastfile", "appfile", "vagrantfile", "procfile", "jenkinsfile", "caddyfile", "pipfile", "cmakelists.txt",
    "build", "workspace", "license", "licence", "copying", "notice", "authors", "contributors", "changelog", "readme", "install", "todo", "version", "codeowners", "pkgbuild", "go.mod", "go.sum", "go.work"];

/// A code or plain text file by its name (`CODE_EXTS`, `CODE_NAMES`), where there is a code editor to open it: the desktop.
pub fn is_code_name(name: &str) -> bool {
    if cfg!(any(target_family = "wasm", target_os = "ios", target_os = "android")) || name.starts_with('.') || kind_of_name(name).is_some() { return false }
    CODE_NAMES.iter().any(|n| name.eq_ignore_ascii_case(n)) || name.rsplit_once('.').is_some_and(|(_, e)| CODE_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether a folder lists a file of this name: a document of any kind, or code (`is_code_name`). Sync, export
/// and import go by `kind_of_name` alone, so a code folder beside the notes is never sent anywhere.
pub fn is_listed_name(name: &str) -> bool { kind_of_name(name).is_some() || is_code_name(name) }

/// The files a folder lists, by extension in any case: their kind, and whether Markdown.
pub const LIBRARY_FILES: [(&str, DocKind, bool); 12] = [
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
    ("mindmap", DocKind::MindMap, false),
    ("sqlite", DocKind::Table, false),
];

/// A file's kind and whether it is Markdown, by its name (`DocKind::of_name`).
pub fn kind_of_name(name: &str) -> Option<(DocKind, bool)> {
    let ext = name.rsplit_once('.').filter(|(s, _)| !s.is_empty())?.1;
    LIBRARY_FILES.iter().find(|(e, ..)| e.eq_ignore_ascii_case(ext)).map(|&(_, k, md)| (k, md))
}

/// A PDF's page, and a code file's: the file as an attachment, which the app shows as its pages, or in its code
/// editor, over the pane where it can.
pub fn pdf_doc(title: &str, file: &std::path::Path) -> crate::model::Document {
    use crate::model::{Block, BlockKind, Document, FileBlock, FileView, RichText};
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let block = FileBlock { src_kind: "path".into(), src: file.to_string_lossy().into_owned(), name, view: FileView::Card };
    Document { title: RichText::plain(title), blocks: vec![Block::new(BlockKind::File(block), RichText::default())], ..Default::default() }
}
