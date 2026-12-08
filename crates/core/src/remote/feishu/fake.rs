//! Feishu in memory, for tests and for building the interface before a real tenant is at hand:
//! documents as block trees with ids and a revision, a wiki of nodes, media, behaving as the
//! online spike found (docs/design/feishu-sync.md §8.2):
//!
//! - `apply` takes ops against the revision given; as the client's does, it refuses one made
//!   against an older revision, unless [`FakeFeishu::set_raw`] makes it Feishu's bare API,
//!   which never refuses (#4);
//! - a replace gives new ids, edited text and moved blocks keep theirs (#3);
//! - deleting a node moves its children up a level (#6);
//! - a client token makes a write land once however often it is sent;
//! - an `upload:` image or attachment comes out an empty block, filled by `put_image` / `put_file`;
//! - a blank whiteboard written gets a token (its board is the test's [`super::board::FakeBoard`]).
//!
//! It can play someone else editing ([`FakeFeishu::other`], [`FakeFeishu::edit`], and
//! [`FakeFeishu::race`] in the window between the client's check and its write), being
//! offline, the rate limit, and a write that lands while its answer is lost.

use super::engine::{Live, LiveBlock, Tagged};
use super::{Applied, Error, FeishuDoc, FeishuMedia, FeishuTree, Fetched, Node, NodeKind, Op, Parent, Result, Revision};
use crate::docxml::parse;
use crate::model::{BlockKind, Document, RichText};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

#[derive(Default)]
pub struct FakeFeishu(Mutex<Inner>);

struct Doc { live: Live, revision: Revision, node: Option<String> }

struct Wiki { node: Node, parent: String }

#[derive(Default)]
struct Inner {
    docs: BTreeMap<String, Doc>,
    nodes: BTreeMap<String, Wiki>,
    /// Each parent's children in order: by node token, or [`top`]'s key.
    kids: BTreeMap<String, Vec<String>>,
    media: BTreeMap<String, Vec<u8>>,
    next: u64,
    /// `obj_edit_time`'s clock: one tick a change.
    clock: u64,
    offline: bool,
    /// The next this many calls are rate limited.
    limited: usize,
    /// The next this many writes land, but their answer is lost.
    lose: usize,
    /// The next this many writes fail before they land.
    fail: usize,
    raw: bool,
    /// The next this many uploads fail; uploads done.
    fail_up: usize,
    uploads: usize,
    /// Someone else's ops, landing just after the next write's revision check.
    race: Vec<(String, Vec<Op>)>,
    /// Someone else's ops, landing just before the next write (which is then refused).
    before: Vec<(String, Vec<Op>)>,
    tokens: HashMap<String, Applied>,
    /// Deletes finish later, as on Feishu: queued, done at the next listing, the latest first; a
    /// node lifted by its parent's delete meanwhile stays (its own delete is lost).
    slow_deletes: bool,
    pending: Vec<String>,
    /// An image put in with a token Feishu has gets a token of its own (as Feishu does).
    rehost: bool,
    /// Writes that landed, calls made.
    writes: usize,
    calls: usize,
}

/// Feishu makes a whiteboard for each blank one written (`<whiteboard type="blank">`).
fn boards_made(nodes: &mut [LiveBlock], next: &mut u64) {
    for n in nodes {
        if let BlockKind::Raw { tag, xml } = &n.block.kind && tag == "whiteboard" && !xml.contains("token=") {
            *next += 1;
            if let Some(b) = super::engine::parse_blocks(&format!("<whiteboard token=\"wbd{next:06}\"></whiteboard>")).ok().and_then(|mut b| b.pop()) { n.block = b }
        }
        boards_made(&mut n.kids, next);
    }
}

/// The key a connection's top-level nodes hang under.
fn top(root: &Parent) -> String {
    match root {
        Parent::Wiki { space, node } if node.is_empty() => format!("space:{space}"),
        Parent::Wiki { node, .. } => node.clone(),
        Parent::Folder(t) => format!("folder:{t}"),
    }
}

impl Inner {
    fn id(&mut self, prefix: &str) -> String { self.next += 1; format!("{prefix}{:06}", self.next) }

    /// Takes `token` out; its children move up into its place (§8.2 #6). The tokens lifted.
    fn remove_now(&mut self, token: &str) -> Vec<String> {
        let Some((parent, at)) = self.unhook(token) else { return vec![] };
        let kids = self.kids.remove(token).unwrap_or_default();
        for k in &kids { if let Some(w) = self.nodes.get_mut(k) { w.parent = parent.clone() } }
        if let Some(list) = self.kids.get_mut(&parent) { list.splice(at..at, kids.clone()); }
        if let Some(w) = self.nodes.remove(token) { self.docs.remove(&w.node.obj); }
        kids
    }

    fn finish_deletes(&mut self) {
        let mut lifted = BTreeSet::new();
        for t in std::mem::take(&mut self.pending).into_iter().rev() {
            if lifted.contains(&t) { continue }
            lifted.extend(self.remove_now(&t));
        }
    }

    fn gate(&mut self) -> Result<()> {
        self.calls += 1;
        if self.offline { return Err(Error::Offline("no network".into())) }
        if self.limited > 0 { self.limited -= 1; return Err(Error::RateLimited { reset: Some(1) }) }
        Ok(())
    }

    fn doc(&mut self, doc: &str) -> Result<&mut Doc> { self.docs.get_mut(doc).ok_or_else(|| Error::NotFound(format!("document {doc}"))) }

    /// `ops` done to `doc`, whole or not at all.
    fn land(&mut self, doc: &str, ops: &[Op]) -> Result<Applied> {
        let mut next = self.next;
        let mut live = self.doc(doc)?.live.clone();
        let made = live.apply(ops, &mut || { next += 1; format!("doxcn{next:06}") })?;
        let uploads = live.empty_uploads().into_iter().map(|(id, n)| (n, id)).collect();
        boards_made(&mut live.nodes, &mut next);
        if self.rehost {
            for id in made.iter().flatten() {
                let Some(b) = live.block(id) else { continue };
                let BlockKind::Image { src, width, .. } = &mut b.kind else { continue };
                if src.is_empty() { continue }
                next += 1;
                let new = format!("img{next:06}");
                if let Some(m) = self.media.get(src.as_str()).cloned() { self.media.insert(new.clone(), m); }
                (*src, *width) = (new, Some(1020.0));
            }
        }
        let d = self.doc(doc)?;
        d.live = live;
        d.revision += ops.len().max(1) as Revision;
        let (revision, title, node) = (d.revision, d.live.head.title.plain_text(), d.node.clone());
        self.next = next;
        self.clock += 1;
        if let Some(n) = node.and_then(|n| self.nodes.get_mut(&n)) { n.node.edited = self.clock; n.node.title = title }
        self.writes += 1;
        Ok(Applied { revision, new_blocks: made, warnings: vec![], uploads })
    }

    /// Three steps in one: `bytes` uploaded under the empty image (or attachment) block `block`, and set as its own.
    fn put(&mut self, doc: &str, block: &str, image: bool, bytes: &[u8]) -> Result<String> {
        self.gate()?;
        if self.offline_writes() { return Err(Error::Offline("lost".into())) }
        let token = self.id(if image { "img" } else { "box" });
        let d = self.doc(doc)?;
        let b = d.live.block(block).ok_or_else(|| Error::NotFound(format!("block {block}")))?;
        match &mut b.kind {
            BlockKind::Image { src_kind, src, .. } if image => (*src_kind, *src) = ("src".into(), token.clone()),
            BlockKind::File(f) if !image => (f.src_kind, f.src) = ("token".into(), token.clone()),
            _ => return Err(Error::Other(format!("block {block} is not an empty {}", if image { "image" } else { "file" }))),
        }
        d.revision += 1;
        self.clock += 1;
        self.media.insert(token.clone(), bytes.to_vec());
        self.uploads += 1;
        Ok(token)
    }

    /// The next of the [`FakeFeishu::fail_uploads`] fails.
    fn offline_writes(&mut self) -> bool { if self.fail_up > 0 { self.fail_up -= 1; true } else { false } }

    fn new_doc(&mut self, xml: &str) -> Result<String> {
        let id = self.id("doc");
        let mut doc = parse(xml).map_err(|e| Error::Other(e.to_string()))?;
        doc.title = RichText::plain(doc.title.plain_text());
        let blocks = std::mem::take(&mut doc.blocks);
        let mut live = Live { doc_id: id.clone(), head: doc, nodes: vec![] };
        if !(blocks.len() == 1 && matches!(blocks[0].kind, BlockKind::Text) && blocks[0].text.is_empty() && blocks[0].children.is_empty()) {
            let mut next = self.next;
            live.apply(&[Op::Insert { at: super::Anchor::Start(id.clone()), xml: super::engine::blocks_xml(&blocks) }], &mut || { next += 1; format!("doxcn{next:06}") })?;
            boards_made(&mut live.nodes, &mut next);
            self.next = next;
        }
        self.docs.insert(id.clone(), Doc { live, revision: 1, node: None });
        Ok(id)
    }

    fn new_node(&mut self, key: &str, obj: String, title: &str, kind: NodeKind) -> Node {
        let token = self.id("wik");
        self.clock += 1;
        let node = Node { token: token.clone(), obj: obj.clone(), kind, title: title.into(), parent: String::new(), has_child: false, edited: self.clock, url: format!("https://fake.feishu.cn/wiki/{token}") };
        if let Some(d) = self.docs.get_mut(&obj) { d.node = Some(token.clone()) }
        self.nodes.insert(token.clone(), Wiki { node: node.clone(), parent: key.into() });
        self.kids.entry(key.into()).or_default().push(token);
        node
    }

    fn shown(&self, token: &str, top: &str) -> Option<Node> {
        let w = self.nodes.get(token)?;
        let mut n = w.node.clone();
        n.parent = if w.parent == top { String::new() } else { w.parent.clone() };
        n.has_child = self.kids.get(token).is_some_and(|k| !k.is_empty());
        Some(n)
    }

    fn unhook(&mut self, token: &str) -> Option<(String, usize)> {
        let parent = self.nodes.get(token)?.parent.clone();
        let list = self.kids.get_mut(&parent)?;
        let at = list.iter().position(|t| t == token)?;
        list.remove(at);
        Some((parent, at))
    }
}

impl FakeFeishu {
    pub fn new() -> Self { Self::default() }
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }

    /// Deletes finish later, as on Feishu (see `Inner::slow_deletes`).
    pub fn slow_deletes(&self, on: bool) { self.inner().slow_deletes = on }
    /// Every call fails as offline until set back.
    pub fn set_offline(&self, offline: bool) { self.inner().offline = offline }
    /// The next `n` calls are rate limited.
    pub fn rate_limit(&self, n: usize) { self.inner().limited = n }
    /// The next `n` writes land but their answer is lost (the caller sees it offline).
    pub fn lose_reply(&self, n: usize) { self.inner().lose = n }
    /// The next `n` writes fail before they land.
    pub fn fail_writes(&self, n: usize) { self.inner().fail = n }
    /// Feishu's bare API: writes against an older revision are taken over whatever is there.
    pub fn set_raw(&self, raw: bool) { self.inner().raw = raw }
    pub fn rehost_images(&self, on: bool) { self.inner().rehost = on }
    /// Someone else's `ops` on `doc` land right after the next write's revision check.
    pub fn race(&self, doc: &str, ops: Vec<Op>) { self.inner().race.push((doc.into(), ops)) }
    /// Someone else's `ops` on `doc` land just before the next write, which is then refused.
    pub fn race_before(&self, doc: &str, ops: Vec<Op>) { self.inner().before.push((doc.into(), ops)) }
    /// Every fault and race still waiting called off.
    pub fn calm(&self) { let mut i = self.inner(); (i.limited, i.lose, i.fail) = (0, 0, 0); i.race.clear(); i.before.clear() }
    pub fn writes(&self) -> usize { self.inner().writes }
    /// The next `n` uploads fail as offline.
    pub fn fail_uploads(&self, n: usize) { self.inner().fail_up = n }
    /// Files uploaded into documents.
    pub fn uploads(&self) -> usize { self.inner().uploads }
    /// A file someone put on Feishu; its media token.
    pub fn add_media(&self, bytes: &[u8]) -> String { let mut i = self.inner(); let t = i.id("box"); i.media.insert(t.clone(), bytes.to_vec()); t }
    pub fn media(&self, token: &str) -> Option<Vec<u8>> { self.inner().media.get(token).cloned() }
    pub fn calls(&self) -> usize { self.inner().calls }

    /// A document in My Space from DocxXML (no ids); its id.
    pub fn add_doc(&self, xml: &str) -> String { self.inner().new_doc(xml).unwrap_or_default() }
    /// Someone else edits `doc`; the ids each insert or replace gave.
    pub fn other(&self, doc: &str, ops: &[Op]) -> Result<Vec<Vec<String>>> { self.inner().land(doc, ops).map(|a| a.new_blocks) }
    /// Someone else edits `doc` freely (the random tests); fresh ids from `id`.
    pub fn edit(&self, doc: &str, f: impl FnOnce(&mut Live, &mut dyn FnMut() -> String)) {
        let mut i = self.inner();
        let mut next = i.next;
        let Ok(d) = i.doc(doc) else { return };
        f(&mut d.live, &mut || { next += 1; format!("doxcn{next:06}") });
        d.revision += 1;
        let (title, node) = (d.live.head.title.plain_text(), d.node.clone());
        i.next = next;
        i.clock += 1;
        let clock = i.clock;
        if let Some(n) = node.and_then(|n| i.nodes.get_mut(&n)) { n.node.edited = clock; n.node.title = title }
    }
    pub fn live(&self, doc: &str) -> Option<Live> { self.inner().docs.get(doc).map(|d| d.live.clone()) }
    pub fn tagged(&self, doc: &str) -> Option<Tagged> { self.live(doc).map(|l| l.tagged()) }
    /// The document as Quiet reads it (no ids).
    pub fn document(&self, doc: &str) -> Option<Document> { self.tagged(doc).map(|t| t.doc) }
    pub fn xml(&self, doc: &str) -> Option<String> { self.live(doc).map(|l| l.xml()) }
    pub fn revision_of(&self, doc: &str) -> Option<Revision> { self.inner().docs.get(doc).map(|d| d.revision) }
    /// The id of the first block (depth first) whose own text is `text`.
    pub fn find(&self, doc: &str, text: &str) -> Option<String> {
        fn walk(n: &[super::engine::LiveBlock], text: &str) -> Option<String> {
            n.iter().find_map(|b| if b.block.text.plain_text() == text { Some(b.id.clone()) } else { walk(&b.kids, text) })
        }
        walk(&self.live(doc)?.nodes, text)
    }
    /// Every node, as listed under `root`, parents first.
    pub fn all_nodes(&self, root: &Parent) -> Vec<Node> {
        let i = self.inner();
        let t = top(root);
        let mut out = vec![];
        let mut queue = vec![t.clone()];
        while let Some(k) = queue.pop() {
            for c in i.kids.get(&k).cloned().unwrap_or_default() {
                if let Some(n) = i.shown(&c, &t) { out.push(n) }
                queue.insert(0, c);
            }
        }
        out
    }
    pub fn node(&self, token: &str, root: &Parent) -> Option<Node> { let i = self.inner(); i.shown(token, &top(root)) }
    /// A node of another kind (a sheet, a mind map) made by someone else.
    pub fn add_other(&self, root: &Parent, parent: &str, title: &str, kind: NodeKind) -> Node {
        let mut i = self.inner();
        let key = if parent.is_empty() { top(root) } else { parent.into() };
        let obj = i.id("obj");
        let n = i.new_node(&key, obj, title, kind);
        i.shown(&n.token, &top(root)).unwrap_or(n)
    }
}

/// A document with every block's text, for tests: `title` then one paragraph per item.
pub fn paragraphs(title: &str, ps: &[&str]) -> String {
    format!("<title>{title}</title>\n{}", ps.iter().map(|p| format!("<p>{p}</p>\n")).collect::<String>())
}

impl FeishuDoc for FakeFeishu {
    fn fetch(&self, doc: &str) -> Result<Fetched> {
        let mut i = self.inner();
        i.gate()?;
        let xml = i.doc(doc)?.live.xml();
        let rev = i.doc(doc)?.revision;
        Ok(Fetched { revision: rev, xml: feishu_cites(&xml, &mut |id| i.doc(id).ok().map(|d| d.live.head.title.plain_text())) })
    }

    fn revision(&self, doc: &str) -> Result<Revision> {
        let mut i = self.inner();
        i.gate()?;
        Ok(i.doc(doc)?.revision)
    }

    fn apply(&self, doc: &str, base: Revision, ops: &[Op], token: &str) -> Result<Applied> {
        let mut i = self.inner();
        i.gate()?;
        if i.fail > 0 { i.fail -= 1; return Err(Error::Offline("connection reset".into())) }
        if let Some(a) = i.tokens.get(token) { return Ok(a.clone()) }
        for (d, o) in std::mem::take(&mut i.before) { i.land(&d, &o)?; }
        if !i.raw && i.doc(doc)?.revision != base { return Err(Error::Rejected) }
        for (d, o) in std::mem::take(&mut i.race) { i.land(&d, &o)?; }
        let a = i.land(doc, ops)?;
        if !token.is_empty() { i.tokens.insert(token.into(), a.clone()); }
        if i.lose > 0 { i.lose -= 1; return Err(Error::Offline("the answer never came".into())) }
        Ok(a)
    }

    fn create(&self, parent: &Parent, xml: &str) -> Result<String> {
        let mut i = self.inner();
        i.gate()?;
        let id = i.new_doc(xml)?;
        if let Parent::Wiki { .. } = parent {
            let title = i.doc(&id)?.live.head.title.plain_text();
            i.new_node(&top(parent), id.clone(), &title, NodeKind::Docx);
        }
        Ok(id)
    }
}

impl FeishuTree for FakeFeishu {
    fn children(&self, root: &Parent, parent: &str) -> Result<Vec<Node>> {
        let mut i = self.inner();
        i.gate()?;
        i.finish_deletes();
        let t = top(root);
        let key = if parent.is_empty() { t.clone() } else { parent.to_string() };
        if !parent.is_empty() && !i.nodes.contains_key(parent) { return Err(Error::NotFound(format!("node {parent}"))) }
        Ok(i.kids.get(&key).cloned().unwrap_or_default().iter().filter_map(|k| i.shown(k, &t)).collect())
    }

    fn create(&self, root: &Parent, parent: &str, title: &str) -> Result<Node> {
        let mut i = self.inner();
        i.gate()?;
        let t = top(root);
        let key = if parent.is_empty() { t.clone() } else { parent.to_string() };
        if !parent.is_empty() && !i.nodes.contains_key(parent) { return Err(Error::NotFound(format!("node {parent}"))) }
        let obj = i.new_doc(&format!("<title>{}</title>", crate::docxml::esc_attr(title)))?;
        let n = i.new_node(&key, obj, title, NodeKind::Docx);
        Ok(i.shown(&n.token, &t).unwrap_or(n))
    }

    fn make_folder(&self, root: &Parent, parent: &str, title: &str) -> Result<Node> {
        if !matches!(root, Parent::Folder(_)) { return FeishuTree::create(self, root, parent, title) }
        let mut i = self.inner();
        i.gate()?;
        let t = top(root);
        let key = if parent.is_empty() { t.clone() } else { parent.to_string() };
        let obj = i.id("fld");
        let n = i.new_node(&key, obj, title, NodeKind::Folder);
        Ok(i.shown(&n.token, &t).unwrap_or(n))
    }

    fn rename(&self, root: &Parent, node: &Node, title: &str) -> Result<()> {
        let mut i = self.inner();
        i.gate()?;
        // As the drive API: only a document's name is its own to change there.
        if matches!(root, Parent::Folder(_)) && !matches!(node.kind, NodeKind::Docx | NodeKind::Folder) { return Err(Error::Other(format!("Feishu can't rename a {:?} in a drive folder", node.kind))) }
        i.clock += 1;
        let clock = i.clock;
        let w = i.nodes.get_mut(&node.token).ok_or_else(|| Error::NotFound(node.token.clone()))?;
        (w.node.title, w.node.edited) = (title.into(), clock);
        let obj = w.node.obj.clone();
        if let Some(d) = i.docs.get_mut(&obj) { d.live.head.title = RichText::plain(title); d.revision += 1 }
        Ok(())
    }

    fn move_to(&self, root: &Parent, node: &Node, parent: &str) -> Result<()> {
        let mut i = self.inner();
        i.gate()?;
        let key = if parent.is_empty() { top(root) } else { parent.to_string() };
        if !parent.is_empty() && !i.nodes.contains_key(parent) { return Err(Error::NotFound(format!("node {parent}"))) }
        // Not under itself.
        let mut up = key.clone();
        while let Some(w) = i.nodes.get(&up) { if up == node.token { return Err(Error::Other("移到自己下面".into())) } up = w.parent.clone() }
        i.unhook(&node.token).ok_or_else(|| Error::NotFound(node.token.clone()))?;
        i.kids.entry(key.clone()).or_default().push(node.token.clone());
        if let Some(w) = i.nodes.get_mut(&node.token) { w.parent = key }
        Ok(())
    }

    fn delete(&self, node: &Node) -> Result<()> {
        let mut i = self.inner();
        i.gate()?;
        if !i.nodes.contains_key(&node.token) { return Err(Error::NotFound(node.token.clone())) }
        if i.slow_deletes { if !i.pending.contains(&node.token) { i.pending.push(node.token.clone()) } return Ok(()) }
        i.remove_now(&node.token);
        Ok(())
    }
}

impl FeishuMedia for FakeFeishu {
    fn download(&self, token: &str) -> Result<Vec<u8>> {
        let mut i = self.inner();
        i.gate()?;
        i.media.get(token).cloned().ok_or_else(|| Error::NotFound(format!("media {token}")))
    }

    fn put_image(&self, doc: &str, block: &str, _name: &str, bytes: &[u8]) -> Result<String> { self.inner().put(doc, block, true, bytes) }
    fn put_file(&self, doc: &str, block: &str, _name: &str, bytes: &[u8]) -> Result<String> { self.inner().put(doc, block, false, bytes) }
}

/// Mentions as Feishu writes them back: the element empty, the document's own title an attribute.
fn feishu_cites(xml: &str, title: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<cite type=\"doc\" doc-id=\"") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find("</cite>") else { break };
        let el = &tail[..end];
        let id = el["<cite type=\"doc\" doc-id=\"".len()..].split('"').next().unwrap_or_default();
        let text = el.split_once('>').map_or("", |(_, t)| t);
        let t = title(id).map(|t| crate::docxml::esc_attr(&t)).unwrap_or_else(|| text.replace('"', "&quot;"));
        out.push_str(&format!("<cite doc-id=\"{id}\" file-type=\"docx\" title=\"{t}\" type=\"doc\"></cite>"));
        rest = &tail[end + "</cite>".len()..];
    }
    out.push_str(rest);
    out
}
