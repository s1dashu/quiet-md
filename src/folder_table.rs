//! 文件夹表 (`显示 › 表格`): a folder page as a 数据表 of its pages, a column per property
//! (`fdl_core::table::folder`). The table is the 数据表's own view over a `BaseState` whose rows
//! are the folder's pages; what only the library can do (a new page, a rename, the trash) goes to
//! the window as `FolderTableAsk::Ops` and goes the way the sidebar's own gestures go.

use crate::table::{BaseState, FolderEvent, TableEvent, TableRef, TableView};
use fdl_core::table::folder::Change;
use gpui::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder tables open, by folder page: an entity of its own, the window drawing the one in front.
#[derive(Default)]
pub(crate) struct FolderTables { open: HashMap<String, Open> }

struct Open {
    dir: PathBuf,
    view: Entity<TableView>,
    /// Rows deleted, their pages in the 回收站 by id: an undo that puts a row back brings its page back.
    trashed: HashMap<u64, String>,
    _subs: Vec<Subscription>,
}

/// What a folder table asks the window.
pub(crate) enum FolderTableAsk {
    /// Its 显示 settings changed (the folder's look keeps them).
    Views(String, String),
    /// New, renamed and deleted rows of folder page `folder`: pages to make, rename and put in the trash.
    Ops { folder: String, state: Entity<BaseState>, ops: Vec<Change> },
    /// A row's page, file `path` of folder page `folder`, opened.
    OpenPage { folder: String, path: PathBuf },
    Toast(&'static str),
}

impl EventEmitter<FolderTableAsk> for FolderTables {}

impl FolderTables {
    /// A table has the keyboard: ⌘Z is its own (its cells, a column taken out of every page).
    pub(crate) fn focused(&self, window: &Window, cx: &App) -> bool {
        self.open.values().any(|o| o.view.read(cx).focus.contains_focused(window, cx))
    }

    /// Folder page `folder` (on disk at `dir`) as a table: its view, made the first time (a frame
    /// later: it needs the window), with the 显示 settings `views` the folder keeps.
    pub(crate) fn body(&mut self, folder: &str, dir: Option<PathBuf>, views: Option<String>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.open.get(folder).filter(|o| Some(&o.dir) == dir.as_ref()) {
            Some(o) => div().flex_1().min_h_0().flex().flex_col().child(o.view.clone()).into_any_element(),
            None => {
                let f = folder.to_string();
                if let Some(dir) = dir { cx.defer_in(window, move |t, window, cx| { t.make(&f, dir, views, window, cx); cx.notify(); }); }
                div().flex_1().into_any_element()
            }
        }
    }

    fn make(&mut self, folder: &str, dir: PathBuf, views: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.get(folder).is_some_and(|o| o.dir == dir) { return }
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let state = BaseState::open_folder(&dir, &name, views, None, cx);
        let view = cx.new(|cx| TableView::new(state.clone(), &TableRef::new(""), true, true, window, cx));
        let (f1, f2) = (folder.to_string(), folder.to_string());
        let subs = vec![
            cx.subscribe(&state, move |_, state, ev: &FolderEvent, cx| match ev {
                FolderEvent::Views(j) => cx.emit(FolderTableAsk::Views(f1.clone(), j.clone())),
                FolderEvent::Ops(ops) => cx.emit(FolderTableAsk::Ops { folder: f1.clone(), state, ops: ops.clone() }),
            }),
            cx.subscribe(&view, move |_, _, ev: &TableEvent, cx| match ev {
                TableEvent::OpenPage(path) => cx.emit(FolderTableAsk::OpenPage { folder: f2.clone(), path: path.clone() }),
                TableEvent::Toast(msg) => cx.emit(FolderTableAsk::Toast(msg)),
                _ => {}
            }),
        ];
        self.open.insert(folder.to_string(), Open { dir, view, trashed: HashMap::new(), _subs: subs });
    }

    /// The page row `rec` of `folder`'s table was, when deleting it put that page in the 回收站.
    pub(crate) fn trashed(&self, folder: &str, rec: u64) -> Option<String> { self.open.get(folder)?.trashed.get(&rec).cloned() }
    /// Row `rec`'s page is back (an undo): it is forgotten.
    pub(crate) fn untrash(&mut self, folder: &str, rec: u64) -> Option<String> { self.open.get_mut(folder)?.trashed.remove(&rec) }
    /// Row `rec`'s page `id` went to the 回收站.
    pub(crate) fn trash(&mut self, folder: &str, rec: u64, id: String) { if let Some(o) = self.open.get_mut(folder) { o.trashed.insert(rec, id); } }
}

/// The file name of `path`, as a table row names its page.
pub(crate) fn file_name(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
