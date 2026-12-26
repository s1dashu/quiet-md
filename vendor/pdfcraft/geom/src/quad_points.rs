//! The quadrilaterals of a `/QuadPoints` array (ISO 32000-2 §12.5.6.10), read by one rule.
//!
//! Redaction apply, the comment summaries and outlines, the inspector and generated appearances
//! all read `/QuadPoints`; they go through [`usable_quads`] so the area a user sees marked is the
//! area apply removes.

/// The usable quadrilaterals of a `/QuadPoints` array, given its entries in order (`None` for an
/// entry that is not a number).
///
/// A quadrilateral is usable only when all eight of its entries are present, numbers, and within
/// the range of a PDF real (finite as an `f32`, Annex C), so the readers that keep `f32` see the
/// same set as those that keep `f64`. Usable values come back on the `f32` grid (each one put
/// through `f32` and back), so the readers fold the same numbers too: a value `f32` cannot hold
/// exactly, like 67108869, is 67108872 for every reader, not just the ones that keep `f32`. An
/// unusable one is skipped whole: the ones after it keep their coordinates, and it never becomes
/// a folded box or zeros. A trailing partial group is dropped.
pub fn usable_quads<I: IntoIterator<Item = Option<f64>>>(entries: I) -> Vec<[f64; 8]> {
    let entries: Vec<Option<f64>> = entries.into_iter().collect();
    entries
        .as_chunks::<8>()
        .0
        .iter()
        .filter_map(|q| {
            let mut quad = [0.0; 8];
            for (slot, v) in quad.iter_mut().zip(q) {
                // NaN and infinities stay non-finite as `f32`; so does a value past its range.
                *slot = v.filter(|v| (*v as f32).is_finite()).map(|v| (v as f32) as f64)?;
            }
            Some(quad)
        })
        .collect()
}

