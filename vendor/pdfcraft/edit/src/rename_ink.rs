//! Rename a spot ink. Every `Separation` and `DeviceN` colour space that names it (ISO 32000-1
//! 8.6.6.4, 8.6.6.5) names the new ink instead, with the `DeviceN` attributes keyed by it
//! (`/Colorants`, and `/MixingHints` `/Solidities`, `/DotGain` and `/PrintingOrder`) and a page's
//! `/SeparationInfo /DeviceColorant` (14.11.4). Renaming to an ink the file already names makes
//! the two print on that one plate.
//!
//! Each space keeps its own alternate space and tint transform, so the page looks the same on
//! screen; [`InkRenamed::alternates_differ`] says when the two inks were defined with different
//! alternates. A `DeviceN` space naming both inks is left as it is and counted in
//! [`InkRenamed::refused`]: renaming would give it two components of one ink.
//!
//! Ink names are given as text: UTF-8, with `#` followed by two hex digits for any other byte
//! and for `#` itself, as in a PDF name (ISO 32000-1 7.3.5), so a name listed that way can be
//! renamed.
//!
//! Content streams aren't read or rewritten: they name colour spaces by resource name, not by
//! ink. An inline image's own colour space keeps the old name.
//!
//! Adapted from pdfcer's `crates/pdfcer-core/src/prepress/ink_alias.rs` and
//! `crates/pdfcer-core/src/edit/ink_manager.rs` at b76734ff (same author, MIT).

use std::collections::{BTreeMap, BTreeSet};

use pdfcraft_cos::{Dict, Document, ObjRef, Object};

use crate::EditError;

/// Nesting followed inside one object. Past it, [`InkRenamed::complete`] is false.
const MAX_DEPTH: u8 = 64;
/// Values, direct or indirect, one rename looks at in all. Past it, [`InkRenamed::complete`] is
/// false.
const MAX_VISITS: usize = 1 << 22;
/// The longest name a PDF reader has to accept (ISO 32000-1 Annex C).
pub const MAX_INK_NAME: usize = 127;
/// The process colorants, which name the device's own plates.
const PROCESS: [&[u8]; 4] = [b"Cyan", b"Magenta", b"Yellow", b"Black"];

/// What [`rename_ink`] changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InkRenamed {
    /// Colour spaces, and pages' `/SeparationInfo` colorants, that named the ink and now name
    /// the new one.
    pub spaces: usize,
    /// Objects rewritten.
    pub objects: usize,
    /// `DeviceN` spaces naming both inks, left as they were.
    pub refused: usize,
    /// The new name was already an ink in the file, so two inks now print as one.
    pub merged: bool,
    /// The two inks were defined with different alternate space families.
    pub alternates_differ: bool,
    /// False when the walk stopped at a limit or an object couldn't be read, so a space may
    /// still name the old ink.
    pub complete: bool,
}

/// The bytes of ink name `name`, given as text with `#XX` for a byte (see the module doc), or
/// `None` when a `#` isn't followed by two hex digits.
#[must_use]
pub fn ink_name_bytes(name: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'#' {
            let hex = tail.get(..2).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| std::str::from_utf8(h).ok())?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            rest = tail.get(2..).unwrap_or_default();
        } else {
            out.push(b);
            rest = tail;
        }
    }
    Some(out)
}

/// Why `from` can't be renamed to `to`, or `None` when it can.
#[must_use]
pub fn ink_rename_refusal(from: &str, to: &str) -> Option<String> {
    match (ink_name_bytes(from), ink_name_bytes(to)) {
        (Some(from), Some(to)) => byte_refusal(&from, &to),
        _ => Some("a # in an ink name must be followed by two hex digits".into()),
    }
}

fn byte_refusal(from: &[u8], to: &[u8]) -> Option<String> {
    let reserved = |n: &[u8]| n == b"All" || n == b"None";
    if from.is_empty() || to.is_empty() {
        return Some("an ink name can't be empty".into());
    }
    if from.len() > MAX_INK_NAME || to.len() > MAX_INK_NAME {
        return Some(format!("an ink name can be at most {MAX_INK_NAME} bytes"));
    }
    if reserved(from) || reserved(to) {
        return Some("All and None aren't inks".into());
    }
    if PROCESS.contains(&from) {
        return Some(format!("{} is a process ink and can't be renamed", String::from_utf8_lossy(from)));
    }
    if from == to {
        return Some("the ink already has that name".into());
    }
    None
}

/// Rename spot ink `from` to `to` in every colour space that names it; see the module doc.
/// `to` may be a process ink (`Black`) or another spot. Nothing changes when no space names
/// `from`: the counts are zero.
///
/// # Errors
///
/// [`EditError::Invalid`] when [`ink_rename_refusal`] refuses the names.
pub fn rename_ink(doc: &mut Document, from: &str, to: &str) -> Result<InkRenamed, EditError> {
    if let Some(why) = ink_rename_refusal(from, to) {
        return Err(EditError::Invalid(why));
    }
    let (Some(from), Some(to)) = (ink_name_bytes(from), ink_name_bytes(to)) else {
        return Err(EditError::Invalid("a # in an ink name must be followed by two hex digits".into()));
    };
    let mut r = Renamer::new(doc, &from, &to);
    for (at, read) in doc.scan_objects_checked() {
        if read.is_err() {
            r.complete = false;
            continue;
        }
        let at = r.slot(at);
        let mut obj = r.current(at);
        if r.rename(&mut obj, 0) {
            r.work.insert(at, obj);
        }
    }
    if r.work.keys().any(|at| r.protected.contains(at)) {
        return Err(EditError::Invalid(
            "a DeviceN space naming both inks shares objects with a space being renamed, so renaming would change it; nothing was changed".into(),
        ));
    }
    let alternates_differ = !r.from_alternates.is_empty() && !r.to_alternates.is_empty() && r.from_alternates != r.to_alternates;
    let mut report = r.report;
    report.objects = r.work.len();
    report.alternates_differ = alternates_differ;
    report.complete = r.complete;
    for (at, obj) in r.work {
        doc.set_existing(at, obj)?;
    }
    Ok(report)
}

struct Renamer<'d> {
    doc: &'d Document,
    from: &'d [u8],
    to: &'d [u8],
    /// Objects rewritten so far, by reference.
    work: BTreeMap<ObjRef, Object>,
    report: InkRenamed,
    from_alternates: BTreeSet<Vec<u8>>,
    to_alternates: BTreeSet<Vec<u8>>,
    /// Objects a refused `DeviceN` reaches through its names or attributes: none may change.
    protected: BTreeSet<ObjRef>,
    visits: usize,
    complete: bool,
}

impl<'d> Renamer<'d> {
    fn new(doc: &'d Document, from: &'d [u8], to: &'d [u8]) -> Self {
        Self {
            doc,
            from,
            to,
            work: BTreeMap::new(),
            report: InkRenamed::default(),
            from_alternates: BTreeSet::new(),
            to_alternates: BTreeSet::new(),
            protected: BTreeSet::new(),
            visits: MAX_VISITS,
            complete: true,
        }
    }

    /// The one key for a live slot: a reference with any generation the slot accepts names the
    /// same object, so its rewrites accumulate in one entry instead of two snapshots.
    fn slot(&self, at: ObjRef) -> ObjRef {
        let accepted = self.doc.accepted_generations(at.num);
        match accepted.first() {
            Some(first) if accepted.contains(&at.generation) => ObjRef::new(at.num, *first),
            _ => at,
        }
    }

    /// An object with this rename's earlier rewrites applied.
    fn current(&self, at: ObjRef) -> Object {
        self.work.get(&at).cloned().unwrap_or_else(|| (*self.doc.get(at)).clone())
    }

    /// Run `f` on a value as the file has it, through one reference, without copying it.
    fn resolved<R>(&self, o: &Object, f: impl FnOnce(&Object) -> R) -> R {
        match o {
            Object::Ref(r) => f(&self.doc.get(*r)),
            other => f(other),
        }
    }

    /// The name `o` is, directly or through a reference.
    fn name_bytes(&self, o: &Object) -> Option<Vec<u8>> {
        self.resolved(o, |x| x.as_name().map(<[u8]>::to_vec))
    }

    /// Apply `f` to `obj`, or, when it is a reference, to the object it names (recorded as a
    /// rewrite). True when `obj` itself changed.
    fn through(&mut self, obj: &mut Object, f: fn(&mut Self, &mut Object) -> bool) -> bool {
        let Object::Ref(at) = obj else {
            return f(self, obj);
        };
        let at = self.slot(*at);
        let mut target = self.current(at);
        if f(self, &mut target) {
            self.work.insert(at, target);
        }
        false
    }

    /// Spend one visit; false once the allowance is gone.
    fn spend(&mut self) -> bool {
        match self.visits.checked_sub(1) {
            Some(left) => {
                self.visits = left;
                true
            }
            None => {
                self.complete = false;
                false
            }
        }
    }

    /// Rename inside `obj`; true when it changed. References aren't followed: every indirect
    /// object is visited on its own.
    fn rename(&mut self, obj: &mut Object, depth: u8) -> bool {
        if depth > MAX_DEPTH {
            self.complete = false;
            return false;
        }
        if !self.spend() {
            return false;
        }
        let deeper = depth.saturating_add(1);
        match obj {
            Object::Array(items) => self.array(items, deeper),
            Object::Dict(d) => self.dict(d, deeper),
            Object::Stream(s) => self.dict(&mut s.dict, deeper),
            _ => false,
        }
    }

    fn dict(&mut self, d: &mut Dict, depth: u8) -> bool {
        let keys: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).collect();
        let mut changed = false;
        for key in keys {
            let colorant = key == b"DeviceColorant";
            let Some(value) = d.get_mut(&key) else { continue };
            if colorant && self.is_from(value) {
                *value = Object::Name(self.to.to_vec());
                self.report.spaces = self.report.spaces.saturating_add(1);
                changed = true;
            } else {
                if colorant && self.name_bytes(value).as_deref() == Some(self.to) {
                    self.report.merged = true;
                }
                changed |= self.rename(value, depth);
            }
        }
        changed
    }

    /// The name or string `from`, directly or through a reference.
    fn is_from(&self, o: &Object) -> bool {
        self.resolved(o, |x| match x {
            Object::Name(n) => n == self.from,
            Object::String(s) => s.bytes == self.from,
            _ => false,
        })
    }

    /// The family name of an alternate space: its name, or its array's first entry.
    fn family(&self, o: Option<&Object>) -> Option<Vec<u8>> {
        self.resolved(o?, |x| match x {
            Object::Name(n) => Some(n.clone()),
            Object::Array(a) => a.first().and_then(|f| self.name_bytes(f)),
            _ => None,
        })
    }

    /// The inks a `Separation` or `DeviceN` array names, and whether it is a `Separation`;
    /// `None` for any other array.
    fn ink_space(&self, items: &[Object]) -> Option<(bool, Vec<Vec<u8>>)> {
        let separation = match self.name_bytes(items.first()?)?.as_slice() {
            b"Separation" => true,
            b"DeviceN" => false,
            _ => return None,
        };
        let names = self.resolved(items.get(1)?, |x| match x {
            Object::Name(n) => vec![n.clone()],
            Object::Array(a) => a.iter().filter_map(|n| self.name_bytes(n)).collect(),
            _ => Vec::new(),
        });
        Some((separation, names))
    }

    fn array(&mut self, items: &mut [Object], depth: u8) -> bool {
        let Some((separation, names)) = self.ink_space(items) else {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= self.rename(item, depth);
            }
            return changed;
        };
        let names_from = names.iter().any(|n| n == self.from);
        let names_to = names.iter().any(|n| n == self.to);
        let alternate = self.family(items.get(2));
        if !names_from {
            if names_to {
                self.report.merged = true;
                self.to_alternates.extend(alternate);
            }
            // A DeviceN may define colorants its component array doesn't use: the keys follow
            // the names inside them.
            let Some(attrs) = items.get_mut(4) else { return false };
            // The spaces are counted before a colliding key drops its definition.
            let renamed = self.rename(attrs, depth);
            return self.through(attrs, Self::attributes) | renamed;
        }
        if !separation && names_to {
            self.report.refused = self.report.refused.saturating_add(1);
            self.report.merged = true;
            self.to_alternates.extend(alternate);
            for slot in [items.get(1), items.get(4)].into_iter().flatten() {
                self.protect(slot, depth);
            }
            return false;
        }
        self.report.spaces = self.report.spaces.saturating_add(1);
        self.from_alternates.extend(alternate);
        let mut changed = match items.get_mut(1) {
            Some(name) if self.name_bytes(name).is_some() => self.entry(name),
            Some(names) => self.through(names, Self::entries),
            None => false,
        };
        if let Some(attrs) = items.get_mut(4) {
            changed |= self.through(attrs, Self::attributes);
            changed |= self.rename(attrs, depth);
        }
        changed
    }

    /// Each entry of a names array.
    fn entries(&mut self, obj: &mut Object) -> bool {
        match obj {
            Object::Array(entries) => entries.iter_mut().fold(false, |changed, e| self.entry(e) | changed),
            other => self.entry(other),
        }
    }

    /// One ink name, given directly or through a reference. A reference is replaced by the new
    /// name itself, so an indirect name object that other spaces may share is never rewritten.
    fn entry(&self, e: &mut Object) -> bool {
        if self.name_bytes(e).as_deref() != Some(self.from) {
            return false;
        }
        *e = Object::Name(self.to.to_vec());
        true
    }

    /// Record every object `o` reaches, through references, as [`Renamer::protected`].
    fn protect(&mut self, o: &Object, depth: u8) {
        if depth > MAX_DEPTH {
            self.complete = false;
            return;
        }
        if !self.spend() {
            return;
        }
        let deeper = depth.saturating_add(1);
        match o {
            Object::Ref(at) => {
                if self.protected.insert(self.slot(*at)) {
                    let target = self.doc.get(*at);
                    self.protect(&target, deeper);
                }
            }
            Object::Array(items) => items.iter().for_each(|i| self.protect(i, deeper)),
            Object::Dict(d) => d.iter().for_each(|(_, v)| self.protect(v, deeper)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, v)| self.protect(v, deeper)),
            _ => {}
        }
    }

    /// A `DeviceN` attributes dictionary: its `/Colorants` and `/MixingHints`.
    fn attributes(&mut self, obj: &mut Object) -> bool {
        let Some(attrs) = obj.as_dict_mut() else { return false };
        let mut changed = attrs.get_mut(b"Colorants").is_some_and(|c| self.through(c, Self::rekey));
        if let Some(hints) = attrs.get_mut(b"MixingHints") {
            changed |= self.through(hints, Self::mixing_hints);
        }
        changed
    }

    fn mixing_hints(&mut self, obj: &mut Object) -> bool {
        let Some(hints) = obj.as_dict_mut() else { return false };
        let mut changed = false;
        for key in [&b"Solidities"[..], b"DotGain"] {
            if let Some(v) = hints.get_mut(key) {
                changed |= self.through(v, Self::rekey);
            }
        }
        if let Some(order) = hints.get_mut(b"PrintingOrder") {
            changed |= self.through(order, Self::reorder);
        }
        changed
    }

    /// Rename the key `from`, or drop it when `to` is already a key, keeping `to`'s value.
    fn rekey(&mut self, obj: &mut Object) -> bool {
        let Some(d) = obj.as_dict_mut() else { return false };
        let Some(value) = d.remove(self.from) else { return false };
        if !d.contains(self.to) {
            d.set(self.to.to_vec(), value);
        }
        true
    }

    /// Rename `from` in a `/PrintingOrder` array, or drop it when `to` is already listed.
    fn reorder(&mut self, obj: &mut Object) -> bool {
        let Object::Array(order) = obj else { return false };
        // An entry may be an indirect name: compare what it names, as [`Renamer::entry`] does.
        let names: Vec<Option<Vec<u8>>> = order.iter().map(|o| self.name_bytes(o)).collect();
        let is = |n: &Option<Vec<u8>>, want: &[u8]| n.as_deref() == Some(want);
        if !names.iter().any(|n| is(n, self.from)) {
            return false;
        }
        if names.iter().any(|n| is(n, self.to)) {
            let mut keep = names.iter().map(|n| !is(n, self.from));
            order.retain(|_| keep.next().unwrap_or(true));
            true
        } else {
            self.entries(obj)
        }
    }
}

