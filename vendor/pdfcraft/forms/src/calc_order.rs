//! The calculation order (`/CO`, ISO 32000-2 §12.7.3): the calculated fields in the order they
//! recalculate, the fields each one's formula reads, and what is wrong with that order.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

use pdfcraft_cos::{Document, ObjRef, Object};

use crate::{Field, FormError, acroform, fields};

/// At most this many reads between calculated fields are checked. A group name stands for every
/// field under it, so a form could otherwise make a check build billions of them.
const MAX_LINKS: usize = 1 << 20;

/// A calculated field, at its place in the calculation order.
#[derive(Clone, Debug, PartialEq)]
pub struct CalculatedField {
    /// The field's full name.
    pub name: String,
    /// The field object. Two calculated fields can share a name in a malformed form; this tells
    /// them apart.
    pub obj: ObjRef,
    /// The fields its formula reads, each once, as the formula names them: a name also stands for
    /// the fields under it. A script's names built at run time (`getField("row" + i)`) aren't here.
    pub reads: Vec<String>,
    /// `/CO` lists it. A field it leaves out calculates after the listed ones.
    pub listed: bool,
    /// What is wrong with its formula or its place in the order.
    pub issues: Vec<CalculationIssue>,
}

/// Something wrong with a calculated field's formula or its place in the calculation order.
#[derive(Clone, Debug, PartialEq)]
pub enum CalculationIssue {
    /// It reads `field`, which the form doesn't have (a field deleted, renamed outside PdfCraft,
    /// or mistyped), so the formula gets no value there.
    MissingField { field: String },
    /// It reads `field`, which calculates after it, so it uses that field's previous value.
    RunsTooEarly { field: String },
    /// Its formula reads its own result: it reads `fields`, which read it back (itself, when it
    /// reads itself directly). No order is right for a loop: one of the formulas has to change.
    Cycle { fields: Vec<String> },
    /// `/CO` leaves it out. PdfCraft calculates it after the listed fields, but other PDF viewers
    /// may not calculate it at all.
    NotInOrder,
    /// Its script also reads fields by names it builds at run time (`getField("row" + i)`). Those
    /// aren't in `reads`, so the order isn't checked against them.
    BuiltNames,
}

/// A form's calculation order and what is wrong with it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalculationOrder {
    /// The calculated fields in the order [`crate::recalculate`] runs them: as `/CO` lists them,
    /// then the ones it leaves out, in field order.
    pub fields: Vec<CalculatedField>,
    /// `/CO` entries that calculate nothing: a field without a calculation, a second entry for a
    /// field, or an object that isn't a field (written as `12 0 R`).
    pub extra: Vec<String>,
    /// Fix order's order, as indexes into `fields`.
    fixed: Vec<usize>,
}

impl CalculationOrder {
    /// The names in the order Fix order writes: each field after the calculated fields it reads,
    /// keeping the current order wherever that allows. Reads within a loop are left as they are.
    pub fn fixed(&self) -> Vec<String> {
        self.fixed.iter().filter_map(|&i| self.fields.get(i)).map(|f| f.name.clone()).collect()
    }

    /// Whether Fix order changes anything: a field moves, joins `/CO`, or an extra entry goes.
    pub fn fixable(&self) -> bool {
        !self.extra.is_empty() || self.fields.iter().any(|f| !f.listed) || self.fixed.iter().enumerate().any(|(k, &i)| k != i)
    }
}

/// Whether a field has a calculation: a Calculate tab formula or a custom Calculate script.
pub(crate) fn is_calculated(f: &Field) -> bool {
    f.actions.calculate != crate::af::Calculate::None || f.actions.scripts.calculate.is_some()
}

/// The entries of `/CO`, as written.
pub(crate) fn co_entries(doc: &Document) -> Vec<Object> {
    acroform(doc).and_then(|af| af.get(b"CO").map(|c| doc.resolve(c)).and_then(|c| c.as_array().cloned())).unwrap_or_default()
}

/// Keep `/CO` in step with whether field `obj` calculates: a field that gets a calculation joins
/// the end of the order, one that loses it leaves, and one whose calculation changes keeps its
/// place, so editing a formula doesn't undo an order set by hand.
pub(crate) fn keep_listed(doc: &mut Document, obj: ObjRef, calculates: bool) -> Result<(), FormError> {
    let mut co = co_entries(doc);
    match (co.iter().any(|o| o.as_ref() == Some(obj)), calculates) {
        (false, true) => co.push(Object::Ref(obj)),
        (true, false) => co.retain(|o| o.as_ref() != Some(obj)),
        _ => return Ok(()),
    }
    write_co(doc, co)
}

/// Write `/CO` (none when `co` is empty), creating the form if needed.
fn write_co(doc: &mut Document, co: Vec<Object>) -> Result<(), FormError> {
    let af_ref = crate::author::ensure_form(doc)?;
    doc.update_dict(af_ref, |d| {
        if co.is_empty() {
            d.remove(b"CO");
        } else {
            d.set(b"CO".to_vec(), Object::Array(co));
        }
    })?;
    Ok(())
}

/// The calculated fields in the order they recalculate, as indexes into `fields` paired with
/// whether `/CO` lists them, and the `/CO` entries that calculate nothing.
pub(crate) fn run_order(doc: &Document, fields: &[Field]) -> (Vec<(usize, bool)>, Vec<String>) {
    let mut by_obj: HashMap<ObjRef, usize> = HashMap::with_capacity(fields.len());
    for (i, f) in fields.iter().enumerate() {
        by_obj.entry(f.obj).or_insert(i);
    }
    let mut placed = HashSet::new();
    let (mut run, mut extra) = (Vec::new(), Vec::new());
    for entry in co_entries(doc) {
        let field = entry.as_ref().and_then(|r| by_obj.get(&r).copied()).and_then(|i| Some((i, fields.get(i)?)));
        match field {
            Some((i, f)) if is_calculated(f) && placed.insert(i) => run.push((i, true)),
            Some((_, f)) => extra.push(f.name.clone()),
            None => extra.push(entry.as_ref().map_or_else(|| "not a reference".to_owned(), |r| r.to_string())),
        }
    }
    run.extend(fields.iter().enumerate().filter(|(i, f)| is_calculated(f) && !placed.contains(i)).map(|(i, _)| (i, false)));
    (run, extra)
}

#[cfg(test)]
thread_local! {
    /// Read names compared while merging a field's reads.
    pub(crate) static NAMES_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The form's calculation order (`fields` as [`fields`] reads them), with each calculated field's
/// reads and issues, and Fix order's order.
pub fn calculation_order(doc: &Document, fields: &[Field]) -> CalculationOrder {
    let (run, extra) = run_order(doc, fields);
    let calculated: Vec<(&Field, bool)> = run.iter().filter_map(|&(i, listed)| Some((fields.get(i)?, listed))).collect();
    let reads: Vec<Vec<String>> = calculated
        .iter()
        .map(|(f, _)| {
            let mut names = f.actions.calculate.reads();
            if let Some(js) = &f.actions.scripts.calculate {
                let mut known: HashSet<String> = names.iter().cloned().collect();
                for name in crate::af::calculation_reads(js) {
                    #[cfg(test)]
                    NAMES_COMPARED.with(|n| n.set(n.get() + 1));
                    if known.insert(name.clone()) {
                        names.push(name);
                    }
                }
            }
            names
        })
        .collect();
    let links = links(calculated.iter().map(|(f, _)| f.name.as_str()), &reads);
    let component = components(&links);
    let mut all: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    all.sort_unstable();
    let name = |k: usize| calculated.get(k).map(|(f, _)| f.name.clone()).unwrap_or_default();
    let mut out = Vec::with_capacity(calculated.len());
    for (k, ((f, listed), reads)) in calculated.iter().zip(reads).enumerate() {
        let own = component.get(k).copied();
        let mut issues: Vec<CalculationIssue> =
            reads.iter().filter(|name| !found(&all, name)).map(|name| CalculationIssue::MissingField { field: name.clone() }).collect();
        let read = links.get(k).map(Vec::as_slice).unwrap_or_default();
        for &j in read {
            if j > k && component.get(j).copied() != own {
                issues.push(CalculationIssue::RunsTooEarly { field: name(j) });
            }
        }
        // Only the loop's fields it reads itself are named, so a loop through thousands of fields
        // isn't listed again for each of them.
        let looped: Vec<String> = read.iter().filter(|&&j| component.get(j).copied() == own).map(|&j| name(j)).collect();
        if !looped.is_empty() {
            issues.push(CalculationIssue::Cycle { fields: looped });
        }
        if !listed {
            issues.push(CalculationIssue::NotInOrder);
        }
        if f.actions.scripts.calculate.as_deref().is_some_and(crate::af::reads_built_names) {
            issues.push(CalculationIssue::BuiltNames);
        }
        out.push(CalculatedField { name: f.name.clone(), obj: f.obj, reads, listed: *listed, issues });
    }
    let fixed = fixed_order(&links, &component);
    CalculationOrder { fields: out, extra, fixed }
}

/// Whether a formula's read `name` finds a field in `names` (sorted): the field of that name or a
/// field under it (`row` for `row.1`), as [`links`], [`crate::recalculate`] and the scripts'
/// `getField` look names up. Acrobat's widget names (`price.0`) aren't fields to any of them, so
/// a read of one gets no value and is missing too.
fn found(names: &[&str], name: &str) -> bool {
    let prefix = format!("{name}.");
    let under = names.partition_point(|n| *n < prefix.as_str());
    names.binary_search(&name).is_ok() || names.get(under).is_some_and(|n| n.starts_with(&prefix))
}

/// For each calculated field (by its place in `names`), the places of the calculated fields it
/// reads, sorted. A read name finds the field of that name and the fields under it, as
/// [`crate::recalculate`] looks values up.
fn links<'a>(names: impl Iterator<Item = &'a str>, reads: &[Vec<String>]) -> Vec<Vec<usize>> {
    let mut sorted: Vec<(&str, usize)> = names.enumerate().map(|(k, n)| (n, k)).collect();
    sorted.sort_unstable();
    let mut budget = MAX_LINKS;
    reads
        .iter()
        .map(|names| {
            let mut out = Vec::new();
            for name in names {
                let prefix = format!("{name}.");
                let exact = sorted.partition_point(|(n, _)| *n < name.as_str());
                let under = sorted.partition_point(|(n, _)| *n < prefix.as_str());
                let same = sorted.get(exact..).unwrap_or_default().iter().take_while(|(n, _)| n == name);
                let below = sorted.get(under..).unwrap_or_default().iter().take_while(|(n, _)| n.starts_with(&prefix));
                for &(_, k) in same.chain(below) {
                    if budget == 0 {
                        break;
                    }
                    budget -= 1;
                    out.push(k);
                }
            }
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect()
}

/// The strongly connected components of `links` (Tarjan's algorithm, without recursion): one
/// component number per node. Fields in one component read each other in a loop.
fn components(links: &[Vec<usize>]) -> Vec<usize> {
    const UNSEEN: usize = usize::MAX;
    let n = links.len();
    let (mut index, mut low, mut component) = (vec![UNSEEN; n], vec![0; n], vec![UNSEEN; n]);
    let mut on_stack = vec![false; n];
    let (mut stack, mut work): (Vec<usize>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
    let (mut next, mut count) = (0, 0);
    // Every index below is a node: `links` only holds places below `n` (see `links`).
    for root in 0..n {
        if index[root] != UNSEEN {
            continue;
        }
        work.push((root, 0));
        while let Some((v, e)) = work.pop() {
            if e == 0 {
                index[v] = next;
                low[v] = next;
                next += 1;
                stack.push(v);
                on_stack[v] = true;
            }
            if let Some(&w) = links[v].get(e) {
                work.push((v, e + 1));
                if index[w] == UNSEEN {
                    work.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            if low[v] == index[v] {
                pop_component(&mut stack, &mut on_stack, &mut component, v, count);
                count += 1;
            }
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[v]);
            }
        }
    }
    component
}

fn pop_component(stack: &mut Vec<usize>, on_stack: &mut [bool], component: &mut [usize], v: usize, count: usize) {
    while let Some(w) = stack.pop() {
        on_stack[w] = false;
        component[w] = count;
        if w == v {
            break;
        }
    }
}

/// Fix order: every node after the nodes it reads in other components, the earliest ready node
/// first, so an order that is already right stays as it is and otherwise only what must move
/// moves. Reads within a component (a loop) are left out: no order satisfies them.
fn fixed_order(links: &[Vec<usize>], component: &[usize]) -> Vec<usize> {
    let n = links.len();
    let mut waits = vec![0usize; n];
    let mut readers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (k, read) in links.iter().enumerate() {
        for &j in read {
            if component.get(j) != component.get(k)
                && let (Some(w), Some(r)) = (waits.get_mut(k), readers.get_mut(j))
            {
                *w += 1;
                r.push(k);
            }
        }
    }
    let mut ready: BinaryHeap<Reverse<usize>> = waits.iter().enumerate().filter(|(_, w)| **w == 0).map(|(k, _)| Reverse(k)).collect();
    let mut out = Vec::with_capacity(n);
    while let Some(Reverse(k)) = ready.pop() {
        out.push(k);
        for &r in readers.get(k).map(Vec::as_slice).unwrap_or_default() {
            if let Some(w) = waits.get_mut(r) {
                *w = w.saturating_sub(1);
                if *w == 0 {
                    ready.push(Reverse(r));
                }
            }
        }
    }
    // Without the reads inside loops no loop is left, so every node is placed; kept total anyway.
    if out.len() < n {
        let placed: HashSet<usize> = out.iter().copied().collect();
        out.extend((0..n).filter(|k| !placed.contains(k)));
    }
    out
}

/// Set the calculation order (Acrobat: Set Field Calculation Order): `names` calculate first, in
/// that order, then the calculated fields left out, in their current order. `/CO` is written
/// afresh, so it lists every calculated field once and nothing else.
///
/// Two calculated fields can share a full name in a malformed form, and the order then names
/// both: a repeated name stands for the next of them in the current order, so the current order
/// sets back unchanged.
pub fn set_calculation_order(doc: &mut Document, names: &[String]) -> Result<(), FormError> {
    let all = fields(doc);
    let (run, _) = run_order(doc, &all);
    let mut by_name: HashMap<&str, VecDeque<usize>> = HashMap::with_capacity(run.len());
    for &(i, _) in &run {
        if let Some(f) = all.get(i) {
            by_name.entry(f.name.as_str()).or_default().push_back(i);
        }
    }
    let mut chosen = HashSet::new();
    let mut co = Vec::with_capacity(names.len());
    for name in names {
        let Some(next) = by_name.get_mut(name.as_str()) else {
            return Err(if all.iter().any(|f| f.name == *name) {
                FormError::Invalid(format!("{name} has no calculation"))
            } else {
                FormError::NoSuchField(name.clone())
            });
        };
        let i = next.pop_front().ok_or_else(|| FormError::Invalid(format!("{name} is in the order twice")))?;
        if let Some(f) = all.get(i) {
            chosen.insert(i);
            co.push(Object::Ref(f.obj));
        }
    }
    co.extend(run.iter().filter(|(i, _)| !chosen.contains(i)).filter_map(|&(i, _)| all.get(i)).map(|f| Object::Ref(f.obj)));
    write_co(doc, co)
}

