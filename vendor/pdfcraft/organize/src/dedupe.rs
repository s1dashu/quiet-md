//! Merging duplicate resources after pages are copied (execution plan M4.5).
//!
//! Combining a document with itself, or inserting pages from a file that uses the same fonts,
//! would otherwise store every font, image and colour profile once per source. Here, objects
//! that are byte-for-byte the same resource after copying are merged into one, and references
//! are rewritten to it.
//!
//! - Only **resource-like** objects are merged: streams (font files, images, form XObjects, ICC
//!   profiles, functions…), font, font-descriptor, graphics-state, pattern, shading, function and
//!   encoding dictionaries, and colour-space arrays. Objects whose *identity* matters (pages,
//!   annotations, form fields, layers, outline items, structure elements) are never merged.
//! - Two objects are equal when they are structurally identical with references compared after
//!   merging, so a font dictionary merges once its font file has. This runs to a fixpoint. A
//!   reference to a plain value (a name, number, boolean or string, such as ImageMagick's
//!   `/ColorSpace 10 0 R` → `/DeviceRGB`) compares as that value; the value objects themselves
//!   are never merged.
//! - Only `candidates` (objects created by the operation) are ever replaced or rewritten. Existing
//!   objects can serve as the merge target but are not changed, so an incremental save stays
//!   small.
//! - Merged objects may now be shared by several pages. Editing code must copy on write (cos
//!   objects are immutable values, so a changed resource is always a new object).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use pdfcraft_cos::{Document, ObjRef, Object};

const RESOURCE_TYPES: &[&[u8]] = &[b"Font", b"FontDescriptor", b"ExtGState", b"Pattern", b"Encoding", b"CMap", b"Halftone"];
const COLOR_SPACE_FAMILIES: &[&[u8]] = &[b"ICCBased", b"Indexed", b"Separation", b"DeviceN", b"CalRGB", b"CalGray", b"Lab", b"Pattern"];

fn is_resource(o: &Object) -> bool {
    match o {
        Object::Stream(s) => !matches!(s.dict.get(b"Type"), Some(Object::Name(n)) if n == b"XRef" || n == b"ObjStm"),
        Object::Dict(d) => {
            matches!(d.get(b"Type"), Some(Object::Name(n)) if RESOURCE_TYPES.contains(&n.as_slice()))
                || d.contains(b"ShadingType")
                || d.contains(b"FunctionType")
        }
        Object::Array(a) => matches!(a.first(), Some(Object::Name(n)) if COLOR_SPACE_FAMILIES.contains(&n.as_slice())),
        _ => false,
    }
}

/// Resource dictionary categories whose entries are shareable resources. `/Properties` is left
/// out on purpose: it names optional content groups, whose identity matters.
const RESOURCE_CATEGORIES: &[&[u8]] = &[b"ExtGState", b"ColorSpace", b"Pattern", b"Shading", b"XObject", b"Font"];

/// Whether `d` carries annotation, page, field, or structure identity rather than resource data.
/// Annotations often omit `/Type /Annot` (ISO 32000-2 Table 166 requires `/Subtype` and `/Rect`),
/// whereas resource dictionaries and category maps never carry `/Rect`, `/Popup`, `/IRT`, or `/FT`.
fn is_identity_dict(doc: &Document, d: &pdfcraft_cos::Dict) -> bool {
    if let Some(t) = d.get(b"Type").map(|v| doc.resolve(v)).as_deref().and_then(Object::as_name)
        && !RESOURCE_TYPES.contains(&t)
    {
        return true;
    }
    d.contains(b"Rect") || d.contains(b"Popup") || d.contains(b"IRT") || d.contains(b"FT") || d.contains(b"Parent")
}

/// Whether a category member has the expected resource shape and is not an identity-bearing
/// dictionary such as an annotation or form field.
fn category_entry(doc: &Document, category: &[u8], value: &Object) -> bool {
    let value = doc.resolve(value);
    match category {
        b"Font" | b"ExtGState" => matches!(&*value, Object::Dict(d) if !is_identity_dict(doc, d)),
        b"XObject" => matches!(&*value, Object::Stream(s) if !is_identity_dict(doc, &s.dict)),
        b"Pattern" | b"Shading" => match &*value {
            Object::Dict(d) => !is_identity_dict(doc, d),
            Object::Stream(s) => !is_identity_dict(doc, &s.dict),
            _ => false,
        },
        b"ColorSpace" => match &*value {
            Object::Name(name) => matches!(name.as_slice(), b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK" | b"Pattern"),
            Object::Array(items) => items.first().and_then(Object::as_name).is_some_and(|name| COLOR_SPACE_FAMILIES.contains(&name)),
            _ => false,
        },
        _ => false,
    }
}

/// References listed in any `/Resources` dictionary reachable inside `o` (pages, forms, Type 3
/// fonts, annotation appearances), including the `/Resources` dictionary itself when indirect.
fn collect_resource_refs(doc: &Document, o: &Object, out: &mut HashSet<ObjRef>) {
    let dict = match o {
        Object::Dict(d) => d,
        Object::Stream(s) => &s.dict,
        Object::Array(a) => {
            for x in a {
                collect_resource_refs(doc, x, out);
            }
            return;
        }
        _ => return,
    };
    for (k, v) in dict.iter() {
        if k.as_slice() == b"Resources" {
            if let Object::Ref(r) = v {
                out.insert(*r);
            }
            let res = doc.resolve(v);
            if let Some(res) = res.as_dict() {
                for cat in RESOURCE_CATEGORIES {
                    let entries = res.get(cat).map(|c| doc.resolve(c));
                    if let Some(entries) = entries.as_ref().and_then(|e| e.as_dict()) {
                        // A malformed category can point directly at an annotation or list
                        // annotations inside a category map. Only resource-name maps whose
                        // members are non-identity resources are containers.
                        if is_identity_dict(doc, entries) || !entries.iter().all(|(_, value)| category_entry(doc, cat, value)) {
                            continue;
                        }
                        if let Some(Object::Ref(cat_ref)) = res.get(cat) {
                            out.insert(*cat_ref);
                        }
                        out.extend(entries.iter().filter_map(|(_, v)| if let Object::Ref(r) = v { Some(*r) } else { None }));
                    }
                }
            }
        } else if matches!(v, Object::Dict(_) | Object::Array(_)) {
            collect_resource_refs(doc, v, out);
        }
    }
}

/// Union-find style lookup of the object a reference now stands for.
fn canon(map: &HashMap<ObjRef, ObjRef>, mut r: ObjRef) -> ObjRef {
    while let Some(n) = map.get(&r) {
        r = *n;
    }
    r
}

/// The value behind `r` when it is a plain value (name, number, boolean or string): it then
/// means that value wherever it is used, whichever object holds it (#878).
fn plain_value(doc: &Document, r: ObjRef) -> Option<std::sync::Arc<Object>> {
    let o = doc.get(r);
    matches!(*o, Object::Bool(_) | Object::Int(_) | Object::Real(_) | Object::Name(_) | Object::String(_)).then_some(o)
}

fn hash_obj(o: &Object, doc: &Document, map: &HashMap<ObjRef, ObjRef>, h: &mut impl Hasher) {
    match o {
        Object::Null => 0u8.hash(h),
        Object::Bool(b) => (1u8, b).hash(h),
        Object::Int(i) => (2u8, i).hash(h),
        Object::Real(f) => (3u8, f.to_bits()).hash(h),
        Object::String(s) => (4u8, &s.bytes).hash(h),
        Object::Name(n) => (5u8, n).hash(h),
        Object::Array(a) => {
            (6u8, a.len()).hash(h);
            for x in a {
                hash_obj(x, doc, map, h);
            }
        }
        Object::Dict(d) => {
            // Key order does not change meaning: combine per-entry hashes order-independently.
            let mut acc = 0u64;
            for (k, v) in d.iter() {
                let mut eh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut eh);
                hash_obj(v, doc, map, &mut eh);
                acc = acc.wrapping_add(eh.finish());
            }
            (7u8, d.len(), acc).hash(h);
        }
        Object::Stream(s) => {
            8u8.hash(h);
            hash_obj(&Object::Dict(s.dict.clone()), doc, map, h);
            s.raw[..].hash(h);
        }
        Object::Ref(r) => {
            let c = canon(map, *r);
            match plain_value(doc, c) {
                Some(v) => hash_obj(&v, doc, map, h),
                None => (9u8, c.num, c.generation).hash(h),
            }
        }
    }
}

fn eq_obj(a: &Object, b: &Object, doc: &Document, map: &HashMap<ObjRef, ObjRef>) -> bool {
    // Plain values behind references compare as the values (as `hash_obj` hashes them).
    let plain = |o: &Object| if let Object::Ref(r) = o { plain_value(doc, canon(map, *r)) } else { None };
    match (plain(a), plain(b)) {
        (Some(x), Some(y)) => return eq_obj(&x, &y, doc, map),
        (Some(x), None) => return eq_obj(&x, b, doc, map),
        (None, Some(y)) => return eq_obj(a, &y, doc, map),
        (None, None) => {}
    }
    match (a, b) {
        (Object::Array(x), Object::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| eq_obj(p, q, doc, map)),
        (Object::Dict(x), Object::Dict(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| eq_obj(v, w, doc, map))),
        (Object::Stream(x), Object::Stream(y)) => x.raw == y.raw && eq_obj(&Object::Dict(x.dict.clone()), &Object::Dict(y.dict.clone()), doc, map),
        (Object::Ref(x), Object::Ref(y)) => canon(map, *x) == canon(map, *y),
        (Object::Real(x), Object::Real(y)) => x.to_bits() == y.to_bits(),
        (Object::String(x), Object::String(y)) => x.bytes == y.bytes,
        _ => a == b,
    }
}

fn rewrite(o: &Object, map: &HashMap<ObjRef, ObjRef>) -> Object {
    match o {
        Object::Ref(r) => Object::Ref(canon(map, *r)),
        Object::Array(a) => Object::Array(a.iter().map(|x| rewrite(x, map)).collect()),
        Object::Dict(d) => {
            let mut out = d.clone();
            for (k, v) in d.iter() {
                out.set(k.clone(), rewrite(v, map));
            }
            Object::Dict(out)
        }
        Object::Stream(s) => {
            let mut s = s.clone();
            if let Object::Dict(d) = rewrite(&Object::Dict(s.dict.clone()), map) {
                s.dict = d;
            }
            Object::Stream(s)
        }
        other => other.clone(),
    }
}

fn contains_ref(o: &Object, map: &HashMap<ObjRef, ObjRef>) -> bool {
    match o {
        Object::Ref(r) => map.contains_key(r),
        Object::Array(a) => a.iter().any(|x| contains_ref(x, map)),
        Object::Dict(d) => d.iter().any(|(_, v)| contains_ref(v, map)),
        Object::Stream(s) => s.dict.iter().any(|(_, v)| contains_ref(v, map)),
        _ => false,
    }
}

/// Merge duplicate resources among `candidates` (into each other or into equal objects already
/// in `doc`), rewrite references inside `candidates`, and free the merged-away objects.
/// When `index_existing` is false, only candidates are compared (a brand-new document).
/// Repeated candidates are processed once, by complete object reference.
/// Returns how many objects were removed.
pub fn dedupe_resources(doc: &mut Document, candidates: &[ObjRef], index_existing: bool) -> usize {
    let cand: HashSet<ObjRef> = candidates.iter().copied().collect();
    let mut sorted: Vec<ObjRef> = candidates.to_vec();
    sorted.sort_unstable_by_key(|r| (r.num, r.generation));
    // A repeated candidate must not merge into itself: that would cycle `canon` and free
    // the canonical object. Keep generations distinct when normalizing references.
    sorted.dedup();
    // Existing objects first, so candidates merge into them rather than the reverse.
    let mut all: Vec<(ObjRef, std::sync::Arc<Object>)> = Vec::new();
    if index_existing {
        for num in doc.object_numbers() {
            let r = ObjRef::new(num, doc.generation(num));
            if !cand.contains(&r) {
                all.push((r, doc.get(r)));
            }
        }
    }
    all.extend(sorted.iter().map(|r| (*r, doc.get(*r))));
    let mut listed = HashSet::new();
    for (_, o) in &all {
        collect_resource_refs(doc, o, &mut listed);
    }
    let universe: Vec<(ObjRef, std::sync::Arc<Object>)> =
        all.into_iter().filter(|(r, o)| is_resource(o) || (listed.contains(r) && !matches!(**o, Object::Null))).collect();

    let mut map: HashMap<ObjRef, ObjRef> = HashMap::new();
    // A fixpoint: each round can make referring objects equal. Depth is small in practice.
    for _round in 0..16 {
        let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut merged = 0;
        for (i, (r, o)) in universe.iter().enumerate() {
            if map.contains_key(r) {
                continue;
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_obj(o, doc, &map, &mut h);
            let bucket = buckets.entry(h.finish()).or_default();
            let target = bucket.iter().map(|j| &universe[*j]).find(|(_, other)| eq_obj(o, other, doc, &map)).map(|(t, _)| *t);
            match target {
                Some(t) if cand.contains(r) => {
                    map.insert(*r, t);
                    merged += 1;
                }
                _ => bucket.push(i),
            }
        }
        if merged == 0 {
            break;
        }
    }
    if map.is_empty() {
        return 0;
    }
    for r in &sorted {
        if map.contains_key(r) {
            continue;
        }
        let o = doc.get(*r);
        if contains_ref(&o, &map) {
            let new = rewrite(&o, &map);
            doc.set(*r, new);
        }
    }
    for r in map.keys() {
        doc.free(*r);
    }
    map.len()
}

