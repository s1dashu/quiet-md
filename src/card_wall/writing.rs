//! The card being written: a whole `Editor` over one Markdown file of the wall's folder. The blank
//! card has no file until something is in it; from then on it is saved a moment after each change,
//! and the file takes its name from the first line once, when the card is put away, so writing
//! never renames it under the reader or in the sync.
use super::{CardWall, WallEvent, PAD_X, PAD_Y};
use crate::editor::card::name_of;
use crate::editor::linked;
use crate::editor::view::{Editor, EditorEvent};
use crate::model::{Document, RichText};
use gpui::*;
use std::time::Duration;
use web_time::Instant;

/// Written this long after the last change; while an input method composes, this long after the last write.
const SAVE: Duration = Duration::from_millis(500);
const SAVE_COMPOSING: Duration = Duration::from_secs(5);
/// A new card's file until it is named: when it was begun.
const STAMP: &str = "YYYY-MM-DD HHmmss";

pub(crate) struct Writing {
    /// Its file; none while nothing has been written on the blank card.
    pub id: Option<String>,
    pub editor: Entity<Editor>,
    /// The file is named by its first line (not by hand).
    auto: bool,
    pub dirty: bool,
    save: Option<Task<()>>,
    saved: Instant,
    /// How tall its text was when last drawn.
    pub h: f32,
    _sub: Subscription,
}

/// `2026-12-25 143052`: a name given before there was a first line.
fn is_stamp(t: &str) -> bool {
    let t = strip_number(t).as_bytes();
    t.len() == STAMP.len() && t.iter().zip(b"0000-00-00 000000").all(|(c, p)| if *p == b'0' { c.is_ascii_digit() } else { c == p })
}

/// A name without the number a taken one is given (`下雪了 2`).
fn strip_number(t: &str) -> &str {
    match t.rsplit_once(' ') { Some((a, n)) if !a.contains(' ') || n.len() < 4 => if !n.is_empty() && n.len() < 4 && n.bytes().all(|b| b.is_ascii_digit()) { a } else { t }, _ => t }
}

/// The file name is the card's own, not one given by hand.
fn auto_named(doc: &Document) -> bool {
    let t = doc.title.text.trim();
    t.is_empty() || is_stamp(t) || strip_number(t) == strip_number(&name_of(doc))
}

fn blank(doc: &Document) -> bool {
    doc.blocks.iter().all(|b| b.kind.has_text() && b.text.text.trim().is_empty() && b.children.is_empty())
}

impl CardWall {
    fn watch(&self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe_in(editor, window, |w, ed, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => w.changed(ed, window, cx),
            EditorEvent::Save => { let at = w.at(ed); w.save(at, cx) }
            EditorEvent::Leave => w.escape(window, cx),
            EditorEvent::NeedsFile => if w.at(ed) { w.ensure_file(cx) },
            EditorEvent::DeleteCard => { let at = w.at(ed); w.delete_writing(at, cx) }
            EditorEvent::OpenDoc(id, how) => cx.emit(WallEvent::Open(id.clone(), *how)),
            EditorEvent::OpenDocAt(id, _, how) => cx.emit(WallEvent::Open(id.clone(), *how)),
            EditorEvent::OpenRelative(url, how) => cx.emit(WallEvent::Relative(url.clone(), *how)),
            EditorEvent::FollowLink(url, how) => cx.emit(WallEvent::Link(url.clone(), *how)),
            EditorEvent::OpenFile(path) => cx.emit(WallEvent::File(path.clone())),
            _ => {}
        })
    }

    /// A blank card's editor: no file yet.
    pub(super) fn new_blank(&self, window: &mut Window, cx: &mut Context<Self>) -> Writing {
        let editor = cx.new(|cx| {
            let doc = Document { blocks: vec![crate::model::Block::text("")], ..Default::default() };
            let mut e = Editor::new(doc, crate::time::now(), None, window, cx);
            (e.markdown, e.core.markdown) = (true, true);
            e.become_card(PAD_X, PAD_Y);
            e.caret_to_end();
            e
        });
        let sub = self.watch(&editor, window, cx);
        Writing { id: None, editor, auto: true, dirty: false, save: None, saved: Instant::now(), h: 0., _sub: sub }
    }

    /// Card `id` opened where it lies.
    pub(super) fn open_card(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Writing> {
        let editor = match linked::open(id, window, cx) { Ok(e) => e, Err(e) => { log::error!("卡片打不开 {id}: {e:#}"); return None } };
        let locked = self.store.lock_of(id).is_some();
        let auto = editor.update(cx, |e, cx| {
            if e.core.doc.blocks.is_empty() { e.core.doc.blocks.push(crate::model::Block::text("")); }
            e.become_card(PAD_X, PAD_Y);
            if locked { e.set_locked(true, false, cx); }
            e.caret_to_end();
            auto_named(&e.core.doc)
        });
        let sub = self.watch(&editor, window, cx);
        Some(Writing { id: Some(id.to_string()), editor, auto, dirty: false, save: None, saved: Instant::now(), h: 0., _sub: sub })
    }

    /// Which card `ed` writes: the blank one (true) or the one opened.
    fn at(&self, ed: &Entity<Editor>) -> bool { self.blank.as_ref().is_some_and(|b| b.editor == *ed) }
    pub(super) fn writing(&mut self, first: bool) -> Option<&mut Writing> { if first { self.blank.as_mut() } else { self.edit.as_mut() } }

    /// The blank card's file, made now: the first words are in, or a picture is about to be.
    pub(super) fn ensure_file(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        let Some(w) = self.blank.as_mut().filter(|w| w.id.is_none()) else { return };
        let secs = (crate::time::now() as i64).max(0) as u64;
        let title = RichText::plain(crate::time::expand_date(STAMP, secs));
        let made = self.store.create_markdown_in(&Document { title: title.clone(), ..Default::default() }, "", Some(&folder))
            .and_then(|id| self.store.load_for_edit(&id, false).map(|d| (id, d.title)));
        match made {
            Ok((id, title)) => {
                linked::adopt(&id, &w.editor);
                w.editor.update(cx, |e, _| { e.doc_id = id.clone(); e.core.doc.title = title; });
                w.id = Some(id);
                cx.emit(WallEvent::Listed);
            }
            // kept in the editor; the next change tries again
            Err(e) => { log::error!("卡片没能建立: {e:#}"); cx.emit(WallEvent::Failed(e.to_string())); }
        }
    }

    fn changed(&mut self, ed: &Entity<Editor>, _: &mut Window, cx: &mut Context<Self>) {
        let first = self.at(ed);
        if first && !blank(&ed.read(cx).core.doc) { self.ensure_file(cx); }
        let Some(w) = self.writing(first) else { return };
        w.dirty = true;
        if let Some(id) = w.id.clone() { linked::mirror(&id, ed, cx); }
        self.follow = true;
        self.save_later(first, cx);
        cx.notify();
    }

    fn save_later(&mut self, first: bool, cx: &mut Context<Self>) {
        let Some(w) = self.writing(first) else { return };
        // each change puts the save off; a dictation that never pauses is still written
        let wait = if w.editor.read(cx).composing() { SAVE_COMPOSING.saturating_sub(w.saved.elapsed()).max(SAVE) } else { SAVE };
        if w.save.is_some() && w.saved.elapsed() > SAVE_COMPOSING { return }
        w.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |t, cx| t.save(first, cx));
        }));
    }

    /// The card being written, deleted: what it held goes to 回收站 whole, a blank one just clears.
    fn delete_writing(&mut self, first: bool, cx: &mut Context<Self>) {
        self.save(first, cx);
        // not written (`save` said so): kept, or its last words would go nowhere
        if self.writing(first).is_some_and(|w| w.dirty && w.id.is_some()) { return }
        let Some(w) = (if first { self.blank.take() } else { self.edit.take() }) else { return };
        (self.big, self.grab) = (false, true);
        if let Some(id) = w.id {
            let (of, editor) = (id.clone(), w.editor.clone());
            cx.defer(move |cx| linked::close(&of, &editor, cx));
            cx.emit(WallEvent::Listed);
            cx.emit(WallEvent::Delete(vec![id]));
        }
        cx.notify();
    }

    /// Pictures let go on the wall `folder`, off the cards being written: a card of its own for each, the first on top.
    pub(crate) fn drop_pictures(&mut self, folder: &str, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for p in paths.iter().rev() {
            let title = RichText::plain(crate::time::expand_date(STAMP, (crate::time::now() as i64).max(0) as u64));
            let id = match self.store.create_markdown_in(&Document { title, ..Default::default() }, "", Some(folder)) {
                Ok(id) => id,
                Err(e) => { log::error!("图片卡片没能建立: {e:#}"); cx.emit(WallEvent::Failed(e.to_string())); break }
            };
            let Some(mut w) = self.open_card(&id, window, cx) else { continue };
            // not taken (too large, unreadable; the editor said so): the card stays blank, and goes
            w.editor.update(cx, |e, cx| e.drop_file_paths(std::slice::from_ref(p), window, cx));
            w.dirty = true;
            self.made.insert(id, self.made.len() as u64 + 1);
            let was = self.edit.replace(w);
            self.put_away(false, cx);
            self.edit = was;
        }
        self.grab = true;
        cx.notify();
    }

    /// Files let go on a card being written, as its editor takes them (scripted runs: the editor's own drop target does it otherwise).
    #[cfg(feature = "devtools")]
    pub(crate) fn drop_on_writing(&mut self, first: bool, at: Point<Pixels>, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if first { self.ensure_file(cx); }
        let Some(w) = self.writing(first) else { return };
        w.editor.clone().update(cx, |e, cx| { e.file_drag_over(at, paths, true, cx); e.drop_file_paths(paths, window, cx); });
    }

    /// Write the card now, if it changed.
    pub(super) fn save(&mut self, first: bool, cx: &mut Context<Self>) {
        let Some(w) = self.writing(first) else { return };
        w.save = None;
        let Some(id) = w.id.clone().filter(|_| w.dirty) else { return };
        let editor = w.editor.clone();
        match linked::save(&id, &editor, cx) {
            Some(saved) => {
                if let Some(w) = self.writing(first) { w.dirty = false; w.saved = Instant::now(); }
                cx.emit(WallEvent::Saved(Box::new(saved)));
            }
            None => {
                cx.emit(WallEvent::Failed(crate::l10n::tr("卡片没能保存", "The card could not be saved").into()));
                self.save_later(first, cx);
            }
        }
    }

    /// Both cards' text on disk: before the page is left, the app quits, the library syncs. False: one could not be written.
    pub(crate) fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        for first in [true, false] { self.save(first, cx); }
        ![true, false].into_iter().any(|f| self.writing(f).is_some_and(|w| w.dirty && w.id.is_some()))
    }

    /// Put a card away: named by its first line, written, or gone when nothing is on it. Its id, if it stays.
    pub(super) fn put_away(&mut self, first: bool, cx: &mut Context<Self>) -> Option<String> {
        let empty = { let w = self.writing(first)?; blank(&w.editor.read(cx).core.doc) };
        if let Some(w) = self.writing(first) && w.auto && w.id.is_some() && !empty {
            let (editor, named) = (w.editor.clone(), { let d = &w.editor.read(cx).core.doc; (name_of(d), d.title.text.clone()) });
            // no words in it (a picture, an emoji): it keeps the time it was begun
            if !named.0.is_empty() && strip_number(&named.1) != named.0 {
                w.dirty = true;
                editor.update(cx, |e, _| e.core.doc.title = RichText::plain(named.0));
            }
        }
        self.save(first, cx);
        // not written: it stays open, with what it holds
        if self.writing(first).is_some_and(|w| w.dirty && w.id.is_some()) { return None }
        let w = if first { self.blank.take() } else { self.edit.take() }?;
        let id = w.id?;
        // later: the window asking for this may be in the middle of leaving the page
        { let (id, editor) = (id.clone(), w.editor.clone()); cx.defer(move |cx| linked::close(&id, &editor, cx)); }
        if empty {
            if let Err(e) = self.store.delete(&id) { log::error!("空卡片没能删掉 {id}: {e:#}"); }
        } else {
            // its face at once, from the text just written, not a frame later from the disk
            let doc = w.editor.read(cx).core.doc.clone();
            self.faces.remove(&id);
            self.fresh = Some((id.clone(), doc));
        }
        cx.emit(WallEvent::Listed);
        (!empty).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use crate::model::Block;

    fn doc(title: &str, body: &str) -> Document { Document { title: RichText::plain(title.to_string()), blocks: vec![Block::text(body)], ..Default::default() } }

    #[test]
    fn a_name_given_by_hand_is_told_from_the_cards_own() {
        assert!(auto_named(&doc("2026-12-25 143052", "随便写")));
        assert!(auto_named(&doc("2026-12-25 143052 2", "随便写")));
        assert!(auto_named(&doc("下雪了", "下雪了。第一片")));
        assert!(auto_named(&doc("下雪了 3", "下雪了。第一片")), "a taken name's number");
        assert!(!auto_named(&doc("初雪", "下雪了。第一片")));
        assert!(!auto_named(&doc("周会 2026", "下雪了。第一片")));
    }

    #[test]
    fn nothing_written_is_blank() {
        assert!(blank(&doc("x", "  ")));
        assert!(!blank(&doc("x", "😀")));
        assert!(!blank(&Document { blocks: vec![Block::new(crate::model::BlockKind::Divider, RichText::default())], ..Default::default() }));
    }
}
