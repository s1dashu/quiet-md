//! Import comments from another PDF (Acrobat: the Comments list's Import Data File, with a PDF
//! chosen): each comment is copied onto the page with the same number, at the same place, with
//! its appearance, pop-up and replies.

use std::collections::{HashMap, HashSet};

use pdfcraft_cos::{Dict, Document, ObjRef, Object};

use crate::import::{Copier, register_layers};
use crate::{OrganizeError, walk};

/// The annotation subtypes copied as comments: the markup annotations of ISO 32000-2 Table 171,
/// except redaction marks (`Redact`) and `Projection`.
const COMMENTS: [&[u8]; 16] = [
    b"Text",
    b"FreeText",
    b"Line",
    b"Square",
    b"Circle",
    b"Polygon",
    b"PolyLine",
    b"Highlight",
    b"Underline",
    b"Squiggly",
    b"StrikeOut",
    b"Stamp",
    b"Caret",
    b"Ink",
    b"FileAttachment",
    b"Sound",
];

/// The Locked annotation flag.
const LOCKED: i64 = 128;

/// One comment of the source: its entry in the page's `/Annots` and its dictionary.
struct Incoming {
    entry: Object,
    dict: Dict,
}

/// Copy the comments of `src` onto the pages of `dst`: the comments of page 1 onto page 1, those of
/// page 2 onto page 2, and so on, each at the position it has in `src`. Comments on pages past the
/// last page of `dst` are left out, and so is a reply whose comment is left out. Each copy keeps its
/// appearance, its pop-up, its replies and its layer. Links, form fields and redaction marks are
/// not copied.
///
/// A comment named (`/NM`) like one already on its page replaces that one, which keeps its object
/// so replies to it stay attached. A locked comment, or an annotation of that name that is no
/// comment (a link, a redaction mark, a form widget), is not replaced: the copy is added beside it
/// without the name. Returns the number of comments copied.
pub fn import_comments(dst: &mut Document, src: &Document) -> Result<usize, OrganizeError> {
    let from = walk(src)?;
    let to = walk(dst)?;
    let pages: Vec<(ObjRef, ObjRef)> = from.iter().zip(&to).map(|((s, _), (d, _))| (*s, *d)).collect();
    let mut incoming: Vec<Vec<Incoming>> = pages.iter().map(|(s, _)| page_comments(src, *s)).collect();
    let kept = threads_kept(src, &incoming);
    for list in &mut incoming {
        list.retain(|c| match irt_parent(src, &c.dict) {
            None => true,
            Some(Some(p)) => kept.contains(&p),
            Some(None) => false,
        });
    }
    let mut copier = Copier::new(src, HashMap::new(), pages.iter().copied().collect());
    // Every comment's object is chosen before any is copied, so a comment that another one reaches
    // through `/IRT` is copied into the object chosen for it by name.
    let mut lists: Vec<Option<PageAnnots>> = Vec::new();
    let mut planned: Vec<(usize, ObjRef, Dict)> = Vec::new();
    for (i, ((_, page), list)) in pages.iter().zip(incoming).enumerate() {
        if list.is_empty() {
            lists.push(None);
            continue;
        }
        let mut annots = PageAnnots::read(dst, *page);
        for Incoming { entry, dict } in list {
            // The same comment listed twice on a page is copied once.
            if entry.as_ref().is_some_and(|r| copier.map.contains_key(&r)) {
                continue;
            }
            let (target, dict) = reserve(dst, src, &mut annots, dict);
            if let Some(r) = entry.as_ref() {
                copier.map.insert(r, target);
            }
            annots.push(target);
            planned.push((i, target, dict));
        }
        lists.push(Some(annots));
    }
    let mut annot_pages = HashMap::new();
    for (i, target, dict) in &planned {
        let copy = copier.copy_value(dst, &Object::Dict(dict.clone()), Some(*target))?;
        dst.set(*target, copy);
        annot_pages.insert(*target, pages[*i].1);
    }
    for (i, target, _) in &planned {
        if let Some(popup) = dst.get(*target).as_dict().and_then(|d| d.reference(b"Popup"))
            && let Some(annots) = lists[*i].as_mut()
        {
            annots.push(popup);
            annot_pages.insert(popup, pages[*i].1);
        }
    }
    // A pop-up that only its `/Parent` ties to a copied comment comes along too.
    for (i, (from, to)) in pages.iter().enumerate() {
        let Some(annots) = lists[i].as_mut() else { continue };
        for (popup, parent) in page_popups(src, *from) {
            if copier.map.contains_key(&popup) || !copier.map.contains_key(&parent) {
                continue;
            }
            let r = dst.add(Object::Null);
            copier.map.insert(popup, r);
            let copy = copier.copy_value(dst, &src.get(popup), Some(r))?;
            dst.set(r, copy);
            annots.push(r);
            annot_pages.insert(r, *to);
        }
    }
    for ((_, page), annots) in pages.iter().zip(lists) {
        if let Some(annots) = annots {
            dst.update_dict(*page, |p| p.set(b"Annots".to_vec(), Object::Array(annots.into_list())))?;
        }
    }
    copier.fix_annotations(dst, &annot_pages)?;
    register_layers(dst, src, &copier.ocgs)?;
    Ok(planned.len())
}

/// Choose the object a comment is copied into: the comment of `annots` with its name, or a new
/// object. Returns it with the dictionary to copy.
fn reserve(dst: &mut Document, src: &Document, annots: &mut PageAnnots, mut dict: Dict) -> (ObjRef, Dict) {
    let nm = dict.get(b"NM").and_then(|n| src.resolve(n).as_string().map(|s| s.to_text()));
    let same = nm.as_deref().and_then(|nm| annots.named(dst, nm));
    // A second incoming comment with the name of one added earlier is added without the name.
    let taken = nm.is_some_and(|nm| !annots.added.insert(nm));
    let target = match same {
        None if taken => {
            dict.remove(b"NM");
            dst.add(Object::Null)
        }
        Some((r, false)) => {
            annots.claimed.insert(r);
            // The replaced comment's pop-up goes with it: the one it names, and any whose `/Parent`
            // is the comment.
            if let Some(p) = dst.get(r).as_dict().and_then(|d| d.reference(b"Popup")) {
                annots.remove(p);
            }
            for p in annots.popups.get(&r).cloned().unwrap_or_default() {
                annots.remove(p);
            }
            r
        }
        Some((_, true)) => {
            dict.remove(b"NM");
            dst.add(Object::Null)
        }
        None => dst.add(Object::Null),
    };
    (target, dict)
}

/// Resolve `dict`'s `/IRT` entry: `None` when `/IRT` is absent or resolves to `null`,
/// `Some(Some(r))` when it references annotation object `r` (directly or through indirect
/// reference objects), or `Some(None)` for any other non-reference value.
fn irt_parent(src: &Document, dict: &Dict) -> Option<Option<ObjRef>> {
    let v = dict.get(b"IRT")?;
    if matches!(v, Object::Null) {
        return None;
    }
    let Some(mut r) = v.as_ref() else {
        return Some(None);
    };
    for _ in 0..8 {
        match *src.get(r) {
            Object::Null => return None,
            Object::Ref(next) => r = next,
            _ => break,
        }
    }
    Some(Some(r))
}

/// The comments of `incoming` that go: a reply goes only with the comment it answers, and that one
/// only with the comment it answers, up to the first comment of the thread. A thread whose replies
/// answer each other in a loop goes, as all of its comments are there. Each comment is visited once.
fn threads_kept(src: &Document, incoming: &[Vec<Incoming>]) -> HashSet<ObjRef> {
    // For each comment: no parent, a parent comment, or a parent that is no comment of the source.
    let parents: HashMap<ObjRef, Option<Option<ObjRef>>> =
        incoming.iter().flatten().filter_map(|c| Some((c.entry.as_ref()?, irt_parent(src, &c.dict)))).collect();
    let mut known: HashMap<ObjRef, bool> = HashMap::new();
    for &start in parents.keys() {
        let (mut path, mut on_path) = (Vec::new(), HashSet::new());
        let mut at = start;
        let kept = loop {
            if let Some(&k) = known.get(&at) {
                break k;
            }
            if !on_path.insert(at) {
                break true;
            }
            match parents.get(&at) {
                None => break false,
                Some(None) => {
                    path.push(at);
                    break true;
                }
                Some(Some(None)) => {
                    path.push(at);
                    break false;
                }
                Some(Some(Some(parent))) => {
                    path.push(at);
                    at = *parent;
                }
            }
        };
        for r in path {
            known.insert(r, kept);
        }
    }
    known.into_iter().filter_map(|(r, k)| k.then_some(r)).collect()
}

/// The comments in `page`'s `/Annots`, in order.
fn page_comments(src: &Document, page: ObjRef) -> Vec<Incoming> {
    let list = src.get(page).as_dict().and_then(|p| p.get(b"Annots").cloned()).map(|a| src.resolve(&a)).and_then(|a| a.as_array().cloned());
    list.unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            let mut dict = src.resolve(&entry).as_dict().cloned()?;
            let subtype = dict.get(b"Subtype").map(|s| src.resolve(s)).and_then(|s| s.as_name().map(<[u8]>::to_vec))?;
            if let Some(Some(r)) = irt_parent(src, &dict) {
                dict.set(b"IRT".to_vec(), Object::Ref(r));
            }
            COMMENTS.contains(&subtype.as_slice()).then_some(Incoming { entry, dict })
        })
        .collect()
}

/// The pop-ups in `page`'s `/Annots` with the comment each belongs to: (pop-up, its `/Parent`).
fn page_popups(src: &Document, page: ObjRef) -> Vec<(ObjRef, ObjRef)> {
    let list = src.get(page).as_dict().and_then(|p| p.get(b"Annots").cloned()).map(|a| src.resolve(&a)).and_then(|a| a.as_array().cloned());
    list.unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let r = entry.as_ref()?;
            let d = src.get(r).as_dict().cloned()?;
            let is_popup = d.get(b"Subtype").map(|s| src.resolve(s)).as_deref().and_then(Object::as_name) == Some(b"Popup".as_slice());
            is_popup.then(|| d.reference(b"Parent").map(|p| (r, p)))?
        })
        .collect()
}

/// The annotation in `annots` named `nm` (compared as text, whatever the encoding), and whether it
/// must not be replaced: a locked comment, or an annotation that is no comment, such as a link, a
/// redaction mark or a form widget.
/// A page's `/Annots` while comments are added to it, indexed so that placing each comment does not
/// scan the whole list.
struct PageAnnots {
    list: Vec<Object>,
    members: HashSet<ObjRef>,
    /// The annotations on the page before the import, by `/NM`, in list order.
    names: HashMap<String, Vec<ObjRef>>,
    /// The pop-ups on the page before the import, by `/Parent`.
    popups: HashMap<ObjRef, Vec<ObjRef>>,
    removed: HashSet<ObjRef>,
    /// The annotations that an incoming comment has already replaced.
    claimed: HashSet<ObjRef>,
    /// The names of the incoming comments placed so far.
    added: HashSet<String>,
}

impl PageAnnots {
    /// The `/Annots` of `page`, with inline annotation dictionaries made indirect objects.
    fn read(dst: &mut Document, page: ObjRef) -> Self {
        let list: Vec<Object> = dst
            .get(page)
            .as_dict()
            .and_then(|p| p.get(b"Annots").cloned())
            .map(|a| dst.resolve(&a))
            .and_then(|a| a.as_array().cloned())
            .unwrap_or_default();
        let list: Vec<Object> = list
            .into_iter()
            .map(|a| match a {
                Object::Dict(_) => Object::Ref(dst.add(a)),
                a => a,
            })
            .collect();
        let (mut members, mut names, mut popups) = (HashSet::new(), HashMap::<String, Vec<ObjRef>>::new(), HashMap::<ObjRef, Vec<ObjRef>>::new());
        for r in list.iter().filter_map(Object::as_ref) {
            members.insert(r);
            let Some(d) = dst.get(r).as_dict().cloned() else { continue };
            if let Some(name) = d.get(b"NM").and_then(|n| dst.resolve(n).as_string().map(|s| s.to_text())) {
                names.entry(name).or_default().push(r);
            }
            if d.get(b"Subtype").map(|s| dst.resolve(s)).as_deref().and_then(Object::as_name) == Some(b"Popup".as_slice())
                && let Some(parent) = d.reference(b"Parent")
            {
                popups.entry(parent).or_default().push(r);
            }
        }
        PageAnnots { list, members, names, popups, removed: HashSet::new(), claimed: HashSet::new(), added: HashSet::new() }
    }

    /// Add `r` at the end, unless the page already lists it.
    fn push(&mut self, r: ObjRef) {
        if self.removed.remove(&r) {
            self.list.retain(|a| a.as_ref() != Some(r));
        }
        if self.members.insert(r) {
            self.list.push(Object::Ref(r));
        }
    }

    /// Take every entry for `r` off the page.
    fn remove(&mut self, r: ObjRef) {
        if self.members.remove(&r) {
            self.removed.insert(r);
        }
    }

    /// The first annotation on the page named `nm`, and whether it must be kept: it is locked, or
    /// it is no comment.
    fn named(&self, dst: &Document, nm: &str) -> Option<(ObjRef, bool)> {
        let mut listed = self.names.get(nm)?.iter().filter(|r| self.members.contains(r));
        let first = *listed.clone().next()?;
        // A second incoming comment with the name of one already replaced is added beside it.
        let Some(&r) = listed.find(|r| !self.claimed.contains(r)) else { return Some((first, true)) };
        let d = dst.get(r).as_dict().cloned()?;
        let flags = d.get(b"F").and_then(|f| dst.resolve(f).as_int()).unwrap_or(0);
        let subtype = d.get(b"Subtype").map(|s| dst.resolve(s));
        let comment = subtype.as_deref().and_then(Object::as_name).is_some_and(|s| COMMENTS.contains(&s));
        Some((r, flags & LOCKED != 0 || !comment || d.contains(b"FT")))
    }

    /// The new `/Annots`.
    fn into_list(self) -> Vec<Object> {
        let removed = self.removed;
        self.list.into_iter().filter(|a| a.as_ref().is_none_or(|r| !removed.contains(&r))).collect()
    }
}

