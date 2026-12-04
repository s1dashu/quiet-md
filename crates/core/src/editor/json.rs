//! Whitespace-only formatting for JSON selected in a document.

use crate::model::{Marks, RichText};

#[derive(Clone, Copy, Debug)]
pub enum JsonFormat { Pretty, Compact }

#[derive(Debug)]
pub enum JsonFormatError {
    Selection,
    Syntax(serde_json::Error),
    OutputTooLarge,
}

/// Validate one complete JSON value, then rewrite its whitespace. Discarding
/// parsed values lets the second pass keep duplicate keys, numbers and escapes
/// exactly as typed.
pub(super) fn format(source: &RichText, format: JsonFormat) -> Result<RichText, JsonFormatError> {
    serde_json::from_str::<serde::de::IgnoredAny>(&source.text).map_err(JsonFormatError::Syntax)?;
    let pretty = matches!(format, JsonFormat::Pretty);
    let mut out = String::with_capacity(source.len());
    let mut previous = '\0';
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0;
    let mut indent_bytes = 0;
    let mut source_links = source.spans().filter(|(_, m)| m.link.is_some()).peekable();
    let mut links = Vec::new();
    for (i, ch) in source.text.char_indices() {
        if in_string {
            // A bare link is entirely inside a string, so its byte length stays the same.
            if source_links.peek().is_some_and(|(range, _)| range.start == i) {
                let (range, marks) = source_links.next().unwrap();
                links.push((out.len()..out.len() + range.len(), marks));
            }
            out.push(ch);
            if !escaped && ch == '"' { in_string = false; }
            escaped = !escaped && ch == '\\';
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\n' | '\r') { continue; }
        if pretty {
            let closing = matches!(ch, '}' | ']');
            if closing { depth -= 1; }
            // Break after an opener or before a closer, except for an empty pair.
            let after_open = matches!(previous, '{' | '[');
            if after_open != closing || previous == ',' {
                let indent = 2 * depth;
                indent_bytes += indent;
                // Deeply nested input can expand quadratically in the editor.
                if indent_bytes > 8 * 1024 * 1024 { return Err(JsonFormatError::OutputTooLarge); }
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
            } else if previous == ':' {
                out.push(' ');
            }
            if matches!(ch, '{' | '[') { depth += 1; }
        }
        out.push(ch);
        in_string = ch == '"';
        previous = ch;
    }
    if links.is_empty() { return Ok(RichText::plain(out)); }
    let mut replacement = RichText::default();
    let mut last = 0;
    for (range, marks) in links {
        replacement.push(&out[last..range.start], Marks::default());
        last = range.end;
        replacement.push(&out[range], marks.clone());
    }
    replacement.push(&out[last..], Marks::default());
    Ok(replacement)
}
