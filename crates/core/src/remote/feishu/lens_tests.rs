use super::*;
use crate::docxml::{parse, serialize};

const ALL: &str = include_str!("../../../tests/fixtures/all-blocks.xml");
/// `to_feishu(down(all-blocks.xml))`, as pushed to Feishu on 2026-12-06…
const ALL_DOWN: &str = include_str!("../../../tests/fixtures/feishu/all-blocks.down.xml");
/// …and what Feishu stored, read back with block ids and style attributes.
const ALL_FEISHU: &str = include_str!("../../../tests/fixtures/feishu/all-blocks.feishu.xml");
/// Feishu's reading of a document of colours, emoji, languages and nestings (feishu-sync.md §8.2).
const MISC_FEISHU: &str = include_str!("../../../tests/fixtures/feishu/misc.feishu.xml");
const IMAGES_FEISHU: &str = include_str!("../../../tests/fixtures/feishu/images.feishu.xml");

/// all-blocks.xml as pushed to Feishu on 2026-12-06: before its 评论 examples (the blocks that carry
/// anchors, added after) — `down` drops anchors anyway, the recorded fixtures just lack those blocks.
pub(crate) fn recorded(xml: &str) -> Document {
    let mut d = crate::docxml::parse(xml).unwrap();
    d.blocks.retain(|b| crate::comments::ids_on(b).is_empty());
    d.comments.clear();
    d
}

fn doc(body: &str) -> Document { parse(&format!("<title>T</title>{body}")).unwrap() }
fn down_xml(body: &str) -> (String, Vec<Loss>) { let (d, l) = down(&doc(body)); (blocks_xml(&d.blocks), l) }

/// `FDL_FEISHU_DOWN=<file> cargo test -p fdl_core dump_down -- --ignored`: `down` of all-blocks.xml as pushed, for trying it on Feishu.
#[test]
#[ignore]
fn dump_down() {
    let (d, losses) = down(&recorded(ALL));
    std::fs::write(std::env::var("FDL_FEISHU_DOWN").unwrap(), to_feishu(&d)).unwrap();
    eprintln!("{losses:?}");
}

// ------------------------------------------------------------------ down

/// 评论 anchors stay local: the pushed form carries none, the commented text goes as it is.
#[test]
fn comments_stay_here() {
    let (d, _) = down(&parse(ALL).unwrap());
    let x = to_feishu(&d);
    assert!(!x.contains("comment-ids") && !x.contains("<comments") && x.contains("被评论的<b>文字</b>"), "{x}");
    assert!(d.comments.is_empty() && crate::comments::spans(&d).is_empty());
}

#[test]
fn all_blocks_goes_down_as_pushed() {
    let local = recorded(ALL);
    let (d, losses) = down(&local);
    assert_eq!(to_feishu(&d), ALL_DOWN, "the pushed form changed: if on purpose, push it again (dump_down) and refresh the fixtures");
    assert_eq!(losses, [Loss::Properties, Loss::IconCover, Loss::BlockColors, Loss::Align, Loss::Footnotes, Loss::DocLinks, Loss::CalloutType, Loss::TableCaption,
        Loss::ExternalImage, Loss::Board, Loss::DataTable]);
    // idempotent, and nothing left to lose
    let (again, more) = down(&d);
    assert_eq!(serialize(&again), serialize(&d));
    assert!(more.is_empty(), "{more:?}");
}

#[test]
fn blocks_feishu_cant_hold_are_rewritten() {
    // a table and a callout out of a callout; an image, code and a grid stay
    let (x, l) = down_xml(r#"<callout emoji="💡"><p>a</p><table><colgroup><col width="100"/></colgroup><tbody><tr><td><p>t</p></td></tr></tbody></table><pre lang="rust"><code>x</code></pre><callout emoji="📌"><p>in</p></callout></callout>"#);
    assert_eq!(x, r#"<callout emoji="💡" background-color="light-orange" border-color="orange"><p>a</p><pre lang="rust"><code>x</code></pre></callout><table><colgroup><col width="100"/></colgroup><tbody><tr><td><p>t</p></td></tr></tbody></table><callout emoji="📌" background-color="light-orange" border-color="orange"><p>in</p></callout>"#);
    assert_eq!(l, [Loss::Moved]);
    // all but text and code out of a quote
    let (x, _) = down_xml(r#"<blockquote><p>q</p><pre lang="go"><code>c</code></pre><hr/><img src="tok" align="left"/></blockquote>"#);
    assert_eq!(x, r#"<blockquote><p>q</p><pre lang="go"><code>c</code></pre></blockquote><hr/><img src="tok" align="left"/>"#);
    // a grid in a column comes apart; more than ten columns fold into the tenth
    let (x, l) = down_xml(r#"<grid><column width-ratio="0.5"><grid><column width-ratio="0.5"><p>a</p></column><column width-ratio="0.5"><p>b</p></column></grid></column><column width-ratio="0.5"><p>r</p></column></grid>"#);
    assert_eq!(x, r#"<grid><column width-ratio="0.5"><p>a</p><p>b</p></column><column width-ratio="0.5"><p>r</p></column></grid>"#);
    assert_eq!(l, [Loss::NestedGrid]);
    let wide = format!("<grid>{}</grid>", (0..12).map(|i| format!(r#"<column width-ratio="0.08"><p>{i}</p></column>"#)).collect::<String>());
    let (d, l) = down(&doc(&wide));
    assert_eq!((d.blocks[0].children.len(), d.blocks[0].children[9].children.len(), l), (10, 3, vec![Loss::WideGrid]));
    // an empty list item over a paragraph is that paragraph on Feishu
    assert_eq!(down_xml("<ul><li><p></p><p>child<p>deeper</p></p></li></ul>").0, "<ul><li>child<p>deeper</p></li></ul>");
    // countdowns, sub-page lists outside a wiki
    let (x, l) = down_xml(r#"<countdown duration="3601" start-time="0" notify="true" color="\#FF8800" timing="date" date="2026-12-31" time="09:30"/><sub-page-list/>"#);
    assert_eq!((x.as_str(), l), ("<p>⏳ 截止 2026-12-31 09:30</p><sub-page-list/>", vec![Loss::Countdown]));
    struct Folder;
    impl Env for Folder { fn wiki(&self) -> bool { false } }
    let (d, l) = down_with(&doc("<sub-page-list/>"), &Folder);
    assert_eq!((blocks_xml(&d.blocks), l), ("<p>子页面</p>".to_string(), vec![Loss::SubPages]));
}

#[test]
fn attributes_and_inline_feishu_cant_hold() {
    // block backgrounds, justify, unknown colours; Feishu's spellings of the rest
    let (x, l) = down_xml(r#"<p background-color="light-blue" align="justify">a <span text-color="light-red" background-color="medium-red">b</span> <span background-color="neutral">c</span></p><table><tbody><tr><td background-color="red" vertical-align="center"><p>x</p></td><td vertical-align="top"><p>y</p></td></tr></tbody></table>"#);
    assert_eq!(x, r#"<p>a <span text-color="red" background-color="red">b</span> c</p><table><colgroup><col width="100"/><col width="100"/></colgroup><tbody><tr><td background-color="medium-red" vertical-align="middle"><p>x</p></td><td><p>y</p></td></tr></tbody></table>"#);
    assert_eq!(l, [Loss::BlockColors, Loss::Colors, Loss::Align]);
    // links that are not web or mail addresses, footnotes, mentions of pages here, unknown inline tags
    let (x, l) = down_xml(r##"<p><a href="#标题">h</a> <a href="mailto:a@b.c">m</a> n<footnote-ref id="2"/> <cite type="doc" href="../a.xml" file-type="docx">A</cite> <mark>hi</mark></p>"##);
    assert_eq!(x, r#"<p>h <a href="mailto:a@b.c">m</a> n[^2] A hi</p>"#);
    assert_eq!(l, [Loss::Links, Loss::Footnotes, Loss::DocLinks, Loss::Objects]);
    struct Synced;
    impl Env for Synced { fn doc_link(&self, l: &InlineDocLink, _: &str) -> Option<String> { Some(format!("<cite type=\"doc\" doc-id=\"dox{}\" file-type=\"docx\">{}</cite>", l.id.len(), l.title)) } }
    let (d, l) = down_with(&doc(r#"<p><cite type="doc" href="../a.xml" file-type="docx">A</cite></p>"#), &Synced);
    assert_eq!((blocks_xml(&d.blocks), l), (r#"<p><cite type="doc" doc-id="dox8" file-type="docx">A</cite></p>"#.to_string(), vec![]));
    // reminders without their label (Feishu writes it after as text), buttons in Feishu's colours
    let (x, l) = down_xml(r#"<p><time expire-time="1761200000000" notify-time="1761199700000" should-notify="false">x</time><button action="OpenLink" src="https://x.cn" background-color="medium-blue">go</button></p>"#);
    assert_eq!(x, r#"<p><time expire-time="1761200000000" notify-time="1761199700000" should-notify="false" is-whole-day="false"/><button action="OpenLink" src="https://x.cn" background-color="blue">go</button></p>"#);
    assert!(l.is_empty());
    // callouts: emoji outside Feishu's set, Markdown type, colours spelled out
    let (x, l) = down_xml(r#"<callout emoji="🫨" background-color="red" md-type="tip"><p>c</p></callout><callout emoji="😀" border-color="light-blue" text-color="blue"><p>d</p></callout>"#);
    assert_eq!(x, r#"<callout emoji="💡" background-color="medium-red" border-color="red"><p>c</p></callout><callout emoji="😀" background-color="light-orange" border-color="blue" text-color="blue"><p>d</p></callout>"#);
    assert_eq!(l, [Loss::CalloutEmoji, Loss::CalloutType]);
    // code: a language Feishu lacks, the Mermaid view, a crop, an external image
    let (x, l) = down_xml(r#"<pre lang="zig" view="code"><code>z</code></pre><pre lang="mermaid" view="code"><code>m</code></pre><img path="a.png" crop="0.1,0.1,0.9,0.9" align="right"/><img href="https://x/y.png" caption="图" align="center"/>"#);
    assert_eq!(x, r#"<pre lang="plaintext"><code>z</code></pre><pre lang="mermaid"><code>m</code></pre><img path="a.png" align="right"/><p align="center"><a href="https://x/y.png">图</a></p>"#);
    assert_eq!(l, [Loss::CodeLanguage, Loss::ExternalImage]);
}

#[test]
fn boards_and_data_tables_go_as_the_sync_renders_them() {
    struct Rendered;
    impl Env for Rendered {
        fn board(&self, _: &crate::whiteboard::Board) -> Option<Block> { Some(doc(r#"<img src="boxtok" width="300"/>"#).blocks.remove(0)) }
        fn data_table(&self, _: &crate::table::TableRef) -> Option<Block> { Some(doc(r#"<table caption="c"><tbody><tr><td background-color="neutral"><p>1</p></td></tr></tbody></table>"#).blocks.remove(0)) }
        fn label(&self, p: Placeholder) -> String { match p { Placeholder::Countdown(_) => "countdown".into(), p => p.zh() } }
    }
    let local = recorded(ALL);
    let (d, losses) = down_with(&local, &Rendered);
    let x = blocks_xml(&d.blocks);
    assert!(x.contains(r#"<img src="boxtok" width="300" align="center"/>"#), "{x}");
    assert!(x.contains(r#"<table><colgroup><col width="100"/></colgroup><tbody><tr><td><p>1</p></td></tr></tbody></table>"#), "{x}");
    assert!(losses.contains(&Loss::Board) && losses.contains(&Loss::Colors));
    assert_eq!(down_with(&doc(r#"<countdown duration="1" start-time="0" notify="true" color="\#FF8800" timing="duration" days="1" hours="0" minutes="5" seconds="0"/>"#), &Rendered).0.blocks[0].text.text, "countdown");
    assert_eq!(down(&doc(r#"<countdown duration="1" start-time="0" notify="true" color="\#FF8800" timing="duration" days="1" hours="0" minutes="5" seconds="0"/>"#)).0.blocks[0].text.text, "⏳ 倒计时 1 天 5 分");
}

// ------------------------------------------------------------------ from Feishu

#[test]
fn feishu_xml_reads_with_its_ids_and_quiets_spellings() {
    let (d, ids) = from_feishu(ALL_FEISHU).unwrap();
    assert_eq!(ids.doc.as_deref(), Some("WlytdaO9XohS0Jxn0SHcVuiqnFc"));
    // every block element's id, each at a path that holds a block
    assert_eq!(ids.blocks.len(), ALL_FEISHU.matches(" id=\"doxcn").count());
    for (p, _) in &ids.blocks { assert!(block_at(&d, p).is_some(), "{p:?}") }
    let id_of = |text: &str| { let p = &ids.blocks.iter().find(|(p, _)| block_at(&d, p).is_some_and(|b| b.text.text == text)).unwrap().1; p.clone() };
    assert_eq!(id_of("缩进的子段落"), "doxcnhjUCNvZjzqIwsRZXKlHdd1");
    assert_eq!(id_of("嵌套"), "doxcnFPavsTSKNjlZIrw17eOsJJ", "a block in a table cell");
    assert_eq!(id_of("右引"), "doxcnUoUu7WkWE5Ofvv1VP60hSh");
    let x = serialize(&d);
    assert!(!x.contains(" id=\"") && !x.contains("rgb") && !x.contains("seq-marker") && !x.contains("&#xA;"), "{x}");
    assert!(x.contains(r#"<span text-color="red" background-color="light-yellow">彩色</span>"#), "{x}");
    assert!(x.contains(r#"<callout emoji="💡" background-color="light-green" border-color="green">"#), "{x}");
    assert!(x.contains(r#"<th background-color="light-gray"><p>A</p></th>"#) && x.contains(r#"<pre lang="rust" caption="例" wrap="true">"#), "{x}");
    assert!(x.contains("<ol>\n      <li>四.一</li>"), "a nested list's seq=\"1\" is just its start: {x}");
    assert!(x.contains(r#"<whiteboard token="L3ogwbnwihhF5Jb5ruQc8gyPnGe"/>"#), "{x}");
    assert!(d.blocks.iter().any(|b| b.text.text.contains("println!(\"<hi> & 'q'\")")), "code keeps its < and & (feishu-sync.md §8.2)");
    // images: Feishu's natural size times its scale, left when it says nothing, a caption's newline dropped
    let (d, _) = from_feishu(IMAGES_FEISHU).unwrap();
    let imgs: Vec<_> = d.blocks.iter().filter_map(|b| match &b.kind { BlockKind::Image { width, caption, .. } => Some((*width, caption.clone(), b.align)), _ => None }).collect();
    assert_eq!(imgs[0], (Some(120.), Some("图注".into()), Align::Left));
    assert_eq!(imgs[1], (Some(180.), None, Align::Left));
}

#[test]
fn feishu_colours_emoji_and_languages_read_back() {
    let (d, _) = from_feishu(MISC_FEISHU).unwrap();
    let x = serialize(&d);
    for lang in crate::lang::LANGS { assert!(x.contains(&format!("<pre lang=\"{}\"><code>L:{}</code></pre>", lang.1, lang.1)), "{}", lang.1) }
    assert!(x.contains(r#"<p>b <button action="OpenLink" src="https://x.cn" background-color="light-blue">go</button></p>"#), "{x}");
    assert!(!x.contains("rgb"), "{x}");
}

// ------------------------------------------------------------------ comparing, lifting

/// Quiet's all-blocks.xml pushed through the lens, stored by Feishu, read back: the same as what
/// was pushed but for what Feishu did on its own with blocks it owns (an @人 it couldn't
/// resolve, a fake sheet it couldn't copy, a blank board given a token, a bookmark given a name).
#[test]
fn what_feishu_stored_is_what_was_pushed() {
    let local = recorded(ALL);
    let (pushed, _) = down(&local);
    let (theirs, _) = from_feishu(ALL_FEISHU).unwrap();
    assert!(!equivalent(&pushed, &theirs));
    let differ: Vec<String> = {
        let (a, b): (Vec<String>, Vec<String>) = (pushed.blocks.iter().map(canon_block).collect(), theirs.blocks.iter().map(canon_block).collect());
        a.iter().filter(|k| !b.contains(k)).cloned().collect()
    };
    assert_eq!(differ.len(), 4, "{differ:#?}");
    assert!(differ[0].contains("ou_1") && differ[1].starts_with("<whiteboard type=\"blank\"") && differ[2].starts_with("<sheet") && differ[3].starts_with("<bookmark"), "{differ:#?}");
    // with those taken as Feishu has them, the two are equivalent
    let mut fixed = pushed.clone();
    fixed.title = theirs.title.clone();
    fixed.blocks.retain(|b| !matches!(&b.kind, BlockKind::Raw { tag, .. } if tag == "sheet"));
    for (i, b) in fixed.blocks.iter_mut().enumerate() {
        if matches!(&b.kind, BlockKind::Raw { .. }) || i == 10 { *b = theirs.blocks[i].clone() }
    }
    assert!(equivalent(&fixed, &theirs), "{}\n{}", canon_doc(&fixed), canon_doc(&theirs));
    // and lifted, every block Feishu left alone is the local original again
    let lifted = lift(&theirs, &local);
    assert_eq!((lifted.props.as_ref(), lifted.icon.as_ref()), (local.props.as_ref(), local.icon.as_ref()));
    let kinds = |d: &Document| d.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Board(_) | BlockKind::DataTable(_)) || matches!(&b.kind, BlockKind::Table(t) if t.caption.is_some())
        || matches!(&b.kind, BlockKind::Callout { md: Some(_), .. }) || b.bg.is_some() || b.align == Align::Justify || matches!(b.kind, BlockKind::Image { .. })).count();
    assert_eq!(kinds(&lifted), kinds(&local), "{}", serialize(&lifted));
    let back: Vec<String> = local.blocks.iter().map(serialize_block).collect();
    let got: Vec<String> = lifted.blocks.iter().map(serialize_block).collect();
    let kept = back.iter().filter(|b| got.contains(b)).count();
    assert_eq!(kept, back.len() - 4, "all but the paragraph that lost its @人, the boards and the sheet");
}

fn serialize_block(b: &Block) -> String { serialize(&Document { comments: vec![], title: RichText::default(), icon: None, cover: None, props: None, blocks: vec![b.clone()] }) }

#[test]
fn feishus_own_spellings_are_equivalent() {
    let pushed = down(&doc(r#"<ol><li>a</li></ol><callout emoji="😀"><p>c</p></callout><grid><column width-ratio="0.333"><p>l</p></column><column width-ratio="0.667"><p>r</p></column></grid><p> </p><p><time expire-time="1" notify-time="1" should-notify="true">x</time></p>"#)).0;
    let theirs = from_feishu(r#"<title id="d">T</title><ol><li id="a" seq="1" seq-marker="1. ">a</li></ol><callout id="b" background-color="rgb(255,245,235)" border-color="rgb(255,186,107)" emoji="😀"><p id="c">c</p></callout><grid id="g"><column id="g1" width-ratio="0.333000"><p id="g2">l</p></column><column id="g3" width-ratio="0.667000"><p id="g4">r</p></column></grid><p id="e"></p><p id="f"><time creator-id="ou_x" expire-time="1" is-whole-day="false" notify-time="1" should-notify="true"></time></p>"#).unwrap().0;
    assert!(equivalent(&pushed, &theirs), "{}\n{}", canon_doc(&pushed), canon_doc(&theirs));
    let mut edited = theirs.clone();
    edited.blocks[0].text = RichText::plain("a!");
    assert!(!equivalent(&pushed, &edited));
    // a link preview Feishu turns into a link
    let a = doc(r#"<p>u <a type="url-preview" href="https://e.com">E</a></p>"#);
    assert!(block_equivalent(&a.blocks[0], &doc(r#"<p>u <a href="https://e.com">E</a></p>"#).blocks[0]));
}

#[test]
fn edits_on_feishu_keep_the_local_originals_around_them() {
    let local = doc(r#"<p background-color="light-blue">one</p><whiteboard type="excalidraw" height="200">{"elements":[]}</whiteboard><callout emoji="🫨" md-type="tip"><p>in</p><table><tbody><tr><td><p>t</p></td></tr></tbody></table></callout><p>tail<footnote-ref id="1"/></p>"#);
    let theirs = |edit: &dyn Fn(&mut Document)| { let mut d = from_feishu(&simulate(&down(&local).0, "d")).unwrap().0; edit(&mut d); d };
    // untouched: the local document, whole
    assert_eq!(serialize(&lift(&theirs(&|_| {}), &local)), serialize(&local));
    // the first paragraph edited: its text is Feishu's, its background still local; the board, the callout and its table, the footnote stay
    let l = lift(&theirs(&|d| d.blocks[0].text = RichText::plain("one!")), &local);
    let mut want = local.clone();
    want.blocks[0].text = RichText::plain("one!");
    assert_eq!(serialize(&l), serialize(&want));
    // inside the callout: the callout is Feishu's now (its table stays outside), its emoji and type still local
    let l = lift(&theirs(&|d| d.blocks[2].children[0].text = RichText::plain("in!")), &local);
    assert_eq!(serialize(&Document { blocks: l.blocks[2..4].to_vec(), ..doc("") }),
        "<title>T</title>\n<callout emoji=\"🫨\" background-color=\"light-orange\" border-color=\"orange\" md-type=\"tip\">\n  <p>in!</p>\n</callout>\n<table>\n  <colgroup><col width=\"100\"/></colgroup>\n  <tbody>\n    <tr><td><p>t</p></td></tr>\n  </tbody>\n</table>\n");
    assert!(matches!(l.blocks[1].kind, BlockKind::Board(_)));
    // moved on Feishu: still the local block
    let l = lift(&theirs(&|d| { let b = d.blocks.remove(1); d.blocks.push(b) }), &local);
    assert!(matches!(l.blocks.last().unwrap().kind, BlockKind::Board(_)));
    // deleted on Feishu: gone
    let l = lift(&theirs(&|d| { d.blocks.remove(1); }), &local);
    assert!(!l.blocks.iter().any(|b| matches!(b.kind, BlockKind::Board(_))));
    // a new block on Feishu: in, between the local ones
    let l = lift(&theirs(&|d| d.blocks.insert(1, Block::text("new"))), &local);
    assert_eq!((l.blocks[1].text.text.as_str(), matches!(l.blocks[2].kind, BlockKind::Board(_))), ("new", true));
}

#[test]
fn writing_helpers() {
    let d = doc("<p>a <b>b</b></p><ul><li>x</li></ul>");
    assert_eq!(blocks_xml(&d.blocks), "<p>a <b>b</b></p><ul><li>x</li></ul>");
    assert_eq!(text_xml(&d.blocks[0].text), "a <b>b</b>");
    assert_eq!(text_xml(&RichText::plain("1\n2 <")), "1<br/>2 &lt;");
    assert_eq!(to_feishu(&doc("<p>x</p>")), "<title>T</title><p>x</p>");
}

// ------------------------------------------------------------------ random documents

fn seed_rng(seed: u64) -> crate::editor::fuzz_tests::Rng { crate::editor::fuzz_tests::Rng((seed ^ 0xfe15).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1) }

/// Nothing Feishu can't hold is left after `down`.
fn representable(bs: &[Block], ctx: &str) -> Result<(), String> {
    for b in bs {
        let bad = |w: &str| Err(format!("{w} left in {ctx}: {}", serialize_block(b)));
        if b.bg.is_some() { return bad("a block background") }
        if b.align == Align::Justify { return bad("justify") }
        match &b.kind {
            BlockKind::Board(_) | BlockKind::DataTable(_) | BlockKind::Countdown(_) => return bad("a block Feishu lacks"),
            BlockKind::Callout { emoji, md, bg, border, .. } if enums::emoji_id(emoji).is_none() || md.is_some() || bg.is_none() || border.is_none() => return bad("a callout's attribute"),
            BlockKind::Code { lang, show_code, .. } if *show_code || !enums::language_ok(&crate::lang::to_token(lang)) => return bad("a code option"),
            BlockKind::Table(t) if t.caption.is_some() => return bad("a caption"),
            BlockKind::Image { src_kind, crop, .. } if src_kind == "href" || crop.is_some() => return bad("an image"),
            BlockKind::Grid if ctx == "column" => return bad("a nested grid"),
            _ if ctx == "callout" && !fits_callout(b) || ctx == "quote" && !fits_quote(b) => return bad("a block"),
            _ => {}
        }
        for (_, m) in b.text.spans() {
            if m.link.as_deref().is_some_and(|l| !link_ok(l)) { return bad("a link") }
            if m.text_color.as_ref().is_some_and(|c| enums::canon(Palette::Text, &c.0) != Some(c.0.as_str())) { return bad("a text colour") }
            if m.bg_color.as_ref().is_some_and(|c| enums::canon(Palette::Highlight, &c.0) != Some(c.0.as_str())) { return bad("a highlight") }
            if let Some(i) = &m.inline && (matches!(i.kind, InlineKind::Footnote(_) | InlineKind::DocLink(_)) || matches!(&i.kind, InlineKind::Other { tag } if !INLINE_TAGS.contains(&tag.as_str()))) { return bad("an inline object") }
        }
        let inner = match b.kind { BlockKind::Callout { .. } => "callout", BlockKind::Quote => "quote", BlockKind::Column { .. } => "column", _ => "nested" };
        representable(&b.children, inner)?;
        if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten() { representable(&c.blocks, "cell")? } }
    }
    Ok(())
}

/// A random document: down holds, is idempotent; what Feishu stores of it reads back
/// equivalent and lifts back to the local document whole; an edit on Feishu is seen, and lifts
/// to the local document with that block Feishu's.
fn lens_holds(seed: u64) {
    let mut rng = seed_rng(seed);
    let local = crate::format_fuzz_tests::random_doc(&mut rng);
    let (pushed, _) = down(&local);
    let x = serialize(&local);
    representable(&pushed.blocks, "top").unwrap_or_else(|e| panic!("seed {seed}: {e}\n{x}"));
    let again = down(&pushed).0;
    assert_eq!(serialize(&again), serialize(&pushed), "seed {seed}: down is not idempotent\n{x}");
    let stored = simulate(&pushed, "doc");
    let (theirs, ids) = from_feishu(&stored).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{stored}"));
    assert_eq!(ids.doc.as_deref(), Some("doc"));
    for (p, _) in &ids.blocks { assert!(block_at(&theirs, p).is_some(), "seed {seed}: {p:?}\n{stored}") }
    assert!(equivalent(&pushed, &theirs), "seed {seed}: not equivalent\n{}\n{}", canon_doc(&pushed), canon_doc(&theirs));
    let lifted = lift(&theirs, &local);
    assert_eq!(serialize(&lifted), x, "seed {seed}: lift lost the local original\n--- stored\n{stored}");
    // an edit on Feishu: a text block's words changed
    let mut edited = theirs.clone();
    let Some(i) = edited.blocks.iter().position(|b| b.kind.nests()) else { return };
    let mut t = edited.blocks[i].text.clone();
    t.push(" 改", Marks::default());
    edited.blocks[i].text = t;
    assert!(!equivalent(&pushed, &edited), "seed {seed}: an edit went unseen");
    let lifted = lift(&edited, &local);
    assert!(lifted.blocks.iter().any(|b| b.text.text.ends_with(" 改")), "seed {seed}: the edit is not in\n{}", serialize(&lifted));
}

#[test]
fn random_documents_go_down_and_lift_back() {
    use crate::editor::fuzz_tests::{report, run_seeds, seeds_from_env};
    let fails = run_seeds(seeds_from_env(300), lens_holds);
    assert!(fails.is_empty(), "{}", report(&fails));
}

// ------------------------------------------------------------------ the reader's Feishu mode

#[test]
fn docxml_patches_for_feishu() {
    // the compact form reads back as the pretty one
    let all = recorded(ALL);
    assert_eq!(serialize(&parse(&docxml::serialize_compact(&all)).unwrap()), serialize(&all));
    assert!(!docxml::serialize_compact(&all).contains('\n'));
    // a link preview is kept as it is, not read as a link
    let d = doc(r#"<p>u <a type="url-preview" href="https://e.com">E</a></p>"#);
    assert!(serialize(&d).contains(r#"<a type="url-preview" href="https://e.com">E</a>"#), "{}", serialize(&d));
    // ids: taken off and noted by path, a table cell's by its slot, a raw block's own and those inside it
    let (d, ids) = docxml::parse_with_ids(r#"<title id="D">T</title><p id="a">x<p id="b">y</p></p><table id="t"><colgroup><col width="100"/><col width="100"/></colgroup><tbody><tr><td id="c0"><p id="p0">0</p></td><td id="c1"><p id="p1">1</p></td></tr></tbody></table><okr id="o"><p id="op">k</p></okr><pre id="k" lang="go" caption="例&#10;"><code>c</code></pre>"#).unwrap();
    assert_eq!(ids.doc.as_deref(), Some("D"));
    let got: Vec<(Vec<usize>, &str)> = ids.blocks.iter().map(|(p, i)| (p.clone(), i.as_str())).collect();
    assert_eq!(got, [(vec![0], "a"), (vec![0, 0], "b"), (vec![1], "t"), (vec![1, 0, 0], "p0"), (vec![1, 1, 0], "p1"), (vec![2], "o"), (vec![3], "k")]);
    let x = serialize(&d);
    assert!(!x.contains(" id=") && x.contains("<okr><p>k</p></okr>") && x.contains(r#"<pre lang="go" caption="例">"#), "{x}");
    // outside Feishu's mode an image without align is centred and its size is its own
    let img = r#"<title>T</title><img src="t" width="100" scale="0.5"/>"#;
    assert!(matches!(parse(img).unwrap().blocks[0], Block { align: Align::Center, kind: BlockKind::Image { width: Some(w), .. }, .. } if w == 100.));
    assert!(matches!(from_feishu(img).unwrap().0.blocks[0], Block { align: Align::Left, kind: BlockKind::Image { width: Some(w), .. }, .. } if w == 50.));
}

#[test]
fn boards_and_data_tables_are_not_listed_as_lost() {
    // they sync as Feishu's whiteboards and bases; a countdown still goes as text
    let all = recorded(ALL);
    let l = losses(&all);
    assert!(!l.contains(&Loss::Board) && !l.contains(&Loss::DataTable), "{l:?}");
    assert!(down(&all).1.contains(&Loss::Board));
}

#[test]
fn what_feishu_keeps_not_of_a_file_or_table_stays_as_the_file_has_it() {
    let local = doc(concat!(
        "<p>前</p>",
        "<img src=\".assets/a.jpg\" width=\"690\" crop=\"0.25,0.1,0.75,0.9\" caption=\"图下说明\" align=\"center\"/>",
        "<figure view-type=\"Preview\"><source path=\".assets/n.md\" name=\"n.md\"/></figure>",
        "<table><tbody><tr><th><p>行</p></th><td><p>一</p></td></tr><tr><th><p>列</p></th><td><p>二</p></td></tr></tbody></table>",
    ));
    // as it comes back from Feishu (files by their paths here): its size, no caption, a card, no header column
    let theirs = doc(concat!(
        "<p>前</p>",
        "<img src=\".assets/a.jpg\" width=\"2000\" height=\"400\" align=\"center\"/>",
        "<figure view-type=\"Card\"><source path=\".assets/n.md\" name=\"n.md\"/></figure>",
        "<table><tbody><tr><td><p>行</p></td><td><p>一</p></td></tr><tr><td><p>列</p></td><td><p>二</p></td></tr></tbody></table>",
    ));
    assert_eq!(serialize(&lift(&theirs, &local)), serialize(&local));
    // a different picture there is Feishu's
    let other = doc("<p>前</p><img src=\".assets/b.jpg\" width=\"2000\" height=\"400\"/>");
    assert!(serialize(&lift(&other, &local)).contains("b.jpg"));
}
