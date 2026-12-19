//! No 多维表格 in the browser: `engine_tables.rs`'s face, doing nothing.

use super::*;
use std::cell::RefCell;
use std::path::Path;

/// Not in the browser.
#[derive(Clone, Copy)]
pub struct TableSync<'a>(std::marker::PhantomData<&'a ()>);

pub(super) type Done = RefCell<BTreeSet<String>>;

#[derive(Default)]
pub(super) struct DocTables { _none: () } // a field, so the engine builds it as it does the real one (`default()`)

pub(super) fn doc_tables(_: &TableSync) -> Result<DocTables> { Ok(DocTables::default()) }

impl DocTables {
    pub(super) fn block(&self, _: &crate::table::TableRef) -> Option<Block> { None }
    pub(super) fn saw(&mut self, _: &Document) {}
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(_: &TableSync, _: Option<&dyn LocalAssets>, _: &str, _: Option<&Document>, _: &mut DocState, _: &Done, _: &mut TableTally, _: &mut Vec<String>) -> Result<(DocTables, bool)> { Ok((DocTables::default(), false)) }
#[allow(clippy::too_many_arguments)]
pub(super) fn lift(_: &TableSync, _: Option<&dyn LocalAssets>, _: &mut Document, _: &mut DocTables, _: bool, _: &Done, _: &mut TableTally, _: &mut Vec<String>) -> Result<()> { Ok(()) }
pub(super) fn sync_rest(_: &TableSync, _: Option<&dyn LocalAssets>, _: &Done, _: &mut TableTally, _: &mut Vec<String>) -> Result<()> { Ok(()) }
pub(super) fn sync_app(_: &TableSync, _: Option<&dyn LocalAssets>, _: &Path, _: &str, _: &Done, _: &mut TableTally) -> Result<bool> { Ok(false) }
pub(super) fn pull_node(_: &TableSync, _: Option<&dyn LocalAssets>, _: &dyn Pages, _: &Node, _: &str, _: &Done, _: &mut TableTally) -> Result<Option<String>> { Ok(None) }
#[allow(clippy::too_many_arguments)]
pub(super) fn push_page(_: &TableSync, _: Option<&dyn LocalAssets>, _: &dyn Pages, _: &Parent, _: &Page, _: &Path, _: &str, _: &Done, _: &mut TableTally) -> Result<Node> { Err(Error::Other("no 多维表格 here".into())) }
