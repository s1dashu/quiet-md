# PDF objects and edits, from PdfCraft

What writes PDF files in `quiet_pdf` (crates/pdf/src/edit.rs): the object layer (reading damaged and
encrypted files, incremental and full saves), annotations, pages, forms, page content and redaction.

- Source: github.com/storytold/pdfcraft @5843caa8 (`annot edit fonts forms geom model organize redact`) and its
  framework craft-libs (`craft-pdf craft-xml craft-stream-codecs`). MIT OR Apache-2.0: LICENSE-MIT,
  LICENSE-APACHE, NOTICE. No fonts, icons or brand assets are carried.
- Copied without their tests. `quiet:` marks what was changed:
  - on the released hayro-syntax 0.10, hayro-ccitt 0.6 and hayro-jbig2 0.5 instead of PdfCraft's patched copies;
  - no built-in fonts: the host hands over the system's (`fonts/src/craft.rs`, `provide`);
  - spot-colour conversion is left out, and an XFA form being redacted just loses its packets (`redact/src/xfa.rs`).
  - words in Han and Hangul are drawn with the host's faces, a line broken between Chinese and Japanese characters
    (`fonts/src/shaping.rs`, `shaped_text.rs`, `lib.rs`), in added text, headers and watermarks too (`edit/src`);
  - notes, attached files and callouts stand upright on a turned page (`annot/src/{create,draw,appearance}.rs`);
  - redaction takes out only what the boxes cover (`redact/src`): of a picture its pixels there, one it can't decode
    drawn by the host (`image.rs`, `provide`), of a drawing the part inside, cut (`cut.rs`, `interp.rs`); and
    `verify::snapshot::remains` looks for what is left under the boxes instead of for the same words anywhere.
- A workspace of its own: `cargo check` here. Not linted or formatted as ours.
