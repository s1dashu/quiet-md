//! quiet: takes the XFA packets out of a form being redacted, after PdfCraft's `pdfcraft_xfa::strip`
//! (MIT OR Apache-2.0) without what only its own layout of such forms leaves behind.
use pdfcraft_cos::{CosError, Document, Object, ObjRef};

/// Whether there were any.
pub(crate) fn strip(doc: &mut Document) -> Result<bool, CosError> {
    let Some(root) = doc.root() else { return Ok(false) };
    let Some(mut catalog) = doc.get(root).as_dict().cloned() else { return Ok(false) };
    let Some(form) = catalog.get(b"AcroForm").cloned() else { return Ok(false) };
    let Some(mut acro) = doc.resolve(&form).as_dict().cloned() else { return Ok(false) };
    let Some(xfa) = acro.get(b"XFA").cloned() else { return Ok(false) };
    let mut streams: Vec<ObjRef> = xfa.as_ref().into_iter().collect();
    if let Object::Array(items) = &*doc.resolve(&xfa) { streams.extend(items.iter().filter_map(Object::as_ref)) }
    acro.remove(b"XFA");
    acro.remove(b"NeedsRendering");
    catalog.remove(b"NeedsRendering");
    match form.as_ref() {
        Some(r) => doc.set(r, Object::Dict(acro)),
        None => { catalog.set(b"AcroForm".to_vec(), Object::Dict(acro)); }
    }
    doc.set(root, Object::Dict(catalog));
    for r in streams { doc.free(r) }
    Ok(true)
}
