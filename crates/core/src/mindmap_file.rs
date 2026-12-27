//! `.mindmap` file I/O bridge between `MindMap` and `Document` (parallel to `whiteboard.rs`).

use crate::mindmap_model::MindMap;

/// Parse a `.mindmap` file into a `Document` holding a single `BlockKind::MindMap`.
pub fn parse_file(text: &str, title: &str) -> anyhow::Result<crate::model::Document> {
    let map = if text.trim().is_empty() { MindMap::starter(title) } else { MindMap::from_file(text)? };
    Ok(file_doc(map, title))
}

pub fn file_doc(map: MindMap, title: &str) -> crate::model::Document {
    use crate::model::*;
    Document {
        title: RichText::plain(title),
        blocks: vec![Block::new(BlockKind::MindMap(std::sync::Arc::new(map)), RichText::default())],
        ..Default::default()
    }
}

/// Extract the `MindMap` from a document opened from a `.mindmap` file.
pub fn mindmap_of(doc: &crate::model::Document) -> Option<&MindMap> {
    doc.blocks.iter().find_map(|b| if let crate::model::BlockKind::MindMap(m) = &b.kind { Some(&**m) } else { None })
}

/// Reverse of `parse_file`: serialize the document's mind map back to pretty JSON.
pub fn write_file(doc: &crate::model::Document) -> String {
    mindmap_of(doc).cloned().unwrap_or_default().file_json()
}
