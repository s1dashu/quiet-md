//! The web client's 数据表 files (webapp/packages/table): SQLite compiled to wasm (sqlite-wasm-rs)
//! runs `sqlite.rs` as the desktop does, its database files read from and written to the library's
//! own file system (`crate::vfs`: in the Worker, the OPFS copy the sync worker keeps). The file
//! goes on syncing as the file it is (cloud-sync.md: one more file of the folder), no new protocol.
//! A database's bytes are read when SQLite opens it and written back whole when it syncs them, so
//! the library sees one write per commit; journals and temporary files stay in memory (a commit is
//! all or nothing as `vfs::write` is). One thread, no other process: locks are no-ops.

use sqlite_wasm_rs::vfs::{
    AccessMode, LockLevel, OpenAccess, OpenOptions, OpenRequest, OpenedFile, SQLiteIoMethods, SQLiteVfs, SyncOptions, VfsError, VfsErrorCode,
    VfsFile, VfsResult, VfsStore, register_vfs,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A journal, WAL or temporary file: SQLite's own, never the library's.
fn scratch(name: &str) -> bool { name.ends_with("-journal") || name.ends_with("-wal") || name.ends_with("-shm") }

fn err(code: VfsErrorCode, e: impl std::fmt::Display) -> VfsError { VfsError::new(code, e.to_string().into()) }

pub struct File {
    /// The library path a database is written back to; None for SQLite's scratch files.
    path: Option<String>,
    data: Rc<RefCell<Vec<u8>>>,
    /// Written since the last sync.
    dirty: bool,
    read_only: bool,
}

impl File {
    fn flush(&mut self) -> VfsResult<()> {
        if !self.dirty { return Ok(()) }
        if let Some(p) = &self.path { crate::vfs::write(p, &*self.data.borrow()).map_err(|e| err(VfsErrorCode::IoWrite, e))?; }
        self.dirty = false;
        Ok(())
    }
    fn writable(&self) -> VfsResult<()> { if self.read_only { Err(err(VfsErrorCode::ReadOnly, "read-only")) } else { Ok(()) } }
}

impl VfsFile for File {
    fn read(&mut self, buf: &mut [u8], offset: u64) -> VfsResult<usize> {
        let d = self.data.borrow();
        let at = offset as usize;
        if at >= d.len() { return Ok(0) }
        let n = buf.len().min(d.len() - at);
        buf[..n].copy_from_slice(&d[at..at + n]);
        Ok(n)
    }
    fn write(&mut self, buf: &[u8], offset: u64) -> VfsResult<()> {
        self.writable()?;
        let mut d = self.data.borrow_mut();
        let (at, end) = (offset as usize, offset as usize + buf.len());
        if end > d.len() { d.resize(end, 0); }
        d[at..end].copy_from_slice(buf);
        self.dirty = true;
        Ok(())
    }
    fn truncate(&mut self, size: u64) -> VfsResult<()> {
        self.writable()?;
        let mut d = self.data.borrow_mut();
        if (size as usize) < d.len() { d.truncate(size as usize); self.dirty = true; }
        Ok(())
    }
    fn sync(&mut self, _: SyncOptions) -> VfsResult<()> { self.flush() }
    fn size(&self) -> VfsResult<u64> { Ok(self.data.borrow().len() as u64) }
    fn lock(&mut self, _: LockLevel) -> VfsResult<()> { Ok(()) }
    fn unlock(&mut self, _: LockLevel) -> VfsResult<()> { Ok(()) }
    fn check_reserved_lock(&self) -> VfsResult<bool> { Ok(false) }
}

/// SQLite's scratch files by name (a journal lives across a commit's opens), and the last error.
#[derive(Default)]
pub struct Data { scratch: RefCell<HashMap<String, Rc<RefCell<Vec<u8>>>>>, error: RefCell<Option<VfsError>> }

pub struct Store;

impl VfsStore for Store {
    type File = File;
    type AppData = Data;

    fn record_error(data: &Data, error: VfsError) { data.error.replace(Some(error)); }
    fn last_error(data: &Data) -> Option<VfsError> { data.error.borrow().clone() }

    fn open_file(data: &Data, request: OpenRequest<'_>) -> VfsResult<OpenedFile<File>> {
        let o = request.options;
        let read_only = o.access() == OpenAccess::ReadOnly;
        let Some(name) = request.filename.map(|f| f.path().to_string()) else {
            return Ok(OpenedFile { file: File { path: None, data: Rc::default(), dirty: false, read_only }, access: o.access() });
        };
        if scratch(&name) {
            let mut s = data.scratch.borrow_mut();
            let bytes = match s.get(&name) {
                Some(_) if o.exclusive() => return Err(err(VfsErrorCode::CantOpen, format!("{name} already exists"))),
                Some(b) => b.clone(),
                None if o.create() => s.entry(name).or_default().clone(),
                None => return Err(err(VfsErrorCode::CantOpen, format!("{name} not found"))),
            };
            return Ok(OpenedFile { file: File { path: None, data: bytes, dirty: false, read_only }, access: o.access() });
        }
        let (bytes, fresh) = match crate::vfs::read(&name) {
            Ok(_) if o.exclusive() => return Err(err(VfsErrorCode::CantOpen, format!("{name} already exists"))),
            Ok(b) => (b, false),
            Err(_) if o.create() => (vec![], true),
            Err(e) => return Err(err(VfsErrorCode::CantOpen, format!("{name}: {e}"))),
        };
        // A new database is made in the library at once (as a native open creates the file), empty until its first commit.
        if fresh && !read_only { crate::vfs::write(&name, []).map_err(|e| err(VfsErrorCode::CantOpen, e))?; }
        Ok(OpenedFile { file: File { path: Some(name), data: Rc::new(RefCell::new(bytes)), dirty: false, read_only }, access: o.access() })
    }

    fn close_file(data: &Data, name: Option<&str>, mut file: File, o: OpenOptions) -> VfsResult<()> {
        file.flush()?;
        if let Some(n) = name && o.delete_on_close() && scratch(n) {
            let mut s = data.scratch.borrow_mut();
            if s.get(n).is_some_and(|b| Rc::ptr_eq(b, &file.data)) { s.remove(n); }
        }
        Ok(())
    }

    fn access(data: &Data, name: &str, _: AccessMode) -> VfsResult<bool> {
        Ok(if scratch(name) { data.scratch.borrow().contains_key(name) } else { crate::vfs::metadata(name).is_ok_and(|m| m.is_file()) })
    }

    fn full_pathname(_: &Data, name: &str) -> VfsResult<String> { Ok(name.into()) }

    fn delete_file(data: &Data, name: &str, _: bool) -> VfsResult<()> {
        if scratch(name) { data.scratch.borrow_mut().remove(name); return Ok(()) }
        crate::vfs::remove_file(name).map_err(|e| err(VfsErrorCode::IoDelete, e))
    }
}

pub struct Io;
impl SQLiteIoMethods for Io { type Store = Store; }

pub struct Vfs;
impl SQLiteVfs<Io> for Vfs {
    type Os = sqlite_wasm_rs::WasmOsCallback;
    fn os(_: &Data) -> &Self::Os { &sqlite_wasm_rs::WasmOsCallback }
}

/// Make this SQLite's default file system, once, before the first file is opened.
pub fn install() {
    thread_local! { static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if DONE.with(|d| d.replace(true)) { return }
    // SAFETY: the registration lives as long as the module (leaked), Data matches Store's AppData,
    // and wasm32 has one thread.
    let reg = unsafe { register_vfs::<Io, Vfs>("quiet", Data::default(), true) };
    if let Ok(reg) = reg { reg.into_raw(); }
}
