//! WebKit can paint anchors without emitting PDF link annotations (#865).
//! Read the final PDF's own line selections so wrapping and page breaks match.
use super::native::ns_string;
use core_graphics::geometry::CGRect;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use objc::{class, msg_send, runtime::Object, sel, sel_impl};

#[derive(Default)]
pub(super) struct Anchors {
    text: String,
    links: Vec<(std::ops::Range<usize>, String)>,
}

impl Anchors {
    pub fn read(html: &str) -> Self {
        use html5ever::tendril::TendrilSink;
        let mut a = Self::default();
        if html.contains("<a href=") {
            let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(html);
            a.visit(&dom.document);
        }
        a
    }

    fn visit(&mut self, node: &Handle) {
        let start = self.text.len();
        let mut url = None;
        match &node.data {
            NodeData::Text { contents } => self.text.extend(contents.borrow().chars().filter(|c| !c.is_whitespace())),
            NodeData::Element { name, attrs, .. } => match name.local.as_ref() {
                "head" | "style" | "script" | "svg" => return,
                "a" => url = attrs.borrow().iter().find(|a| a.name.local.as_ref() == "href" && crate::paste::link_ok(&a.value)).map(|a| a.value.to_string()),
                _ => {}
            },
            _ => {}
        }
        for child in node.children.borrow().iter() { self.visit(child); }
        if let Some(url) = url && self.text.len() > start { self.links.push((start..self.text.len(), url)); }
    }
}

#[repr(C)]
struct Range { location: usize, length: usize }
unsafe impl objc::Encode for Range {
    fn encode() -> objc::Encoding { unsafe { objc::Encoding::from_str("{_NSRange=QQ}") } }
}

pub(super) type Links = Vec<Vec<(CGRect, *mut Object)>>;

pub(super) unsafe fn link(note: *mut Object) -> *mut Object {
    unsafe {
        let url: *mut Object = msg_send![note, URL];
        if !url.is_null() { return url }
        let action: *mut Object = msg_send![note, action];
        if action.is_null() { return std::ptr::null_mut() }
        let is_url: objc::runtime::BOOL = msg_send![action, isKindOfClass: class!(PDFActionURL)];
        if is_url != objc::runtime::NO {
            return msg_send![action, URL]
        }
        std::ptr::null_mut()
    }
}

/// All objects live in the caller's autorelease pool. Locations in the PDF
/// are UTF-16 offsets, including the whitespace removed for matching.
pub(super) unsafe fn missing(doc: *mut Object, pages: usize, a: &Anchors) -> Links {
    let mut out = vec![vec![]; pages];
    if a.links.is_empty() { return out }
    unsafe {
        let mut text = String::new();
        let mut positions = Vec::new();
        let mut existing = vec![vec![]; pages];
        for (i, rects) in existing.iter_mut().enumerate() {
            let page: *mut Object = msg_send![doc, pageAtIndex: i];
            let notes: *mut Object = msg_send![page, annotations];
            let n: usize = msg_send![notes, count];
            for j in 0..n {
                let note: *mut Object = msg_send![notes, objectAtIndex: j];
                let bounds: CGRect = msg_send![note, bounds];
                rects.push(bounds);
            }
            let string: *mut Object = msg_send![page, string];
            if string.is_null() { continue }
            let ptr: *const std::ffi::c_char = msg_send![string, UTF8String];
            if ptr.is_null() { continue }
            let mut offset = 0;
            for c in std::ffi::CStr::from_ptr(ptr).to_string_lossy().chars() {
                if !c.is_whitespace() {
                    positions.push((text.len(), i, offset, offset + c.len_utf16()));
                    text.push(c);
                }
                offset += c.len_utf16();
            }
        }
        let aligned = text == a.text;
        for (range, href) in &a.links {
            let label = &a.text[range.clone()];
            let start = if aligned { range.start } else {
                // A generated list number, for example, may shift the text.
                // Never guess which repeated label to make clickable.
                let mut hits = text.match_indices(label);
                let Some((pos, _)) = hits.next() else { continue };
                if hits.next().is_some() || a.text.matches(label).nth(1).is_some() { continue }
                pos
            };
            let url: *mut Object = msg_send![class!(NSURL), URLWithString: ns_string(href)];
            if url.is_null() { continue }
            let first = positions.partition_point(|p| p.0 < start);
            let end = positions.partition_point(|p| p.0 < start + label.len());
            for part in positions[first..end].chunk_by(|a, b| a.1 == b.1) {
                let (_, i, location, _) = part[0];
                let length = part[part.len() - 1].3 - location;
                let page: *mut Object = msg_send![doc, pageAtIndex: i];
                let selection: *mut Object = msg_send![page, selectionForRange: Range { location, length }];
                if selection.is_null() { continue }
                let lines: *mut Object = msg_send![selection, selectionsByLine];
                let count: usize = msg_send![lines, count];
                for j in 0..count {
                    let line: *mut Object = msg_send![lines, objectAtIndex: j];
                    let r: CGRect = msg_send![line, boundsForPage: page];
                    if r.size.width > 0. && r.size.height > 0. && !existing[i].iter().any(|other| other.is_intersects(&r)) {
                        out[i].push((r, url));
                    }
                }
            }
        }
    }
    out
}

/// Attach the missing links to the original pages without re-rendering them.
pub(super) unsafe fn save(doc: *mut Object, missing: &Links, destination: *mut Object) -> bool {
    unsafe extern "C" { static PDFAnnotationSubtypeLink: *mut Object; }
    unsafe {
        let border: *mut Object = msg_send![class!(PDFBorder), new];
        let _: () = msg_send![border, autorelease];
        let _: () = msg_send![border, setLineWidth: 0f64];
        for (i, links) in missing.iter().enumerate() {
            let page: *mut Object = msg_send![doc, pageAtIndex: i];
            for &(at, url) in links {
                let note: *mut Object = msg_send![class!(PDFAnnotation), alloc];
                let note: *mut Object = msg_send![note, initWithBounds: at forType: PDFAnnotationSubtypeLink withProperties: std::ptr::null_mut::<Object>()];
                if note.is_null() { return false }
                let _: () = msg_send![note, setURL: url];
                let _: () = msg_send![note, setBorder: border];
                let _: () = msg_send![page, addAnnotation: note];
                let _: () = msg_send![note, release];
            }
        }
        let ok: objc::runtime::BOOL = msg_send![doc, writeToURL: destination];
        ok != objc::runtime::NO
    }
}
