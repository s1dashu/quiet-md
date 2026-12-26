//! 电子表格 as a standalone `.sheet` file: one [`SheetBlock`] as JSON, the same
//! snapshot a document's `<sheet type="leaf">` block holds. A `.sheet` file opens
//! as a document titled by its file name, holding that one block.

use crate::model::{Block, BlockKind, Document, RichText, SheetBlock};

/// A `.sheet` file's text as a document: titled by its file name, holding the one sheet.
pub fn parse_file(text: &str, title: &str) -> anyhow::Result<Document> {
    let sh = if text.trim().is_empty() { SheetBlock::default() } else { serde_json::from_str::<SheetBlock>(text)? };
    Ok(file_doc(sh, title))
}

/// `parse_file` reversed: the one sheet block's snapshot as JSON.
pub fn write_file(doc: &Document) -> String {
    let sh = doc.blocks.iter().find_map(|b| if let BlockKind::Sheet(sh) = &b.kind { Some(sh) } else { None }).cloned().unwrap_or_default();
    serde_json::to_string_pretty(&sh).unwrap_or_default() + "\n"
}

pub fn file_doc(sh: SheetBlock, title: &str) -> Document {
    Document { title: RichText::plain(title), blocks: vec![Block::new(BlockKind::Sheet(sh), RichText::default())], ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SheetCell;

    #[test]
    fn file_and_document_forms_round_trip() {
        let sh = SheetBlock {
            cols: 26, rows: 200, header: true, widths: vec![(0, 140.0)],
            cells: vec![SheetCell { col: 0, row: 0, input: "Item".into(), style: None, image: None }, SheetCell { col: 1, row: 0, input: "=1+2".into(), style: Some(serde_json::json!({ "bold": true })), image: None }],
        };
        let doc = file_doc(sh.clone(), "预算");
        let text = write_file(&doc);
        let back = parse_file(&text, "预算").unwrap();
        assert_eq!(back.blocks.len(), 1);
        assert!(matches!(&back.blocks[0].kind, BlockKind::Sheet(s) if *s == sh));
        assert!(matches!(&parse_file("", "空").unwrap().blocks[0].kind, BlockKind::Sheet(s) if *s == SheetBlock::default()));
        assert!(parse_file("not json", "x").is_err());
    }
}
