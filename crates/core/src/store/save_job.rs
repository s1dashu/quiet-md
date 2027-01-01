//! An editor's save written off the window's thread. Serializing and writing a big page takes tens
//! of milliseconds (a million characters: 12 ms to serialize, 7 to write and sync, 4 to read it
//! back twice, 85 to keep the text it replaces in the object store), which typing feels.
//!
//! Three hops. The window's thread hands over what the save needs ([`Store::save_job`]: how to
//! make a copy of the page, what its file held when last read or written, where its versions go);
//! another thread makes the copy and finds what in it is to be looked up in the library
//! ([`SaveJob::prepare`]: its 数据表, the pages it mentions), which the window's thread looks up
//! ([`Store::save_job_ready`]: a few ids); another thread puts the page in the form its file takes,
//! reads, serializes, writes and keeps the text it replaces as a version, under the library's lock
//! ([`SaveJob::run`]); the window's thread takes the result back ([`Store::save_done`]: the index,
//! the baseline, the title's file name). Nothing walks or copies the page on the window's thread:
//! between two saves of steady typing its core is clocked down and its caches are cold, and there a
//! copy of a million characters took 16 ms, a walk of it 5.
//!
//! A DocxXML page of a library in folders goes this way, and a Markdown page of one once this
//! library wrote its file itself, or one opened with a prepared baseline (`ReadsAs`): whether a save changes the text
//! at all is then a comparison, not a parse of the file (`Store::wrote_last`, `Store::reads_as`). A
//! first save before that comparison is ready, one
//! with 评论 (their sidecar), one whose pictures are to be copied beside it, a 本机文件, a page
//! with a 数据表 to bring up to date, the old layout, and anything [`SaveJob::run`] finds not as it
//! was (changed outside, moved, gone) are saved on the window's thread as before
//! (`save_editor_naming_later_since`), which merges a change made outside.
use super::*;

/// What writing one page needs, taken on the window's thread (`Store::save_job`).
pub struct SaveJob {
    id: String,
    file: PathBuf,
    /// Makes the copy of the page (`prepare`).
    make: Option<Box<dyn FnOnce() -> Option<Document> + Send>>,
    /// The page as the editor has it (handed back as it is: `Written::take_doc`), what the lists
    /// take from it, and what in it is to be looked up first.
    doc: Option<Document>,
    row: Option<SavedRow>,
    found: Found,
    /// The library folders holding it, innermost first: its pictures and files in them are written relative (`portable_sources`).
    tops: Vec<PathBuf>,
    /// Its folder, and where each page it mentions is (`links_to_paths`).
    dir: String,
    links: HashMap<String, String>,
    /// What the file held when the editor last read or wrote it (`Store::loaded`).
    base: Option<String>,
    root: PathBuf,
    stamp: Option<Box<Stamp>>,
    /// `.quiet/format.json`, and the layouts this library was opened as (`begin_write`'s checks).
    format: (PathBuf, bool, bool),
    noting: Option<PathBuf>,
    history: Option<Keep>,
    /// A Markdown page: what its text is written with (`markdown_text`).
    md: Option<MdJob>,
}

/// A Markdown page's `MdWrite`, owned: the library, its file, the copies made beside it, its folder
/// (which mentions are relative to) and where each page it mentions is (`Store::save_job_ready`).
struct MdJob { top: PathBuf, path: PathBuf, copied: Option<HashMap<PathBuf, String>>, mentions: HashMap<String, String>, reads_as: Option<std::sync::Arc<String>> }

/// A steady-state body edit changes just the modification time. Check the same
/// disk snapshots as begin_write under the worker's lock, leaving all other cases
/// (including a concurrent library change) to the regular save_done path.
struct Stamp {
    before: Meta, title: String, writes: u64, clock: u64, me: Device, merged: meta::Merged,
    key: String, seen: Option<meta::Seen>, modified: u64, inode: Option<crate::file_ids::FileId>,
}

impl Stamp {
    fn finish(&mut self, job: &SaveJob, title: &str, md: Option<&MarkdownMeta>) -> bool {
        let mut after = self.before.clone();
        if !title.is_empty() && self.title != title { return false }
        let Some(md) = md else { return false };
        md.clone().put(&mut after);
        // local_file_for can canonicalize a virtual drive. Resolve it here, not when taking the job.
        if after != self.before || !meta::still(&local_file_for(&job.root, &self.key), &self.seen) { return false }
        if meta::prepare_commit(&job.root, &self.me, &mut self.merged, &mut vec![]) { return false }
        self.modified = now();
        if self.modified != self.before.modified {
            let changes = vec![(job.id.clone(), "modified".into(), self.modified.into())];
            let clock = std::cell::Cell::new(self.clock);
            if meta::commit_refreshed(&job.root, &self.me, &clock, &mut self.merged, changes).is_err() { return false }
        }
        self.inode = crate::vfs::metadata(&job.file).ok().and_then(|m| crate::file_ids::of(&job.file, &m));
        true
    }
}

/// Where the text a save replaces is kept, and whether it was this library's own last save.
struct Keep { quiet_dir: PathBuf, top: PathBuf, recording: bool, previous_rel: Option<String>, limit: u32, ours: bool }

/// What `SaveJob::run` did, for `Store::save_done`.
pub struct Written { id: String, title: String, outcome: Outcome, row: Option<SavedRow>, doc: Option<Document>, md: Option<MarkdownMeta> }

/// What a page holds that its save must look up in the library first: its 数据表 (a moved one's
/// reference is brought up to date on the window's thread) and the pages it mentions (written as paths).
#[derive(Default)]
struct Found { tables: Vec<crate::table_model::TableRef>, links: HashSet<String>, comments: bool }

impl Found {
    fn of(doc: &Document) -> Self {
        let mut f = Found::default();
        doc.for_each_block(|b| if let crate::model::BlockKind::DataTable(t) = &b.kind { f.tables.push(t.clone()) });
        layout::each_inline_ref(doc, &mut |i| if let Some(l) = i.doc_link() { f.links.insert(l.id.clone()); });
        f.comments = !doc.comments.is_empty();
        f
    }
}

/// What the lists take from the page saved, worked out on the job's thread too.
pub struct SavedRow {
    pub title: String,
    pub icon: Option<String>,
    pub body: String,
    pub reminders: Vec<crate::model::InlineReminder>,
    pub links: Vec<crate::model::DocLink>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
}

impl SavedRow {
    pub fn of(doc: &Document) -> Self {
        SavedRow { title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text(), reminders: doc.reminders(), links: doc.page_links(), tags: doc.tags(), aliases: doc.aliases() }
    }
}

enum Outcome {
    /// `xml` is on disk.
    Wrote { xml: String, warnings: Vec<String>, stamp: Option<Box<Stamp>> },
    /// A Markdown page read from elsewhere that the save doesn't change (`ReadsAs`): its file left alone.
    Same,
    /// Not as it was when handed over: saved on the window's thread instead.
    Again,
    Failed(anyhow::Error),
}

impl SaveJob {
    pub fn id(&self) -> &str { &self.id }

    /// The first hop, on any thread: the copy made, what the lists take from it, and what in it
    /// is to be looked up (`Store::save_job_ready`).
    pub fn prepare(&mut self) {
        let Some(make) = self.make.take() else { return };
        self.doc = make();
        if self.doc.is_some() && self.md.is_none() { self.tops = Store::library_tops_at(&self.root, &self.file); }
        if let Some(d) = &self.doc { self.row = Some(SavedRow::of(d)); self.found = Found::of(d); }
    }

    /// The last hop, on any thread: read, serialize, write. One job of a page at a time: the next
    /// is taken once this one's result is back (`save_done`), so the baseline it checks is current.
    pub fn run(mut self) -> Written {
        self.prepare();
        let title = self.row.as_ref().map(|r| r.title.trim().to_string()).unwrap_or_default();
        let md = self.md.as_ref().and(self.doc.as_ref()).map(|d| MarkdownMeta::of(&d.blocks));
        let stamp = self.stamp.take();
        let outcome = match &self.doc { Some(doc) => self.write(doc, &title, md.as_ref(), stamp), None => Outcome::Again };
        Written { id: self.id, title, outcome, row: self.row, doc: self.doc, md }
    }

    fn write(&self, doc: &Document, title: &str, md: Option<&MarkdownMeta>, stamp: Option<Box<Stamp>>) -> Outcome {
        let mut held = match lock_file(&lock_path_at(&self.root)) { Ok(f) => vec![f], Err(e) => return Outcome::Failed(e) };
        if !self.format.1 {
            match lock_file(&self.root.join(INTERNAL).join(".lock")) { Ok(f) => held.push(f), Err(e) => return Outcome::Failed(e) }
        }
        let _lock = WriteLock(held, self.noting.clone());
        // As `begin_write`: a library a newer Quiet changed meanwhile isn't written to here.
        let (format, v5, v6) = &self.format;
        let Some(marker) = crate::vfs::read(format).ok().and_then(|b| serde_json::from_slice::<FormatMarker>(&b).ok()) else { return Outcome::Again };
        if marker.format > FORMAT || (!v5 && marker.format >= 5) || (!v6 && marker.format >= 6) { return Outcome::Again }
        // Moved or gone meanwhile (a rename, the 回收站): saved where it is now, or not at all.
        // Looking for a link stats even ordinary files. Do it under the worker's lock (#956).
        let Ok(file) = links::contents(&self.file) else { return Outcome::Again };
        let stamp = stamp.filter(|_| file == self.file);
        let Ok(disk) = crate::vfs::read_to_string(&file) else { return Outcome::Again };
        // Changed outside since it was read: the window's thread merges the two.
        if self.base.as_ref().is_some_and(|b| *b != disk) { return Outcome::Again }
        // (an empty DocxXML file is a writer between truncating and writing: not written over here)
        if disk.trim().is_empty() { return Outcome::Again }
        // As its file takes it (`serialize_with_copies`, `write_doc_against`), on a copy of its own.
        let plain = self.md.is_some() || self.links.is_empty() && doc.comments.is_empty() && portable_sources_in(&self.tops, doc).is_none();
        let xml = if let Some(m) = &self.md {
            let mention = |to: &str| m.mentions.get(to).cloned();
            let (text, files) = markdown_text(doc, Some(&disk), &MdWrite { relocating: false, top: &m.top, file: &m.path, base: None, name: None, copied: m.copied.as_ref(), mentions: Some(&mention) });
            // pictures to copy beside it first (an Obsidian vault's attachment folder): the window's thread
            if !files.is_empty() { return Outcome::Again }
            // as the file read writes itself: unchanged, its formatting the user's (`write_doc_against`)
            if disk != text && m.reads_as.as_ref().is_some_and(|r| **r == text) { return Outcome::Same }
            text
        } else if plain { docxml::serialize(doc) } else {
            let mut doc = doc.clone();
            if !doc.comments.is_empty() { crate::comments::refresh_quotes(&mut doc); }
            let mut doc = portable_sources_in(&self.tops, &doc).unwrap_or(doc);
            if !self.links.is_empty() { links_to_paths_by(&self.dir, &mut doc, &|id| self.links.get(id).cloned()); }
            docxml::serialize(&doc)
        };
        let mut warnings = vec![];
        if disk != xml {
            match crate::disk::write_if_current(&file, xml.as_bytes(), true, Flush::Full, &disk) {
                Ok(true) => {}
                Ok(false) => return Outcome::Again,
                Err(e) => return Outcome::Failed(e),
            }
            // As `write_doc_against`: best-effort, never failing the save.
            // The user may have disabled and cleared history while this job waited for the lock.
            if let Some(k) = &self.history && (!k.recording || crate::objects::recording(&k.top)) {
                let ours = k.ours;
                if k.recording {
                    if ours { crate::objects::keep(&k.top, disk.as_bytes()) }
                    else if let Some(rel) = &k.previous_rel {
                        let o = Store::objects_at(&k.top, &k.quiet_dir);
                        record_previous_in(&o, &k.top, rel, disk.as_bytes(), true);
                    }
                } else if let Err(e) = crate::versions::snapshot(&k.quiet_dir, &self.id, if self.md.is_some() { "md" } else { "xml" }, &disk, crate::time::now_ms(), k.limit, !ours) {
                    warnings.push(format!("保存版本历史失败：{e}"));
                }
            }
        }
        let stamp = stamp.and_then(|mut st| st.finish(self, title, md).then_some(st));
        Outcome::Wrote { xml, warnings, stamp }
    }
}

impl Written {
    /// Whether the background write also checked and recorded the modification time.
    pub fn indexed_on_worker(&self) -> bool { matches!(self.outcome, Outcome::Wrote { stamp: Some(_), .. }) }
    pub fn id(&self) -> &str { &self.id }
    /// The copy of the page the job wrote, as the editor had it: what the next copy can start from.
    pub fn take_doc(&mut self) -> Option<Document> { self.doc.take() }
    /// What the lists take from the page saved.
    pub fn take_row(&mut self) -> Option<SavedRow> { self.row.take() }
}

impl Store {
    /// The save of the page `make` makes a copy of, as a job for other threads, or None when it
    /// is saved on this one as before (see the module). Until `save_done` (or a `save_job_ready`
    /// that says no), the page's file is the job's: `refresh_external` doesn't take what it
    /// writes for a change made outside.
    pub fn save_job(&mut self, id: &str, make: impl FnOnce() -> Option<Document> + Send + 'static) -> Option<SaveJob> {
        if self.flat || self.batch.lock.is_some() || self.kind(id) != DocKind::Doc { return None }
        let markdown = self.is_markdown(id);
        // (a Markdown page: once this library wrote it, and without 评论: see the module)
        let ours = self.written.borrow().get(id) == Some(&true);
        let reads_as = (markdown && !ours).then(|| self.loaded.borrow().get(id).and_then(|l| self.reads_as(id, l))).flatten();
        if markdown && ((!ours && reads_as.is_none()) || self.comment_seen.borrow().get(id).is_some_and(|c| !c.is_empty())) { return None }
        let m = self.index.get(id)?;
        if m.local() || m.read_only_file() || self.ensure_unlocked(id).is_err() { return None }
        // (what another copy changed in the library meanwhile is read once the job is back: `save_done`)
        let file = self.path(id);
        let base = self.loaded.borrow().get(id).cloned();
        // The first write enables object recording. Capture the mode only after that.
        let noting = self.noting();
        let (keeps, limit) = self.history_setting();
        let history = keeps.then(|| {
            let recording = self.recording();
            let ours = base.is_some() && ours;
            let previous_rel = if recording && !ours && crate::objects::wanted() { self.rel_of(id) } else { None };
            Keep { quiet_dir: self.history_base(), top: self.top_dir.clone(), recording, previous_rel, limit, ours }
        });
        let stamp = if markdown && self.v6 { self.save_stamp(id, m) } else { None };
        *self.saving.borrow_mut().entry(id.to_string()).or_default() += 1;
        Some(SaveJob {
            id: id.to_string(), file, make: Some(Box::new(make)), doc: None, row: None, found: Found::default(), tops: vec![], dir: self.doc_dir(id), links: HashMap::new(),
            base, root: self.top_dir.clone(), stamp, format: (self.internal().join("format.json"), self.v5, self.v6), noting, history,
            md: markdown.then(|| MdJob { top: self.top_dir.clone(), path: self.path(id), copied: self.copied.borrow().get(id).cloned(), mentions: HashMap::new(), reads_as }),
        })
    }

    fn save_stamp(&self, id: &str, m: &Meta) -> Option<Box<Stamp>> {
        let merged = self.merged.borrow();
        // Bound the cost of snapshotting on the window thread.
        if merged.items.len() > 256 || merged.get(id, "path")?.as_str()? != m.rel { return None }
        let synced = self.synced.borrow();
        let s = synced.as_ref()?;
        if s.read != merged.read || !s.absent.is_empty() || s.index != self.index || s.foreign != self.foreign || s.trash != self.trash { return None }
        // A fresh listing can have read the device index without writing it.
        // Prove the whole in-memory round trip is exact before letting a body
        // edit commit just "modified". Leave any normalization to save_meta.
        if s.whole && (self.index.len() + self.foreign.len() > 256 || self.meta_now() != *self.seen.borrow()) { return None }
        if self.seen.borrow().get(id)?.get("modified")?.as_u64()? != m.modified { return None }
        let title = self.markdown_title(id);
        Some(Box::new(Stamp { before: m.clone(), title, writes: self.writes.get(), clock: self.clock.get(),
            me: self.me.clone(), merged: merged.clone(), key: self.key.clone(), seen: s.local.clone(), modified: 0, inode: None }))
    }

    fn accept_stamp(&mut self, id: &str, st: Stamp) -> Option<Meta> {
        if self.batch.lock.is_some() || self.writes.get() != st.writes || self.clock.get() != st.clock || self.index.get(id)? != &st.before
            || self.merged.get_mut().read != st.merged.read { return None }
        let s = self.synced.get_mut().as_mut()?;
        if s.read != st.merged.read || s.local != st.seen || s.index.get(id)? != &st.before { return None }
        self.seen.get_mut().get_mut(id)?.insert("modified".into(), st.modified.into());
        self.writes.set(st.writes + 1);
        self.clock.set(st.clock.max(st.merged.max));
        *self.merged.get_mut() = st.merged;
        s.index.get_mut(id)?.modified = st.modified;
        let m = self.index.get_mut(id)?;
        m.modified = st.modified;
        if let Some(f) = st.inode {
            self.inodes.insert(id.into(), crate::file_ids::Seen { path: m.rel.clone(), id: f });
            self.inodes_due.set(true);
        }
        Some(m.clone())
    }

    /// Between the hops (`SaveJob::prepare`, `SaveJob::run`): where the pages it mentions are, and
    /// whether its 数据表 are where it says. False when it is saved here instead (a copy not made,
    /// a 数据表 reference to bring up to date, as the file is written: `serialize_with_copies`).
    pub fn save_job_ready(&mut self, job: &mut SaveJob) -> bool {
        let ready = job.doc.is_some() && !job.found.tables.iter().any(|t| self.updated_table_ref(t).is_some()) && !(job.md.is_some() && job.found.comments);
        if ready && let Some(md) = &mut job.md {
            md.mentions = self.mention_paths(&job.id, &job.found.links);
        } else if ready { job.links = job.found.links.iter().filter_map(|l| Some((l.clone(), self.link_path(l)?))).collect(); }
        else { self.job_gone(&job.id); }
        ready
    }

    fn job_gone(&self, id: &str) { let mut s = self.saving.borrow_mut(); if let Some(n) = s.get_mut(id) { *n -= 1; if *n == 0 { s.remove(id); } } }

    /// A job's result taken back: what `save_editor_naming_later_since` returns (the page's
    /// metadata, whether its file name is due to follow its title), or None when the job left it
    /// to this thread (`save_editor_naming_later_since` then).
    pub fn save_done(&mut self, w: Written) -> Result<Option<(Meta, bool)>> {
        let id = w.id.as_str();
        self.job_gone(id);
        let (xml, warnings, stamp) = match w.outcome {
            Outcome::Again => return Ok(None),
            Outcome::Failed(e) => return Err(e),
            Outcome::Wrote { xml, warnings, stamp } => (Some(xml), warnings, stamp),
            Outcome::Same => (None, vec![], None),
        };
        let (m, due) = if let Some(m) = stamp.and_then(|st| self.accept_stamp(id, *st)) {
            self.warnings.extend(warnings);
            (m, false)
        } else {
            let _lock = self.begin_write()?;
            self.warnings.extend(warnings);
            // As `write_doc_against` under `save_editor_naming_later`: a move the title asks for is left to `follow_name`.
            // (a Markdown page is named by its file: renamed when its title isn't the file's name, never to nothing)
            let named = self.named_by_file(id);
            let renamed = named || self.parsed.get(id).is_some_and(|p| p.2.title != w.title);
            let changed = !named || (w.title != self.markdown_title(id) && !w.title.is_empty());
            let due = changed && self.title_moves(id, &w.title, renamed);
            if changed && !due && let Err(e) = self.follow_title(id, &w.title, renamed) { self.warnings.push(format!("未能按标题重命名文件：{e}")); }
            let m = self.index.get_mut(id).ok_or_else(|| anyhow::anyhow!("文档不存在"))?;
            m.modified = now();
            if let Some(md) = w.md { md.put(m) }
            let m = m.clone();
            self.save_index()?;
            if xml.is_some() { self.note_file(id); }
            (m, due)
        };
        // left alone, as the window's save leaves a page it doesn't change: the text it read stays the baseline
        let Some(xml) = xml else { self.written.borrow_mut().remove(id); return Ok(Some((m, due))) };
        self.parsed.remove(id);
        self.reads_as_gone(id);
        self.loaded.borrow_mut().insert(id.to_string(), xml);
        self.written.borrow_mut().insert(id.to_string(), true);
        Ok(Some((m, due)))
    }

    /// Whether a job (`save_job`) is writing `id` now.
    pub fn saving(&self, id: &str) -> bool { self.saving.borrow().contains_key(id) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(name: &str) -> (crate::vfs::TestDir, Store) {
        let d = crate::vfs::TestDir::new(&format!("fdl-test-savejob-{name}"));
        let s = Store::open_at(d.to_path_buf()).unwrap();
        (d, s)
    }

    fn page(title: &str, text: &str) -> Document {
        let mut d = Document { title: crate::model::RichText::plain(title), ..Default::default() };
        d.blocks[0].text = crate::model::RichText::plain(text);
        d
    }

    /// `d`'s save as the window takes it through: made and looked through on another thread,
    /// looked up here, then written on another thread (`Written`, for `save_done`).
    fn through(s: &mut Store, id: &str, d: Document) -> Written {
        let mut job = s.save_job(id, move || Some(d)).expect("a DocxXML page goes off the thread");
        assert!(s.saving(id));
        let mut job = std::thread::spawn(move || { job.prepare(); job }).join().unwrap();
        assert!(s.save_job_ready(&mut job));
        std::thread::spawn(move || job.run()).join().unwrap()
    }

    /// Off the window's thread the file is what the window's own save writes, byte for byte
    /// (every block kind: all-blocks.xml; a mention, written as a path), and the history and
    /// baseline follow as they do.
    #[test]
    fn a_job_writes_what_the_window_would() {
        let fixture = crate::vfs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/all-blocks.xml")).unwrap();
        let mut all = docxml::parse(&fixture).unwrap();
        assert!(docxml::serialize(&all) == fixture, "all-blocks.xml round-trips byte for byte");
        let (_a, mut a) = lib("same-a");
        let (_b, mut b) = lib("same-b");
        let (ia, ib) = (a.create_from(&page("Same", "one")).unwrap(), b.create_from(&page("Same", "one")).unwrap());
        // a mention of another page, as the editor has it (by id)
        let ta = a.create_from(&page("Other", "x")).unwrap();
        let tb = b.create_from_in(&page("Other", "x"), None).unwrap();
        let mention = |to: &str| {
            let mut b = crate::model::Block::text("见 ");
            b.text.push("\u{fffc}", crate::model::Marks { inline: Some(docxml::to_inline(crate::model::InlineKind::DocLink(crate::model::InlineDocLink { id: to.into(), title: "Other".into() }))), ..Default::default() });
            b
        };
        a.load_for_edit(&ia, false).unwrap();
        b.load_for_edit(&ib, false).unwrap();
        all.blocks.push(mention(&ta));
        let (_, due_a) = a.save_editor_naming_later(&ia, &all).unwrap();
        all.blocks.pop();
        all.blocks.push(mention(&tb));
        let w = through(&mut b, &ib, all.clone());
        let (_, due) = b.save_done(w).unwrap().expect("written");
        assert!(due == due_a && !b.saving(&ib));
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&ia)).unwrap(), crate::vfs::read_to_string(b.path(&ib)).unwrap());
        assert!(fa == fb, "the same bytes as the window's save");
        assert!(fb.contains("Other.xml"), "the mention written as a path");
        assert!(b.refresh_external(&ib).unwrap().is_none(), "its own write is no change made outside");
        // the title's file name is left to `follow_name`, as the window's save leaves it
        let w = through(&mut b, &ib, page("Renamed", "two"));
        let (_, due) = b.save_done(w).unwrap().unwrap();
        assert!(due);
        assert_eq!(a.versions(&ia).len(), b.versions(&ib).len(), "versions kept as the window's save keeps them");
    }

    /// While a job writes, the file holding its text is not taken for a change made outside.
    #[test]
    fn its_own_write_is_never_a_change_from_outside() {
        let (_d, mut s) = lib("ours");
        let id = s.create_from(&page("Ours", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let w = through(&mut s, &id, page("Ours", "two"));
        // written, not yet taken back: the window's look at the disk passes it by
        assert!(s.refresh_external(&id).unwrap().is_none());
        s.save_done(w).unwrap().unwrap();
        assert!(s.refresh_external(&id).unwrap().is_none());
        // a change made outside after it is taken in
        crate::vfs::write(s.path(&id), docxml::serialize(&page("Ours", "three"))).unwrap();
        assert_eq!(s.refresh_external(&id).unwrap().unwrap().blocks[0].text.text, "three");
    }

    /// A change made outside while a job waited: nothing written over, the window's thread saves (and merges).
    #[test]
    fn a_change_from_outside_meanwhile_goes_back_to_the_window() {
        let (_d, mut s) = lib("outside");
        let id = s.create_from(&page("Out", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let job = s.save_job(&id, || Some(page("Out", "mine"))).unwrap();
        let theirs = docxml::serialize(&page("Out", "theirs"));
        crate::vfs::write(s.path(&id), &theirs).unwrap();
        assert!(s.save_done(job.run()).unwrap().is_none(), "left to the window's thread");
        assert_eq!(crate::vfs::read_to_string(s.path(&id)).unwrap(), theirs);
        assert!(!s.saving(&id));
        // gone meanwhile (the 回收站, a move): the same
        let job = s.save_job(&id, || Some(page("Out", "mine"))).unwrap();
        crate::vfs::remove_file(s.path(&id)).unwrap();
        assert!(s.save_done(job.run()).unwrap().is_none());
        // no copy made: the same, nothing written
        crate::vfs::write(s.path(&id), &theirs).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let mut job = s.save_job(&id, || None).unwrap();
        job.prepare();
        assert!(!s.save_job_ready(&mut job) && !s.saving(&id));
        assert_eq!(crate::vfs::read_to_string(s.path(&id)).unwrap(), theirs);
    }

    /// A write that fails is reported as the window's save reports it.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let (d, mut s) = lib("fails");
        let id = s.create_from(&page("Fails", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let job = s.save_job(&id, || Some(page("Fails", "two"))).unwrap();
        let dir = s.path(&id).parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = s.save_done(job.run());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert!(!s.saving(&id));
        drop(d);
    }

    /// A Markdown page goes off the thread once this library wrote its file: not its first save after
    /// it was read (whether the text changed at all takes a parse then), not with 评论.
    #[test]
    fn a_markdown_page_goes_once_written_here() {
        let (d, mut s) = lib("which");
        crate::vfs::write(d.join("note.md"), "# Note\n\ntext\n").unwrap();
        let md = s.list().into_iter().find(|e| s.is_markdown(&e.id)).unwrap().id;
        let mut doc = s.load_for_edit(&md, false).unwrap();
        assert!(s.save_job(&md, || Some(page("Note", "x"))).is_none(), "read, not written here yet");
        doc.blocks[0].text.push(" more", Default::default());
        s.save_editor_naming_later(&md, &doc).unwrap();
        let job = s.save_job(&md, || Some(page("Note", "x"))).expect("written here: off the thread");
        drop(job);
        s.job_gone(&md);
        // with a 评论 the window's thread writes its sidecar
        let mut with = doc.clone();
        with.comments.push(crate::model::Thread { id: "c000000000001".into(), quote: String::new(), whole: true, solved: None, replies: vec![] });
        let mut job = s.save_job(&md, move || Some(with)).unwrap();
        job.prepare();
        assert!(!s.save_job_ready(&mut job) && !s.saving(&md));
    }

    /// Off the window's thread a Markdown page is written as the window writes it, byte for byte
    /// (formatting kept where blocks didn't change, front matter, a mention as a path, a folded
    /// heading in its `Meta`), versions kept alike.
    #[test]
    fn a_markdown_job_writes_what_the_window_would() {
        let text = "---\ntags: [a]\n---\n\n# Head\n\nkept  *as*   typed\n\n* one\n* two\n\n## Fold\n\nunder it\n";
        let (da, mut a) = lib("md-a");
        let (db, mut b) = lib("md-b");
        for d in [&da, &db] { crate::vfs::write(d.join("Note.md"), text).unwrap(); crate::vfs::write(d.join("Other.md"), "x\n").unwrap(); }
        let ids = |s: &mut Store| { let l = s.list(); let f = |t: &str| l.iter().find(|e| e.title == t).unwrap().id.clone(); (f("Note"), f("Other")) };
        let ((na, oa), (nb, ob)) = (ids(&mut a), ids(&mut b));
        let (mut pa, mut pb) = (a.load_for_edit(&na, false).unwrap(), b.load_for_edit(&nb, false).unwrap());
        // the first save on the window's thread in both
        pa.blocks.last_mut().unwrap().text.push(" one", Default::default());
        pb.blocks.last_mut().unwrap().text.push(" one", Default::default());
        a.save_editor_naming_later(&na, &pa).unwrap();
        b.save_editor_naming_later(&nb, &pb).unwrap();
        // then a mention, a fold, more text: the window's save in a, a job in b
        let mention = |to: &str| {
            let mut k = crate::model::Block::text("见 ");
            k.text.push("\u{fffc}", crate::model::Marks { inline: Some(docxml::to_inline(crate::model::InlineKind::DocLink(crate::model::InlineDocLink { id: to.into(), title: "Other".into() }))), ..Default::default() });
            k
        };
        let edit = |p: &mut Document, to: &str| {
            p.blocks.push(mention(to));
            if let Some(h) = p.blocks.iter_mut().find(|k| k.text.text == "Fold") { h.folded = true; }
            p.blocks[1].text.push(" two", Default::default());
        };
        edit(&mut pa, &oa);
        edit(&mut pb, &ob);
        let (_, due_a) = a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        let (mb, due) = b.save_done(w).unwrap().expect("written off the thread");
        assert!(due == due_a && !b.saving(&nb));
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&na)).unwrap(), crate::vfs::read_to_string(b.path(&nb)).unwrap());
        assert!(fa == fb, "the same bytes as the window's save:\n{fa}\n---\n{fb}");
        assert!(fb.contains("kept  *as*   typed") && fb.starts_with("---\ntags: [a]"), "unchanged blocks and front matter as typed");
        assert!(fb.contains("Other.md"), "the mention written as a path");
        assert_eq!(mb.folds, a.index[&na].folds);
        assert!(!mb.folds.is_empty(), "the fold kept in its Meta");
        assert!(b.refresh_external(&nb).unwrap().is_none(), "its own write is no change made outside");
        assert_eq!(a.versions(&na).len(), b.versions(&nb).len(), "versions kept alike");
        // and the next one goes off the thread again
        assert!(b.save_job(&nb, || None).is_some());
    }

    /// A big Markdown page opened goes off the thread from its first save, once what its file reads
    /// as is known (`ReadsAs`): unchanged, its file is left alone as the window's save leaves it (a
    /// picture it carries inline opens as an asset, which only a change writes); changed, it is
    /// written as the window writes it, the text it replaces kept as a version (one read, not this
    /// library's own).
    #[test]
    fn a_big_markdown_pages_first_save_goes_off_the_thread() {
        let text = "# Head\n\n![](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==)\n\nkept  *as*   typed\n";
        let (da, mut a) = lib("reads-a");
        let (db, mut b) = lib("reads-b");
        for d in [&da, &db] { crate::vfs::write(d.join("Note.md"), text).unwrap(); }
        let id = |s: &mut Store| s.list().into_iter().find(|e| e.title == "Note").unwrap().id;
        let (na, nb) = (id(&mut a), id(&mut b));
        let (mut pa, mut pb) = (a.load_for_edit(&na, false).unwrap(), b.load_for_edit(&nb, false).unwrap());
        assert!(b.save_job(&nb, || None).is_none(), "not known yet: the window's thread");
        b.reads_as_job(&nb, text, &pb).expect("a page of the library")();
        // unchanged
        a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        b.save_done(w).unwrap().expect("taken off the thread");
        assert_eq!(crate::vfs::read_to_string(b.path(&nb)).unwrap(), text, "left alone");
        assert_eq!(crate::vfs::read_to_string(a.path(&na)).unwrap(), text, "as the window leaves it");
        assert!(b.written.borrow().get(&nb).is_none() && b.versions(&nb).is_empty());
        // changed
        pa.blocks.last_mut().unwrap().text.push(" more", Default::default());
        pb.blocks.last_mut().unwrap().text.push(" more", Default::default());
        a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        b.save_done(w).unwrap().expect("written off the thread");
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&na)).unwrap(), crate::vfs::read_to_string(b.path(&nb)).unwrap());
        assert!(fa == fb && fb.contains(".assets/") && fb.contains("kept  *as*   typed more"), "the same bytes as the window's save:\n{fa}\n---\n{fb}");
        assert_eq!(a.versions(&na).len(), b.versions(&nb).len(), "the text read kept alike");
        assert!(!b.versions(&nb).is_empty());
        // from now on its own: off the thread as before, with nothing left of what it read as
        assert!(b.reads_as.borrow().is_empty());
        assert!(b.save_job(&nb, || None).is_some());
    }

    #[test]
    fn first_markdown_save_after_read_only_relist_indexes_on_worker() {
        let (dir, mut s) = lib("cold-relist");
        for i in 0..25 { crate::vfs::write(dir.join(format!("资料{i:02}.md")), "untouched\n").unwrap(); }
        let path = dir.join("工作记录.md");
        crate::vfs::write(&path, "本地输入\n").unwrap();
        let id = s.list().into_iter().find(|e| e.title == "工作记录").unwrap().id;
        // A background writer starts without a Synced snapshot. A second
        // listing of the same 26 files has no reason to write the index.
        let mut listed = s.tree_writer();
        assert_eq!(listed.list().len(), 26);
        s.adopt(listed);
        s.touch(&id).unwrap();
        s.flush_view_state().unwrap();
        assert!(s.synced.borrow().as_ref().unwrap().whole);
        let mut doc = s.load_for_autosave(&id, false, |job| job()).unwrap();
        doc.blocks[0].text.push("继续", Default::default());
        let written = through(&mut s, &id, doc);
        assert!(written.indexed_on_worker());
        let (saved, due) = s.save_done(written).unwrap().unwrap();
        assert!(!due);
        assert_eq!(s.merged.borrow().get(&id, "modified").unwrap().as_u64(), Some(saved.modified));
        assert_eq!(crate::vfs::read_to_string(path).unwrap(), "本地输入继续\n");
        assert_eq!(crate::vfs::read_to_string(dir.join("资料07.md")).unwrap(), "untouched\n");
    }

    #[test]
    fn first_markdown_save_still_requires_an_exact_whole_index() {
        let (dir, mut s) = lib("cold-mismatch");
        for name in ["page.md", "other.md"] { crate::vfs::write(dir.join(name), "initial\n").unwrap(); }
        s.list();
        let mut listed = s.tree_writer();
        let rows = listed.list();
        s.adopt(listed);
        let id = &rows.iter().find(|e| e.title == "page").unwrap().id;
        let other = &rows.iter().find(|e| e.title == "other").unwrap().id;
        assert!(s.save_stamp(id, &s.index[id]).is_some());
        // A field the next full save has to reconcile, on a different page.
        s.seen.get_mut().get_mut(other).unwrap().remove("created");
        assert!(s.save_stamp(id, &s.index[id]).is_none());
    }

    #[test]
    fn first_body_edit_can_index_on_worker_and_keep_the_original() {
        let (dir, mut s) = lib("first-stamp");
        let path = dir.join("Note.md");
        crate::vfs::write(&path, "first\n").unwrap();
        let id = s.list().into_iter().find(|e| s.is_markdown(&e.id)).unwrap().id;
        s.index.get_mut(&id).unwrap().modified = 1;
        s.save_index().unwrap();
        let mut doc = s.load_for_autosave(&id, false, |job| job()).unwrap();
        doc.blocks[0].text.push(" edit", Default::default());
        let w = through(&mut s, &id, doc);
        assert!(w.indexed_on_worker());
        let (m, due) = s.save_done(w).unwrap().unwrap();
        assert!(!due && m.modified > 1);
        assert_eq!(crate::vfs::read_to_string(&path).unwrap(), "first edit\n");
        assert!(!s.versions(&id).is_empty());
    }

    #[test]
    fn small_markdown_first_save_uses_the_open_snapshot_and_respects_external_changes() {
        let (dir, mut s) = lib("first-save");
        let path = dir.join("Note.md");
        let text = "Title\r\n=====\r\n\r\nOne  *two*\r\n";
        crate::vfs::write(&path, text).unwrap();
        let id = s.list().into_iter().find(|e| e.title == "Note").unwrap().id;
        let mut old = None;
        s.load_for_autosave(&id, false, |job| old = Some(job)).unwrap();
        s.forget_loaded(&id);
        old.unwrap()();
        assert!(s.reads_as.borrow().is_empty());
        let mut doc = s.load_for_autosave(&id, false, |job| job()).unwrap();
        s.load_for_autosave(&id, true, |_| panic!("shared page")).unwrap();
        let w = through(&mut s, &id, doc.clone());
        assert!(s.save_done(w).unwrap().is_some());
        assert_eq!(crate::vfs::read(&path).unwrap(), text.as_bytes());
        doc.blocks.last_mut().unwrap().text.push("!", Default::default());
        let outside = text.replace("One", "New");
        crate::vfs::write(&path, &outside).unwrap();
        let w = through(&mut s, &id, doc);
        assert!(s.save_done(w).unwrap().is_none());
        assert_eq!(crate::vfs::read(&path).unwrap(), outside.as_bytes());
    }

    #[test]
    fn markdown_worker_rechecks_the_file_after_rendering() {
        let dir = crate::vfs::TestDir::new("markdown-job-late-edit");
        let path = dir.join("note.md");
        let save = || crate::disk::write_if_current(&path, b"ours\n", true, Flush::Full, "base\n").unwrap();
        crate::vfs::write(&path, "next\n").unwrap();
        assert!(!save());
        assert_eq!(crate::vfs::read_to_string(&path).unwrap(), "next\n");
        crate::vfs::remove_file(&path).unwrap();
        assert!(!save());
        assert!(crate::vfs::metadata(&path).is_err());
        crate::vfs::write(&path, "base\n").unwrap();
        assert!(save());
        assert_eq!(crate::vfs::read_to_string(&path).unwrap(), "ours\n");
    }

    #[cfg(unix)]
    #[test]
    fn autosave_does_not_write_a_detached_link_target() {
        let (dir, mut s) = lib("worker-link");
        let id = s.create_from(&page("Link", "first")).unwrap();
        let path = s.path(&id);
        let target = dir.join(".target");
        crate::vfs::rename(&path, &target).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let written = through(&mut s, &id, page("Link", "second"));
        s.save_done(written).unwrap().unwrap();
        assert!(links::is_link(&path));
        let saved = crate::vfs::read_to_string(&target).unwrap();
        assert!(saved.contains("second"));
        let mut job = s.save_job(&id, || Some(page("Link", "third"))).unwrap();
        job.prepare();
        assert!(s.save_job_ready(&mut job));
        crate::vfs::remove_file(&path).unwrap();
        let written = std::thread::spawn(move || job.run()).join().unwrap();
        assert!(s.save_done(written).unwrap().is_none());
        assert!(!s.saving(&id) && !path.fs_exists());
        assert_eq!(crate::vfs::read_to_string(&target).unwrap(), saved);
    }

    #[test]
    fn autosave_discovers_asset_roots_during_worker_preparation() {
        let (dir, mut s) = lib("worker-roots");
        let nested = dir.join("Work");
        crate::vfs::create_dir_all(&nested).unwrap();
        crate::vfs::write(nested.join("Page.xml"), "<title>Page</title><p>one</p>").unwrap();
        let id = s.list().into_iter().find(|e| e.title == "Page" && e.meta.folder.is_none()).unwrap().id;
        s.load_for_edit(&id, false).unwrap();
        let mut job = s.save_job(&id, || Some(page("Page", "two"))).unwrap();
        assert!(job.tops.is_empty());
        let mut job = std::thread::spawn(move || { job.prepare(); job }).join().unwrap();
        assert_eq!(job.tops, s.library_tops(&id));
        assert!(job.tops.contains(&s.top_dir));
        assert!(s.save_job_ready(&mut job));
        let written = std::thread::spawn(move || job.run()).join().unwrap();
        s.save_done(written).unwrap().unwrap();
        assert!(crate::vfs::read_to_string(nested.join("Page.xml")).unwrap().contains("two"));
    }

    #[test]
    fn markdown_autosaves_recheck_local_settings_on_the_worker() {
        let (d, mut s) = lib("stamp-local");
        for i in 0..26 { crate::vfs::write(d.join(format!("note{i}.md")), "first\n").unwrap(); }
        let id = s.list().into_iter().find(|e| e.title == "note0").unwrap().id;
        let mut doc = s.load_for_edit(&id, false).unwrap();
        doc.blocks[0].text.push(" edit", Default::default());
        s.save_editor_naming_later(&id, &doc).unwrap();
        s.save_index().unwrap();
        for word in [" one", " two"] {
            doc.blocks[0].text.push(word, Default::default());
            let w = through(&mut s, &id, doc.clone());
            assert!(w.indexed_on_worker());
            s.save_done(w).unwrap().unwrap();
        }
        doc.blocks[0].text.push(" three", Default::default());
        let mut job = s.save_job(&id, move || Some(doc)).unwrap();
        assert!(job.stamp.is_some());
        job.prepare();
        assert!(s.save_job_ready(&mut job));
        let mut settings = s.settings();
        settings.window_maximized = !settings.window_maximized;
        s.save_settings(&settings).unwrap();
        let w = std::thread::spawn(move || job.run()).join().unwrap();
        assert!(matches!(w.outcome, Outcome::Wrote { stamp: None, .. }));
        s.save_done(w).unwrap().unwrap();
        assert_eq!(s.settings().window_maximized, settings.window_maximized);
        assert!(crate::vfs::read_to_string(d.join("note0.md")).unwrap().contains("one two three"));
        assert_eq!(crate::vfs::read_to_string(d.join("note25.md")).unwrap(), "first\n");
    }

    #[test]
    fn finishing_a_markdown_worker_save_does_not_wait_for_the_next_writer() {
        let (dir, mut s) = lib("worker-lock");
        crate::vfs::write(dir.join("Page.md"), "first\n").unwrap();
        let id = s.list().into_iter().find(|e| s.is_markdown(&e.id)).unwrap().id;
        let mut doc = s.load_for_autosave(&id, false, |job| job()).unwrap();
        doc.blocks[0].text.push(" edit", Default::default());
        let w = through(&mut s, &id, doc);
        assert!(w.indexed_on_worker());
        // A second process may be doing a slow drive write by the time the
        // window receives the first result. Time out only as a deadlock guard.
        let lock = lock_file(&s.lock_path()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let result = rx.recv_timeout(std::time::Duration::from_secs(5));
            drop(lock);
            result
        });
        let saved = s.save_done(w);
        let _ = tx.send(());
        assert!(writer.join().unwrap().is_ok(), "window waited for the next writer");
        assert!(!saved.unwrap().unwrap().1);
        assert!(s.meta_held());
    }

    #[test]
    fn markdown_stamp_checks_concurrent_changes() {
        let (d, mut s) = lib("stamp");
        crate::vfs::write(d.join("note.md"), "first\n").unwrap();
        let id = s.list().into_iter().find(|e| s.is_markdown(&e.id)).unwrap().id;
        let mut doc = s.load_for_edit(&id, false).unwrap();
        doc.blocks[0].text.push(" edit", Default::default());
        s.save_editor_naming_later(&id, &doc).unwrap();
        // Force a timestamp change even when both saves take place in the same second.
        s.index.get_mut(&id).unwrap().modified = 1;
        s.save_index().unwrap();
        for _ in 0..2 {
            doc.blocks[0].text.push(" more", Default::default());
            let w = through(&mut s, &id, doc.clone());
            assert!(matches!(w.outcome, Outcome::Wrote { stamp: Some(_), .. }));
            let (m, due) = s.save_done(w).unwrap().unwrap();
            assert!(!due && m.modified > 1);
            assert_eq!(s.merged.borrow().get(&id, "modified").unwrap().as_u64(), Some(m.modified));
            assert!(s.meta_held());
        }
        let pending = through(&mut s, &id, doc.clone());
        assert!(pending.indexed_on_worker());
        s.set_pinned(&id, true).unwrap();
        assert!(s.save_done(pending).unwrap().unwrap().0.pinned);
        s.set_pinned(&id, false).unwrap();
        let mut job = s.save_job(&id, move || Some(doc)).unwrap();
        job.prepare();
        assert!(s.save_job_ready(&mut job));
        let mut other = Store::open_at(d.to_path_buf()).unwrap();
        other.set_pinned(&id, true).unwrap();
        let w = job.run();
        assert!(matches!(w.outcome, Outcome::Wrote { stamp: None, .. }));
        assert!(s.save_done(w).unwrap().unwrap().0.pinned);
    }

}
