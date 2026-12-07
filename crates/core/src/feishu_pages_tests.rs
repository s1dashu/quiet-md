use super::*;
use crate::remote::feishu::engine::{TreeOptions, sync_tree};
use crate::remote::feishu::fake::{FakeFeishu, paragraphs};
use crate::remote::feishu::state::StateDir;
use crate::remote::feishu::{Anchor, FeishuTree, Op, Parent};

struct T { dir: std::path::PathBuf, f: FakeFeishu, p: StorePages, st: StateDir, root: Parent }

impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

fn token() -> String { uuid::Uuid::new_v4().to_string() }

impl T {
    fn new() -> T {
        let dir = std::env::temp_dir().join(format!("quiet-feishu-pages-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_at(dir.clone()).unwrap();
        let st = StateDir::new(&dir, "dev", "k");
        T { f: FakeFeishu::new(), p: StorePages::new(store), st, root: Parent::Wiki { space: "s".into(), node: String::new() }, dir }
    }
    fn sync(&self) -> crate::remote::feishu::engine::TreeOutcome {
        sync_tree(&self.f, &self.f, &self.p, &self.st, &self.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }).unwrap()
    }
    fn page(&self, title: &str) -> Option<Page> { self.p.list().unwrap().into_iter().find(|p| p.title == title) }
    fn feishu_page(&self, parent: &str, title: &str, ps: &[&str]) -> crate::remote::feishu::Node {
        let n = FeishuTree::create(&self.f, &self.root, parent, title).unwrap();
        let ids = self.f.tagged(&n.obj).unwrap();
        if !ps.is_empty() { self.f.other(&n.obj, &[Op::Insert { at: Anchor::Start(ids.doc_id), xml: ps.iter().map(|p| format!("<p>{p}</p>")).collect() }]).unwrap(); }
        n
    }
}

#[test]
fn a_wiki_comes_down_into_the_folder_and_goes_back_up() {
    let t = T::new();
    let plan = t.feishu_page("", "计划", &["第一段"]);
    t.feishu_page(&plan.token, "子页", &["子页的段"]);
    let o = t.sync();
    assert_eq!(o.pulled, 2, "{o:?}");
    let p = t.page("计划").unwrap();
    let kid = t.page("子页").unwrap();
    assert_eq!(kid.parent, p.id, "a node with children is a folder whose 正文 is its document");
    assert_eq!(p.link.as_ref().unwrap().node, plan.token);
    let text = String::from_utf8(t.p.read(&p.id).unwrap().unwrap()).unwrap();
    assert!(text.contains("第一段"), "{text}");
    // Nothing more the next time.
    let o = t.sync();
    assert_eq!((o.pulled, o.pushed, o.docs), (0, 0, 0), "{o:?}");
    // A page written here goes up.
    let id = t.p.create("", "本地的", paragraphs("本地的", &["这里写的"]).as_bytes()).unwrap();
    let o = t.sync();
    assert_eq!(o.pushed, 1, "{o:?}");
    let node = t.f.all_nodes(&t.root).into_iter().find(|n| n.title == "本地的").unwrap();
    assert!(t.f.xml(&node.obj).unwrap().contains("这里写的"));
    assert_eq!(t.page("本地的").unwrap().id, id);
    // Renamed on Feishu: renamed here.
    FeishuTree::rename(&t.f, &t.root, &node, "改名了").unwrap();
    t.sync();
    assert!(t.page("改名了").is_some());
}

#[test]
fn the_connection_lives_in_the_folder_metadata() {
    let t = T::new();
    assert_eq!(crate::store::feishu_connection(&t.dir), None);
    let c = crate::remote::feishu::state::Connection { url: "https://x.feishu.cn/wiki/abc".into(), ..Default::default() };
    crate::store::save_feishu_connection(&t.dir, Some(&c)).unwrap();
    assert_eq!(crate::store::feishu_connection(&t.dir), Some(c));
    crate::store::save_feishu_connection(&t.dir, None).unwrap();
    assert_eq!(crate::store::feishu_connection(&t.dir), None);
}

#[test]
fn metadata_without_a_feishu_link_stays_as_it_was() {
    let t = T::new();
    let id = t.p.create("", "旧页", paragraphs("旧页", &["正文"]).as_bytes()).unwrap();
    let meta = |dir: &std::path::Path| -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut out = vec![];
        fn walk(p: &std::path::Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() { let p = e.path(); if p.is_dir() { walk(&p, out) } else { out.push((p.clone(), std::fs::read(&p).unwrap())) } }
        }
        walk(&dir.join(crate::store::INTERNAL).join("meta"), &mut out);
        out.sort();
        out
    };
    let before = meta(&t.dir);
    assert!(!before.is_empty());
    assert!(before.iter().all(|(_, b)| !String::from_utf8_lossy(b).contains("\"feishu\"")), "no key without a link");
    // Read back in (an older library) and written again unchanged: the same bytes.
    t.p.set_link(&id, None).unwrap();
    let store = Store::open_at(t.dir.clone()).unwrap();
    drop(store);
    assert_eq!(meta(&t.dir), before);
    // A link is written, and taken away reads as none.
    t.p.set_link(&id, Some(&PageLink { node: "n".into(), obj: "o".into(), url: "u".into() })).unwrap();
    assert!(meta(&t.dir).iter().any(|(_, b)| String::from_utf8_lossy(b).contains("\"feishu\"")));
    t.p.set_link(&id, None).unwrap();
    // (what stays is the removal itself, so another device doesn't bring the link back)
    assert!(t.page("旧页").unwrap().link.is_none());
    // An old Meta as JSON reads in and writes out without the key.
    let old = serde_json::to_value(crate::store::Meta::default()).unwrap();
    assert!(old.get("feishu").is_none());
    let m: crate::store::Meta = serde_json::from_value(old.clone()).unwrap();
    assert!(m.feishu.is_none());
    assert_eq!(serde_json::to_value(&m).unwrap(), old);
}

#[test]
fn a_folder_inside_connects_on_its_own() {
    let t = T::new();
    let f = t.p.store().create_folder("项目", None).unwrap();
    t.p.create("", "外面的", paragraphs("外面的", &["不在项目里"]).as_bytes()).unwrap();
    let inner = StorePages::under(Store::open_at(t.dir.clone()).unwrap(), Some(f.clone()));
    let id = inner.create("", "里面的", paragraphs("里面的", &["在项目里"]).as_bytes()).unwrap();
    let pages = inner.list().unwrap();
    assert_eq!(pages.iter().map(|p| (p.title.as_str(), p.parent.as_str())).collect::<Vec<_>>(), vec![("里面的", "")]);
    assert_eq!(pages[0].id, id);
    // Its connection sits beside the top-level folder's, each its own.
    let c = |u: &str| crate::remote::feishu::state::Connection { url: u.into(), ..Default::default() };
    crate::store::save_feishu_connection(&t.dir, Some(&c("top"))).unwrap();
    crate::store::save_feishu_connection_at(&t.dir, Some(&f), Some(&c("inner"))).unwrap();
    let mut all = crate::store::feishu_connections(&t.dir);
    all.sort_by_key(|x| x.0.clone());
    assert_eq!(all, vec![(None, c("top")), (Some(f.clone()), c("inner"))]);
    crate::store::save_feishu_connection_at(&t.dir, Some(&f), None).unwrap();
    assert_eq!(crate::store::feishu_connections(&t.dir), vec![(None, c("top"))]);
    // The wiki under it comes down into it.
    let o = sync_tree(&t.f, &t.f, &inner, &t.st, &t.root, &TreeOptions { now: 1, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }).unwrap();
    assert_eq!(o.pushed, 1, "{o:?}");
    t.feishu_page("", "飞书来的", &["段"]);
    sync_tree(&t.f, &t.f, &inner, &t.st, &t.root, &TreeOptions { now: 2, token: &token, progress: &|_, _| {}, delete_on_feishu: false, assets: None, boards: None, tables: None, web: None }).unwrap();
    let came = inner.list().unwrap().into_iter().find(|p| p.title == "飞书来的").unwrap();
    assert_eq!(came.parent, "");
    assert!(t.p.store().folder_of_note(&came.id).is_none() && t.p.list().unwrap().iter().any(|p| p.id == came.id && p.parent == f), "made inside 项目");
}

/// A 数据表 file is a table page, with its file; one made for a 多维表格 node lands in the folder.
#[test]
fn table_files_are_table_pages() {
    let t = T::new();
    let base = crate::table::Base::blank_named(0, "任务", "标题");
    let id = t.p.store().create_table_in("任务表", &base, None).unwrap();
    let p = t.page("任务表").unwrap();
    assert_eq!(p.id, id);
    assert!(p.table.as_ref().is_some_and(|f| f.exists() && f.extension().is_some_and(|e| e == "sqlite")), "{p:?}");
    let (made, path) = t.p.create_table("", "飞书的表", &base).unwrap().unwrap();
    assert!(path.exists());
    assert_eq!(t.page("飞书的表").unwrap().table, Some(path));
    assert_eq!(t.page("飞书的表").unwrap().id, made);
    // without table sync: neither goes up
    let o = t.sync();
    assert_eq!(o.pushed, 0, "{o:?}");
}
