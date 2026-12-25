use fdl_core::docxml;
use fdl_core::markdown::{losses, parse_file, write_file, Loss};
use fdl_core::model::BlockKind;

/// #967: pictures in a cell are written as picture lines and read back as pictures;
/// a file's link stays in the cell, and words around them keep their order.
#[test]
fn a_cells_pictures_and_file_links_round_trip() {
    let doc = docxml::parse("<title></title><table><thead><tr><th>Kind</th><th>Content</th></tr></thead><tbody>\
        <tr><td><p>picture</p></td><td><img href=\"p.png\"/></td></tr>\
        <tr><td><p>text and picture</p></td><td><p>before</p><img href=\"p.png\"/><p>after</p></td></tr>\
        <tr><td><p>file</p></td><td><source path=\"f.pdf\" name=\"f.pdf\"/></td></tr>\
        </tbody></table>").unwrap();
    let md = write_file(&doc, "", None);
    assert_eq!(md, "| Kind | Content |\n| --- | --- |\n| picture | ![](p.png) |\n| text and picture | before<br>![](p.png)<br>after |\n| file | [f.pdf](f.pdf) |\n");
    let back = parse_file(&md, "", None);
    let BlockKind::Table(t) = &back.blocks[0].kind else { panic!() };
    let cell = |r: usize| &t.rows[r][1].blocks;
    assert!(matches!(&cell(1)[..], [b] if matches!(&b.kind, BlockKind::Image { src, .. } if src == "p.png")), "{:?}", cell(1));
    assert!(matches!(&cell(2)[..], [a, b, c] if a.text.text == "before" && matches!(b.kind, BlockKind::Image { .. }) && c.text.text == "after"), "{:?}", cell(2));
    assert_eq!(cell(3)[0].text.text, "f.pdf");
    assert_eq!(cell(3)[0].text.spans().find_map(|(_, m)| m.link.clone()).as_deref(), Some("f.pdf"));
    assert_eq!(write_file(&back, "", None), md);
    assert_eq!(losses(&doc), [Loss::Files]);
    let pictures = docxml::parse("<title></title><table><thead><tr><th>Kind</th><th>Content</th></tr></thead><tbody>\
        <tr><td><p>picture</p></td><td><img href=\"p.png\"/></td></tr></tbody></table>").unwrap();
    assert!(losses(&pictures).is_empty(), "{:?}", losses(&pictures));
}
