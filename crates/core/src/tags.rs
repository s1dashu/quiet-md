//! Multi-level Obsidian tag extraction and tree building.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagNode {
    pub name: String,
    pub full_path: String,
    pub direct_count: usize,
    pub total_count: usize,
    pub children: Vec<TagNode>,
}

/// Extract inline `#tag` and `#a/b/c` from plain/markdown text.
/// Skips headings (`# `), pure numeric `#123`, and URLs like `https://x.y#anchor`.
pub fn extract_inline_tags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = BTreeSet::new();
    for (_, tag) in tag_ranges(text) {
        if seen.insert(tag.clone()) {
            tags.push(tag);
        }
    }
    tags
}

/// Every inline `#tag` as the byte range it covers, `#` included, in text order.
/// Same rules as `extract_inline_tags`; duplicates kept, so callers can style each.
pub fn tag_ranges(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b'(' | b'[' | b',' | b';');
            if prev_ok {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() {
                    let ch = text[end..].chars().next().expect("end is a character boundary");
                    if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
                        end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if end > start {
                    let raw = text[start..end].trim_end_matches('/');
                    if !raw.is_empty() && !raw.bytes().all(|b| b.is_ascii_digit()) {
                        out.push((i..start + raw.len(), raw.to_string()));
                    }
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[derive(Default)]
struct BuilderNode {
    direct: usize,
    children: BTreeMap<String, BuilderNode>,
}

impl BuilderNode {
    fn insert(&mut self, parts: &[&str]) {
        if let Some((first, rest)) = parts.split_first() {
            let child = self.children.entry((*first).to_string()).or_default();
            if rest.is_empty() {
                child.direct += 1;
            } else {
                child.insert(rest);
            }
        }
    }

    fn into_nodes(self, prefix: &str) -> Vec<TagNode> {
        self.children
            .into_iter()
            .map(|(name, node)| {
                let full_path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
                let direct_count = node.direct;
                let children = node.into_nodes(&full_path);
                let total_count = direct_count + children.iter().map(|c| c.total_count).sum::<usize>();
                TagNode { name, full_path, direct_count, total_count, children }
            })
            .collect()
    }
}

pub fn build_tag_tree<'a, I>(doc_tags: I) -> Vec<TagNode>
where
    I: IntoIterator<Item = &'a [String]>,
{
    let mut root = BuilderNode::default();
    for tags in doc_tags {
        let mut unique = BTreeSet::new();
        for t in tags {
            let clean = t.trim().trim_start_matches('#').trim_matches('/');
            if !clean.is_empty() {
                unique.insert(clean);
            }
        }
        for t in unique {
            let parts: Vec<&str> = t.split('/').filter(|p| !p.is_empty()).collect();
            if !parts.is_empty() {
                root.insert(&parts);
            }
        }
    }
    root.into_nodes("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_inline_nested_tags() {
        let s = "Hello #work/project/alpha and #rust, not #123 or https://a.b#sec or # heading";
        assert_eq!(extract_inline_tags(s), vec!["work/project/alpha", "rust"]);
    }

    #[test]
    fn builds_hierarchy_with_counts() {
        let a = vec!["work/a".to_string(), "work/b".to_string()];
        let b = vec!["work".to_string(), "life/health".to_string()];
        let tree = build_tag_tree([a.as_slice(), b.as_slice()]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].name, "life");
        assert_eq!(tree[0].total_count, 1);
        assert_eq!(tree[1].name, "work");
        assert_eq!(tree[1].direct_count, 1);
        assert_eq!(tree[1].total_count, 3);
        assert_eq!(tree[1].children.len(), 2);
    }
}

#[cfg(test)]
mod range_tests {
    use super::tag_ranges;

    /// Ranges cover the `#` and stop before Chinese punctuation.
    #[test]
    fn ranges_match_tag_text() {
        let text = "正文 #life/test 和 #中文标签，再看";
        let rs = tag_ranges(text);
        assert_eq!(rs.len(), 2);
        assert_eq!(&text[rs[0].0.clone()], "#life/test");
        assert_eq!(&text[rs[1].0.clone()], "#中文标签");
    }

    /// A code span's `#tag` is literal text: the caller drops those ranges.
    #[test]
    fn pure_numeric_and_anchor_are_not_tags() {
        let text = "#123 https://a.b#sec 词#贴";
        assert!(tag_ranges(text).is_empty());
    }
}
