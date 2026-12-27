//! A library document edited inside another view: a 数据库's 记录详情 note (`table::notes`), a
//! 嵌入's preview (`embed.rs`). Each is a whole `Editor` of that document, one document with the
//! windows' pages showing it and with every other such view (#488), saved through the library as
//! any page is.

use gpui::*;
use crate::editor::view::Editor;
use crate::shared_store::SharedStore;

/// What these views ask of the windows (`Workspace::host_views`, given at the start): the editors
/// of the windows' pages showing a document, and a change to one followed in them.
pub struct Host {
    pub showing: fn(&str, &mut App) -> Vec<Entity<Editor>>,
    pub mirror: fn(&str, &fdl_core::editor::core::Core, &mut App),
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

thread_local! {
    /// Every such view's editor, by document id.
    static OPEN: std::cell::RefCell<Vec<(String, WeakEntity<Editor>)>> = Default::default();
}

/// The views' editors of document `id`, but `but`.
pub(crate) fn editors(id: &str, but: Option<&Entity<Editor>>) -> Vec<Entity<Editor>> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|(_, e)| e.upgrade().is_some());
        o.iter().filter(|(i, _)| i == id).filter_map(|(_, e)| e.upgrade()).filter(|e| Some(e) != but).collect()
    })
}

fn showing(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { HOST.get().map(|h| (h.showing)(id, cx)).unwrap_or_default() }

fn store(cx: &App) -> Option<SharedStore> { cx.has_global::<SharedStore>().then(|| cx.global::<SharedStore>().clone()) }

/// Document `id` in an editor of its own, shown inside another view: its live state and save
/// baseline when it is open elsewhere already.
pub(crate) fn open(id: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Editor>> {
    let store = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?;
    let peer = showing(id, cx).into_iter().chain(editors(id, None)).next();
    let doc = store.load_for_edit(id, peer.is_some())?;
    let meta = store.listed(|tops| tops.iter().flat_map(|r| &r.1).find(|e| e.id == id).map(|e| e.meta.clone()));
    let editor = cx.new(|cx| {
        let mut e = Editor::new(doc, meta.as_ref().map_or_else(crate::time::now, |m| m.modified), Default::default(), window, cx);
        if let Some(m) = &meta { e.created = m.created; e.markdown = m.markdown; e.core.markdown = m.markdown; }
        e.doc_id = id.to_string();
        // shown narrow, in a panel or a card: no outline beside the text
        e.cat_pinned = false;
        e
    });
    if let Some(p) = peer { let core = p.read(cx).core.clone(); editor.update(cx, |e, cx| e.receive_document(&core, cx)); }
    OPEN.with(|o| o.borrow_mut().push((id.to_string(), editor.downgrade())));
    Ok(editor)
}

/// `editor`, begun on a blank card, writes document `id` from here on (`card_wall`).
pub(crate) fn adopt(id: &str, editor: &Entity<Editor>) { OPEN.with(|o| o.borrow_mut().push((id.to_string(), editor.downgrade()))); }

/// `editor` changed: the windows and the other views showing its document follow at once.
pub(crate) fn mirror(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    let core = editor.read(cx).core.clone();
    if let Some(host) = HOST.get() { (host.mirror)(id, &core, cx) }
    for e in editors(id, Some(editor)) { e.update(cx, |e, cx| e.receive_document(&core, cx)); }
}

/// Write `editor`'s document now; the library's lists follow. A file named after its title moves
/// with a new one: the returned row says where it is.
pub(crate) fn save(id: &str, editor: &Entity<Editor>, cx: &mut App) -> Option<crate::table::NoteSaved> {
    let store = store(cx)?;
    let doc = editor.read(cx).core.doc.clone();
    match store.with(Some(id), |s| s.save_editor(id, &doc)) {
        Ok(meta) => {
            // changed outside since it was read: the save merged the two, the editor takes the merge
            if let Ok(Some(m)) = store.with(Some(id), |s| Ok(s.take_outside_merge(id))) { editor.update(cx, |e, cx| e.receive_external(&m.doc, cx)); }
            editor.update(cx, |e, _| e.modified = meta.modified);
            let saved = crate::table::NoteSaved { id: id.to_string(), title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text().into(), meta };
            store.update_listed(id, |e| { (e.title, e.icon, e.body) = (saved.title.clone(), saved.icon.clone(), saved.body.clone()); e.meta.rel = saved.meta.rel.clone(); e.meta.modified = saved.meta.modified; });
            Some(saved)
        }
        Err(e) => { log::error!("保存失败 {id}: {e:#}"); None }
    }
}

/// `editor` is no longer shown: the library forgets the document's baseline unless a window or
/// another view still shows it.
pub(crate) fn close(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    OPEN.with(|o| o.borrow_mut().retain(|(_, e)| e.upgrade().is_some_and(|e| &e != editor)));
    let shown = !showing(id, cx).is_empty() || !editors(id, None).is_empty();
    if !shown && let Some(store) = store(cx) { store.forget_loaded(id); }
}
