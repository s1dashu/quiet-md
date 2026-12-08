use super::super::fake::{FakeFeishu, paragraphs};
use super::super::state::{DocState, Keep, PageLink, StateDir};
use super::*;
use crate::remote::cloud::conflict::{self, Pick};
use std::cell::{Cell, RefCell};

// ------------------------------------------------------------ helpers

#[derive(Default)]
struct MemKeep(RefCell<BTreeMap<String, DocState>>);
impl Keep for MemKeep {
    fn doc(&self, doc: &str) -> Result<DocState> { Ok(self.0.borrow().get(doc).cloned().unwrap_or_else(|| DocState::new(doc))) }
    fn save_doc(&self, s: &DocState) -> Result<()> { self.0.borrow_mut().insert(s.doc.clone(), s.clone()); Ok(()) }
}
impl MemKeep { fn state(&self, doc: &str) -> DocState { Keep::doc(self, doc).unwrap() } }

#[derive(Default)]
struct MemDoc(RefCell<Option<Vec<u8>>>);
impl LocalDoc for MemDoc {
    fn read(&self) -> Result<Option<Vec<u8>>> { Ok(self.0.borrow().clone()) }
    fn write(&self, bytes: &[u8]) -> Result<()> { *self.0.borrow_mut() = Some(bytes.to_vec()); Ok(()) }
}
impl MemDoc {
    fn doc(&self) -> Document { parse(std::str::from_utf8(self.0.borrow().as_deref().unwrap()).unwrap()).unwrap() }
    fn set(&self, d: &Document) { *self.0.borrow_mut() = Some(serialize(d).into_bytes()) }
    fn set_xml(&self, x: &str) { self.set(&parse(x).unwrap()) }
}

thread_local!(static TOKENS: Cell<u64> = const { Cell::new(0) });
fn token() -> String { TOKENS.with(|t| { t.set(t.get() + 1); format!("token-{}", t.get()) }) }

fn opts() -> DocOptions<'static> { DocOptions { path: "笔记.xml", now: 1000, token: &token, assets: None, boards: None, tables: None, pages: None } }

fn sync(f: &FakeFeishu, l: &MemDoc, k: &MemKeep, doc: &str) -> Result<DocOutcome> { sync_doc(f, l, k, doc, &opts()) }

fn xml(d: &Document) -> String { serialize(d) }

fn texts(d: &Document) -> Vec<String> { d.blocks.iter().map(|b| b.text.plain_text()).collect() }

/// A fake document and a local file synced with it once.
fn linked(ps: &[&str]) -> (FakeFeishu, MemDoc, MemKeep, String) {
    let f = FakeFeishu::new();
    let doc = f.add_doc(&paragraphs("笔记", ps));
    let (l, k) = (MemDoc::default(), MemKeep::default());
    sync(&f, &l, &k, &doc).unwrap();
    (f, l, k, doc)
}

fn edit_local(l: &MemDoc, f: impl FnOnce(&mut Document)) { let mut d = l.doc(); f(&mut d); l.set(&d) }

// ------------------------------------------------------------ block ids

#[test]
fn ids_go_on_and_come_off_every_block() {
    let mut doc = parse(crate::merge::tests::NESTED).unwrap();
    doc.title = RichText::plain(doc.title.plain_text());
    let mut n = 0;
    let l = Live { doc_id: "D".into(), head: Document { blocks: vec![], ..doc.clone() }, nodes: super::fresh(doc.blocks.clone(), &mut || { n += 1; format!("b{n}") }) };
    let x = l.xml();
    assert!(x.starts_with("<title id=\"D\">"), "{x}");
    let t = read_tagged(&x).unwrap();
    assert_eq!(xml(&t.doc), xml(&doc));
    assert_eq!(t.doc_id, "D");
    fn count(ids: &[Ids]) -> usize { ids.iter().map(|i| 1 + count(&i.children)).sum() }
    assert_eq!(count(&t.ids), n);
    assert_eq!(write_tagged(&t), x);
}

#[test]
fn an_empty_items_text_paragraph_takes_no_id() {
    let d = parse("<title>t</title>\n<ul><li><p></p><p>子段</p></li></ul>\n").unwrap();
    let mut n = 0;
    let l = Live { doc_id: "D".into(), head: Document { blocks: vec![], ..d.clone() }, nodes: super::fresh(d.blocks.clone(), &mut || { n += 1; format!("b{n}") }) };
    let t = read_tagged(&l.xml()).unwrap();
    assert_eq!(t.ids, vec![Ids { id: "b1".into(), children: vec![Ids { id: "b2".into(), children: vec![] }] }]);
}

// ------------------------------------------------------------ one document

#[test]
fn the_first_sync_brings_feishus_document_down() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    assert_eq!(texts(&l.doc()), ["一", "二"]);
    assert_eq!(l.doc().title.plain_text(), "笔记");
    assert_eq!(k.state(&doc).base.unwrap().revision, f.revision_of(&doc).unwrap());
    assert_eq!(f.writes(), 0);
}

#[test]
fn nothing_changed_is_one_call() {
    let (f, l, k, doc) = linked(&["一"]);
    let before = f.calls();
    assert_eq!(sync(&f, &l, &k, &doc).unwrap(), DocOutcome::default());
    assert_eq!(f.calls(), before + 1);
}

#[test]
fn a_local_text_edit_goes_up_keeping_the_blocks_id() {
    let (f, l, k, doc) = linked(&["一", "二", "三"]);
    let id = f.find(&doc, "二").unwrap();
    edit_local(&l, |d| d.blocks[1].text = RichText::plain("二 改"));
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(o.pushed, 1);
    assert_eq!(f.find(&doc, "二 改"), Some(id));
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
    assert_eq!(sync(&f, &l, &k, &doc).unwrap(), DocOutcome::default());
}

#[test]
fn new_neighbouring_blocks_go_as_one_insert() {
    let (f, _l, _k, doc) = linked(&["一", "四"]);
    let t = f.tagged(&doc).unwrap();
    let want = parse(&paragraphs("笔记", &["一", "二", "三", "四"])).unwrap();
    let ops = diff(&t, &want);
    assert!(matches!(ops.as_slice(), [Op::Insert { at: Anchor::After(a), xml }] if *a == t.ids[0].id && xml.contains("二") && xml.contains("三")), "{ops:?}");
}

#[test]
fn a_moved_block_moves_keeping_its_id() {
    let (f, l, k, doc) = linked(&["一", "二", "三", "四"]);
    let id = f.find(&doc, "四").unwrap();
    edit_local(&l, |d| { let b = d.blocks.remove(3); d.blocks.insert(0, b) });
    let t = f.tagged(&doc).unwrap();
    let ops = diff(&t, &l.doc());
    assert!(matches!(ops.as_slice(), [Op::Move { to: Anchor::Start(_), blocks }] if *blocks == vec![id.clone()]), "{ops:?}");
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["四", "一", "二", "三"]);
    assert_eq!(f.find(&doc, "四"), Some(id));
}

#[test]
fn a_changed_kind_is_replaced_and_attributes_are_set() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    edit_local(&l, |d| { d.blocks[0].kind = BlockKind::Heading { level: 2, seq_auto: false }; d.blocks[1].align = Align::Center });
    let ops = diff(&f.tagged(&doc).unwrap(), &l.doc());
    assert!(matches!(ops.as_slice(), [Op::SetAttrs { attrs, .. }, Op::Replace { xml, .. }] if attrs == &[("align".to_string(), "center".to_string())] && xml.contains("<h2>")), "{ops:?}");
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn edits_inside_a_quote_and_lists_stay_inside() {
    let f = FakeFeishu::new();
    let doc = f.add_doc("<title>t</title>\n<blockquote><p>甲</p><p>乙</p></blockquote>\n<ul><li>一<ul><li>一.一</li></ul></li></ul>\n");
    let (l, k) = (MemDoc::default(), MemKeep::default());
    sync(&f, &l, &k, &doc).unwrap();
    let (q, inner) = (f.tagged(&doc).unwrap().ids[0].id.clone(), f.find(&doc, "一.一").unwrap());
    l.set_xml("<title>t</title>\n<blockquote><p>甲</p><p>乙 改</p><p>丙</p></blockquote>\n<ul><li>一<ul><li>一.一 改</li></ul></li></ul>\n");
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
    assert_eq!(f.tagged(&doc).unwrap().ids[0].id, q);
    assert_eq!(f.find(&doc, "一.一 改"), Some(inner));
}

#[test]
fn edits_to_different_blocks_on_both_sides_both_land() {
    let (f, l, k, doc) = linked(&["一", "二", "三", "四"]);
    let one = f.find(&doc, "一").unwrap();
    f.other(&doc, &[Op::EditText { block: f.find(&doc, "四").unwrap(), xml: "四 飞书改".into() }]).unwrap();
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 本地改"));
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(o.wrote && o.pushed == 1 && o.conflict.is_none(), "{o:?}");
    assert_eq!(texts(&l.doc()), ["一 本地改", "二", "三", "四 飞书改"]);
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
    assert_eq!(f.find(&doc, "一 本地改"), Some(one));
}

#[test]
fn a_block_both_changed_stays_ours_here_and_theirs_on_feishu_until_picked() {
    let (f, l, k, doc) = linked(&["一", "今天天气好", "三"]);
    f.other(&doc, &[Op::EditText { block: f.find(&doc, "今天天气好").unwrap(), xml: "今天天气好！".into() }]).unwrap();
    edit_local(&l, |d| { d.blocks[1].text = RichText::plain("今天上海天气好"); d.blocks[2].text = RichText::plain("三 改") });
    let o = sync(&f, &l, &k, &doc).unwrap();
    let c = o.conflict.clone().expect("a conflict");
    assert_eq!(c.theirs_device, FEISHU);
    assert_eq!(c.regions.len(), 1);
    assert_eq!(texts(&l.doc()), ["一", "今天上海天气好", "三 改"]);
    // The rest went up; the conflicted block didn't.
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一", "今天天气好！", "三 改"]);
    assert_eq!(k.state(&doc).held.len(), 1);
    // Rounds after hold it back too.
    let w = f.writes();
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 又改"));
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一 又改", "今天天气好！", "三 改"]);
    assert_eq!(f.writes(), w + 1);
    // Mine picked: it goes up.
    release(&k, &doc).unwrap();
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一 又改", "今天上海天气好", "三 改"]);
}

#[test]
fn theirs_picked_on_the_bar_settles_both_sides() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    f.other(&doc, &[Op::EditText { block: f.find(&doc, "二").unwrap(), xml: "二 飞书".into() }]).unwrap();
    edit_local(&l, |d| d.blocks[1].text = RichText::plain("二 本地"));
    let c = sync(&f, &l, &k, &doc).unwrap().conflict.unwrap();
    let now = conflict::apply(l.0.borrow().as_deref().unwrap(), &c, Pick::Theirs).unwrap();
    *l.0.borrow_mut() = Some(now);
    release(&k, &doc).unwrap();
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&l.doc()), ["一", "二 飞书"]);
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn deletes_go_both_ways() {
    let (f, l, k, doc) = linked(&["一", "二", "三", "四"]);
    f.other(&doc, &[Op::Delete { first: f.find(&doc, "四").unwrap(), last: f.find(&doc, "四").unwrap() }]).unwrap();
    edit_local(&l, |d| { d.blocks.remove(1); });
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&l.doc()), ["一", "三"]);
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn edits_made_offline_go_up_when_back() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    f.set_offline(true);
    edit_local(&l, |d| d.blocks.push(Block::text("离线加的")));
    assert!(matches!(sync(&f, &l, &k, &doc), Err(Error::Offline(_))));
    assert!(matches!(super::super::state::SyncState::of_error(&Error::Offline(String::new())), super::super::state::SyncState::Offline));
    edit_local(&l, |d| d.blocks.push(Block::text("又加一段")));
    f.set_offline(false);
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一", "二", "离线加的", "又加一段"]);
}

#[test]
fn a_write_whose_answer_was_lost_lands_once() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    edit_local(&l, |d| d.blocks.insert(1, Block::text("新的一段")));
    f.lose_reply(1);
    assert!(sync(&f, &l, &k, &doc).is_err());
    assert!(k.state(&doc).pending.is_some());
    // Meanwhile someone inserts right where ours landed.
    let new = f.find(&doc, "新的一段").unwrap();
    f.other(&doc, &[Op::Insert { at: Anchor::After(new), xml: "<p>飞书加的</p>".into() }]).unwrap();
    let w = f.writes();
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(f.writes(), w, "the replay is taken as landed, nothing sent again");
    assert_eq!(texts(&l.doc()), ["一", "新的一段", "飞书加的", "二"]);
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
    assert!(k.state(&doc).pending.is_none());
}

#[test]
fn a_write_that_failed_before_landing_is_sent_again() {
    let (f, l, k, doc) = linked(&["一"]);
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 改"));
    f.fail_writes(1);
    assert!(sync(&f, &l, &k, &doc).is_err());
    // A crash here: the state is all there is.
    let k2 = MemKeep(RefCell::new(k.0.borrow().clone()));
    sync(&f, &l, &k2, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一 改"]);
    assert_eq!(f.writes(), 1);
}

#[test]
fn the_rate_limit_stops_a_round_and_the_next_carries_on() {
    let (f, l, k, doc) = linked(&["一"]);
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 改"));
    f.rate_limit(1);
    let e = sync(&f, &l, &k, &doc).unwrap_err();
    assert!(matches!(e, Error::RateLimited { .. }));
    assert!(matches!(super::super::state::SyncState::of_error(&e), super::super::state::SyncState::Syncing { wait: Some(_), .. }));
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一 改"]);
}

#[test]
fn an_edit_landing_before_ours_is_merged_and_we_try_again() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    f.race_before(&doc, vec![Op::EditText { block: f.find(&doc, "二").unwrap(), xml: "二 抢先".into() }]);
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 改"));
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(!o.busy);
    assert_eq!(texts(&l.doc()), ["一 改", "二 抢先"]);
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn feishu_changing_under_every_try_is_left_for_the_next_round() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    let two = f.find(&doc, "二").unwrap();
    for i in 0..TRIES { f.race_before(&doc, vec![Op::EditText { block: two.clone(), xml: format!("二 {i}") }]); }
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 改"));
    // Each try is refused once: the next race lands with the next try.
    let mut busy = false;
    for _ in 0..TRIES { let o = sync(&f, &l, &k, &doc).unwrap(); busy |= o.busy; if !o.busy { break } }
    let _ = busy;
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn an_edit_in_the_window_after_the_check_survives_a_text_edit() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    f.race(&doc, vec![Op::EditText { block: f.find(&doc, "二").unwrap(), xml: "二 窗口里改".into() }]);
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("一 改"));
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一 改", "二 窗口里改"]);
    // The base is what our write made, so the next round brings theirs down.
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(texts(&l.doc()), ["一 改", "二 窗口里改"]);
}

#[test]
fn a_title_edit_goes_as_the_documents_text() {
    let (f, l, k, doc) = linked(&["一"]);
    edit_local(&l, |d| d.title = RichText::plain("新标题"));
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(f.document(&doc).unwrap().title.plain_text(), "新标题");
}

#[test]
fn a_new_local_file_fills_an_empty_feishu_document() {
    let f = FakeFeishu::new();
    let doc = f.add_doc("<title>空</title>");
    let (l, k) = (MemDoc::default(), MemKeep::default());
    l.set_xml(&paragraphs("本地", &["一", "二"]));
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(xml(&f.document(&doc).unwrap()), xml(&l.doc()));
}

#[test]
fn the_state_survives_on_disk() {
    let dir = std::env::temp_dir().join(format!("quiet-feishu-state-{}", uuid::Uuid::new_v4()));
    let s = StateDir::new(&dir, "device-1", "conn/1");
    let (f, l) = (FakeFeishu::new(), MemDoc::default());
    let doc = f.add_doc(&paragraphs("t", &["一"]));
    sync_doc(&f, &l, &s, &doc, &opts()).unwrap();
    assert!(s.0.ends_with(".quiet/local/device-1/feishu/conn_1"));
    assert_eq!(s.doc(&doc).unwrap().base.unwrap().revision, f.revision_of(&doc).unwrap());
    let st = s.doc(&doc).unwrap();
    let back: DocState = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
    assert_eq!(back, st);
    s.forget().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------ a tree

#[derive(Clone, Debug, Default)]
struct Rec { page: Page, doc: Option<Vec<u8>>, trashed: bool }

#[derive(Default)]
struct MemPages { recs: RefCell<Vec<Rec>>, next: Cell<u64>, mine: Cell<bool>, tables: RefCell<Option<std::path::PathBuf>>, cut: Cell<bool> }

impl MemPages {
    fn new() -> Self { let p = MemPages::default(); p.mine.set(true); p }
    fn stamp(&self) -> u128 { self.next.set(self.next.get() + 1); self.next.get() as u128 }
    fn add(&self, parent: &str, title: &str, doc: Option<&str>) -> String {
        let id = format!("p{}", self.stamp());
        let modified = self.stamp();
        self.recs.borrow_mut().push(Rec { page: Page { id: id.clone(), parent: parent.into(), title: title.into(), path: format!("{title}.xml"), modified, link: None, mine: self.mine.get(), external: false, table: None }, doc: doc.map(|d| d.as_bytes().to_vec()), trashed: false });
        id
    }
    fn by_title(&self, t: &str) -> Option<Rec> { self.recs.borrow().iter().find(|r| r.page.title == t && !r.trashed).cloned() }
    fn edit(&self, id: &str, f: impl FnOnce(&mut Rec)) {
        let m = self.stamp();
        let mut recs = self.recs.borrow_mut();
        if let Some(r) = recs.iter_mut().find(|r| r.page.id == id) { f(r); r.page.modified = m }
    }
    fn remove(&self, id: &str) { self.recs.borrow_mut().retain(|r| r.page.id != id) }
    fn text(&self, title: &str) -> Vec<String> { texts(&parse(std::str::from_utf8(self.by_title(title).unwrap().doc.as_deref().unwrap()).unwrap()).unwrap()) }
}

impl Pages for MemPages {
    fn list(&self) -> Result<Vec<Page>> {
        let recs = self.recs.borrow();
        let live: Vec<&Rec> = recs.iter().filter(|r| !r.trashed).collect();
        // Parents first.
        let depth = |p: &Page| { let mut d = 0; let mut at = p.parent.clone(); while let Some(r) = live.iter().find(|r| r.page.id == at) { d += 1; at = r.page.parent.clone() } d };
        let mut out: Vec<Page> = live.iter().map(|r| r.page.clone()).collect();
        out.sort_by_key(depth);
        Ok(out)
    }
    fn read(&self, id: &str) -> Result<Option<Vec<u8>>> { Ok(self.recs.borrow().iter().find(|r| r.page.id == id).and_then(|r| r.doc.clone())) }
    fn write(&self, id: &str, bytes: &[u8]) -> Result<()> { self.edit(id, |r| r.doc = Some(bytes.to_vec())); Ok(()) }
    fn create(&self, parent: &str, title: &str, bytes: &[u8]) -> Result<String> {
        let id = self.add(parent, title, Some(std::str::from_utf8(bytes).unwrap()));
        self.edit(&id, |r| r.page.mine = false);
        Ok(id)
    }
    fn create_external(&self, parent: &str, title: &str, _kind: &NodeKind, _url: &str) -> Result<String> {
        let id = self.add(parent, title, None);
        self.edit(&id, |r| { r.page.external = true; r.page.mine = false });
        Ok(id)
    }
    fn create_table(&self, parent: &str, title: &str, base: &crate::table::Base) -> Result<Option<(String, std::path::PathBuf)>> {
        let Some(root) = self.tables.borrow().clone() else { return Ok(None) };
        let path = root.join(format!("{title}.sqlite"));
        crate::table::sqlite::create(&path, base).map_err(|e| Error::Local(e.to_string()))?;
        let id = self.add(parent, title, None);
        self.edit(&id, |r| { r.page.table = Some(path.clone()); r.page.mine = false });
        Ok(Some((id, path)))
    }
    fn rename(&self, id: &str, title: &str) -> Result<()> { self.edit(id, |r| r.page.title = title.into()); Ok(()) }
    fn move_to(&self, id: &str, parent: &str) -> Result<()> { self.edit(id, |r| r.page.parent = parent.into()); Ok(()) }
    fn trash(&self, id: &str) -> Result<()> { self.edit(id, |r| r.trashed = true); Ok(()) }
    fn set_link(&self, id: &str, link: Option<&PageLink>) -> Result<()> {
        // The process stopping right before the link is written (quit, a crash).
        if self.cut.get() { return Err(Error::Offline("stopped".into())) }
        let mut recs = self.recs.borrow_mut();
        if let Some(r) = recs.iter_mut().find(|r| r.page.id == id) { r.page.link = link.cloned() }
        Ok(())
    }
}

struct Tree { f: FakeFeishu, p: MemPages, dir: StateDir, root: Parent, tmp: std::path::PathBuf }

impl Drop for Tree { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.tmp); } }

impl Tree {
    fn new() -> Tree {
        let tmp = std::env::temp_dir().join(format!("quiet-feishu-tree-{}", uuid::Uuid::new_v4()));
        let dir = StateDir::new(&tmp, "dev", "wiki");
        Tree { f: FakeFeishu::new(), p: MemPages::new(), dir, root: Parent::Wiki { space: "s".into(), node: String::new() }, tmp }
    }
    fn sync(&self) -> TreeOutcome { self.sync_with(false) }
    fn sync_with(&self, delete: bool) -> TreeOutcome {
        sync_tree(&self.f, &self.f, &self.p, &self.dir, &self.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: delete, assets: None, boards: None, tables: None, web: None }).unwrap()
    }
    fn node(&self, title: &str) -> Option<Node> { self.f.all_nodes(&self.root).into_iter().find(|n| n.title == title) }
    /// Someone makes a node on Feishu under `parent` (a title; "" = the top).
    fn feishu_page(&self, parent: &str, title: &str, ps: &[&str]) -> Node {
        let node = if parent.is_empty() { String::new() } else { self.node(parent).unwrap().token };
        let n = FeishuTree::create(&self.f, &self.root, &node, title).unwrap();
        let ids = self.f.tagged(&n.obj).unwrap();
        if !ps.is_empty() { self.f.other(&n.obj, &[Op::Insert { at: Anchor::Start(ids.doc_id), xml: ps.iter().map(|p| format!("<p>{p}</p>")).collect() }]).unwrap(); }
        n
    }
    fn trash_kids(&self) -> Vec<String> {
        let Some(bin) = self.node(TRASH_TITLE) else { return vec![] };
        self.f.children(&self.root, &bin.token).unwrap().into_iter().map(|n| n.title).collect()
    }
}

#[test]
fn a_new_wiki_comes_down_as_pages() {
    let t = Tree::new();
    t.feishu_page("", "计划", &["第一段"]);
    t.feishu_page("计划", "子页", &["子页的段"]);
    t.f.add_other(&t.root, "", "预算表", NodeKind::Sheet);
    let o = t.sync();
    assert_eq!(o.pulled, 3, "{o:?}");
    let plan = t.p.by_title("计划").unwrap();
    assert_eq!(t.p.by_title("子页").unwrap().page.parent, plan.page.id);
    assert_eq!(t.p.text("子页"), ["子页的段"]);
    assert!(t.p.by_title("预算表").unwrap().page.external);
    assert_eq!(plan.page.link.unwrap().node, t.node("计划").unwrap().token);
    // Nothing more the next time.
    let o = t.sync();
    assert_eq!((o.pulled, o.pushed, o.docs, o.renamed, o.moved), (0, 0, 0, 0, 0), "{o:?}");
}

#[test]
fn new_pages_go_up_from_the_device_they_appeared_on() {
    let t = Tree::new();
    let a = t.p.add("", "文件夹", None);
    t.p.add(&a, "笔记", Some(&paragraphs("笔记", &["本地写的"])));
    t.p.mine.set(false);
    t.p.add("", "别的设备的", Some(&paragraphs("别的设备的", &["x"])));
    let o = t.sync();
    assert_eq!((o.pushed, o.waiting), (2, 1), "{o:?}");
    let note = t.node("笔记").unwrap();
    assert_eq!(note.parent, t.node("文件夹").unwrap().token);
    assert_eq!(texts(&t.f.document(&note.obj).unwrap()), ["本地写的"]);
    assert!(t.node("别的设备的").is_none());
    assert_eq!(t.p.by_title("笔记").unwrap().page.link.unwrap().node, note.token);
}

#[test]
fn renames_and_moves_go_both_ways() {
    let t = Tree::new();
    t.feishu_page("", "甲", &[]);
    t.feishu_page("", "乙", &[]);
    t.feishu_page("", "丙", &[]);
    t.sync();
    // Here: 甲 renamed, 乙 moved under 甲. On Feishu: 丙 renamed and moved under 甲.
    let (a, b) = (t.p.by_title("甲").unwrap().page.id, t.p.by_title("乙").unwrap().page.id);
    t.p.rename(&a, "甲改").unwrap();
    t.p.move_to(&b, &a).unwrap();
    let c = t.node("丙").unwrap();
    t.f.rename(&t.root, &c, "丙改").unwrap();
    t.f.move_to(&t.root, &c, &t.node("甲").unwrap().token).unwrap();
    let o = t.sync();
    assert_eq!((o.renamed, o.moved), (2, 2), "{o:?}");
    let a2 = t.node("甲改").unwrap();
    assert_eq!(t.node("乙").unwrap().parent, a2.token);
    assert_eq!(t.p.by_title("丙改").unwrap().page.parent, a);
    assert_eq!(t.f.document(&a2.obj).unwrap().title.plain_text(), "甲改");
    let o = t.sync();
    assert_eq!((o.renamed, o.moved), (0, 0), "{o:?}");
}

#[test]
fn contents_sync_inside_the_tree() {
    let t = Tree::new();
    let n = t.feishu_page("", "页", &["一", "二"]);
    t.sync();
    let id = t.p.by_title("页").unwrap().page.id;
    t.p.edit(&id, |r| { let mut d = parse(std::str::from_utf8(r.doc.as_deref().unwrap()).unwrap()).unwrap(); d.blocks[0].text = RichText::plain("一 本地"); r.doc = Some(serialize(&d).into_bytes()) });
    t.f.other(&n.obj, &[Op::EditText { block: t.f.find(&n.obj, "二").unwrap(), xml: "二 飞书".into() }]).unwrap();
    let o = t.sync();
    assert_eq!(o.docs, 1);
    assert_eq!(t.p.text("页"), ["一 本地", "二 飞书"]);
    assert_eq!(texts(&t.f.document(&n.obj).unwrap()), ["一 本地", "二 飞书"]);
}

#[test]
fn a_page_removed_here_goes_into_the_trash_node() {
    let t = Tree::new();
    t.feishu_page("", "留着", &[]);
    t.feishu_page("", "删掉", &[]);
    t.feishu_page("删掉", "删掉的子页", &[]);
    t.sync();
    let gone = t.p.by_title("删掉").unwrap().page.id;
    let kid = t.p.by_title("删掉的子页").unwrap().page.id;
    t.p.remove(&kid);
    t.p.remove(&gone);
    let o = t.sync();
    assert_eq!(o.trashed_there, 1, "{o:?}");
    assert_eq!(t.trash_kids(), ["删掉"]);
    assert!(t.p.by_title(TRASH_TITLE).is_none(), "the trash node isn't a page here");
    let o = t.sync();
    assert_eq!((o.pulled, o.trashed_here, o.trashed_there), (0, 0, 0), "{o:?}");
}

#[test]
fn removing_for_real_when_chosen() {
    let t = Tree::new();
    t.feishu_page("", "删掉", &[]);
    t.sync();
    t.p.remove(&t.p.by_title("删掉").unwrap().page.id);
    t.sync_with(true);
    assert!(t.node("删掉").is_none());
    assert!(t.node(TRASH_TITLE).is_none());
}

#[test]
fn a_node_removed_on_feishu_goes_to_quiets_trash_and_its_children_move_up() {
    let t = Tree::new();
    t.feishu_page("", "父", &[]);
    t.feishu_page("父", "子", &["子的段"]);
    t.sync();
    t.f.delete(&t.node("父").unwrap()).unwrap();
    let o = t.sync();
    assert_eq!(o.trashed_here, 1, "{o:?}");
    assert!(t.p.by_title("父").is_none());
    assert_eq!(t.p.by_title("子").unwrap().page.parent, "");
}

#[test]
fn removed_here_but_changed_on_feishu_comes_back() {
    let t = Tree::new();
    let n = t.feishu_page("", "页", &["一"]);
    t.sync();
    t.p.remove(&t.p.by_title("页").unwrap().page.id);
    t.f.other(&n.obj, &[Op::EditText { block: t.f.find(&n.obj, "一").unwrap(), xml: "一 飞书改".into() }]).unwrap();
    let o = t.sync();
    assert_eq!((o.pulled, o.trashed_there), (1, 0), "{o:?}");
    assert_eq!(t.p.text("页"), ["一 飞书改"]);
    assert!(t.trash_kids().is_empty());
}

#[test]
fn removed_on_feishu_but_changed_here_goes_back_up() {
    let t = Tree::new();
    t.feishu_page("", "页", &["一"]);
    t.sync();
    t.f.delete(&t.node("页").unwrap()).unwrap();
    let id = t.p.by_title("页").unwrap().page.id;
    t.p.edit(&id, |r| { let mut d = parse(std::str::from_utf8(r.doc.as_deref().unwrap()).unwrap()).unwrap(); d.blocks[0].text = RichText::plain("一 本地改"); r.doc = Some(serialize(&d).into_bytes()) });
    let o = t.sync();
    assert_eq!((o.pushed, o.trashed_here), (1, 0), "{o:?}");
    let n = t.node("页").unwrap();
    assert_eq!(texts(&t.f.document(&n.obj).unwrap()), ["一 本地改"]);
    assert_eq!(t.p.by_title("页").unwrap().page.link.unwrap().node, n.token);
}

#[test]
fn a_tree_round_offline_fails_whole_and_the_next_catches_up() {
    let t = Tree::new();
    t.feishu_page("", "页", &["一"]);
    t.f.set_offline(true);
    assert!(matches!(sync_tree(&t.f, &t.f, &t.p, &t.dir, &t.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }), Err(Error::Offline(_))));
    t.f.set_offline(false);
    assert_eq!(t.sync().pulled, 1);
}

// ------------------------------------------------------------ random

fn seeds() -> u64 { std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(200) }

use crate::merge::tests::{Rng, edited};

fn word(rng: &mut Rng) -> String { (0..6).map(|_| char::from(b'a' + rng.below(26) as u8)).collect() }

/// One random edit someone makes on Feishu: text, a new block, a block removed or moved.
fn feishu_edit(f: &FakeFeishu, doc: &str, rng: &mut Rng) {
    let (a, b, c, w) = (rng.below(1000), rng.below(1000), rng.below(4), word(rng));
    f.edit(doc, |l, id| {
        fn all(n: &[LiveBlock], at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) { for (i, b) in n.iter().enumerate() { at.push(i); out.push(at.clone()); all(&b.kids, at, out); at.pop(); } }
        let mut paths = vec![];
        all(&l.nodes, &mut vec![], &mut paths);
        if paths.is_empty() { return }
        let p = paths[a % paths.len()].clone();
        let (parent, i) = (p[..p.len() - 1].to_vec(), p[p.len() - 1]);
        let Some(list) = super::list_at(&mut l.nodes, &parent) else { return };
        let columns = matches!(list[0].block.kind, BlockKind::Column { .. });
        match c {
            0 if list[i].block.kind.nests() || matches!(list[i].block.kind, BlockKind::Code { .. }) => {
                let t = &mut list[i].block.text;
                *t = if b % 2 == 0 { RichText::plain(format!("{} {w}", t.plain_text())) } else { RichText::plain(w) };
            }
            1 if !columns => { let at = b % (list.len() + 1); list.insert(at, LiveBlock { id: id(), block: Block::text(&w), kids: vec![] }) }
            2 if !columns && list.len() > 1 => { list.remove(i); }
            3 if !columns && list.len() > 1 => { let x = list.remove(i); let at = b % (list.len() + 1); list.insert(at, x) }
            _ => {}
        }
    });
}

fn words(d: &Document) -> BTreeSet<String> {
    fn walk(bs: &[Block], out: &mut BTreeSet<String>) { for b in bs { for w in b.text.plain_text().split_whitespace() { if w.len() == 6 && w.bytes().all(|c| c.is_ascii_lowercase()) { out.insert(w.into()); } } walk(&b.children, out) } }
    let mut out = BTreeSet::new();
    walk(&d.blocks, &mut out);
    out
}

/// The local file and Feishu's document hold the same, but for what the lens changes (§5.2).
fn same(local: &Document, feishu: &Document) -> bool { lens::equivalent(&lens::down(local).0, feishu) }

fn ids_of(t: &Tagged) -> BTreeMap<String, String> {
    fn walk(bs: &[Block], ids: &[Ids], out: &mut BTreeMap<String, String>) { for (b, i) in bs.iter().zip(ids) { out.insert(i.id.clone(), crate::merge::key(b)); walk(&b.children, &i.children, out) } }
    let mut out = BTreeMap::new();
    walk(&t.doc.blocks, &t.ids, &mut out);
    out
}

/// Local and Feishu edits in turn, synced after each step: the two sides come together, no
/// side's new words are lost (they are in the document or in the conflict record), and a block
/// only this side's edits left alone keeps its id.
#[test]
fn random_edits_on_both_sides_come_together() {
    let base0 = parse(crate::merge::tests::NESTED).unwrap();
    for seed in 1..=seeds() {
        let mut rng = Rng(seed * 0x51_7cc1_b727 + 11);
        let f = FakeFeishu::new();
        let doc = f.add_doc(&serialize(&base0));
        let (l, k) = (MemDoc::default(), MemKeep::default());
        sync(&f, &l, &k, &doc).unwrap();
        assert!(same(&l.doc(), &f.document(&doc).unwrap()), "seed {seed}: first sync");
        for step in 0..8 {
            let before_local = l.doc();
            let before_feishu = f.tagged(&doc).unwrap();
            let who = rng.below(3);
            if who != 1 { l.set(&edited(&before_local, &mut rng)) }
            if who != 0 { for _ in 0..1 + rng.below(3) { feishu_edit(&f, &doc, &mut rng) } }
            let fault = rng.below(10);
            match fault {
                0 => f.lose_reply(1),
                1 => f.rate_limit(1 + rng.below(2)),
                2 => f.fail_writes(1),
                3 => { let id = f.find(&doc, "结尾"); if let Some(id) = id { f.race(&doc, vec![Op::EditText { block: id, xml: format!("结尾 {}", word(&mut rng)) }]) } }
                _ => {}
            }
            let ours = l.doc();
            let theirs = f.tagged(&doc).unwrap();
            // Blocks held back from an earlier conflict make the sides differ on purpose.
            let held = !k.state(&doc).held.is_empty();
            let (new_here, new_there) = (&words(&ours) - &words(&before_local), &words(&theirs.doc) - &words(&before_feishu.doc));
            let mut out = None;
            for _ in 0..4 { match sync(&f, &l, &k, &doc) { Ok(o) => { out = Some(o); break } Err(_) => continue } }
            let o = out.unwrap_or_else(|| panic!("seed {seed} step {step}: never synced"));
            f.calm();
            let merged = l.doc();
            assert!(read_tagged(&f.xml(&doc).unwrap()).is_ok(), "seed {seed} step {step}: Feishu's ids don't line up");
            let mut kept = words(&merged);
            if let Some(c) = &o.conflict { kept.extend(words(&parse(std::str::from_utf8(&c.theirs).unwrap()).unwrap())) }
            kept.extend(words(&f.document(&doc).unwrap()));
            for w in new_here.iter().chain(&new_there) { assert!(kept.contains(w), "seed {seed} step {step}: {w} lost\nlocal {}\nfeishu {}", xml(&merged), xml(&f.document(&doc).unwrap())) }
            // Only one side changed: the other takes it whole.
            // (Someone's edit in the write's window is a third side.)
            if who == 0 && o.conflict.is_none() && fault != 3 && !held { assert!(same(&ours, &f.document(&doc).unwrap()), "seed {seed} step {step}: local only\nlocal {}\nfeishu {}", xml(&ours), xml(&f.document(&doc).unwrap())) }
            if who == 1 && o.conflict.is_none() && !held { assert!(same(&merged, &theirs.doc), "seed {seed} step {step}: Feishu only\nlocal {}\nfeishu {}", xml(&merged), xml(&theirs.doc)) }
            // Blocks untouched by the push kept their ids.
            if who == 1 && !held {
                let (a, b) = (ids_of(&theirs), ids_of(&f.tagged(&doc).unwrap()));
                assert!(a.iter().all(|(id, key)| b.get(id) == Some(key)), "seed {seed} step {step}: ids changed with nothing to push");
            }
            // A conflict: the person picks.
            let mut found = o.conflict;
            for _ in 0..3 {
                let Some(c) = found.take() else { break };
                let pick = if rng.below(2) == 0 { Pick::Mine } else { Pick::Theirs };
                let now = conflict::apply(l.0.borrow().as_deref().unwrap(), &c, pick);
                if let Some(now) = now { *l.0.borrow_mut() = Some(now) }
                release(&k, &doc).unwrap();
                found = sync(&f, &l, &k, &doc).unwrap().conflict;
            }
            // The window's edit comes down the round after.
            if fault == 3 { let o = sync(&f, &l, &k, &doc).unwrap(); assert!(o.conflict.is_none() || !k.state(&doc).held.is_empty(), "seed {seed} step {step}") }
            if k.state(&doc).held.is_empty() {
                assert!(same(&l.doc(), &f.document(&doc).unwrap()), "seed {seed} step {step}: apart after sync\nlocal {}\nfeishu {}", xml(&l.doc()), xml(&f.document(&doc).unwrap()));
                // Settled: nothing more to send.
                let o = sync(&f, &l, &k, &doc).unwrap();
                assert!(o.pushed == 0 && !o.wrote, "seed {seed} step {step}: not settled {o:?}\nlocal {}\nfeishu {}", xml(&l.doc()), f.xml(&doc).unwrap());
            }
        }
    }
}

// ------------------------------------------------------------ images and attachments

#[derive(Default)]
struct MemAssets { files: RefCell<BTreeMap<String, Vec<u8>>> }
impl LocalAssets for MemAssets {
    fn read(&self, src: &str) -> Result<Vec<u8>> { self.files.borrow().get(src).cloned().ok_or_else(|| Error::Local(format!("没有 {src}"))) }
    fn save(&self, name: &str, bytes: &[u8]) -> Result<String> { let s = format!(".assets/{}", asset_name(name, bytes)); self.files.borrow_mut().insert(s.clone(), bytes.to_vec()); Ok(s) }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-one-picture";

fn sync_with(f: &FakeFeishu, a: &MemAssets, l: &MemDoc, k: &MemKeep, doc: &str) -> DocOutcome {
    sync_doc(f, l, k, doc, &DocOptions { assets: Some(Assets { feishu: f, local: a }), ..opts() }).unwrap()
}

/// Each image and attachment of a document: (image?, source kind, source).
fn media_of(d: &Document) -> Vec<(bool, String, String)> {
    let mut d = d.clone();
    let mut out = vec![];
    each_media(&mut d.blocks, &mut |image, kind, src, _| out.push((image, kind.clone(), src.clone())));
    out
}

#[test]
fn a_picture_on_feishu_comes_down_once_into_assets() {
    let f = FakeFeishu::new();
    let t = f.add_media(PNG);
    let doc = f.add_doc(&format!("<title>笔记</title>\n<p>前</p>\n<img src=\"{t}\"/>\n"));
    let (l, k, a) = (MemDoc::default(), MemKeep::default(), MemAssets::default());
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert!(o.wrote && o.pushed == 0, "{o:?}");
    let m = media_of(&l.doc());
    assert_eq!(m.len(), 1);
    assert!(m[0].2.starts_with(".assets/") && m[0].2.ends_with(".png"), "{m:?}");
    assert_eq!(a.files.borrow().get(&m[0].2).map(Vec::as_slice), Some(PNG));
    assert_eq!(k.state(&doc).base.unwrap().assets.get(&t), Some(&m[0].2));
    // Again: nothing downloaded, nothing pushed, the file as it was.
    let calls = f.calls();
    a.files.borrow_mut().clear();
    edit_local(&l, |d| d.blocks[0].text = RichText::plain("前，改"));
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert_eq!(o.pushed, 1, "{o:?}");
    assert!(a.files.borrow().is_empty(), "downloaded again");
    assert!(f.calls() > calls);
    assert_eq!(media_of(&f.document(&doc).unwrap()), vec![(true, "src".into(), t)]);
}

#[test]
fn a_picture_added_here_goes_up_in_three_steps_and_only_once() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    let a = MemAssets::default();
    a.files.borrow_mut().insert(".assets/p.png".into(), PNG.to_vec());
    edit_local(&l, |d| d.blocks.insert(1, parse_blocks("<img src=\".assets/p.png\" width=\"200\"/>").unwrap().remove(0)));
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert!(o.warnings.is_empty() && o.pushed == 1, "{o:?}");
    assert_eq!(f.uploads(), 1);
    let theirs = f.document(&doc).unwrap();
    let m = media_of(&theirs);
    assert_eq!(m.len(), 1);
    assert_eq!(f.media(&m[0].2).as_deref(), Some(PNG));
    assert_eq!(texts(&theirs), ["一", "", "二"]);
    // The file keeps its path; the base knows the token, so nothing is sent again.
    assert_eq!(media_of(&l.doc()), vec![(true, "src".into(), ".assets/p.png".into())]);
    let st = k.state(&doc);
    assert_eq!(st.base.as_ref().unwrap().assets.get(&m[0].2).map(String::as_str), Some(".assets/p.png"));
    assert_eq!(st.base.unwrap().revision, f.revision_of(&doc).unwrap());
    let w = f.writes();
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert_eq!((o.pushed, o.wrote, f.writes(), f.uploads()), (0, false, w, 1));
    // The same picture once more: its token again, no upload.
    edit_local(&l, |d| d.blocks.push(parse_blocks("<img src=\".assets/p.png\"/>").unwrap().remove(0)));
    sync_with(&f, &a, &l, &k, &doc);
    assert_eq!(f.uploads(), 1);
    assert_eq!(media_of(&f.document(&doc).unwrap()).iter().filter(|x| x.2 == m[0].2).count(), 2);
}

#[test]
fn attachments_go_both_ways_with_their_names() {
    let f = FakeFeishu::new();
    let t = f.add_media(b"%PDF-1.4 report");
    let doc = f.add_doc(&format!("<title>笔记</title>\n<figure view-type=\"Card\"><source token=\"{t}\" name=\"报告.pdf\"/></figure>\n<p>正文</p>\n"));
    let (l, k, a) = (MemDoc::default(), MemKeep::default(), MemAssets::default());
    sync_with(&f, &a, &l, &k, &doc);
    let here = l.doc();
    let BlockKind::File(file) = &here.blocks[0].kind else { panic!("{}", xml(&here)) };
    assert_eq!((file.src_kind.as_str(), file.name.as_str()), ("path", "报告.pdf"));
    assert!(file.src.ends_with("-报告.pdf"), "{}", file.src);
    assert_eq!(a.files.borrow().get(&file.src).map(Vec::as_slice), Some(&b"%PDF-1.4 report"[..]));
    // One added here goes up.
    a.files.borrow_mut().insert(".assets/表.xlsx".into(), b"PK sheet".to_vec());
    edit_local(&l, |d| d.blocks.push(parse_blocks("<figure view-type=\"Preview\"><source path=\".assets/表.xlsx\" name=\"表.xlsx\"/></figure>").unwrap().remove(0)));
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert!(o.warnings.is_empty(), "{o:?}");
    let m = media_of(&f.document(&doc).unwrap());
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].2.as_str(), m[1].1.as_str()), (t.as_str(), "token"));
    assert_eq!(f.media(&m[1].2).as_deref(), Some(&b"PK sheet"[..]));
    assert_eq!(f.uploads(), 1);
}

#[test]
fn an_upload_that_fails_leaves_an_empty_block_the_next_round_fills() {
    let (f, l, k, doc) = linked(&["一"]);
    let a = MemAssets::default();
    a.files.borrow_mut().insert(".assets/p.png".into(), PNG.to_vec());
    edit_local(&l, |d| d.blocks.push(parse_blocks("<img src=\".assets/p.png\"/>").unwrap().remove(0)));
    f.fail_uploads(1);
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert_eq!(o.warnings.len(), 1, "{o:?}");
    assert_eq!(media_of(&f.document(&doc).unwrap()), vec![(true, "src".into(), String::new())]);
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert!(o.warnings.is_empty(), "{o:?}");
    let m = media_of(&f.document(&doc).unwrap());
    assert_eq!(m.len(), 1, "{m:?} {o:?} {:?}", f.xml(&doc));
    assert_eq!(f.media(&m[0].2).as_deref(), Some(PNG));
    assert_eq!(media_of(&l.doc()), vec![(true, "src".into(), ".assets/p.png".into())]);
    // Settled.
    let o = sync_with(&f, &a, &l, &k, &doc);
    assert_eq!((o.pushed, f.uploads()), (0, 1));
}

#[test]
fn a_lost_answer_to_a_write_with_a_picture_ends_with_one_picture() {
    let (f, l, k, doc) = linked(&["一"]);
    let a = MemAssets::default();
    a.files.borrow_mut().insert(".assets/p.png".into(), PNG.to_vec());
    edit_local(&l, |d| d.blocks.push(parse_blocks("<img src=\".assets/p.png\"/>").unwrap().remove(0)));
    f.lose_reply(1);
    assert!(sync_doc(&f, &l, &k, &doc, &DocOptions { assets: Some(Assets { feishu: &f, local: &a }), ..opts() }).is_err());
    assert!(k.state(&doc).pending.is_some());
    sync_with(&f, &a, &l, &k, &doc);
    let theirs = f.document(&doc).unwrap();
    let m = media_of(&theirs);
    assert_eq!(m.len(), 1, "{}", xml(&theirs));
    assert_eq!(f.media(&m[0].2).as_deref(), Some(PNG));
    assert_eq!(texts(&theirs), ["一", ""]);
}

#[test]
fn without_assets_sources_stay_as_they_are() {
    let f = FakeFeishu::new();
    let t = f.add_media(PNG);
    let doc = f.add_doc(&format!("<title>笔记</title>\n<img src=\"{t}\"/>\n"));
    let (l, k) = (MemDoc::default(), MemKeep::default());
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(media_of(&l.doc()), vec![(true, "src".into(), t)]);
}

#[test]
fn asset_names_come_from_the_content() {
    assert_eq!(asset_name("image.png", b"x"), asset_name("image.png", b"x"));
    assert_ne!(asset_name("image.png", b"x"), asset_name("image.png", b"y"));
    assert!(asset_name("image.jpg", b"x").ends_with(".jpg"));
    let n = asset_name("a/b:c.pdf", b"x");
    assert!(n.ends_with("-a_b_c.pdf") && !n.contains('/'), "{n}");
    let dir = std::env::temp_dir().join(format!("quiet-feishu-assets-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let fa = FolderAssets { root: dir.clone() };
    let s = fa.save("image.png", PNG).unwrap();
    assert!(s.starts_with(".assets/"), "{s}");
    assert_eq!(fa.save("image.png", PNG).unwrap(), s);
    assert_eq!(fa.read(&s).unwrap(), PNG);
    assert!(fa.read("../x").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

/// What a document shows, block by block: text, or the bytes of its picture.
fn shown(d: &Document, bytes: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
    d.blocks.iter().map(|b| match &b.kind {
        BlockKind::Image { src, .. } => format!("图 {:?}", bytes(src).map(|b| String::from_utf8_lossy(&b).into_owned())),
        _ => b.text.plain_text(),
    }).collect()
}

/// Pictures added, removed and moved on both sides, with uploads failing and answers lost: the
/// two sides show the same pictures, each came down or went up once, and none is left empty.
#[test]
fn random_pictures_on_both_sides_come_together() {
    for seed in 1..=seeds() {
        let mut rng = Rng(seed * 0x2545_f491 + 7);
        let f = FakeFeishu::new();
        let doc = f.add_doc(&paragraphs("笔记", &["一", "二", "三"]));
        let (l, k, a) = (MemDoc::default(), MemKeep::default(), MemAssets::default());
        let pics: Vec<String> = (0..3).map(|i| { let s = format!(".assets/p{i}.png"); a.files.borrow_mut().insert(s.clone(), format!("\u{89}PNG-local-{i}").into_bytes()); s }).collect();
        sync_with(&f, &a, &l, &k, &doc);
        for step in 0..10 {
            let who = rng.below(3);
            if who != 1 {
                let mut d = l.doc();
                let n = d.blocks.len();
                match rng.below(3) {
                    0 => d.blocks.insert(rng.below(n + 1), parse_blocks(&format!("<img src=\"{}\"/>", pics[rng.below(3)])).unwrap().remove(0)),
                    1 if n > 1 => { d.blocks.remove(rng.below(n)); }
                    _ => { let at = rng.below(n); d.blocks[at].text = RichText::plain(word(&mut rng)) }
                }
                l.set(&d);
            }
            if who != 0 {
                let t = f.add_media(format!("\u{89}PNG-feishu-{seed}-{step}").as_bytes());
                let (c, at) = (rng.below(3), rng.below(8));
                f.edit(&doc, |lv, id| {
                    let n = lv.nodes.len();
                    match c {
                        0 => lv.nodes.insert(at % (n + 1), LiveBlock { id: id(), block: parse_blocks(&format!("<img src=\"{t}\"/>")).unwrap().remove(0), kids: vec![] }),
                        1 if n > 1 => { lv.nodes.remove(at % n); }
                        _ if n > 1 => { let x = lv.nodes.remove(at % n); lv.nodes.insert(at % n, x) }
                        _ => {}
                    }
                });
            }
            match rng.below(6) { 0 => f.fail_uploads(1), 1 => f.lose_reply(1), 2 => f.fail_writes(1), _ => {} }
            let opts = DocOptions { assets: Some(Assets { feishu: &f, local: &a }), ..opts() };
            let pick = |o: DocOutcome| if let Some(c) = o.conflict {
                if let Some(now) = conflict::apply(l.0.borrow().as_deref().unwrap(), &c, Pick::Mine) { *l.0.borrow_mut() = Some(now) }
                release(&k, &doc).unwrap();
            };
            for _ in 0..4 { if let Ok(o) = sync_doc(&f, &l, &k, &doc, &opts) { pick(o); break } }
            f.calm();
            // Settle: a failed upload goes the round after; a conflict, the person keeps theirs.
            for _ in 0..3 { pick(sync_doc(&f, &l, &k, &doc, &opts).unwrap()) }
            if !k.state(&doc).held.is_empty() { continue }
            let (here, there) = (l.doc(), f.document(&doc).unwrap());
            let files = a.files.borrow().clone();
            let a_side = shown(&here, &|s| files.get(s).cloned());
            let b_side = shown(&there, &|t| f.media(t));
            assert_eq!(a_side, b_side, "seed {seed} step {step}\nlocal {}\nfeishu {}", xml(&here), xml(&there));
            assert!(media_of(&there).iter().all(|m| !m.2.is_empty() && f.media(&m.2).is_some()), "seed {seed} step {step}: an empty picture on Feishu\n{}", xml(&there));
            assert!(media_of(&here).iter().all(|m| files.contains_key(&m.2)), "seed {seed} step {step}: a picture here without its file\n{}", xml(&here));
        }
    }
}

// ------------------------------------------------------------ the lens

#[test]
fn what_feishu_cant_hold_stays_here_through_its_edits() {
    let f = FakeFeishu::new();
    let doc = f.add_doc(&paragraphs("笔记", &[]));
    let (l, k) = (MemDoc::default(), MemKeep::default());
    l.set_xml("<title>笔记</title>\n<p align=\"justify\" background-color=\"light-blue\">两端对齐的段</p>\n<p>别的</p>\n");
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(o.losses.contains(&lens::Loss::Align) && o.losses.contains(&lens::Loss::BlockColors), "{o:?}");
    let theirs = f.document(&doc).unwrap();
    assert_eq!((theirs.blocks[0].align, theirs.blocks[0].bg.is_none()), (Align::Left, true), "{}", xml(&theirs));
    let rich = xml(&l.doc());
    // Settled, though the two differ.
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(o.pushed == 0 && !o.wrote, "{o:?}");
    // Feishu edits another block: the rich one stays.
    let other = f.find(&doc, "别的").unwrap();
    f.other(&doc, &[Op::EditText { block: other, xml: "别的，飞书改".into() }]).unwrap();
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(o.wrote && o.pushed == 0, "{o:?}");
    assert_eq!(xml(&l.doc()), rich.replace("别的", "别的，飞书改"));
    // Feishu edits the rich block's text: its text comes down, what Feishu can't show stays.
    let p = f.find(&doc, "两端对齐的段").unwrap();
    f.other(&doc, &[Op::EditText { block: p, xml: "两端对齐的段，飞书改".into() }]).unwrap();
    sync(&f, &l, &k, &doc).unwrap();
    let here = l.doc();
    assert_eq!((here.blocks[0].text.plain_text().as_str(), here.blocks[0].align), ("两端对齐的段，飞书改", Align::Justify), "{}", xml(&here));
    assert!(here.blocks[0].bg.is_some());
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(o.pushed == 0 && !o.wrote, "{o:?}");
}

#[test]
fn feishus_own_spellings_are_not_changes() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    // Feishu writes the colour of a run its own way: equivalent, nothing to send or take.
    let one = f.find(&doc, "一").unwrap();
    let rgb = super::super::enums::css(super::super::enums::Palette::Text, "red").unwrap();
    assert!(rgb.starts_with("rgb"), "{rgb}");
    f.edit(&doc, |lv, _| { if let Some(b) = lv.block(&one) { *b = parse_blocks(&format!("<p><span text-color=\"{rgb}\">一</span></p>")).unwrap().remove(0) } });
    edit_local(&l, |d| d.blocks[0] = parse_blocks("<p><span text-color=\"red\">一</span></p>").unwrap().remove(0));
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(o.pushed, 0, "{o:?}");
    let ops = diff(&read_tagged(&f.xml(&doc).unwrap()).unwrap(), &lens::down(&l.doc()).0);
    assert!(ops.is_empty(), "{ops:?}");
}

// ------------------------------------------------------------ no base

/// A file and a Feishu document that weren't synced on this device (another device linked them).
fn unlinked(local: &str, feishu: &str) -> (FakeFeishu, MemDoc, MemKeep, String) {
    let f = FakeFeishu::new();
    let doc = f.add_doc(feishu);
    let (l, k) = (MemDoc::default(), MemKeep::default());
    l.set_xml(local);
    (f, l, k, doc)
}

#[test]
fn without_a_base_what_both_hold_is_kept_once() {
    let (f, l, k, doc) = unlinked("<title>笔记</title>\n<p>一</p>\n<p>二</p>\n<p>三，本地</p>\n<blockquote>\n  <p>里一</p>\n  <p>里二，本地</p>\n</blockquote>\n",
        "<title>笔记</title>\n<p>一</p>\n<p>二</p>\n<p>三，飞书</p>\n<blockquote>\n  <p>里一</p>\n  <p>里二，飞书</p>\n</blockquote>\n");
    let o = sync(&f, &l, &k, &doc).unwrap();
    let here = l.doc();
    // Both changed the same places: ours here, theirs in the record (the bar), nothing twice.
    let all = xml(&here);
    let c = o.conflict.expect("a conflict");
    let theirs = String::from_utf8(c.theirs.clone()).unwrap();
    for (w, n) in [("<p>一</p>", 1), ("<p>二</p>", 1), ("三，本地", 1), ("<p>里一</p>", 1), ("里二，本地", 1)] {
        assert_eq!(all.matches(w).count(), n, "{w} in {all}");
    }
    assert!(theirs.contains("三，飞书") && theirs.contains("里二，飞书"), "{theirs}");
    assert_eq!(here.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Quote)).count(), 1, "{all}");
    // Feishu keeps its own until the person picks.
    let there = xml(&f.document(&doc).unwrap());
    assert!(there.contains("三，飞书") && there.matches("<p>一</p>").count() == 1, "{there}");
}

#[test]
fn without_a_base_the_same_under_the_lens_is_the_same() {
    // Here: justified (Feishu can't); there: as Feishu holds it. One document, not two.
    let (f, l, k, doc) = unlinked("<title>笔记</title>\n<p align=\"justify\">一</p>\n<p>二</p>\n", "<title>笔记</title>\n<p>一</p>\n<p>二</p>\n");
    let o = sync(&f, &l, &k, &doc).unwrap();
    assert!(!o.wrote && o.pushed == 0 && o.conflict.is_none(), "{o:?}");
    assert_eq!(l.doc().blocks[0].align, Align::Justify);
    assert_eq!(texts(&f.document(&doc).unwrap()), ["一", "二"]);
}

// ------------------------------------------------------------ online, with a real test tenant

#[cfg(not(target_family = "wasm"))]
mod online {
    use super::super::super::api::{Api, Fixed};
    use super::super::super::doc::DocsAi;
    use super::super::super::media::Media;
    use super::super::super::tree::Tree as Wiki;
    use super::super::super::Brand;
    use super::*;
    use std::sync::Arc;

    // The test tenant's folder and wiki space (the same as the client's online test).
    const TEST_FOLDER: &str = "NNnkfr4pJlDqmtdOUABcVazfnch";
    const TEST_SPACE: &str = "7715878539450387700";

    /// A 1×1 PNG.
    const DOT: [u8; 70] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 2, 1, 0xa5, 0xd1, 0xa0, 0x6e, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82];

    fn api() -> Arc<Api> {
        let token = std::env::var("FEISHU_TEST_TOKEN").ok().filter(|t| !t.trim().is_empty()).expect("set FEISHU_TEST_TOKEN");
        Arc::new(Api::simple(Brand::Feishu, Arc::new(crate::remote::UreqHttp::new(None)), Arc::new(Fixed(token.trim().into()))))
    }

    fn uuid() -> String { uuid::Uuid::new_v4().to_string() }

    fn drive_doc(doc: &str) -> Node { Node { token: doc.into(), obj: doc.into(), kind: NodeKind::Docx, title: String::new(), parent: String::new(), has_child: false, edited: 0, url: String::new() } }

    fn feishu_texts(d: &DocsAi, doc: &str) -> Vec<String> { texts(&read_tagged(&d.fetch(doc).unwrap().xml).unwrap().doc) }

    /// A 数据表 in a document: embedded as a base on Feishu where the page has it, its records
    /// in it, then settled. `FEISHU_TEST_TOKEN="$(~/.local/bin/feishu-test-token)" cargo test -p
    /// fdl_core --release online_l7 -- --ignored --nocapture`; made in the test folder as
    /// 「（可删）」 and deleted after (its base with it).
    #[test]
    #[ignore]
    fn online_l7_a_table_in_a_document() {
        let api = api();
        let d = DocsAi::new(api.clone());
        let doc = d.create(&Parent::Folder(TEST_FOLDER.into()), "<title>Quiet L7 在线测试（可删）</title><p>上面</p><p>下面</p>").unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table_in_document(&api, &d, &doc)));
        Wiki::new(api).delete(&drive_doc(&doc)).unwrap();
        if let Err(e) = r { std::panic::resume_unwind(e) }
    }

    fn table_in_document(api: &Arc<Api>, d: &DocsAi, doc: &str) {
        use super::super::super::{bitable::{self, Bitable, FeishuBase}, table_sync};
        let root = std::env::temp_dir().join(format!("quiet-feishu-l7-{}", uuid()));
        let dir = root.join(".state");
        std::fs::create_dir_all(root.join(".assets")).unwrap();
        crate::table::sqlite::create(&root.join(".assets/任务.sqlite"), &table_sync::tests::sample()).unwrap();
        let fb = Bitable { api: api.clone() };
        let embed = |doc: &str| bitable::embed(api, doc, doc, -1);
        let create = |_: &Parent, _: &str, _: &str| -> Result<Node> { Err(Error::Other("not here".into())) };
        let ts = TableSync { feishu: &fb, root: &root, dir: &dir, embed: &embed, create: &create, options: table_sync::Options::default() };
        let (l, k) = (MemDoc::default(), MemKeep::default());
        let opts = DocOptions { path: "在线.xml", now: 1, token: &uuid, assets: None, boards: None, tables: Some(ts), pages: None };
        sync_doc(d, &l, &k, doc, &opts).unwrap();
        assert_eq!(texts(&l.doc()), ["上面", "下面"]);
        edit_local(&l, |x| x.blocks.insert(1, Block::new(BlockKind::DataTable(crate::table::TableRef::new(".assets/任务.sqlite")), RichText::default())));
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("up: {o:?}");
        let there = read_tagged(&d.fetch(doc).unwrap().xml).unwrap().doc;
        eprintln!("{}", xml(&there));
        assert_eq!(super::tables::shape(&there), ["上面", "[表]", "下面"]);
        let (app, table) = super::tables::bitables(&there).remove(0);
        let ts_there = fb.tables(&app).unwrap();
        assert_eq!(ts_there.iter().map(|t| (t.table_id.as_str(), t.name.as_str())).collect::<Vec<_>>(), [(table.as_str(), "任务")]);
        assert_eq!(fb.records(&app, &table, None).unwrap().len(), 3);
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("again: {o:?}");
        assert!(o.pushed == 0 && !o.wrote && o.tables.conflicts == 0, "{o:?}");
        assert_eq!(super::tables::datatables(&l.doc()).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// One document both ways, with a picture: `FEISHU_TEST_TOKEN="$(~/.local/bin/feishu-test-token)"
    /// cargo test -p fdl_core --release online_l3 -- --ignored --nocapture`. Made in the test folder
    /// as 「（可删）」 and deleted after.
    #[test]
    #[ignore]
    fn online_l3_one_document() {
        let api = api();
        let (d, m) = (DocsAi::new(api.clone()), Media::new(api.clone()));
        let doc = d.create(&Parent::Folder(TEST_FOLDER.into()), "<title>Quiet L3 在线测试（可删）</title><p>一</p><p>二</p><p>三</p>").unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one_document(&d, &m, &doc)));
        Wiki::new(api).delete(&drive_doc(&doc)).unwrap();
        if let Err(e) = r { std::panic::resume_unwind(e) }
    }

    fn one_document(d: &DocsAi, m: &Media, doc: &str) {
        let (l, k, a) = (MemDoc::default(), MemKeep::default(), MemAssets::default());
        a.files.borrow_mut().insert(".assets/dot.png".into(), DOT.to_vec());
        let opts = DocOptions { path: "在线.xml", now: 1, token: &uuid, assets: Some(Assets { feishu: m, local: &a }), boards: None, tables: None, pages: None };
        // Down.
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("first: {o:?}");
        assert_eq!(texts(&l.doc()), ["一", "二", "三"]);
        // Both sides, different blocks.
        edit_local(&l, |x| x.blocks[0].text = RichText::plain("一，本地改"));
        let f = d.fetch(doc).unwrap();
        let t = read_tagged(&f.xml).unwrap();
        d.apply(doc, f.revision, &[Op::EditText { block: t.ids[2].id.clone(), xml: "三，飞书改".into() }], &uuid()).unwrap();
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("both: {o:?}");
        assert!(o.wrote && o.pushed > 0 && o.conflict.is_none(), "{o:?}");
        assert_eq!(texts(&l.doc()), ["一，本地改", "二", "三，飞书改"]);
        assert_eq!(feishu_texts(d, doc), ["一，本地改", "二", "三，飞书改"]);
        // The block Feishu didn't touch kept its id.
        assert_eq!(read_tagged(&d.fetch(doc).unwrap().xml).unwrap().ids[1].id, t.ids[1].id);
        // A picture, up in three steps.
        edit_local(&l, |x| x.blocks.insert(1, parse_blocks("<img src=\".assets/dot.png\"/>").unwrap().remove(0)));
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("picture: {o:?}");
        assert!(o.warnings.is_empty(), "{o:?}");
        let there = read_tagged(&d.fetch(doc).unwrap().xml).unwrap().doc;
        let media = media_of(&there);
        assert_eq!(media.len(), 1, "{}", xml(&there));
        assert_eq!(m.download(&media[0].2).unwrap(), DOT);
        // Feishu gave the new picture its own display size: that comes down once (an image
        // without a size is shown at Feishu's default; the lens doesn't count it as the same yet).
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("size: {o:?}");
        assert!(o.pushed == 0 && o.conflict.is_none(), "{o:?}");
        // Settled: nothing more either way.
        let o = sync_doc(d, &l, &k, doc, &opts).unwrap();
        eprintln!("settled: {o:?}");
        assert!(o.pushed == 0 && !o.wrote, "{o:?}");
    }

    /// A small tree in the test wiki space, under a node made for it and deleted after (all its
    /// nodes with it): a page made here goes up, a node made there comes down, a rename goes up.
    #[test]
    #[ignore]
    fn online_l3_a_small_tree() {
        let api = api();
        let (d, t) = (DocsAi::new(api.clone()), Wiki::new(api.clone()));
        let space = Parent::Wiki { space: TEST_SPACE.into(), node: String::new() };
        let top = t.create(&space, "", "Quiet L3 树（可删）").unwrap();
        let root = Parent::Wiki { space: TEST_SPACE.into(), node: top.token.clone() };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a_small_tree(&d, &t, &root)));
        fn all(t: &Wiki, root: &Parent, parent: &str, out: &mut Vec<Node>) {
            for n in t.children(root, parent).unwrap_or_default() { if n.has_child { all(t, root, &n.token, out) } out.push(n) }
        }
        let mut nodes = vec![];
        all(&t, &root, "", &mut nodes);
        for n in nodes { let _ = t.delete(&n); }
        t.delete(&top).unwrap();
        if let Err(e) = r { std::panic::resume_unwind(e) }
    }

    fn a_small_tree(d: &DocsAi, t: &Wiki, root: &Parent) {
        let tmp = std::env::temp_dir().join(format!("quiet-feishu-online-{}", uuid()));
        let dir = StateDir::new(&tmp, "dev", "online");
        let p = MemPages::new();
        let opts = TreeOptions { now: 1, token: &uuid, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None };
        let titles = || t.children(root, "").unwrap().into_iter().map(|n| n.title).collect::<Vec<_>>();
        // Up.
        let mine = p.add("", "本地页（可删）", Some("<title>本地页（可删）</title>\n<p>本地写的</p>\n"));
        let o = sync_tree(t, d, &p, &dir, root, &opts).unwrap();
        eprintln!("up: {o:?}");
        let node = t.children(root, "").unwrap().into_iter().find(|n| n.title == "本地页（可删）").expect("made on Feishu");
        assert_eq!(feishu_texts(d, &node.obj), ["本地写的"]);
        // Down.
        let n = t.create(root, "", "飞书页（可删）").unwrap();
        let f = d.fetch(&n.obj).unwrap();
        d.apply(&n.obj, f.revision, &[Op::Insert { at: Anchor::End(n.obj.clone()), xml: "<p>飞书写的</p>".into() }], &uuid()).unwrap();
        let o = sync_tree(t, d, &p, &dir, root, &opts).unwrap();
        eprintln!("down: {o:?}");
        let page = p.by_title("飞书页（可删）").expect("made here");
        assert!(texts(&parse(std::str::from_utf8(page.doc.as_deref().unwrap()).unwrap()).unwrap()).contains(&"飞书写的".to_string()));
        // A rename goes up.
        p.rename(&mine, "本地页 改名（可删）").unwrap();
        let o = sync_tree(t, d, &p, &dir, root, &opts).unwrap();
        eprintln!("rename: {o:?}");
        assert!(titles().contains(&"本地页 改名（可删）".to_string()), "{:?}", titles());
        // Settled.
        let o = sync_tree(t, d, &p, &dir, root, &opts).unwrap();
        eprintln!("settled: {o:?}");
        assert_eq!((o.pulled, o.pushed, o.renamed, o.moved), (0, 0, 0, 0), "{o:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

// ------------------------------------------------------------ boards (L6)

use super::super::board::{FakeBoard, FeishuBoard};
use std::rc::Rc;

/// Feishu's whiteboards in memory, one [`FakeBoard`] each by token.
#[derive(Default)]
struct Whiteboards(RefCell<BTreeMap<String, Rc<FakeBoard>>>);
impl Whiteboards {
    fn get(&self, t: &str) -> Rc<FakeBoard> { self.0.borrow_mut().entry(t.into()).or_insert_with(|| Rc::new(FakeBoard::new())).clone() }
    fn writes(&self) -> usize { self.0.borrow().values().map(|b| b.writes()).sum() }
    /// Someone moves a node on the whiteboard (the first of its shapes).
    fn nudge(&self, t: &str, dx: i64) -> bool {
        let b = self.get(t);
        let n = b.nodes.lock().unwrap().iter().find(|n| n["type"] == "composite_shape" && n.get("parent_id").is_none()).cloned();
        let Some(n) = n else { return false };
        let x = n["x"].as_f64().unwrap_or(0.) as i64 + dx;
        b.update(t, n["id"].as_str().unwrap(), &serde_json::json!({ "node": { "type": "composite_shape", "x": x } })).unwrap();
        true
    }
}
impl FeishuBoard for Whiteboards {
    fn nodes(&self, b: &str) -> Result<Vec<serde_json::Value>> { self.get(b).nodes(b) }
    fn create(&self, b: &str, nodes: &[serde_json::Value], overwrite: bool, token: &str) -> Result<Vec<String>> { self.get(b).create(b, nodes, overwrite, token) }
    fn update(&self, b: &str, id: &str, node: &serde_json::Value) -> Result<()> { self.get(b).update(b, id, node) }
    fn delete(&self, b: &str, ids: &[String]) -> Result<()> { self.get(b).delete(b, ids) }
    fn upload(&self, b: &str, name: &str, bytes: &[u8]) -> Result<String> { self.get(b).upload(b, name, bytes) }
    fn download(&self, token: &str) -> Result<Vec<u8>> {
        let all: Vec<Rc<FakeBoard>> = self.0.borrow().values().cloned().collect();
        all.iter().find_map(|b| b.download(token).ok()).ok_or_else(|| Error::NotFound(token.into()))
    }
}

const BOARD: &str = include_str!("../../../tests/fixtures/board/all-elements.excalidraw");

fn board_block(b: Board) -> Block { Block::new(BlockKind::Board(Arc::new(b)), RichText::default()) }
fn a_board() -> Board { Board::from_file(BOARD).unwrap() }
fn boards_here(d: &Document) -> Vec<Arc<Board>> { let mut v = vec![]; super::boards_of(&d.blocks, &mut v); v }
fn tokens_there(f: &FakeFeishu, doc: &str) -> Vec<String> {
    fn walk(bs: &[Block], out: &mut Vec<String>) { for b in bs { if let Some(t) = super::whiteboard_token(b) { out.push(t) } walk(&b.children, out) } }
    let mut out = vec![];
    walk(&read_tagged(&f.xml(doc).unwrap()).unwrap().doc.blocks, &mut out);
    out
}

fn sync_boards_with(f: &FakeFeishu, w: &Whiteboards, a: &MemAssets, l: &MemDoc, k: &MemKeep, doc: &str) -> DocOutcome {
    sync_doc(f, l, k, doc, &DocOptions { assets: Some(Assets { feishu: f, local: a }), boards: Some(BoardSync { feishu: w, user: "ou_test" }), ..opts() }).unwrap()
}

#[test]
fn a_board_goes_up_as_a_whiteboard_and_comes_and_goes_both_ways() {
    let (f, l, k, doc) = linked(&["前", "后"]);
    let (w, a) = (Whiteboards::default(), MemAssets::default());
    a.files.borrow_mut().insert(".assets/x".into(), vec![]);
    edit_local(&l, |d| d.blocks.insert(1, board_block(a_board())));
    let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(o.pushed > 0 && o.warnings.is_empty(), "{o:?}");
    let t = tokens_there(&f, &doc);
    assert_eq!(t.len(), 1, "{}", f.xml(&doc).unwrap());
    assert!(!t[0].is_empty());
    assert!(!w.get(&t[0]).nodes.lock().unwrap().is_empty(), "the elements went up");
    assert_eq!(k.state(&doc).boards.len(), 1);
    assert_eq!(texts(&f.document(&doc).unwrap()), ["前", "", "后"]);
    // The local board stays a board.
    assert_eq!(boards_here(&l.doc()).len(), 1);
    // Settled.
    let bw = w.writes();
    let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(o.pushed == 0 && !o.wrote, "{o:?}");
    assert_eq!(w.writes(), bw);
    // Someone moves a shape on the whiteboard: it comes down; the document isn't touched.
    let before = boards_here(&l.doc())[0].clone();
    assert!(w.nudge(&t[0], 40));
    let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(o.wrote && o.pushed == 0, "{o:?}");
    let after = boards_here(&l.doc())[0].clone();
    assert_ne!(board_key(&before), board_key(&after));
    let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(o.pushed == 0 && !o.wrote, "{o:?}");
    // Moved here: it goes up, still the same whiteboard.
    edit_local(&l, |d| for b in &mut d.blocks { if let BlockKind::Board(bd) = &mut b.kind { let mut x = (**bd).clone(); x.elements[0].x += 25.; x.elements[0].version += 1; *bd = Arc::new(x) } });
    let bw = w.writes();
    let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(o.pushed == 0, "the document didn't change: {o:?}");
    assert!(w.writes() > bw);
    assert_eq!(tokens_there(&f, &doc), t);
    // Feishu edits a paragraph: the board isn't disturbed.
    let p = f.find(&doc, "后").unwrap();
    f.other(&doc, &[Op::EditText { block: p, xml: "后，飞书改".into() }]).unwrap();
    let keep_key = board_key(&boards_here(&l.doc())[0]);
    sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert_eq!(board_key(&boards_here(&l.doc())[0]), keep_key);
    assert_eq!(tokens_there(&f, &doc), t);
    // Removed here: its whiteboard block goes from the document, its link with it.
    edit_local(&l, |d| d.blocks.retain(|b| !matches!(b.kind, BlockKind::Board(_))));
    sync_boards_with(&f, &w, &a, &l, &k, &doc);
    assert!(tokens_there(&f, &doc).is_empty(), "{}", f.xml(&doc).unwrap());
    assert!(k.state(&doc).boards.is_empty());
}

#[test]
fn two_boards_keep_their_own_whiteboards() {
    let (f, l, k, doc) = linked(&["一"]);
    let (w, a) = (Whiteboards::default(), MemAssets::default());
    let mut small = Board::default();
    small.elements.push(a_board().elements[0].clone());
    edit_local(&l, |d| { d.blocks.push(board_block(a_board())); d.blocks.push(board_block(small.clone())) });
    sync_boards_with(&f, &w, &a, &l, &k, &doc);
    let t = tokens_there(&f, &doc);
    assert_eq!(t.len(), 2);
    assert!(w.get(&t[0]).nodes.lock().unwrap().len() > w.get(&t[1]).nodes.lock().unwrap().len(), "each its own");
    // The second edited on Feishu: only it changes here.
    let first = board_key(&boards_here(&l.doc())[0]);
    assert!(w.nudge(&t[1], 10));
    sync_boards_with(&f, &w, &a, &l, &k, &doc);
    let now = boards_here(&l.doc());
    assert_eq!(board_key(&now[0]), first);
    // Without board sync a board is a line on Feishu, as before.
    let (f2, l2, k2, doc2) = linked(&["一"]);
    edit_local(&l2, |d| d.blocks.push(board_block(a_board())));
    sync(&f2, &l2, &k2, &doc2).unwrap();
    assert!(tokens_there(&f2, &doc2).is_empty());
}

/// Boards and paragraphs edited on both sides, boards added and removed here: every board here
/// has its own whiteboard on Feishu, and a round after another moves nothing.
#[test]
fn random_boards_on_both_sides_settle() {
    for seed in 1..=seeds() / 10 + 1 {
        let mut rng = Rng(seed * 0x9e37_79b9 + 3);
        let (f, l, k, doc) = linked(&["一", "二", "三"]);
        let (w, a) = (Whiteboards::default(), MemAssets::default());
        for step in 0..6 {
            if rng.below(2) == 0 {
                let mut d = l.doc();
                let n = d.blocks.len();
                match rng.below(5) {
                    0 => { let mut b = Board::default(); b.elements.push(a_board().elements[rng.below(3)].clone()); d.blocks.insert(rng.below(n + 1), board_block(b)) }
                    1 => if let Some(i) = d.blocks.iter().position(|b| matches!(b.kind, BlockKind::Board(_))) { d.blocks.remove(i); },
                    2 => for b in &mut d.blocks { if let BlockKind::Board(bd) = &mut b.kind { let mut x = (**bd).clone(); if let Some(e) = x.elements.first_mut() { e.x += 7.; e.version += 1 } *bd = Arc::new(x); break } },
                    _ => { let i = rng.below(n); if d.blocks[i].kind.has_text() { d.blocks[i].text = RichText::plain(word(&mut rng)) } }
                }
                l.set(&d);
            }
            if rng.below(2) == 0 {
                let ts = tokens_there(&f, &doc);
                if !ts.is_empty() && rng.below(2) == 0 { w.nudge(&ts[rng.below(ts.len())], 5); }
                else if let Some(id) = f.find(&doc, "二").or_else(|| f.find(&doc, "一")) { f.other(&doc, &[Op::EditText { block: id, xml: format!("二 {}", word(&mut rng)) }]).unwrap(); }
            }
            let o = sync_boards_with(&f, &w, &a, &l, &k, &doc);
            if let Some(c) = &o.conflict { if let Some(now) = conflict::apply(l.0.borrow().as_deref().unwrap(), c, Pick::Mine) { *l.0.borrow_mut() = Some(now) } release(&k, &doc).unwrap(); sync_boards_with(&f, &w, &a, &l, &k, &doc); }
            let (bw, o) = (w.writes(), sync_boards_with(&f, &w, &a, &l, &k, &doc));
            assert!(o.pushed == 0 && !o.wrote && w.writes() == bw, "seed {seed} step {step}: not settled {o:?}\n{}", f.xml(&doc).unwrap());
            let (here, there) = (boards_here(&l.doc()), tokens_there(&f, &doc));
            assert_eq!(here.len(), there.len(), "seed {seed} step {step}: boards here and whiteboards there\n{}", f.xml(&doc).unwrap());
            assert!(there.iter().all(|t| !t.is_empty()) && there.iter().collect::<BTreeSet<_>>().len() == there.len(), "seed {seed} step {step}: {there:?}");
            assert_eq!(k.state(&doc).boards.iter().map(|b| b.token.clone()).collect::<BTreeSet<_>>(), there.iter().cloned().collect(), "seed {seed} step {step}");
        }
    }
}

// ------------------------------------------------------------ 数据表 (L7)

mod tables {
    use super::*;
    use super::super::super::bitable::{self, BField, BRecord, BTable, BView, FeishuBase, ty};
    use super::super::super::table_sync::{self, tests::{FakeBase, OPT, agree, get, sample, set}};
    use crate::table::{Base as Tables, Value};
    use serde_json::{Map, Value as Json, json};
    use std::rc::Rc;

    /// Feishu's apps, each an in-memory base; a new one comes as Feishu makes it (one blank
    /// table of two fields and three empty records).
    #[derive(Default)]
    pub(super) struct Bases { pub(super) apps: RefCell<BTreeMap<String, Rc<FakeBase>>>, next: Cell<u64> }

    impl Bases {
        pub(super) fn app(&self, a: &str) -> Rc<FakeBase> { self.apps.borrow_mut().entry(a.into()).or_default().clone() }
        pub(super) fn blank(&self) -> (String, String) {
            self.next.set(self.next.get() + 1);
            let app = format!("bas{:04}", self.next.get());
            let fb = self.app(&app);
            let t = fb.create_table(&app, "数据表", &[BField { field_name: "Multiline".into(), ty: ty::TEXT, ..Default::default() }, BField { field_name: "Single option".into(), ty: ty::SINGLE, ..Default::default() }]).unwrap();
            fb.create_records(&app, &t, &[Map::new(), Map::new(), Map::new()]).unwrap();
            (app, t)
        }
        pub(super) fn writes(&self) -> usize { self.apps.borrow().values().map(|a| a.writes()).sum() }
    }

    impl FeishuBase for Bases {
        fn tables(&self, a: &str) -> Result<Vec<BTable>> { self.app(a).tables(a) }
        fn create_table(&self, a: &str, name: &str, fields: &[BField]) -> Result<String> { self.app(a).create_table(a, name, fields) }
        fn rename_table(&self, a: &str, t: &str, name: &str) -> Result<()> { self.app(a).rename_table(a, t, name) }
        fn delete_table(&self, a: &str, t: &str) -> Result<()> { self.app(a).delete_table(a, t) }
        fn fields(&self, a: &str, t: &str) -> Result<Vec<BField>> { self.app(a).fields(a, t) }
        fn create_field(&self, a: &str, t: &str, f: &BField) -> Result<BField> { self.app(a).create_field(a, t, f) }
        fn update_field(&self, a: &str, t: &str, id: &str, f: &BField) -> Result<BField> { self.app(a).update_field(a, t, id, f) }
        fn delete_field(&self, a: &str, t: &str, id: &str) -> Result<()> { self.app(a).delete_field(a, t, id) }
        fn records(&self, a: &str, t: &str, filter: Option<&Json>) -> Result<Vec<BRecord>> { self.app(a).records(a, t, filter) }
        fn records_by_id(&self, a: &str, t: &str, ids: &[String]) -> Result<Vec<BRecord>> { self.app(a).records_by_id(a, t, ids) }
        fn create_records(&self, a: &str, t: &str, cells: &[Map<String, Json>]) -> Result<Vec<String>> { self.app(a).create_records(a, t, cells) }
        fn update_records(&self, a: &str, t: &str, cells: &[(String, Map<String, Json>)]) -> Result<()> { self.app(a).update_records(a, t, cells) }
        fn delete_records(&self, a: &str, t: &str, ids: &[String]) -> Result<()> { self.app(a).delete_records(a, t, ids) }
        fn views(&self, a: &str, t: &str) -> Result<Vec<BView>> { self.app(a).views(a, t) }
        fn create_view(&self, a: &str, t: &str, name: &str, kind: &str) -> Result<String> { self.app(a).create_view(a, t, name, kind) }
        fn update_view(&self, a: &str, t: &str, id: &str, name: Option<&str>, property: &Json) -> Result<()> { self.app(a).update_view(a, t, id, name, property) }
        fn delete_view(&self, a: &str, t: &str, id: &str) -> Result<()> { self.app(a).delete_view(a, t, id) }
        fn download(&self, token: &str) -> Result<Vec<u8>> { for a in self.apps.borrow().values() { if let Ok(b) = a.download(token) { return Ok(b) } } Err(Error::NotFound(token.into())) }
        fn upload(&self, a: &str, name: &str, bytes: &[u8]) -> Result<String> { self.app(a).upload(a, name, bytes) }
    }

    /// The bitable blocks of a Feishu document: (app, table) in order, at every depth.
    pub(super) fn bitables(d: &Document) -> Vec<(String, String)> {
        fn walk(bs: &[Block], out: &mut Vec<(String, String)>) { for b in bs { if let BlockKind::Raw { tag, xml } = &b.kind && tag == "bitable" && let Some(k) = bitable::embedded(xml) { out.push(k) } walk(&b.children, out) } }
        let mut out = vec![];
        walk(&d.blocks, &mut out);
        out
    }

    pub(super) fn datatables(d: &Document) -> Vec<crate::table::TableRef> {
        fn walk(bs: &[Block], out: &mut Vec<crate::table::TableRef>) { for b in bs { if let BlockKind::DataTable(r) = &b.kind { out.push(r.clone()) } walk(&b.children, out) } }
        let mut out = vec![];
        walk(&d.blocks, &mut out);
        out
    }

    /// The top-level blocks as words: a paragraph's text, `[表]` for a table either way.
    pub(super) fn shape(d: &Document) -> Vec<String> {
        d.blocks.iter().map(|b| match &b.kind { BlockKind::DataTable(_) => "[表]".into(), BlockKind::Raw { tag, .. } if tag == "bitable" => "[表]".into(), _ => b.text.plain_text() }).collect()
    }

    /// A library folder, its state, Feishu's documents, tree and bases.
    pub(super) struct Lib { pub f: FakeFeishu, pub bases: Bases, pub root: std::path::PathBuf, pub dir: std::path::PathBuf }

    impl Drop for Lib { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); } }

    impl Lib {
        pub(super) fn new() -> Lib {
            let root = std::env::temp_dir().join(format!("quiet-feishu-tables-{}", uuid::Uuid::new_v4()));
            let dir = root.join(".state");
            std::fs::create_dir_all(&dir).unwrap();
            Lib { f: FakeFeishu::new(), bases: Bases::default(), root, dir }
        }
        /// Someone on Feishu embeds a new base at the end of `doc`.
        pub(super) fn embed(&self, doc: &str) -> (String, String, String) {
            let (app, table) = self.bases.blank();
            let mut made = String::new();
            self.f.edit(doc, |l, new| {
                let id = new();
                made = id.clone();
                let at = Anchor::End(l.doc_id.clone());
                l.apply(&[Op::Insert { at, xml: format!("<bitable table-id=\"{table}\" token=\"{app}\"></bitable>") }], &mut || id.clone()).unwrap();
            });
            (made, app, table)
        }
        pub(super) fn with<T>(&self, f: impl FnOnce(&TableSync) -> T) -> T {
            let embed = |doc: &str| Ok(self.embed(doc));
            let create = |root: &Parent, parent: &str, title: &str| {
                let n = self.f.add_other(root, parent, title, NodeKind::Bitable);
                let (app, _) = self.bases.blank();
                let a = self.bases.app(&app); self.bases.apps.borrow_mut().insert(n.obj.clone(), a);
                Ok(n)
            };
            f(&TableSync { feishu: &self.bases, root: &self.root, dir: &self.dir, embed: &embed, create: &create, options: OPT })
        }
        pub(super) fn sync(&self, l: &MemDoc, k: &MemKeep, doc: &str) -> DocOutcome {
            self.with(|ts| sync_doc(&self.f, l, k, doc, &DocOptions { path: "笔记.xml", now: 1000, token: &token, assets: None, boards: None, tables: Some(*ts), pages: None }).unwrap())
        }
        pub(super) fn file(&self, src: &str) -> std::path::PathBuf { self.root.join(src) }
        pub(super) fn load(&self, src: &str) -> Tables { crate::table::sqlite::load(&self.file(src)).unwrap() }
        pub(super) fn save(&self, src: &str, b: &Tables) { let p = self.file(src); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); let _ = std::fs::remove_file(&p); crate::table::sqlite::create(&p, b).unwrap() }
        pub(super) fn app_of(&self, src: &str) -> String { super::super::tables::links(&self.dir).unwrap()[src].clone() }
        pub(super) fn agree(&self, src: &str) {
            let app = self.app_of(src);
            agree(&self.bases.app(&app), &self.load(src), &table_sync::load_state(&self.dir, &app).unwrap());
        }
    }

    const PAGE: &str = "<title>周报</title>\n<p>上面</p>\n<datatable src=\".assets/任务.sqlite\"/>\n<p>下面</p>\n";

    /// A 数据表 new to Feishu: a base embedded where the page has it, its table and records
    /// pushed into it (taking over the blank one Feishu made); the page stays as it was; a
    /// second round changes nothing anywhere.
    #[test]
    fn a_page_table_goes_up_as_an_embedded_base_where_it_stands() {
        let lib = Lib::new();
        lib.save(".assets/任务.sqlite", &sample());
        let (l, k) = (MemDoc::default(), MemKeep::default());
        let doc = lib.f.add_doc(&paragraphs("周报", &["上面", "下面"]));
        l.set_xml(PAGE);
        lib.sync(&l, &k, &doc);
        let d = lib.f.document(&doc).unwrap();
        assert_eq!(shape(&d), ["上面", "[表]", "下面"]);
        let (app, table) = bitables(&d).remove(0);
        assert_eq!(lib.app_of(".assets/任务.sqlite"), app);
        let fb = lib.bases.app(&app);
        let t = fb.table_named("任务");
        assert_eq!((t.t.table_id.as_str(), t.records.len()), (table.as_str(), 3));
        assert_eq!(fb.tables(&app).unwrap().len(), 1);
        lib.agree(".assets/任务.sqlite");
        assert_eq!(xml(&l.doc()), xml(&parse(PAGE).unwrap()));
        let (w, bw) = (lib.f.writes(), lib.bases.writes());
        let o = lib.sync(&l, &k, &doc);
        assert_eq!((lib.f.writes(), lib.bases.writes(), o.wrote), (w, bw, false));
        assert!(!o.losses.contains(&lens::Loss::DataTable));
    }

    /// Cells edited on both sides cross; the page is left alone.
    #[test]
    fn cells_cross_both_ways_through_the_page() {
        let lib = Lib::new();
        lib.save(".assets/任务.sqlite", &sample());
        let (l, k) = (MemDoc::default(), MemKeep::default());
        let doc = lib.f.add_doc(&paragraphs("周报", &["上面", "下面"]));
        l.set_xml(PAGE);
        lib.sync(&l, &k, &doc);
        let app = lib.app_of(".assets/任务.sqlite");
        lib.bases.app(&app).edit("任务", "甲", json!({ "数": 7 }));
        let mut b = lib.load(".assets/任务.sqlite");
        set(&mut b, "乙", "数", Value::Number(9.));
        lib.save(".assets/任务.sqlite", &b);
        let w = lib.f.writes();
        lib.sync(&l, &k, &doc);
        let b = lib.load(".assets/任务.sqlite");
        assert_eq!(get(&b, "甲", "数"), &Value::Number(7.));
        assert_eq!(lib.bases.app(&app).cell("任务", "乙", "数"), json!(9.0));
        lib.agree(".assets/任务.sqlite");
        assert_eq!(lib.f.writes(), w);
        assert_eq!(xml(&l.doc()), xml(&parse(PAGE).unwrap()));
    }

    /// A base someone embeds on Feishu comes down as a file in `.assets/` and a 数据表 block on
    /// it, in its place; the round after changes nothing.
    #[test]
    fn a_base_embedded_on_feishu_comes_down_as_a_table() {
        let lib = Lib::new();
        let (l, k) = (MemDoc::default(), MemKeep::default());
        let doc = lib.f.add_doc(&paragraphs("周报", &["上面"]));
        lib.sync(&l, &k, &doc);
        let (_, app, _) = lib.embed(&doc);
        lib.bases.app(&app).add("数据表", json!({ "Multiline": "从飞书来" }));
        let o = lib.sync(&l, &k, &doc);
        assert!(o.wrote);
        let d = l.doc();
        assert_eq!(shape(&d), ["上面", "[表]"]);
        let r = datatables(&d).remove(0);
        assert_eq!(r.src, format!(".assets/feishu-{app}.sqlite"));
        let b = lib.load(&r.src);
        assert_eq!(b.tables.len(), 1);
        assert!(b.tables[0].records.iter().any(|x| b.tables[0].title(x) == "从飞书来"));
        lib.agree(&r.src);
        let (w, bw) = (lib.f.writes(), lib.bases.writes());
        let o = lib.sync(&l, &k, &doc);
        assert_eq!((lib.f.writes(), lib.bases.writes(), o.wrote), (w, bw, false));
        assert_eq!(bitables(&lib.f.document(&doc).unwrap()).len(), 1);
    }

    /// Pages with 数据表 and the bases' cells edited on both sides, tables added on both sides,
    /// blocks moved and removed here: each round settles, every 数据表 here is a base there in
    /// the same place, holding the same cells.
    #[test]
    fn random_tables_on_both_sides_settle() {
        for seed in 1..=seeds() / 10 + 1 {
            let mut rng = Rng(seed * 0x9e37_79b9 + 11);
            let lib = Lib::new();
            lib.save(".assets/任务.sqlite", &sample());
            let (l, k) = (MemDoc::default(), MemKeep::default());
            let doc = lib.f.add_doc(&paragraphs("周报", &["一", "二"]));
            l.set_xml("<title>周报</title>\n<p>一</p>\n<datatable src=\".assets/任务.sqlite\"/>\n<p>二</p>\n");
            let mut made = 0;
            for step in 0..8 {
                let srcs: Vec<String> = datatables(&l.doc()).into_iter().map(|r| r.src).filter(|s| !s.starts_with(".assets/feishu-")).collect();
                if rng.below(2) == 0 {
                    let mut d = l.doc();
                    let n = d.blocks.len();
                    match rng.below(5) {
                        0 => if let Some(i) = d.blocks.iter().position(|b| matches!(b.kind, BlockKind::DataTable(_))) { let b = d.blocks.remove(i); d.blocks.insert(rng.below(n), b) },
                        1 => { let i = rng.below(n); if d.blocks[i].kind.has_text() { d.blocks[i].text = RichText::plain(word(&mut rng)) } }
                        2 => if !srcs.is_empty() && lib.file(&srcs[0]).exists() {
                            let src = &srcs[rng.below(srcs.len())];
                            let mut b = lib.load(src);
                            set(&mut b, ["甲", "乙"][rng.below(2)], "数", Value::Number(rng.below(50) as f64));
                            lib.save(src, &b);
                        },
                        3 => if made < 2 { made += 1; let src = format!(".assets/表{made}.sqlite"); lib.save(&src, &sample()); d.blocks.insert(rng.below(n + 1), Block::new(BlockKind::DataTable(crate::table::TableRef::new(src)), RichText::default())) },
                        _ => if n > 2 && let Some(i) = d.blocks.iter().rposition(|b| matches!(b.kind, BlockKind::DataTable(_))) { d.blocks.remove(i); },
                    }
                    l.set(&d);
                }
                if rng.below(2) == 0 {
                    let linked: Vec<String> = srcs.iter().filter_map(|s| super::super::tables::links(&lib.dir).unwrap().get(s).cloned()).collect();
                    match rng.below(3) {
                        0 if !linked.is_empty() => lib.bases.app(&linked[rng.below(linked.len())]).edit("任务", "丙", json!({ "数": rng.below(50) })),
                        1 if bitables(&lib.f.document(&doc).unwrap()).len() < 3 => { lib.embed(&doc); }
                        _ => if let Some(id) = lib.f.find(&doc, "二").or_else(|| lib.f.find(&doc, "一")) { lib.f.other(&doc, &[Op::EditText { block: id, xml: format!("二 {}", word(&mut rng)) }]).unwrap(); },
                    }
                }
                let o = lib.sync(&l, &k, &doc);
                if let Some(c) = &o.conflict { if let Some(now) = conflict::apply(l.0.borrow().as_deref().unwrap(), c, Pick::Mine) { *l.0.borrow_mut() = Some(now) } release(&k, &doc).unwrap(); lib.sync(&l, &k, &doc); }
                let (bw, o) = (lib.bases.writes(), lib.sync(&l, &k, &doc));
                assert!(o.pushed == 0 && !o.wrote && lib.bases.writes() == bw, "seed {seed} step {step}: not settled {o:?}\n{}", lib.f.xml(&doc).unwrap());
                let (here, there) = (l.doc(), lib.f.document(&doc).unwrap());
                assert_eq!(shape(&here), shape(&there), "seed {seed} step {step}\n{}", lib.f.xml(&doc).unwrap());
                let refs = datatables(&here);
                assert_eq!(refs.len(), bitables(&there).len(), "seed {seed} step {step}");
                for r in refs { lib.agree(&r.src) }
            }
        }
    }

    /// The block moved here moves on Feishu (the base stays the same); removed here, it goes there.
    #[test]
    fn the_block_moves_and_goes_with_the_page() {
        let lib = Lib::new();
        lib.save(".assets/任务.sqlite", &sample());
        let (l, k) = (MemDoc::default(), MemKeep::default());
        let doc = lib.f.add_doc(&paragraphs("周报", &["上面", "下面"]));
        l.set_xml(PAGE);
        lib.sync(&l, &k, &doc);
        let before = bitables(&lib.f.document(&doc).unwrap());
        l.set_xml("<title>周报</title>\n<p>上面</p>\n<p>下面</p>\n<datatable src=\".assets/任务.sqlite\"/>\n");
        lib.sync(&l, &k, &doc);
        let d = lib.f.document(&doc).unwrap();
        assert_eq!(shape(&d), ["上面", "下面", "[表]"]);
        assert_eq!(bitables(&d), before);
        l.set_xml("<title>周报</title>\n<p>上面</p>\n<p>下面</p>\n");
        lib.sync(&l, &k, &doc);
        assert_eq!(shape(&lib.f.document(&doc).unwrap()), ["上面", "下面"]);
    }
}

mod table_pages {
    use super::*;
    use super::super::super::bitable::FeishuBase;
    use super::tables::{Lib, datatables};
    use super::super::super::table_sync::tests::{agree, get, sample, set};
    use crate::table::Value;
    use serde_json::json;

    struct T { lib: Lib, p: MemPages, st: StateDir, root: Parent }

    impl T {
        fn new() -> T {
            let lib = Lib::new();
            let p = MemPages::new();
            *p.tables.borrow_mut() = Some(lib.root.clone());
            let st = StateDir::new(&lib.root.join(".tree"), "dev", "wiki");
            T { lib, p, st, root: Parent::Wiki { space: "s".into(), node: String::new() } }
        }
        fn sync(&self) -> TreeOutcome {
            self.lib.with(|ts| sync_tree(&self.lib.f, &self.lib.f, &self.p, &self.st, &self.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: Some(*ts), web: None }).unwrap())
        }
        /// A table page made here.
        fn table(&self, title: &str, b: &crate::table::Base) -> String {
            let path = self.lib.root.join(format!("{title}.sqlite"));
            crate::table::sqlite::create(&path, b).unwrap();
            let id = self.p.add("", title, None);
            self.p.edit(&id, |r| r.page.table = Some(path));
            id
        }
        fn node(&self, title: &str) -> Option<Node> { self.lib.f.all_nodes(&self.root).into_iter().find(|n| n.title == title) }
        fn agree(&self, path: &std::path::Path, app: &str) {
            let b = crate::table::sqlite::load(path).unwrap();
            agree(&self.lib.bases.app(app), &b, &super::super::super::table_sync::load_state(&self.lib.dir, app).unwrap());
        }
    }

    /// A table page new here becomes a 多维表格 node with its tables; one new on Feishu a table
    /// page with its records; edits cross each round after (a record's edit leaves the node's
    /// time alone); a quiet round writes nothing.
    #[test]
    fn table_pages_and_base_nodes_go_both_ways() {
        let t = T::new();
        let id = t.table("任务表", &sample());
        let o = t.sync();
        assert_eq!(o.pushed, 1);
        let n = t.node("任务表").unwrap();
        assert_eq!(n.kind, NodeKind::Bitable);
        assert_eq!(t.p.by_title("任务表").unwrap().page.link.unwrap().node, n.token);
        let path = t.lib.root.join("任务表.sqlite");
        t.agree(&path, &n.obj);
        assert_eq!(t.lib.bases.app(&n.obj).tables(&n.obj).unwrap().len(), 1);

        // new on Feishu
        let m = t.lib.f.add_other(&t.root, "", "飞书的表", NodeKind::Bitable);
        let (blank, _) = t.lib.bases.blank();
        let a = t.lib.bases.app(&blank); t.lib.bases.apps.borrow_mut().insert(m.obj.clone(), a);
        t.lib.bases.app(&m.obj).add("数据表", json!({ "Multiline": "第一条" }));
        let o = t.sync();
        assert_eq!(o.pulled, 1);
        let r = t.p.by_title("飞书的表").unwrap();
        let mpath = r.page.table.clone().unwrap();
        let b = crate::table::sqlite::load(&mpath).unwrap();
        assert!(b.tables[0].records.iter().any(|x| b.tables[0].title(x) == "第一条"));
        t.agree(&mpath, &m.obj);

        // edits both ways
        t.lib.bases.app(&n.obj).edit("任务", "甲", json!({ "数": 5 }));
        let mut b = crate::table::sqlite::load(&path).unwrap();
        set(&mut b, "丙", "数", Value::Number(3.));
        std::fs::remove_file(&path).unwrap();
        crate::table::sqlite::create(&path, &b).unwrap();
        t.p.edit(&id, |_| {});
        t.sync();
        let b = crate::table::sqlite::load(&path).unwrap();
        assert_eq!(get(&b, "甲", "数"), &Value::Number(5.));
        assert_eq!(t.lib.bases.app(&n.obj).cell("任务", "丙", "数"), json!(3.0));
        t.agree(&path, &n.obj);
        let (w, bw) = (t.lib.f.writes(), t.lib.bases.writes());
        let o = t.sync();
        assert_eq!((t.lib.f.writes(), t.lib.bases.writes(), o.pushed, o.pulled), (w, bw, 0, 0));
        assert!(t.p.by_title("飞书的表").unwrap().page.table.is_some());
    }

    /// In a drive folder Feishu won't rename a base: renamed here, that page fails once and keeps
    /// its name apart; the round goes on, and the next doesn't try again.
    #[test]
    fn a_base_feishu_wont_rename_fails_alone() {
        let mut t = T::new();
        t.root = Parent::Folder("fld".into());
        let id = t.table("任务表", &sample());
        t.sync();
        assert!(t.node("任务表").is_some());
        t.p.rename(&id, "改名的表").unwrap();
        let o = t.sync();
        assert_eq!(o.failed.len(), 1, "{o:?}");
        assert!(t.node("任务表").is_some());
        let o = t.sync();
        assert!(o.failed.is_empty(), "{o:?}");
        assert_eq!(t.p.by_title("改名的表").unwrap().page.id, id);
    }

    /// Without table sync a table page stays here and a 多维表格 node is a link entry.
    #[test]
    fn without_table_sync_tables_stay_apart() {
        let t = T::new();
        t.table("任务表", &sample());
        t.lib.f.add_other(&t.root, "", "飞书的表", NodeKind::Bitable);
        let o = sync_tree(&t.lib.f, &t.lib.f, &t.p, &t.st, &t.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }).unwrap();
        assert_eq!((o.pushed, o.pulled), (0, 1));
        assert!(t.node("任务表").is_none());
        assert!(t.p.by_title("飞书的表").unwrap().page.external);
    }

    /// A document page with a 数据表 in a tree: embedded once, its base synced once a round.
    #[test]
    fn a_table_in_a_tree_page_goes_with_it() {
        let t = T::new();
        t.lib.save(".assets/任务.sqlite", &sample());
        t.p.add("", "周报", Some("<title>周报</title>\n<p>上面</p>\n<datatable src=\".assets/任务.sqlite\"/>\n"));
        t.sync();
        let n = t.node("周报").unwrap();
        assert_eq!(super::tables::bitables(&t.lib.f.document(&n.obj).unwrap()).len(), 1);
        let app = t.lib.app_of(".assets/任务.sqlite");
        t.lib.bases.app(&app).edit("任务", "乙", json!({ "数": 8 }));
        // the page untouched on both sides: the base still goes round
        t.sync();
        assert_eq!(get(&t.lib.load(".assets/任务.sqlite"), "乙", "数"), &Value::Number(8.));
        let d = parse(std::str::from_utf8(t.p.by_title("周报").unwrap().doc.as_deref().unwrap()).unwrap()).unwrap();
        assert_eq!(datatables(&d).len(), 1);
    }
}

// ------------------------------------------------------------ found in L9 (the real tenant)

#[test]
fn renamed_or_edited_here_then_removed_still_goes_into_the_trash_node() {
    // Our own rename and push move the node's time; the next round's removal isn't "changed on Feishu".
    let t = Tree::new();
    t.feishu_page("", "甲", &["一"]);
    t.feishu_page("", "乙", &["二"]);
    t.sync();
    let (a, b) = (t.p.by_title("甲").unwrap().page.id, t.p.by_title("乙").unwrap().page.id);
    t.p.rename(&a, "甲改").unwrap();
    t.p.edit(&b, |r| r.doc = Some(paragraphs("乙", &["二 本地改"]).into_bytes()));
    let o = t.sync();
    assert_eq!(o.renamed, 1, "{o:?}");
    t.p.remove(&a);
    t.p.remove(&b);
    let o = t.sync();
    assert_eq!((o.pulled, o.trashed_there), (0, 2), "{o:?}");
    let mut kids = t.trash_kids();
    kids.sort();
    assert_eq!(kids, ["乙", "甲改"]);
}

#[test]
fn a_whiteboard_edited_on_feishu_comes_down_in_a_tree() {
    // A board's edits leave its document's time alone: the page still goes each round.
    let t = Tree::new();
    let w = Whiteboards::default();
    let mut d = parse(&paragraphs("页", &["前"])).unwrap();
    d.blocks.push(board_block(a_board()));
    t.p.add("", "页", Some(&serialize(&d)));
    let go = || sync_tree(&t.f, &t.f, &t.p, &t.dir, &t.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: Some(BoardSync { feishu: &w, user: "ou_test" }), tables: None, web: None }).unwrap();
    assert_eq!(go().pushed, 1);
    let obj = t.node("页").unwrap().obj;
    let wb = t.dir.doc(&obj).unwrap().boards[0].token.clone();
    let board = || { let p = parse(std::str::from_utf8(t.p.by_title("页").unwrap().doc.as_deref().unwrap()).unwrap()).unwrap(); board_key(&boards_here(&p)[0]) };
    let before = board();
    go();
    assert!(w.nudge(&wb, 40));
    go();
    assert_ne!(board(), before, "the whiteboard's edit came down");
}

#[test]
fn a_first_sync_tells_its_progress() {
    let t = Tree::new();
    for i in 0..30 { t.feishu_page("", &format!("页{i}"), &["x"]); }
    let seen = RefCell::new(vec![]);
    let o = sync_tree(&t.f, &t.f, &t.p, &t.dir, &t.root, &TreeOptions { now: 1, token: &token, progress: &|d, n| seen.borrow_mut().push((d, n)), delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }).unwrap();
    assert_eq!(o.pulled, 30);
    let seen = seen.into_inner();
    assert!(seen.len() >= 30, "{seen:?}");
    assert!(seen.iter().all(|(d, n)| d <= n && *n >= 30), "{seen:?}");
    assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0), "never backwards: {seen:?}");
    assert_eq!(seen.last().map(|x| x.0 == x.1), Some(true));
}

#[test]
fn in_a_drive_folder_folders_are_folders() {
    // A document there can't hold others: a folder here is a drive folder, and so is the trash.
    let mut t = Tree::new();
    t.root = Parent::Folder("F".into());
    let a = t.p.add("", "文件夹", None);
    t.p.add(&a, "笔记", Some(&paragraphs("笔记", &["本地写的"])));
    let gone = t.p.add("", "要删的", Some(&paragraphs("要删的", &["x"])));
    let o = t.sync();
    assert_eq!(o.pushed, 3, "{o:?}");
    let f = t.node("文件夹").unwrap();
    assert_eq!(f.kind, NodeKind::Folder);
    assert_eq!(t.node("笔记").unwrap().parent, f.token);
    t.p.remove(&gone);
    let o = t.sync();
    assert_eq!(o.trashed_there, 1, "{o:?}");
    assert_eq!(t.node(TRASH_TITLE).unwrap().kind, NodeKind::Folder);
    assert_eq!(t.trash_kids(), ["要删的"]);
    // A folder made on Feishu comes as a folder (MemPages: a page with an empty document).
    t.f.make_folder(&t.root, "", "飞书的文件夹").unwrap();
    let o = t.sync();
    assert_eq!(o.pulled, 1, "{o:?}");
    assert!(!t.p.by_title("飞书的文件夹").unwrap().page.external);
    let o = t.sync();
    assert_eq!((o.pulled, o.pushed, o.trashed_here, o.trashed_there), (0, 0, 0, 0), "{o:?}");
}

#[test]
fn stopped_between_pulling_a_page_and_linking_it_the_next_round_takes_it_back() {
    // L9: a first sync stopped partway left one page made here but unlinked; the next round
    // pulled the node again as 「… (2)」 and pushed the orphan to Feishu as new.
    let t = Tree::new();
    t.feishu_page("", "设计月报", &["飞书写的"]);
    t.p.cut.set(true);
    let r = sync_tree(&t.f, &t.f, &t.p, &t.dir, &t.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None });
    assert!(r.is_err());
    assert!(t.p.by_title("设计月报").unwrap().page.link.is_none());
    t.p.cut.set(false);
    let o = t.sync();
    assert_eq!((o.pushed, o.pulled), (0, 0), "{o:?}");
    assert_eq!(t.p.list().unwrap().len(), 1, "no second copy here");
    assert_eq!(t.f.all_nodes(&t.root).len(), 1, "none on Feishu");
    assert_eq!(t.p.text("设计月报"), ["飞书写的"]);
    assert!(t.dir.pulling().unwrap().is_empty());
    let o = t.sync();
    assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "{o:?}");
}

#[test]
fn removing_a_folder_for_real_takes_whats_under_it_too() {
    // Feishu lifts a deleted document's children a level and finishes deletes later: with
    // 「也在飞书删除」 a folder removed here must not leave its pages on Feishu a level up.
    for slow in [false, true] {
        let t = Tree::new();
        t.feishu_page("", "留着", &[]);
        t.feishu_page("", "文件夹", &[]);
        t.feishu_page("文件夹", "子", &["子的段"]);
        t.feishu_page("子", "孙", &["孙的段"]);
        t.sync();
        t.f.slow_deletes(slow);
        t.p.remove(&t.p.by_title("孙").unwrap().page.id);
        t.p.remove(&t.p.by_title("子").unwrap().page.id);
        t.p.remove(&t.p.by_title("文件夹").unwrap().page.id);
        let o = t.sync_with(true);
        assert_eq!(o.trashed_there, 1, "slow {slow}: {o:?}");
        let o = t.sync_with(true);
        let left: Vec<String> = t.f.all_nodes(&t.root).into_iter().map(|n| n.title).collect();
        assert_eq!(left, ["留着"], "slow {slow}");
        assert_eq!((o.pulled, o.pushed), (0, 0), "slow {slow}: nothing came back here: {o:?}");
        assert_eq!(t.p.list().unwrap().iter().map(|p| p.title.clone()).collect::<Vec<_>>(), ["留着"]);
    }
}

// ------------------------------------------------------------ @文档 and links between pages

const WEB: &str = "https://fake.feishu.cn";

impl Tree {
    fn sync_linked(&self) -> TreeOutcome {
        sync_tree(&self.f, &self.f, &self.p, &self.dir, &self.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: Some(WEB) }).unwrap()
    }
    fn local(&self, title: &str) -> Document { parse(std::str::from_utf8(self.p.by_title(title).unwrap().doc.as_deref().unwrap()).unwrap()).unwrap() }
    fn remote(&self, title: &str) -> Document { self.f.document(&self.node(title).unwrap().obj).unwrap() }
}

/// Each run of block `i`: its text, its link, the @文档's target.
fn runs(d: &Document, i: usize) -> Vec<(String, Option<String>, Option<String>)> {
    let t = &d.blocks[i].text;
    t.spans().map(|(r, m)| {
        let doc = match m.inline.as_ref().map(|i| &i.kind) { Some(crate::model::InlineKind::DocLink(l)) => Some(l.id.clone()), _ => None };
        (t.text[r].to_string(), m.link.clone(), doc)
    }).collect()
}

fn cite(id: &str, title: &str) -> String { format!("<cite type=\"doc\" doc-id=\"{id}\" file-type=\"docx\">{title}</cite>") }

#[test]
fn mentions_and_links_between_new_pages_go_up_as_feishus_in_the_same_round() {
    let t = Tree::new();
    // 甲 comes first and points at 乙, which has no node until later in the round.
    let b = format!("p{}", t.p.next.get() + 3);
    let a = t.p.add("", "甲", Some(&format!("<title>甲</title>\n<p>见 {} 和 <a href=\"乙.xml#第二节\">第二节</a> 和 <a href=\"乙.xml\">乙页</a> 和 <a href=\"图.png\">图</a></p>\n", cite(&b, "乙"))));
    assert_eq!(t.p.add("", "乙", Some("<title>乙</title>\n<p>一</p>\n<h2>第二节</h2>\n")), b);
    let o = t.sync_linked();
    assert_eq!(o.pushed, 2, "{o:?}");
    let (nb, d) = (t.node("乙").unwrap(), t.remote("甲"));
    let h = t.f.find(&nb.obj, "第二节").unwrap();
    let rs = runs(&d, 0);
    assert!(rs.iter().any(|r| r.2.as_deref() == Some(nb.obj.as_str())), "a cite of 乙's document: {rs:?}");
    assert!(rs.iter().any(|r| r.0 == "第二节" && r.1.as_deref() == Some(format!("{}#{h}", nb.url).as_str())), "the heading's block: {rs:?}");
    assert!(rs.iter().any(|r| r.0 == "乙页" && r.1.as_deref() == Some(nb.url.as_str())), "{rs:?}");
    assert!(rs.iter().any(|r| r.0.ends_with("图") && r.1.is_none()), "a file's link is lost: {rs:?}");
    // Here nothing changed, and nothing goes either way the next time.
    let before = t.p.by_title("甲").unwrap().doc;
    let o = t.sync_linked();
    assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "{o:?}");
    assert_eq!(t.p.by_title("甲").unwrap().doc, before);
    assert_eq!(runs(&t.local("甲"), 0).iter().filter_map(|r| r.2.clone()).collect::<Vec<_>>(), [b]);
    let _ = a;
}

#[test]
fn feishus_mentions_come_down_as_the_folders_and_go_back_as_they_were() {
    let t = Tree::new();
    // 甲 first: its mention of 乙 comes down before 乙 has a page here.
    let na = t.feishu_page("", "甲", &[]);
    let nb = t.feishu_page("", "乙", &["一"]);
    t.f.other(&nb.obj, &[Op::Insert { at: Anchor::End(t.f.tagged(&nb.obj).unwrap().doc_id), xml: "<h2>第二节</h2>".into() }]).unwrap();
    let h = t.f.find(&nb.obj, "第二节").unwrap();
    let ids = t.f.tagged(&na.obj).unwrap();
    let p = format!("<p>见 {} 和 {} 和 <a href=\"{}#{h}\">那节</a></p>", cite(&nb.obj, "乙"), cite("doxElsewhere", "别处"), nb.url);
    t.f.other(&na.obj, &[Op::Insert { at: Anchor::Start(ids.doc_id), xml: p }]).unwrap();
    let o = t.sync_linked();
    assert_eq!(o.pulled, 2, "{o:?}");
    let b = t.p.by_title("乙").unwrap().page.id;
    let rs = runs(&t.local("甲"), 0);
    assert!(rs.iter().any(|r| r.2.as_deref() == Some(b.as_str())), "乙's page here: {rs:?}");
    assert!(rs.iter().any(|r| r.0 == "别处" && r.1.as_deref() == Some(format!("{WEB}/docx/doxElsewhere").as_str()) && r.2.is_none()), "a document elsewhere is its address: {rs:?}");
    assert!(rs.iter().any(|r| r.0 == "那节" && r.1.as_deref() == Some("乙.xml#第二节")), "{rs:?}");
    // Nothing moves the next time, and Feishu keeps its cites.
    let o = t.sync_linked();
    assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "{o:?}");
    let d = t.remote("甲");
    let rs = runs(&d, 0);
    assert!(rs.iter().any(|r| r.2.as_deref() == Some("doxElsewhere")), "{rs:?}");
    assert!(rs.iter().any(|r| r.2.as_deref() == Some(nb.obj.as_str())), "{rs:?}");
    // An edit here goes up with the mentions as Feishu's.
    let id = t.p.by_title("甲").unwrap().page.id;
    t.p.edit(&id, |r| { let mut d = parse(std::str::from_utf8(r.doc.as_deref().unwrap()).unwrap()).unwrap(); d.blocks.push(Block::new(BlockKind::Text, RichText::plain("本地加的"))); r.doc = Some(serialize(&d).into_bytes()) });
    let o = t.sync_linked();
    assert_eq!(o.docs, 1, "{o:?}");
    let d = t.remote("甲");
    assert_eq!(texts(&d).last().unwrap(), "本地加的");
    let rs = runs(&d, 0);
    assert!(rs.iter().any(|r| r.2.as_deref() == Some(nb.obj.as_str())) && rs.iter().any(|r| r.2.as_deref() == Some("doxElsewhere")), "{rs:?}");
    assert!(rs.iter().any(|r| r.0 == "那节" && r.1.as_deref() == Some(format!("{}#{h}", nb.url).as_str())), "{rs:?}");
    assert_eq!((t.sync_linked().docs, t.sync_linked().pushed), (0, 0));
}

#[test]
fn without_feishus_address_mentions_stay_lost_as_before() {
    let t = Tree::new();
    let b = format!("p{}", t.p.next.get() + 3);
    t.p.add("", "甲", Some(&format!("<title>甲</title>\n<p>见 {}</p>\n", cite(&b, "乙"))));
    t.p.add("", "乙", Some("<title>乙</title>\n<p>一</p>\n"));
    t.sync();
    assert!(runs(&t.remote("甲"), 0).iter().all(|r| r.2.is_none()));
}

/// Mentions and links between pages added and removed on both sides, synced after each step: each
/// side names the same pages (here by id, there by document), and a second round moves nothing.
#[test]
fn random_mentions_between_pages_settle() {
    for seed in 1..=seeds() / 10 + 1 {
        let mut rng = Rng(seed * 0x2545_f491_4f6c + 7);
        let t = Tree::new();
        let titles = ["甲", "乙", "丙"];
        for n in titles { t.feishu_page("", n, &["开头"]); }
        t.sync_linked();
        for step in 0..8 {
            let at = titles[rng.below(3)];
            let to = titles[rng.below(3)];
            let w = word(&mut rng);
            if rng.below(2) == 0 {
                let target = t.p.by_title(to).unwrap().page.id;
                let p = match rng.below(4) {
                    0 => format!("<p>{w} {}</p>", cite(&target, to)),
                    1 => format!("<p>{w} <a href=\"{to}.xml\">去{to}</a></p>"),
                    2 => format!("<p>{w} <a href=\"https://example.com/{w}\">外面</a></p>"),
                    _ => String::new(),
                };
                let id = t.p.by_title(at).unwrap().page.id;
                t.p.edit(&id, |r| {
                    let mut d = parse(std::str::from_utf8(r.doc.as_deref().unwrap()).unwrap()).unwrap();
                    if p.is_empty() { if d.blocks.len() > 1 { d.blocks.pop(); } } else { d.blocks.extend(parse(&format!("<title></title>{p}")).unwrap().blocks) }
                    r.doc = Some(serialize(&d).into_bytes())
                });
            } else {
                let (n, target) = (t.node(at).unwrap(), t.node(to).unwrap());
                let p = match rng.below(3) { 0 => format!("<p>{w} {}</p>", cite(&target.obj, to)), 1 => format!("<p>{w} {}</p>", cite("doxElsewhere", "别处")), _ => format!("<p>{w} <a href=\"{}\">去{to}</a></p>", target.url) };
                t.f.other(&n.obj, &[Op::Insert { at: Anchor::End(t.f.tagged(&n.obj).unwrap().doc_id), xml: p }]).unwrap();
            }
            t.sync_linked();
            let o = t.sync_linked();
            assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "seed {seed} step {step}: not settled {o:?}");
            for n in titles {
                let (l, r) = (t.local(n), t.remote(n));
                let here: Vec<String> = l.blocks.iter().flat_map(|b| runs(&Document { blocks: vec![b.clone()], ..Default::default() }, 0)).filter_map(|r| r.2).map(|id| t.p.recs.borrow().iter().find(|x| x.page.id == id).and_then(|x| x.page.link.clone()).map_or(id, |k| k.obj)).collect();
                let there: Vec<String> = r.blocks.iter().flat_map(|b| runs(&Document { blocks: vec![b.clone()], ..Default::default() }, 0)).filter_map(|r| r.2).filter(|id| id != "doxElsewhere").collect();
                assert_eq!(here, there, "seed {seed} step {step}: {n}\nlocal {}\nfeishu {}", xml(&l), xml(&r));
                assert_eq!(texts(&l).len(), texts(&r).len(), "seed {seed} step {step}: {n}");
            }
        }
    }
}

#[test]
fn a_mentioned_page_renamed_on_either_side_settles() {
    let t = Tree::new();
    let b = format!("p{}", t.p.next.get() + 3);
    t.p.add("", "甲", Some(&format!("<title>甲</title>\n<p>见 {}</p>\n", cite(&b, "乙"))));
    t.p.add("", "乙", Some("<title>乙</title>\n<p>一</p>\n"));
    t.sync_linked();
    // On Feishu: its cites read back with the new title.
    let nb = t.node("乙").unwrap();
    t.f.rename(&t.root, &nb, "乙飞书改").unwrap();
    t.sync_linked();
    let o = t.sync_linked();
    assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "{o:?}");
    assert_eq!(runs(&t.local("甲"), 0).iter().filter_map(|r| r.2.clone()).collect::<Vec<_>>(), std::slice::from_ref(&b));
    // Here.
    t.p.rename(&b, "乙本地改").unwrap();
    t.sync_linked();
    let o = t.sync_linked();
    assert_eq!((o.pulled, o.pushed, o.docs, o.renamed), (0, 0, 0, 0), "{o:?}");
    assert!(runs(&t.remote("甲"), 0).iter().any(|r| r.2.as_deref() == Some(nb.obj.as_str())));
}

#[test]
fn the_list_before_connecting_leaves_out_what_points_at_the_folders_pages() {
    let t = Tree::new();
    let b = t.p.add("", "乙", Some("<title>乙</title>\n<p>一</p>\n"));
    let d = parse(&format!("<title>甲</title>\n<p>{} <a href=\"乙.xml#x\">乙</a></p>\n", cite(&b, "乙"))).unwrap();
    let pages = t.p.list().unwrap();
    assert!(folder_losses(&d, "甲.xml", &pages).is_empty());
    let d = parse(&format!("<title>甲</title>\n<p>{} <a href=\"丁.xml\">丁</a> <a href=\"图.png\">图</a></p>\n", cite("p999", "别的"))).unwrap();
    assert_eq!(folder_losses(&d, "甲.xml", &pages), [lens::Loss::Links, lens::Loss::DocLinks]);
}

#[test]
fn a_markdown_file_keeps_its_name_as_feishus_title_round_after_round() {
    let f = FakeFeishu::new();
    // tree.create makes the node with the page's name as its title
    let doc = f.add_doc("<title>笔记</title>");
    let (l, k) = (MemDoc::default(), MemKeep::default());
    *l.0.borrow_mut() = Some("一\n\n二\n".as_bytes().to_vec());
    let o = DocOptions { path: "资料/笔记.md", ..opts() };
    sync_doc(&f, &l, &k, &doc, &o).unwrap();
    let after_first = f.writes();
    sync_doc(&f, &l, &k, &doc, &o).unwrap();
    assert_eq!(f.document(&doc).unwrap().title.plain_text(), "笔记", "never cleared");
    assert_eq!(f.writes(), after_first, "nothing changed, nothing sent");
    let text = String::from_utf8(l.0.borrow().clone().unwrap()).unwrap();
    assert!(text.contains('一') && text.contains('二') && !text.contains("笔记"), "the file holds no title: {text}");
}

#[test]
fn a_first_write_that_broke_off_is_finished_from_the_file_and_nothing_comes_back() {
    let f = FakeFeishu::new();
    // what landed of the first write, as Feishu holds it (not quite what was sent)
    let doc = f.add_doc("<title>笔记</title><p>一（飞书的样子）</p>");
    let (l, k) = (MemDoc::default(), MemKeep::default());
    l.set_xml(&paragraphs("笔记", &["一", "二"]));
    let before = xml(&l.doc());
    let mut s = DocState::new(&doc);
    s.fresh = true;
    k.save_doc(&s).unwrap();
    sync(&f, &l, &k, &doc).unwrap();
    assert_eq!(xml(&l.doc()), before, "the file is as it was");
    assert_eq!(xml(&f.document(&doc).unwrap()), before, "Feishu has the file");
    assert!(!k.state(&doc).fresh && k.state(&doc).base.is_some(), "settled");
}

#[test]
fn a_picture_feishu_hosts_anew_when_put_in_again_stays_the_same_file_here() {
    let (f, l, k, doc) = linked(&["一", "二"]);
    let a = MemAssets::default();
    a.files.borrow_mut().insert(".assets/p.png".into(), PNG.to_vec());
    edit_local(&l, |d| d.blocks.insert(1, parse_blocks("<img src=\".assets/p.png\" width=\"200\" caption=\"说明\"/>").unwrap().remove(0)));
    sync_with(&f, &a, &l, &k, &doc);
    f.rehost_images(true);
    // changed here: the block goes again with the token Feishu gave, and Feishu gives another
    edit_local(&l, |d| if let BlockKind::Image { width, .. } = &mut d.blocks[1].kind { *width = Some(300.0) });
    let mine = xml(&l.doc());
    sync_with(&f, &a, &l, &k, &doc);
    let t = media_of(&f.document(&doc).unwrap())[0].2.clone();
    assert_eq!(k.state(&doc).base.unwrap().assets.get(&t).map(String::as_str), Some(".assets/p.png"), "the new token is the same file");
    a.files.borrow_mut().clear();
    for _ in 0..2 {
        let o = sync_with(&f, &a, &l, &k, &doc);
        assert!(!o.wrote, "{o:?}");
        assert_eq!(xml(&l.doc()), mine, "the file is as it was");
        assert!(a.files.borrow().is_empty(), "nothing downloaded");
    }
}
