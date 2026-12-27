//! Mind map editing operations and undo/redo history.

use super::layout::{DropPosition, DropTarget, Layout, NavDir};
use super::model::{CopiedStyle, EdgeStyle, FloatingTopic, LayoutKind, MindMap, MindNode, NodeId, NodeImage, NodeShape, NodeSummary, Relationship, Side, ThemeKind};
use std::collections::{HashSet, VecDeque};

const MAX_HISTORY: usize = 200;

#[derive(Clone, Debug)]
struct Snapshot {
    map: MindMap,
    selected: NodeId,
}

/// Captured undo/redo history of a `MindMapEditor`, preserved across Canvas ↔ Outline view switches.
#[derive(Clone, Debug, Default)]
pub struct MindMapHistory {
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

/// Stateful editing session for a mind map (model + selection + undo/redo stack).
#[derive(Clone, Debug)]
pub struct MindMapEditor {
    pub map: MindMap,
    pub selected: NodeId,
    /// Additional selected node IDs when multi-selecting (never duplicates `selected`).
    pub multi_selected: Vec<NodeId>,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl MindMapEditor {
    pub fn new(map: MindMap) -> Self {
        let selected = map.root.id.clone();
        Self { map, selected, multi_selected: vec![], undo: VecDeque::new(), redo: vec![] }
    }

    /// True when the backing file was saved by a newer format version (`version > FORMAT_VERSION`)
    /// and must remain strictly read-only.
    pub fn is_read_only(&self) -> bool { self.map.is_unsupported_version() }

    /// Snapshot the current undo/redo stacks so view switches (e.g. Canvas ↔ Outline) keep full history.
    pub fn history(&self) -> MindMapHistory {
        MindMapHistory { undo: self.undo.clone(), redo: self.redo.clone() }
    }

    /// Restore previously saved undo/redo stacks onto this editor session.
    pub fn restore_history(&mut self, history: MindMapHistory) {
        self.undo = history.undo;
        self.redo = history.redo;
    }

    /// Sync edits made in Outline mode back into this editor without losing prior undo/redo history.
    /// If Outline made no changes (`next == self.map`), both undo and redo stacks stay completely intact.
    /// If Outline changed the map, the pre-outline state is pushed as one undo step.
    pub fn apply_outline_sync(&mut self, next: MindMap, focus: Option<&str>) -> bool {
        if self.is_read_only() { return false; }
        let changed = next != self.map;
        if changed {
            self.checkpoint();
            self.map = next;
        }
        if let Some(nid) = focus && self.map.is_visible(nid) {
            self.selected = nid.to_string();
            self.multi_selected.clear();
        } else if !self.map.is_visible(&self.selected) {
            self.selected = self.map.root.id.clone();
            self.multi_selected.clear();
        }
        changed
    }

    /// Reload from an external file change while keeping selection valid if possible.
    pub fn reload(&mut self, map: MindMap) {
        self.map = map;
        if !self.map.is_visible(&self.selected) {
            self.selected = self.map.root.id.clone();
        }
        self.multi_selected.clear();
        self.undo.clear();
        self.redo.clear();
    }

    fn checkpoint(&mut self) {
        if self.undo.len() >= MAX_HISTORY { self.undo.pop_front(); }
        self.undo.push_back(Snapshot { map: self.map.clone(), selected: self.selected.clone() });
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn undo(&mut self) -> bool {
        if self.is_read_only() { return false; }
        let Some(prev) = self.undo.pop_back() else { return false };
        self.redo.push(Snapshot { map: self.map.clone(), selected: self.selected.clone() });
        self.map = prev.map;
        self.selected = prev.selected;
        self.multi_selected.clear();
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.is_read_only() { return false; }
        let Some(next) = self.redo.pop() else { return false };
        if self.undo.len() >= MAX_HISTORY { self.undo.pop_front(); }
        self.undo.push_back(Snapshot { map: self.map.clone(), selected: self.selected.clone() });
        self.map = next.map;
        self.selected = next.selected;
        self.multi_selected.clear();
        true
    }

    pub fn select(&mut self, id: &str) -> bool {
        if !self.map.is_visible(id) { return false; }
        let changed = self.selected != id || !self.multi_selected.is_empty();
        self.selected = id.to_string();
        self.multi_selected.clear();
        changed
    }

    /// All currently selected node IDs (primary + multi-selected).
    pub fn selected_ids(&self) -> Vec<NodeId> {
        if self.multi_selected.is_empty() {
            return vec![self.selected.clone()];
        }
        if self.multi_selected.len() <= 4 {
            let mut out = Vec::with_capacity(1 + self.multi_selected.len());
            out.push(self.selected.clone());
            for id in &self.multi_selected {
                if id != &self.selected && self.map.is_visible(id) { out.push(id.clone()); }
            }
            return out;
        }
        let want: rustc_hash::FxHashSet<&str> = self.multi_selected.iter().map(String::as_str).collect();
        let mut vis = rustc_hash::FxHashSet::with_capacity_and_hasher(want.len(), Default::default());
        fn collect_vis<'a>(n: &'a MindNode, want: &rustc_hash::FxHashSet<&str>, vis: &mut rustc_hash::FxHashSet<&'a str>) {
            if want.contains(n.id.as_str()) { vis.insert(n.id.as_str()); }
            if !n.collapsed {
                for c in &n.children { collect_vis(c, want, vis); }
                for sm in &n.summaries { collect_vis(&sm.topic, want, vis); }
            }
        }
        collect_vis(&self.map.root, &want, &mut vis);
        for f in &self.map.floating { collect_vis(&f.root, &want, &mut vis); }
        let mut out = Vec::with_capacity(1 + vis.len());
        out.push(self.selected.clone());
        for id in &self.multi_selected {
            if id != &self.selected && vis.contains(id.as_str()) { out.push(id.clone()); }
        }
        out
    }

    pub fn selected_set(&self) -> HashSet<NodeId> {
        self.selected_ids().into_iter().collect()
    }

    pub fn has_multi_selection(&self) -> bool {
        !self.multi_selected.is_empty()
    }

    /// Toggle `id` in the multi-selection (`Cmd+Click`).
    pub fn toggle_select(&mut self, id: &str) -> bool {
        if !self.map.is_visible(id) { return false; }
        if self.selected == id {
            if let Some(next) = self.multi_selected.pop() {
                self.selected = next;
                return true;
            }
            return false;
        }
        if let Some(pos) = self.multi_selected.iter().position(|x| x == id) {
            self.multi_selected.remove(pos);
        } else {
            self.multi_selected.push(id.to_string());
        }
        true
    }

    /// Replace the selection with a list of visible IDs (from marquee box selection).
    pub fn set_selection(&mut self, ids: Vec<NodeId>) -> bool {
        let visible: Vec<NodeId> = ids.into_iter().filter(|id| self.map.is_visible(id)).collect();
        let Some((first, rest)) = visible.split_first() else { return false };
        self.selected = first.clone();
        self.multi_selected = rest.to_vec();
        true
    }

    /// Select all visible nodes (`Cmd+A`).
    pub fn select_all(&mut self, layout: &Layout) -> bool {
        let ids: Vec<NodeId> = layout.nodes.iter().map(|n| n.id.clone()).collect();
        self.set_selection(ids)
    }

    pub fn navigate(&mut self, layout: &Layout, dir: NavDir) -> bool {
        let Some(next) = layout.navigate(&self.map, &self.selected, dir) else { return false };
        self.select(&next)
    }

    /// Add a new child node under `parent_id`, auto-expanding it, and select the new node.
    pub fn add_child(&mut self, parent_id: &str, text: &str) -> Option<NodeId> {
        if self.is_read_only() { return None; }
        self.map.find(parent_id)?;
        let is_root_like = self.map.is_root(parent_id)
            || self.map.is_floating_root(parent_id)
            || self.map.is_summary_root(parent_id);
        let parent_eff = self.map.effective_numbering_kind_for(parent_id);
        let map_numbering = self.map.numbering;
        self.checkpoint();
        let new_id = self.map.next_id();
        self.map.reveal(parent_id);
        let parent = self.map.find_mut(parent_id)?;
        parent.collapsed = false;
        // Keep new Tab-children as normal unnumbered nodes unless `parent` itself has branch numbering
        // active (with numbered peers) or map-wide multi-level `Decimal` numbering is enabled.
        let child_off = if parent.numbering.is_some() {
            parent.numbering == Some(super::model::NumberingKind::None)
                || parent.children.last().is_some_and(|c| c.number_mode == super::model::NodeNumberingMode::Off)
        } else {
            parent.number_mode == super::model::NodeNumberingMode::Off
                || (!is_root_like && parent_eff != super::model::NumberingKind::None && map_numbering != super::model::NumberingKind::Decimal)
        };
        let mut child = MindNode::new(new_id.clone(), text);
        if child_off {
            child.number_mode = super::model::NodeNumberingMode::Off;
        }
        parent.children.push(child);
        self.selected = new_id.clone();
        Some(new_id)
    }

    /// Add a sibling immediately after `id`. If `id` is root, floating root, or summary root, adds a child instead.
    pub fn add_sibling(&mut self, id: &str, text: &str) -> Option<NodeId> {
        if self.is_read_only() { return None; }
        if self.map.is_root(id) || self.map.is_floating_root(id) || self.map.is_summary_root(id) {
            return self.add_child(id, text);
        }
        self.map.parent_of(id)?;
        self.checkpoint();
        let new_id = self.map.next_id();
        let (parent, idx) = self.map.parent_of_mut(id)?;
        let inherited_side = parent.children[idx].side;
        let inherited_off = parent.children[idx].number_mode == super::model::NodeNumberingMode::Off;
        let mut node = MindNode::new(new_id.clone(), text);
        node.side = inherited_side;
        if inherited_off {
            node.number_mode = super::model::NodeNumberingMode::Off;
        }
        parent.children.insert(idx + 1, node);
        parent.adjust_summaries_on_insert(idx + 1);
        self.selected = new_id.clone();
        self.multi_selected.clear();
        Some(new_id)
    }

    /// Insert a new parent wrapping `id`. No-op for root, floating roots, or summary roots.
    pub fn insert_parent(&mut self, id: &str, text: &str) -> Option<NodeId> {
        if self.map.is_root(id) || self.map.is_floating_root(id) || self.map.is_summary_root(id) || self.map.parent_of(id).is_none() {
            return None;
        }
        self.checkpoint();
        let new_id = self.map.next_id();
        let (parent, idx) = self.map.parent_of_mut(id)?;
        let mut child = parent.children.remove(idx);
        let side = child.side.take();
        let mut wrapper = MindNode::new(new_id.clone(), text);
        wrapper.side = side;
        wrapper.children.push(child);
        parent.children.insert(idx, wrapper);
        self.selected = new_id.clone();
        self.multi_selected.clear();
        Some(new_id)
    }

    /// Group all currently selected sibling nodes under a single new wrapper parent (`⇧Tab`).
    /// Falls back to `insert_parent` on the primary selected node when selection is single or cross-parent.
    pub fn insert_parent_for_selection(&mut self, default_text: &str) -> Option<NodeId> {
        if !self.has_multi_selection() {
            let cur = self.selected.clone();
            return self.insert_parent(&cur, default_text);
        }
        let raw: Vec<NodeId> = self.selected_ids().into_iter()
            .filter(|id| !self.map.is_root(id) && !self.map.is_floating_root(id) && !self.map.is_summary_root(id))
            .collect();
        let top = self.map.top_level_in_set(&raw);
        if top.len() < 2 {
            let target = top.first().cloned().unwrap_or_else(|| self.selected.clone());
            return self.insert_parent(&target, default_text);
        }
        // Require all top-level selected nodes to share the same parent for sibling grouping.
        let mut parent_id: Option<NodeId> = None;
        let mut indices: Vec<usize> = Vec::with_capacity(top.len());
        for id in &top {
            let Some((p, idx)) = self.map.parent_of(id) else {
                let cur = self.selected.clone();
                return self.insert_parent(&cur, default_text);
            };
            match &parent_id {
                None => parent_id = Some(p.id.clone()),
                Some(pid) if pid != &p.id => {
                    let cur = self.selected.clone();
                    return self.insert_parent(&cur, default_text);
                }
                _ => {}
            }
            indices.push(idx);
        }
        indices.sort_unstable();
        indices.dedup();
        let pid = parent_id?;
        self.checkpoint();
        let new_id = self.map.next_id();
        let parent = self.map.find_mut(&pid)?;
        let insert_idx = indices[0];
        let side = parent.children.get(insert_idx).and_then(|c| c.side);
        let mut moved = Vec::with_capacity(indices.len());
        for &i in indices.iter().rev() {
            let mut ch = parent.children.remove(i);
            parent.adjust_summaries_on_remove(i);
            ch.side = None;
            moved.push(ch);
        }
        moved.reverse();
        let mut wrapper = MindNode::new(new_id.clone(), default_text);
        wrapper.side = side;
        wrapper.children = moved;
        let pos = insert_idx.min(parent.children.len());
        parent.children.insert(pos, wrapper);
        parent.adjust_summaries_on_insert(pos);
        self.selected = new_id.clone();
        self.multi_selected.clear();
        Some(new_id)
    }

    /// Delete `id` and its subtree. Main root cannot be deleted; floating roots and summary roots can.
    /// Moves selection to the nearest sibling or the parent.
    pub fn delete_node(&mut self, id: &str) -> bool {
        if self.is_read_only() { return false; }
        if self.map.is_root(id) { return false; }
        if let Some(fi) = self.map.floating.iter().position(|f| f.root.id == id) {
            self.checkpoint();
            let removed = self.map.floating.remove(fi).root;
            self.map.relationships.retain(|r| !removed.contains(&r.from) && !removed.contains(&r.to));
            self.selected = self.map.root.id.clone();
            self.multi_selected.clear();
            return true;
        }
        if self.map.is_summary_root(id) {
            let removed_ids: HashSet<NodeId> = self.map.find(id).map(|n| {
                let mut set = HashSet::new();
                fn collect(x: &MindNode, out: &mut HashSet<NodeId>) {
                    out.insert(x.id.clone());
                    for c in &x.children { collect(c, out); }
                    for sm in &x.summaries { collect(&sm.topic, out); }
                }
                collect(n, &mut set);
                set
            }).unwrap_or_default();
            self.checkpoint();
            if let Some(owner) = self.map.remove_summary_by_id(id) {
                self.map.relationships.retain(|r| !removed_ids.contains(&r.from) && !removed_ids.contains(&r.to));
                self.selected = if self.map.is_visible(&owner) { owner } else { self.map.root.id.clone() };
                self.multi_selected.clear();
                return true;
            }
            return false;
        }
        let Some((parent, idx)) = self.map.parent_of(id) else { return false };
        let next_sel = if idx > 0 {
            parent.children[idx - 1].id.clone()
        } else if idx + 1 < parent.children.len() {
            parent.children[idx + 1].id.clone()
        } else {
            parent.id.clone()
        };
        self.checkpoint();
        if let Some((parent_mut, i)) = self.map.parent_of_mut(id) {
            let removed = parent_mut.children.remove(i);
            parent_mut.adjust_summaries_on_remove(i);
            self.map.relationships.retain(|r| !removed.contains(&r.from) && !removed.contains(&r.to));
            self.selected = next_sel;
            self.multi_selected.clear();
            return true;
        }
        false
    }

    /// Delete `id` only, promoting its direct children up to `id`'s parent in place (`⇧⌫`).
    pub fn delete_node_keep_children(&mut self, id: &str) -> bool {
        if self.is_read_only() { return false; }
        if self.map.is_root(id) || self.map.is_floating_root(id) || self.map.is_summary_root(id) { return false; }
        let Some((parent, idx)) = self.map.parent_of(id) else { return false };
        let parent_id = parent.id.clone();
        let has_kids = !parent.children[idx].children.is_empty();
        if !has_kids { return self.delete_node(id); }
        self.checkpoint();
        let parent_is_root = self.map.is_root(&parent_id);
        let first_child_id = if let Some((parent_mut, i)) = self.map.parent_of_mut(id) {
            let removed = parent_mut.children.remove(i);
            let inherited_side = removed.side;
            let first = removed.children[0].id.clone();
            for (offset, mut child) in removed.children.into_iter().enumerate() {
                if parent_is_root { child.side = inherited_side; }
                parent_mut.children.insert(i + offset, child);
            }
            Some(first)
        } else {
            None
        };
        if let Some(first) = first_child_id {
            self.map.relationships.retain(|r| r.from != id && r.to != id);
            self.selected = first;
            self.multi_selected.clear();
            return true;
        }
        false
    }

    /// Update the text of `id`. Returns true if the text actually changed.
    pub fn set_text(&mut self, id: &str, text: String) -> bool {
        if self.is_read_only() { return false; }
        let Some(cur) = self.map.find(id) else { return false };
        if cur.text == text { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.text = text; return true; }
        false
    }

    /// Toggle collapsed state on a node that has children (including the root node).
    pub fn toggle_collapse(&mut self, id: &str) -> bool {
        let Some(n) = self.map.find(id) else { return false };
        if n.children.is_empty() { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.collapsed = !n.collapsed;
        }
        if !self.map.is_visible(&self.selected) {
            self.selected = id.to_string();
        }
        true
    }

    /// Switch layout algorithm (`MindMap` / `LogicRight` / `OrgDown`).
    pub fn set_layout(&mut self, layout: LayoutKind) -> bool {
        if self.is_read_only() { return false; }
        if self.map.layout == layout { return false; }
        self.checkpoint();
        self.map.layout = layout;
        true
    }

    /// Switch visual color theme.
    pub fn set_theme(&mut self, theme: ThemeKind) -> bool {
        if self.is_read_only() { return false; }
        if self.map.theme == theme { return false; }
        self.checkpoint();
        self.map.theme = theme;
        true
    }

    /// Switch branch connector style (`Bezier` / `Orthogonal` / `Straight`).
    pub fn set_edge_style(&mut self, style: EdgeStyle) -> bool {
        if self.is_read_only() { return false; }
        if self.map.edge_style == style { return false; }
        self.checkpoint();
        self.map.edge_style = style;
        true
    }

    /// Set or clear a custom hex accent color on node `id`.
    pub fn set_node_color(&mut self, id: &str, color: Option<String>) -> bool {
        if self.map.find(id).is_none_or(|n| n.color == color) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.color = color;
            return true;
        }
        false
    }

    /// Set or clear a leading emoji/icon marker on node `id`.
    pub fn set_node_icon(&mut self, id: &str, icon: Option<String>) -> bool {
        let icon = icon.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.find(id).is_none_or(|n| n.icon == icon) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.icon = icon;
            return true;
        }
        false
    }

    /// Toggle a tag on node `id` (adds if absent, removes if present).
    pub fn toggle_tag(&mut self, id: &str, tag: &str) -> bool {
        let tag = tag.trim();
        if tag.is_empty() || self.map.find(id).is_none() { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            if let Some(pos) = n.tags.iter().position(|t| t == tag) {
                n.tags.remove(pos);
            } else {
                n.tags.push(tag.to_string());
            }
            return true;
        }
        false
    }

    /// Toggle a visual boundary around node `id`'s subtree.
    pub fn toggle_boundary(&mut self, id: &str) -> bool {
        if self.map.find(id).is_none() { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.boundary = if n.boundary.is_some() { None } else { Some(String::new()) };
            return true;
        }
        false
    }

    /// Set or clear a legacy brace summary on node `id`'s children.
    pub fn set_summary(&mut self, id: &str, summary: Option<String>) -> bool {
        let normalized = summary.map(|s| s.trim().to_string());
        if self.map.find(id).is_none_or(|n| n.summary == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.summary = normalized;
            return true;
        }
        false
    }

    /// Create (or focus existing) XMind-style range summary covering the current selection.
    /// - Root / floating root / summary root with children -> summarizes all of its direct children (`0..=len-1`).
    /// - Single child node -> summarizes that node (`idx..=idx`) under its parent.
    /// - Multiple selected nodes -> finds their lowest common ancestor `P` and summarizes the contiguous
    ///   child span `min_idx..=max_idx` under `P`.
    ///
    /// Returns the summary topic's `NodeId` and selects it for immediate editing.
    pub fn add_summary_for_selection(&mut self, default_label: &str) -> Option<NodeId> {
        let sel = self.selected_ids();
        if sel.is_empty() { return None; }

        // Special case: single node that has no parent (root, floating root, or summary root) -> summarize all its children.
        if sel.len() == 1 && self.map.parent_of(&sel[0]).is_none() {
            let owner_id = sel[0].clone();
            let count = self.map.find(&owner_id).map(|n| n.children.len()).unwrap_or(0);
            if count == 0 { return None; }
            return self.add_summary_range(&owner_id, 0, count - 1, default_label);
        }

        // Gather ancestor paths for every selected node that belongs to the same tree.
        let paths: Vec<Vec<NodeId>> = sel.iter()
            .map(|id| self.map.ancestor_path(id))
            .filter(|p| p.len() >= 2)
            .collect();
        if paths.is_empty() {
            // Fallback: maybe main root was selected alone or with nothing valid
            let count = self.map.root.children.len();
            if count > 0 {
                return self.add_summary_range(&self.map.root.id.clone(), 0, count - 1, default_label);
            }
            return None;
        }

        // Require all selected nodes to share the same tree root (main root vs floating tree).
        let tree_root = &paths[0][0];
        if !paths.iter().all(|p| &p[0] == tree_root) {
            // Fall back to summarizing the primary selected node under its own parent.
            let (parent, idx) = self.map.parent_of(&self.selected)?;
            let pid = parent.id.clone();
            return self.add_summary_range(&pid, idx, idx, default_label);
        }

        // Compute deepest common ancestor strictly above every path's leaf (so we can map each path to a child index).
        let min_len = paths.iter().map(|p| p.len()).min().unwrap_or(0);
        let mut lca_depth = 0usize;
        for d in 1..min_len.saturating_sub(1) {
            let cand = &paths[0][d];
            if paths.iter().all(|p| &p[d] == cand) {
                lca_depth = d;
            } else {
                break;
            }
        }
        let owner_id = paths[0][lca_depth].clone();
        let owner = self.map.find(&owner_id)?;
        let mut min_idx = usize::MAX;
        let mut max_idx = 0usize;
        for p in &paths {
            let child_id = &p[lca_depth + 1];
            if let Some(ci) = owner.children.iter().position(|c| &c.id == child_id) {
                min_idx = min_idx.min(ci);
                max_idx = max_idx.max(ci);
            }
        }
        if min_idx == usize::MAX || min_idx > max_idx { return None; }
        self.add_summary_range(&owner_id, min_idx, max_idx, default_label)
    }

    /// Add (or select existing) XMind-style range summary `start..=end` on `owner_id`'s children.
    pub fn add_summary_range(&mut self, owner_id: &str, start: usize, end: usize, default_label: &str) -> Option<NodeId> {
        let owner = self.map.find(owner_id)?;
        if owner.children.is_empty() || start > end || end >= owner.children.len() { return None; }
        if let Some(existing) = owner.summaries.iter().find(|sm| sm.start == start && sm.end == end) {
            let id = existing.topic.id.clone();
            self.selected = id.clone();
            self.multi_selected.clear();
            return Some(id);
        }
        self.checkpoint();
        self.map.reveal(owner_id);
        let new_id = self.map.next_id();
        let owner_mut = self.map.find_mut(owner_id)?;
        owner_mut.collapsed = false;
        owner_mut.summaries.push(NodeSummary {
            start,
            end,
            topic: MindNode::new(new_id.clone(), default_label),
        });
        self.selected = new_id.clone();
        self.multi_selected.clear();
        Some(new_id)
    }

    /// Look up the current `(start, end)` range of a summary by its topic `NodeId`.
    pub fn summary_range_of(&self, topic_id: &str) -> Option<(usize, usize)> {
        fn walk(n: &MindNode, tid: &str) -> Option<(usize, usize)> {
            if let Some(sm) = n.summaries.iter().find(|s| s.topic.id == tid) {
                return Some((sm.start, sm.end));
            }
            for c in &n.children {
                if let Some(r) = walk(c, tid) { return Some(r); }
            }
            for sm in &n.summaries {
                if let Some(r) = walk(&sm.topic, tid) { return Some(r); }
            }
            None
        }
        walk(&self.map.root, topic_id)
            .or_else(|| self.map.floating.iter().find_map(|f| walk(&f.root, topic_id)))
    }

    /// Update a summary's child range live (without creating an undo checkpoint; used during handle drag).
    pub fn set_summary_range_live(&mut self, topic_id: &str, start: usize, end: usize) -> bool {
        fn walk(n: &mut MindNode, tid: &str, start: usize, end: usize) -> Option<bool> {
            let max_idx = n.children.len().checked_sub(1)?;
            if let Some(sm) = n.summaries.iter_mut().find(|s| s.topic.id == tid) {
                let s = start.min(max_idx);
                let e = end.min(max_idx);
                if s > e || (sm.start == s && sm.end == e) { return Some(false); }
                sm.start = s;
                sm.end = e;
                return Some(true);
            }
            for c in &mut n.children {
                if let Some(changed) = walk(c, tid, start, end) { return Some(changed); }
            }
            for sm in &mut n.summaries {
                if let Some(changed) = walk(&mut sm.topic, tid, start, end) { return Some(changed); }
            }
            None
        }
        if let Some(changed) = walk(&mut self.map.root, topic_id, start, end) { return changed; }
        self.map.floating.iter_mut().find_map(|f| walk(&mut f.root, topic_id, start, end)).unwrap_or(false)
    }

    /// Commit a new `(start, end)` range on a summary with a single undo checkpoint.
    pub fn set_summary_range(&mut self, topic_id: &str, start: usize, end: usize) -> bool {
        let Some((cur_s, cur_e)) = self.summary_range_of(topic_id) else { return false };
        if cur_s == start && cur_e == end { return false; }
        self.checkpoint();
        self.set_summary_range_live(topic_id, start, end)
    }

    /// Move `id` up (`delta = -1`) or down (`delta = 1`) among its siblings.
    pub fn move_sibling(&mut self, id: &str, delta: isize) -> bool {
        if self.map.is_root(id) || delta == 0 { return false; }
        let Some((parent, idx)) = self.map.parent_of(id) else { return false };
        let target = idx as isize + delta;
        if target < 0 || target as usize >= parent.children.len() { return false; }
        self.checkpoint();
        if let Some((parent_mut, i)) = self.map.parent_of_mut(id) {
            let item = parent_mut.children.remove(i);
            parent_mut.children.insert(target as usize, item);
            return true;
        }
        false
    }

    /// Move `id` under `new_parent_id` (optionally at `index` and explicit `side`). Prevents cycles.
    pub fn reparent(&mut self, id: &str, new_parent_id: &str, index: Option<usize>) -> bool {
        self.reparent_with_side(id, new_parent_id, index, None)
    }

    pub fn reparent_with_side(&mut self, id: &str, new_parent_id: &str, index: Option<usize>, side: Option<Side>) -> bool {
        if self.is_read_only() { return false; }
        if self.map.is_root(id) || self.map.is_summary_root(id) || id == new_parent_id { return false; }
        let Some(node) = self.map.find(id) else { return false };
        if node.contains(new_parent_id) || self.map.find(new_parent_id).is_none() { return false; }
        let same_parent_old = self.map.parent_of(id)
            .filter(|(p, _)| p.id == new_parent_id)
            .map(|(_, i)| i);
        // No-op if moving to exact same slot & side under the same parent.
        if let (Some(old_i), Some(target_i)) = (same_parent_old, index) {
            let cur_side = self.map.find(id).and_then(|n| n.side);
            if (target_i == old_i || target_i == old_i + 1) && cur_side == side {
                return false;
            }
        }
        self.checkpoint();
        let mut moved = if let Some(fi) = self.map.floating.iter().position(|f| f.root.id == id) {
            self.map.floating.remove(fi).root
        } else {
            let Some((old_parent, old_idx)) = self.map.parent_of_mut(id) else { return false };
            let removed = old_parent.children.remove(old_idx);
            old_parent.adjust_summaries_on_remove(old_idx);
            removed
        };
        moved.side = if self.map.is_root(new_parent_id) { side } else { None };
        self.map.reveal(new_parent_id);
        let Some(new_parent) = self.map.find_mut(new_parent_id) else { return false };
        new_parent.collapsed = false;
        let adjusted = match (same_parent_old, index) {
            (Some(old_i), Some(t)) if old_i < t => t.saturating_sub(1),
            (_, Some(t)) => t,
            (_, None) => new_parent.children.len(),
        };
        let pos = adjusted.min(new_parent.children.len());
        new_parent.children.insert(pos, moved);
        new_parent.adjust_summaries_on_insert(pos);
        self.selected = id.to_string();
        self.multi_selected.clear();
        true
    }

    /// Apply a computed drag-and-drop `DropTarget` (`Into`, `Before`, or `After`).
    pub fn apply_drop(&mut self, dragged_id: &str, drop: &DropTarget) -> bool {
        match drop.position {
            DropPosition::Into => self.reparent_with_side(dragged_id, &drop.target_id, None, drop.side),
            DropPosition::Before | DropPosition::After => {
                let Some((parent, idx)) = self.map.parent_of(&drop.target_id) else { return false };
                let parent_id = parent.id.clone();
                let side = if self.map.is_root(&parent_id) { drop.side.or(parent.children[idx].side) } else { None };
                let insert_at = if drop.position == DropPosition::Before { idx } else { idx + 1 };
                self.reparent_with_side(dragged_id, &parent_id, Some(insert_at), side)
            }
        }
    }

    /// Move multiple selected nodes together to `drop` in a single undo step, preserving tree order
    /// and deduplicating descendants whose ancestor is also in `dragged_ids`.
    pub fn apply_drop_many(&mut self, dragged_ids: &[NodeId], drop: &DropTarget) -> bool {
        if self.is_read_only() { return false; }
        let raw: Vec<NodeId> = dragged_ids.iter()
            .filter(|id| !self.map.is_root(id) && !self.map.is_summary_root(id))
            .cloned()
            .collect();
        // Deduplicate & order dragged roots in visual DFS order in a single O(N) pass.
        let ordered = self.map.top_level_in_set(&raw);
        if ordered.is_empty() { return false; }
        if ordered.len() == 1 {
            return self.apply_drop(&ordered[0], drop);
        }
        let valid_set: HashSet<NodeId> = ordered.iter().cloned().collect();

        let (new_parent_id, target_idx, side) = match drop.position {
            DropPosition::Into => (drop.target_id.clone(), None, drop.side),
            DropPosition::Before | DropPosition::After => {
                let Some((parent, idx)) = self.map.parent_of(&drop.target_id) else { return false };
                let pid = parent.id.clone();
                let side = if self.map.is_root(&pid) { drop.side.or(parent.children[idx].side) } else { None };
                let insert_at = if drop.position == DropPosition::Before { idx } else { idx + 1 };
                (pid, Some(insert_at), side)
            }
        };
        if self.map.find(&new_parent_id).is_none() { return false; }
        // Prevent cycles: none of the dragged roots may be or contain `new_parent_id` or `drop.target_id`.
        if ordered.iter().any(|id| {
            id == &new_parent_id
                || id == &drop.target_id
                || self.map.find(id).is_some_and(|n| n.contains(&new_parent_id) || n.contains(&drop.target_id))
        }) {
            return false;
        }

        // Compute how many dragged items currently sit before `target_idx` under `new_parent_id`.
        let mut shift_left = 0usize;
        if let Some(ti) = target_idx
            && let Some(np) = self.map.find(&new_parent_id)
        {
            for (i, ch) in np.children.iter().enumerate() {
                if i < ti && valid_set.contains(&ch.id) {
                    shift_left += 1;
                }
            }
        }

        self.checkpoint();
        let mut extracted: Vec<MindNode> = Vec::with_capacity(ordered.len());
        let target_is_root = self.map.is_root(&new_parent_id);
        for id in &ordered {
            let mut moved = if let Some(fi) = self.map.floating.iter().position(|f| f.root.id == *id) {
                self.map.floating.remove(fi).root
            } else if let Some((old_parent, old_idx)) = self.map.parent_of_mut(id) {
                let removed = old_parent.children.remove(old_idx);
                old_parent.adjust_summaries_on_remove(old_idx);
                removed
            } else {
                continue;
            };
            moved.side = if target_is_root { side } else { None };
            extracted.push(moved);
        }
        if extracted.is_empty() { return false; }

        self.map.reveal(&new_parent_id);
        let Some(new_parent) = self.map.find_mut(&new_parent_id) else { return false };
        new_parent.collapsed = false;
        let base_pos = match target_idx {
            Some(ti) => ti.saturating_sub(shift_left).min(new_parent.children.len()),
            None => new_parent.children.len(),
        };
        let moved_ids: Vec<NodeId> = extracted.iter().map(|n| n.id.clone()).collect();
        for (offset, node) in extracted.into_iter().enumerate() {
            let pos = (base_pos + offset).min(new_parent.children.len());
            new_parent.children.insert(pos, node);
            new_parent.adjust_summaries_on_insert(pos);
        }
        self.set_selection(moved_ids);
        true
    }

    /// Delete all currently selected non-root nodes in a single undo step.
    pub fn delete_selected(&mut self) -> bool {
        if self.is_read_only() { return false; }
        let ids: Vec<NodeId> = self.selected_ids().into_iter().filter(|id| !self.map.is_root(id)).collect();
        if ids.is_empty() { return false; }
        if ids.len() == 1 {
            self.multi_selected.clear();
            return self.delete_node(&ids[0]);
        }
        // Filter out nodes whose ancestor is also selected in O(N).
        let roots = self.map.top_level_in_set(&ids);
        if roots.is_empty() { return false; }
        self.checkpoint();
        let fallback = self.map.parent_of(&roots[0]).map(|(p, _)| p.id.clone()).unwrap_or_else(|| self.map.root.id.clone());
        for id in &roots {
            if self.map.is_summary_root(id) {
                let removed_ids: HashSet<NodeId> = self.map.find(id).map(|n| {
                    let mut set = HashSet::new();
                    fn collect(x: &MindNode, out: &mut HashSet<NodeId>) {
                        out.insert(x.id.clone());
                        for c in &x.children { collect(c, out); }
                        for sm in &x.summaries { collect(&sm.topic, out); }
                    }
                    collect(n, &mut set);
                    set
                }).unwrap_or_default();
                if self.map.remove_summary_by_id(id).is_some() {
                    self.map.relationships.retain(|r| !removed_ids.contains(&r.from) && !removed_ids.contains(&r.to));
                }
            } else if let Some((parent_mut, idx)) = self.map.parent_of_mut(id) {
                let removed = parent_mut.children.remove(idx);
                parent_mut.adjust_summaries_on_remove(idx);
                self.map.relationships.retain(|r| !removed.contains(&r.from) && !removed.contains(&r.to));
            }
        }
        self.selected = if self.map.is_visible(&fallback) { fallback } else { self.map.root.id.clone() };
        self.multi_selected.clear();
        true
    }

    /// Set or clear custom color on all selected nodes in one undo step.
    pub fn set_selected_color(&mut self, color: Option<String>) -> bool {
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.color != color) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.color = color.clone());
        true
    }

    /// Set or clear emoji icon on all selected nodes in one undo step.
    pub fn set_selected_icon(&mut self, icon: Option<String>) -> bool {
        let icon = icon.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.icon != icon) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.icon = icon.clone());
        true
    }

    /// Toggle `tag` across all selected nodes in one undo step (adds to all if primary lacks it, else removes from all).
    pub fn toggle_selected_tag(&mut self, tag: &str) -> bool {
        let tag = tag.trim();
        if tag.is_empty() { return false; }
        let ids = self.selected_ids();
        let add = !self.map.find(&self.selected).is_some_and(|n| n.tags.iter().any(|t| t == tag));
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| {
            if add {
                if !n.tags.iter().any(|t| t == tag) { n.tags.push(tag.to_string()); }
            } else {
                n.tags.retain(|t| t != tag);
            }
        });
        true
    }

    /// Cycle task checkbox across all selected nodes in one undo step.
    pub fn cycle_selected_todo(&mut self) -> bool {
        let Some(cur) = self.map.find(&self.selected).map(|n| n.todo) else { return false };
        let next = match cur { None => Some(false), Some(false) => Some(true), Some(true) => None };
        let ids = self.selected_ids();
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.todo = next);
        true
    }

    /// Copy the subtree rooted at `id` as an indented Markdown outline.
    pub fn copy_subtree(&self, id: &str) -> Option<String> {
        let node = self.map.find(id)?;
        Some(super::markdown::subtree_to_outline(node))
    }

    /// Copy all currently selected subtrees in visual tree order (deduplicating descendants
    /// whose ancestor is also selected) as one indented Markdown outline.
    pub fn copy_selected(&self) -> Option<String> {
        if !self.has_multi_selection() {
            return self.copy_subtree(&self.selected);
        }
        let raw = self.selected_ids();
        let top_set: HashSet<NodeId> = self.map.top_level_in_set(&raw).into_iter().collect();
        if top_set.is_empty() { return None; }
        let mut out = String::new();
        fn collect(n: &MindNode, want: &HashSet<NodeId>, out: &mut String) {
            if want.contains(&n.id) {
                out.push_str(&super::markdown::subtree_to_outline(n));
                return;
            }
            for c in &n.children { collect(c, want, out); }
            for sm in &n.summaries { collect(&sm.topic, want, out); }
        }
        collect(&self.map.root, &top_set, &mut out);
        for ft in &self.map.floating { collect(&ft.root, &top_set, &mut out); }
        (!out.is_empty()).then_some(out)
    }

    /// Paste an indented text/Markdown outline as new children under `parent_id`.
    /// Returns the IDs of the newly inserted top-level pasted nodes.
    pub fn paste_outline(&mut self, parent_id: &str, text: &str) -> Vec<NodeId> {
        if self.is_read_only() { return vec![]; }
        if self.map.find(parent_id).is_none() { return vec![]; }
        let mut next = self.map.next_numeric_id_start();
        let nodes = super::markdown::parse_outline_nodes(text, || {
            let cand = format!("n{next}");
            next += 1;
            cand
        });
        if nodes.is_empty() { return vec![]; }
        self.checkpoint();
        self.map.reveal(parent_id);
        let inserted: Vec<NodeId> = nodes.iter().map(|n| n.id.clone()).collect();
        if let Some(parent) = self.map.find_mut(parent_id) {
            parent.collapsed = false;
            parent.children.extend(nodes);
        }
        if let Some(first) = inserted.first() {
            self.selected = first.clone();
        }
        inserted
    }

    /// Case-insensitive depth-first search over all nodes (including collapsed subtrees).
    pub fn search_nodes(&self, query: &str) -> Vec<NodeId> {
        let q = query.trim().to_lowercase();
        if q.is_empty() { return vec![]; }
        fn walk(n: &MindNode, q: &str, out: &mut Vec<NodeId>) {
            let clean = super::model::strip_inline_formatting(&n.text);
            if clean.to_lowercase().contains(q)
                || n.text.to_lowercase().contains(q)
                || n.note.as_deref().is_some_and(|nt| nt.to_lowercase().contains(q))
            {
                out.push(n.id.clone());
            }
            for c in &n.children { walk(c, q, out); }
        }
        let mut out = vec![];
        walk(&self.map.root, &q, &mut out);
        for f in &self.map.floating { walk(&f.root, &q, &mut out); }
        out
    }

    /// Case-insensitive literal replacement of `query` with `replacement` inside node `id`.
    pub fn replace_in_node(&mut self, id: &str, query: &str, replacement: &str) -> bool {
        if query.is_empty() { return false; }
        let Some(cur) = self.map.find(id) else { return false };
        let Some(updated) = replace_case_insensitive(&cur.text, query, replacement) else { return false };
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.text = updated;
            return true;
        }
        false
    }

    /// Case-insensitive literal replacement across all nodes in one undoable step.
    /// Returns the number of modified nodes.
    pub fn replace_all(&mut self, query: &str, replacement: &str) -> usize {
        if query.is_empty() { return 0; }
        fn count_hits(n: &MindNode, q: &str, rep: &str) -> usize {
            let self_hit = usize::from(replace_case_insensitive(&n.text, q, rep).is_some());
            self_hit + n.children.iter().map(|c| count_hits(c, q, rep)).sum::<usize>()
        }
        let total = count_hits(&self.map.root, query, replacement)
            + self.map.floating.iter().map(|f| count_hits(&f.root, query, replacement)).sum::<usize>();
        if total == 0 { return 0; }
        self.checkpoint();
        fn apply(n: &mut MindNode, q: &str, rep: &str) {
            if let Some(next) = replace_case_insensitive(&n.text, q, rep) {
                n.text = next;
            }
            for c in &mut n.children { apply(c, q, rep); }
        }
        apply(&mut self.map.root, query, replacement);
        for f in &mut self.map.floating { apply(&mut f.root, query, replacement); }
        total
    }

    /// Expand every node with `depth < max_depth` and collapse nodes at `depth == max_depth`
    /// that have children (e.g. `max_depth = 1` shows level-1 branches collapsed).
    pub fn expand_to_depth(&mut self, max_depth: usize) -> bool {
        fn would_change(n: &MindNode, depth: usize, max_d: usize) -> bool {
            let want_collapsed = depth >= max_d && !n.children.is_empty() && depth > 0;
            if n.collapsed != want_collapsed { return true; }
            n.children.iter().any(|c| would_change(c, depth + 1, max_d))
        }
        let changed = would_change(&self.map.root, 0, max_depth)
            || self.map.floating.iter().any(|f| would_change(&f.root, 1, max_depth));
        if !changed { return false; }
        self.checkpoint();
        fn apply(n: &mut MindNode, depth: usize, max_d: usize) {
            n.collapsed = depth >= max_d && !n.children.is_empty() && depth > 0;
            for c in &mut n.children { apply(c, depth + 1, max_d); }
        }
        apply(&mut self.map.root, 0, max_depth);
        for f in &mut self.map.floating { apply(&mut f.root, 1, max_depth); }
        if !self.map.is_visible(&self.selected) {
            self.selected = self.map.root.id.clone();
            self.multi_selected.clear();
        }
        true
    }

    /// Reset manual left/right side overrides on root children so balanced MindMap layout
    /// evenly distributes primary branches across both sides.
    pub fn balance_sides(&mut self) -> bool {
        if !self.map.root.children.iter().any(|c| c.side.is_some()) { return false; }
        self.checkpoint();
        for c in &mut self.map.root.children {
            c.side = None;
        }
        true
    }

    /// Reveal any collapsed ancestors of `id` and select it. Returns true if the tree expanded.
    pub fn focus_node(&mut self, id: &str) -> bool {
        if self.map.find(id).is_none() { return false; }
        let expanded = self.map.reveal(id);
        self.selected = id.to_string();
        expanded
    }

    /// Return the set of nodes in the active branch of `id` (its ancestors, itself, and descendants),
    /// used by Focus Mode to dim unrelated branches.
    pub fn active_branch(&self, id: &str) -> std::collections::HashSet<NodeId> {
        let mut set = std::collections::HashSet::new();
        fn mark_path(n: &MindNode, target: &str, set: &mut std::collections::HashSet<NodeId>) -> bool {
            if n.id == target {
                mark_sub(n, set);
                return true;
            }
            for c in &n.children {
                if mark_path(c, target, set) {
                    set.insert(n.id.clone());
                    return true;
                }
            }
            false
        }
        fn mark_sub(n: &MindNode, set: &mut std::collections::HashSet<NodeId>) {
            set.insert(n.id.clone());
            for c in &n.children { mark_sub(c, set); }
        }
        mark_path(&self.map.root, id, &mut set);
        set
    }

    /// Cycle task checkbox state (`None` -> `Some(false)` -> `Some(true)` -> `None`).
    pub fn cycle_todo(&mut self, id: &str) -> bool {
        let Some(cur) = self.map.find(id).map(|n| n.todo) else { return false };
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.todo = match cur {
                None => Some(false),
                Some(false) => Some(true),
                Some(true) => None,
            };
            return true;
        }
        false
    }

    /// Clear task checkbox from node `id` (restore to normal node).
    pub fn clear_todo(&mut self, id: &str) -> bool {
        if self.map.find(id).is_none_or(|n| n.todo.is_none()) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.todo = None;
            return true;
        }
        false
    }

    /// Toggle an existing checkbox between checked and unchecked (when clicking the checkbox).
    pub fn toggle_todo_checked(&mut self, id: &str) -> bool {
        let Some(Some(done)) = self.map.find(id).map(|n| n.todo) else { return false };
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.todo = Some(!done);
            return true;
        }
        false
    }

    /// Toggle the `todo_ordinal`-th Markdown task checkbox inside a Knowledge Card's body (`node.note`)
    /// directly from canvas browse mode, preserving all formatting in a single undoable step.
    pub fn toggle_card_body_todo(&mut self, id: &str, todo_ordinal: usize) -> bool {
        fn toggle_in(blocks: &mut [crate::model::Block], cur: &mut usize, target: usize) -> bool {
            for b in blocks {
                if let crate::model::BlockKind::Todo { done } = &mut b.kind {
                    if *cur == target {
                        *done = !*done;
                        return true;
                    }
                    *cur += 1;
                }
                if toggle_in(&mut b.children, cur, target) {
                    return true;
                }
            }
            false
        }
        let Some(node) = self.map.find(id) else { return false };
        let mut doc = super::outline::card_node_to_doc(node);
        let mut cur = 0usize;
        if !toggle_in(&mut doc.blocks, &mut cur, todo_ordinal) {
            return false;
        }
        let (_, next_note) = super::outline::doc_to_card_node_fields(&doc);
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.note = next_note;
            return true;
        }
        false
    }

    /// Toggle whether an inline cloze blank `(id, idx)` is bookmarked as weak / unmastered.
    pub fn toggle_weak_cloze(&mut self, id: &str, idx: usize) -> bool {
        self.map.toggle_weak_cloze(id, idx)
    }

    /// Set or clear a node's note. Empty/whitespace notes are cleared to `None`.
    pub fn set_note(&mut self, id: &str, note: Option<String>) -> bool {
        if self.is_read_only() { return false; }
        let normalized = note.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.find(id).is_none_or(|n| n.note == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.note = normalized;
            return true;
        }
        false
    }

    /// Update a study card's title (`text`) and Markdown body (`note`) together from
    /// the native Markdown editor drawer. When `coalesce` is `true`, updates in place
    /// without pushing another undo snapshot so one `⌘Z` reverts the whole drawer session.
    pub fn set_card_fields(&mut self, id: &str, text: String, note: Option<String>, coalesce: bool) -> bool {
        let normalized_note = note
            .map(|s| s.trim_end().to_string())
            .filter(|s| !s.trim().is_empty());
        if self.map.find(id).is_none_or(|n| n.text == text && n.note == normalized_note) {
            return false;
        }
        if !coalesce {
            self.checkpoint();
        }
        if let Some(n) = self.map.find_mut(id) {
            n.text = text;
            n.note = normalized_note;
            return true;
        }
        false
    }

    /// Expand every collapsed node in the mind map.
    pub fn expand_all(&mut self) -> bool {
        fn has_collapsed(n: &MindNode) -> bool {
            n.collapsed || n.children.iter().any(has_collapsed)
        }
        fn clear(n: &mut MindNode) {
            n.collapsed = false;
            for c in &mut n.children { clear(c); }
        }
        if !has_collapsed(&self.map.root) { return false; }
        self.checkpoint();
        clear(&mut self.map.root);
        true
    }

    /// Collapse all depth-1 branches that have children.
    pub fn collapse_branches(&mut self) -> bool {
        let any_open = self.map.root.children.iter().any(|c| !c.children.is_empty() && !c.collapsed);
        if !any_open { return false; }
        self.checkpoint();
        for c in &mut self.map.root.children {
            if !c.children.is_empty() { c.collapsed = true; }
        }
        if !self.map.is_visible(&self.selected) {
            self.selected = self.map.root.id.clone();
        }
        true
    }

    /// Add a cross-branch relationship between two distinct existing nodes.
    pub fn add_relationship(&mut self, from: &str, to: &str, label: Option<String>) -> Option<String> {
        if from == to || self.map.find(from).is_none() || self.map.find(to).is_none() { return None; }
        if self.map.relationships.iter().any(|r| (r.from == from && r.to == to) || (r.from == to && r.to == from)) {
            return None;
        }
        self.checkpoint();
        let mut n = self.map.relationships.len() + 1;
        let id = loop {
            let cand = format!("r{n}");
            if !self.map.relationships.iter().any(|r| r.id == cand) { break cand; }
            n += 1;
        };
        let label = label.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        self.map.relationships.push(Relationship::new(id.clone(), from, to, label));
        Some(id)
    }

    /// Whether `node_id` participates in any cross-branch relationship.
    pub fn has_relationships(&self, node_id: &str) -> bool {
        self.map.relationships.iter().any(|r| r.from == node_id || r.to == node_id)
    }

    /// Remove all cross-branch relationships connected to `node_id`.
    pub fn remove_relationships_of(&mut self, node_id: &str) -> bool {
        if !self.has_relationships(node_id) { return false; }
        self.checkpoint();
        self.map.relationships.retain(|r| r.from != node_id && r.to != node_id);
        true
    }

    /// Set or clear the label on relationship `rel_id`.
    pub fn set_relationship_label(&mut self, rel_id: &str, label: Option<String>) -> bool {
        let normalized = label.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.relationships.iter().find(|r| r.id == rel_id).is_none_or(|r| r.label == normalized) {
            return false;
        }
        self.checkpoint();
        if let Some(r) = self.map.relationships.iter_mut().find(|r| r.id == rel_id) {
            r.label = normalized;
            return true;
        }
        false
    }

    /// Delete a single cross-branch relationship by its `rel_id`.
    pub fn remove_relationship(&mut self, rel_id: &str) -> bool {
        let Some(pos) = self.map.relationships.iter().position(|r| r.id == rel_id) else { return false };
        self.checkpoint();
        self.map.relationships.remove(pos);
        true
    }

    /// Set or clear a hyperlink URL on node `id`.
    pub fn set_link(&mut self, id: &str, url: Option<String>) -> bool {
        if self.is_read_only() { return false; }
        let normalized = url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.find(id).is_none_or(|n| n.link == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.link = normalized; return true; }
        false
    }

    /// Set or clear priority badge (`1`, `2`, `3`) on all selected nodes.
    pub fn set_selected_priority(&mut self, priority: Option<u8>) -> bool {
        let p = priority.filter(|&v| (1..=3).contains(&v));
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.priority != p) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.priority = p);
        true
    }

    /// Set or clear an embedded image on node `id`.
    pub fn set_node_image(&mut self, id: &str, image: Option<NodeImage>) -> bool {
        if self.map.find(id).is_none_or(|n| n.image == image) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.image = image; return true; }
        false
    }

    /// Set or clear visual shape (`Rounded`, `Pill`, `Underline`, `Card`) on all selected nodes.
    pub fn set_selected_shape(&mut self, shape: Option<NodeShape>) -> bool {
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.shape != shape) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.shape = shape);
        true
    }

    /// Set or clear visual shape on a single node `id`.
    pub fn set_node_shape(&mut self, id: &str, shape: Option<NodeShape>) -> bool {
        if self.map.find(id).is_none_or(|n| n.shape == shape) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.shape = shape; return true; }
        false
    }

    /// Toggle bold text override across all selected nodes.
    pub fn toggle_selected_bold(&mut self) -> bool {
        let default_bold = self.map.depth_of(&self.selected).map(super::layout::node_metrics).is_some_and(|m| m.bold);
        let Some(cur) = self.map.find(&self.selected).map(|n| n.bold.unwrap_or(default_bold)) else { return false };
        let next = Some(!cur);
        let ids = self.selected_ids();
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.bold = next);
        true
    }

    /// Update or clear the label on node `id`'s boundary.
    pub fn set_boundary_label(&mut self, id: &str, label: Option<String>) -> bool {
        let normalized = label.map(|s| s.trim().to_string());
        if self.map.find(id).is_none_or(|n| n.boundary == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.boundary = normalized; return true; }
        false
    }

    /// Copy visual style from node `id` for the style brush (`⌥⌘C`).
    pub fn copy_style(&self, id: &str) -> Option<CopiedStyle> {
        let n = self.map.find(id)?;
        Some(CopiedStyle {
            color: n.color.clone(),
            fill_color: n.fill_color.clone(),
            text_color: n.text_color.clone(),
            icon: n.icon.clone(),
            shape: n.shape,
            bold: n.bold,
            italic: n.italic,
            strikethrough: n.strikethrough,
            font_size: n.font_size,
            priority: n.priority,
        })
    }

    /// Paste a copied visual style onto all selected nodes (`⌥⌘V`).
    pub fn paste_style(&mut self, style: &CopiedStyle) -> bool {
        let ids = self.selected_ids();
        if ids.is_empty() { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| {
            n.color = style.color.clone();
            n.fill_color = style.fill_color.clone();
            n.text_color = style.text_color.clone();
            n.icon = style.icon.clone();
            n.shape = style.shape;
            n.bold = style.bold;
            n.italic = style.italic;
            n.strikethrough = style.strikethrough;
            n.font_size = style.font_size;
            n.priority = style.priority;
        });
        true
    }

    /// Create a new independent floating topic at scene `(x, y)`.
    pub fn add_floating(&mut self, text: &str, x: f32, y: f32) -> NodeId {
        self.checkpoint();
        let id = self.map.next_id();
        self.map.floating.push(FloatingTopic { root: MindNode::new(id.clone(), text), x, y });
        self.selected = id.clone();
        self.multi_selected.clear();
        id
    }

    /// Move an existing floating topic's root to scene `(x, y)`.
    pub fn move_floating(&mut self, id: &str, x: f32, y: f32) -> bool {
        let Some(pos) = self.map.floating.iter().position(|f| f.root.id == id) else { return false };
        self.checkpoint();
        self.map.floating[pos].x = x;
        self.map.floating[pos].y = y;
        true
    }

    /// Replace the entire map (e.g. after importing `.xmind` or `.opml`) in one undoable step.
    pub fn replace_map(&mut self, map: MindMap) {
        self.checkpoint();
        self.selected = map.root.id.clone();
        self.multi_selected.clear();
        self.map = map;
    }

    /// Insert an imported subtree (`MindNode`) as a child of `parent_id`, assigning collision-free IDs.
    pub fn insert_subtree(&mut self, parent_id: &str, mut subtree: MindNode) -> Option<NodeId> {
        self.map.find(parent_id)?;
        let mut next = self.map.next_numeric_id_start();
        fn reid(n: &mut MindNode, next: &mut u64) {
            n.id = format!("n{}", *next);
            *next += 1;
            for c in &mut n.children { reid(c, next); }
            for sm in &mut n.summaries { reid(&mut sm.topic, next); }
        }
        reid(&mut subtree, &mut next);
        let inserted_id = subtree.id.clone();
        self.checkpoint();
        if let Some(p) = self.map.find_mut(parent_id) {
            p.collapsed = false;
            p.children.push(subtree);
        }
        self.selected = inserted_id.clone();
        self.multi_selected.clear();
        Some(inserted_id)
    }

    /// Change the map-wide automatic node numbering format (`None`, `Number`, `Decimal`, `LowerAlpha`, `Alpha`, `Chinese`).
    pub fn set_numbering(&mut self, kind: super::model::NumberingKind) -> bool {
        if self.map.numbering == kind { return false; }
        self.checkpoint();
        self.map.numbering = kind;
        true
    }

    /// Toggle the explicit cloze (blank) mark on all selected non-root nodes.
    pub fn toggle_selected_cloze(&mut self) -> bool {
        let ids: Vec<NodeId> = self.selected_ids().into_iter().filter(|id| !self.map.is_root(id)).collect();
        if ids.is_empty() { return false; }
        let target = !self.map.find(&ids[0]).is_some_and(|n| n.cloze);
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.cloze = target);
        true
    }

    /// Clear all explicit cloze marks across the map.
    pub fn clear_all_cloze(&mut self) -> bool {
        if !self.map.has_cloze_marks() { return false; }
        fn clear(n: &mut MindNode) {
            n.cloze = false;
            for c in &mut n.children { clear(c); }
        }
        self.checkpoint();
        clear(&mut self.map.root);
        for f in &mut self.map.floating { clear(&mut f.root); }
        true
    }

    // ---- Typography, fill/text colors, canvas style, callouts, branch numbering, resize & relationship styles ----

    pub fn set_selected_fill_color(&mut self, color: Option<String>) -> bool {
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.fill_color != color) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.fill_color = color.clone());
        true
    }

    pub fn set_selected_text_color(&mut self, color: Option<String>) -> bool {
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.text_color != color) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.text_color = color.clone());
        true
    }

    pub fn toggle_selected_italic(&mut self) -> bool {
        let Some(cur) = self.map.find(&self.selected).map(|n| n.italic) else { return false };
        let next = !cur;
        let ids = self.selected_ids();
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.italic = next);
        true
    }

    pub fn toggle_selected_strikethrough(&mut self) -> bool {
        let Some(cur) = self.map.find(&self.selected).map(|n| n.strikethrough) else { return false };
        let next = !cur;
        let ids = self.selected_ids();
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.strikethrough = next);
        true
    }

    pub fn set_selected_font_size(&mut self, sz: Option<super::model::FontSize>) -> bool {
        let normalized = sz.filter(|&s| s != super::model::FontSize::Normal);
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.font_size != normalized) { return false; }
        self.checkpoint();
        self.map.visit_in_set_mut(&ids, |n| n.font_size = normalized);
        true
    }

    pub fn set_canvas_bg(&mut self, bg: super::model::CanvasBg) -> bool {
        if self.map.canvas_bg == bg { return false; }
        self.checkpoint();
        self.map.canvas_bg = bg;
        true
    }

    pub fn set_grid_style(&mut self, grid: super::model::GridStyle) -> bool {
        if self.map.grid_style == grid { return false; }
        self.checkpoint();
        self.map.grid_style = grid;
        true
    }

    pub fn set_show_notes(&mut self, show: bool) -> bool {
        if self.map.show_notes == show { return false; }
        self.checkpoint();
        self.map.show_notes = show;
        true
    }

    pub fn toggle_show_notes(&mut self) -> bool {
        let next = !self.map.show_notes;
        self.set_show_notes(next)
    }

    pub fn set_hide_completed(&mut self, hide: bool) -> bool {
        if self.map.hide_completed == hide { return false; }
        self.checkpoint();
        self.map.hide_completed = hide;
        true
    }

    pub fn toggle_hide_completed(&mut self) -> bool {
        let next = !self.map.hide_completed;
        self.set_hide_completed(next)
    }

    pub fn set_image_display(&mut self, mode: super::model::ImageDisplayMode) -> bool {
        if self.map.image_display == mode { return false; }
        self.checkpoint();
        self.map.image_display = mode;
        true
    }

    pub fn set_callout(&mut self, id: &str, text: Option<String>) -> bool {
        let normalized = text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.find(id).is_none_or(|n| n.callout == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.callout = normalized; return true; }
        false
    }

    pub fn set_branch_numbering(&mut self, id: &str, kind: Option<super::model::NumberingKind>) -> bool {
        if self.map.find(id).is_none_or(|n| n.numbering == kind) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.numbering = kind;
            return true;
        }
        false
    }

    /// Set a single node's numbering override (`Auto` = continue, `Restart` = restart at 1, `Off` = suppress).
    /// When enabling numbering (`Auto` or `Restart`) on a branch where no numbering format is active yet,
    /// activates `NumberingKind::Number` on the parent while keeping other siblings unnumbered (`Off`).
    pub fn set_node_numbering_mode(&mut self, id: &str, mode: super::model::NodeNumberingMode) -> bool {
        if self.map.is_root(id) || self.map.is_floating_root(id) || self.map.is_summary_root(id) {
            return false;
        }
        let eff = self.map.effective_numbering_kind_for(id);
        let Some((cur_mode, has_custom)) = self.map.find(id).map(|n| {
            (n.number_mode, n.number_kind.is_some() || n.number_start.is_some() || n.number_prefix.is_some())
        }) else {
            return false;
        };
        if eff == super::model::NumberingKind::None {
            if mode == super::model::NodeNumberingMode::Off {
                if cur_mode == mode && !has_custom { return false; }
                self.checkpoint();
                if let Some(n) = self.map.find_mut(id) {
                    n.number_mode = mode;
                    n.number_kind = None;
                    n.number_start = None;
                    n.number_prefix = None;
                    return true;
                }
                return false;
            }
            // Activate `Number` on parent so this node immediately gets numbered without unexpectedly numbering peers
            self.checkpoint();
            if let Some((parent, idx)) = self.map.parent_of_mut(id) {
                parent.numbering = Some(super::model::NumberingKind::Number);
                for (i, ch) in parent.children.iter_mut().enumerate() {
                    if i == idx {
                        ch.number_mode = mode;
                        ch.number_kind = None;
                        ch.number_start = None;
                        ch.number_prefix = None;
                    } else {
                        ch.number_mode = super::model::NodeNumberingMode::Off;
                    }
                }
                return true;
            }
            return false;
        }
        if cur_mode == mode && !has_custom {
            return false;
        }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.number_mode = mode;
            n.number_start = None;
            if mode == super::model::NodeNumberingMode::Off {
                n.number_kind = None;
                n.number_prefix = None;
            }
            return true;
        }
        false
    }

    /// Batch-apply a numbering format (`1.`, `1.1`, `a.`, `A.`, `一.`) or remove numbering (`None`)
    /// across all currently selected non-root nodes in a single undo step.
    /// Groups selected nodes by parent in tree order so sibling sequences stay continuous and
    /// unselected siblings / descendants are preserved untouched.
    pub fn set_selected_numbering(&mut self, kind: super::model::NumberingKind) -> bool {
        use super::model::{NodeNumberingMode, NumberingKind};
        let eligible: Vec<NodeId> = self.selected_ids().into_iter()
            .filter(|id| !self.map.is_root(id) && !self.map.is_floating_root(id) && !self.map.is_summary_root(id))
            .collect();
        if eligible.is_empty() {
            return false;
        }
        let snap = Snapshot { map: self.map.clone(), selected: self.selected.clone() };
        if kind == NumberingKind::None {
            for id in &eligible {
                if let Some(n) = self.map.find_mut(id) {
                    n.number_mode = NodeNumberingMode::Off;
                    n.number_kind = None;
                    n.number_start = None;
                    n.number_prefix = None;
                }
            }
            if self.map == snap.map { return false; }
            if self.undo.len() >= MAX_HISTORY { self.undo.pop_front(); }
            self.undo.push_back(snap);
            self.redo.clear();
            return true;
        }

        let sel_set: HashSet<NodeId> = eligible.iter().cloned().collect();
        let mut by_parent: std::collections::HashMap<NodeId, (usize, Vec<usize>)> = std::collections::HashMap::new();
        for id in &eligible {
            if let Some((parent, idx)) = self.map.parent_of(id) {
                let depth = self.map.depth_of(&parent.id).unwrap_or(0);
                by_parent.entry(parent.id.clone()).or_insert_with(|| (depth, Vec::new())).1.push(idx);
            }
        }
        let mut groups: Vec<(NodeId, usize, Vec<usize>)> = by_parent
            .into_iter()
            .map(|(pid, (d, mut idxs))| {
                idxs.sort_unstable();
                idxs.dedup();
                (pid, d, idxs)
            })
            .collect();
        // Process shallowest parents first so multi-level selections inherit cleanly top-down.
        groups.sort_by_key(|(_, d, _)| *d);

        for (pid, _, sel_indices) in groups {
            let Some(first_id) = self.map.find(&pid).and_then(|p| p.children.get(sel_indices[0])).map(|c| c.id.clone()) else {
                continue;
            };
            let eff = self.map.effective_numbering_kind_for(&first_id);
            let sel_idx_set: HashSet<usize> = sel_indices.iter().copied().collect();
            let Some(parent) = self.map.find_mut(&pid) else { continue };

            let other_numbered = eff != NumberingKind::None
                && parent.children.iter().enumerate().any(|(i, c)| !sel_idx_set.contains(&i) && c.number_mode != NodeNumberingMode::Off);

            if eff == NumberingKind::None || !other_numbered {
                let was_unnumbered = eff == NumberingKind::None;
                parent.numbering = Some(kind);
                for (i, ch) in parent.children.iter_mut().enumerate() {
                    if sel_idx_set.contains(&i) {
                        ch.number_mode = NodeNumberingMode::Auto;
                        ch.number_kind = None;
                        ch.number_start = None;
                        ch.number_prefix = None;
                        // Keep unselected grandchildren unnumbered when activating a brand-new numbering branch.
                        if was_unnumbered
                            && !ch.children.is_empty()
                            && ch.numbering.is_none()
                            && !ch.children.iter().any(|gc| sel_set.contains(&gc.id))
                        {
                            ch.numbering = Some(NumberingKind::None);
                        }
                    } else {
                        ch.number_mode = NodeNumberingMode::Off;
                        if was_unnumbered
                            && !ch.children.is_empty()
                            && ch.numbering.is_none()
                            && !ch.children.iter().any(|gc| sel_set.contains(&gc.id))
                        {
                            ch.numbering = Some(NumberingKind::None);
                        }
                    }
                }
            } else {
                // Compute effective kind just before each sibling in the original order so
                // unselected siblings after our selection keep their original format.
                let mut kind_before = vec![eff; parent.children.len()];
                let mut running = eff;
                for (i, ch) in parent.children.iter().enumerate() {
                    kind_before[i] = running;
                    if ch.number_mode != NodeNumberingMode::Off
                        && let Some(k) = ch.number_kind
                    {
                        running = k;
                    }
                }
                let first_i = sel_indices[0];
                let prev_kind = kind_before[first_i];
                for (pos, &idx) in sel_indices.iter().enumerate() {
                    if let Some(ch) = parent.children.get_mut(idx) {
                        ch.number_start = None;
                        ch.number_prefix = None;
                        if pos == 0 {
                            let same = kind == prev_kind;
                            ch.number_kind = if same { None } else { Some(kind) };
                            ch.number_mode = if same { NodeNumberingMode::Auto } else { NodeNumberingMode::Restart };
                        } else {
                            ch.number_kind = None;
                            ch.number_mode = NodeNumberingMode::Auto;
                        }
                    }
                }
                // Preserve the original format of the first unselected numbered sibling after `last_i`.
                let last_i = *sel_indices.last().unwrap();
                for i in (last_i + 1)..parent.children.len() {
                    if sel_idx_set.contains(&i) { continue; }
                    let ch = &mut parent.children[i];
                    if ch.number_mode != NodeNumberingMode::Off {
                        if ch.number_kind.is_none() && kind_before[i] != kind {
                            ch.number_kind = Some(kind_before[i]);
                        }
                        break;
                    }
                }
            }
        }

        if self.map == snap.map { return false; }
        if self.undo.len() >= MAX_HISTORY { self.undo.pop_front(); }
        self.undo.push_back(snap);
        self.redo.clear();
        true
    }

    /// Batch-set numbering mode (`Auto` = continue, `Restart` = restart sequence from 1 at the first
    /// selected sibling under each parent and auto-continue the rest, `Off` = remove) across all
    /// selected non-root nodes in a single undo step.
    pub fn set_selected_numbering_mode(&mut self, mode: super::model::NodeNumberingMode) -> bool {
        use super::model::{NodeNumberingMode, NumberingKind};
        if mode == NodeNumberingMode::Off {
            return self.set_selected_numbering(NumberingKind::None);
        }
        let eligible: Vec<NodeId> = self.selected_ids().into_iter()
            .filter(|id| !self.map.is_root(id) && !self.map.is_floating_root(id) && !self.map.is_summary_root(id))
            .collect();
        if eligible.is_empty() {
            return false;
        }
        if eligible.len() == 1 {
            return self.set_node_numbering_mode(&eligible[0], mode);
        }
        let snap = Snapshot { map: self.map.clone(), selected: self.selected.clone() };
        let sel_set: HashSet<NodeId> = eligible.iter().cloned().collect();
        let mut by_parent: std::collections::HashMap<NodeId, (usize, Vec<usize>)> = std::collections::HashMap::new();
        for id in &eligible {
            if let Some((parent, idx)) = self.map.parent_of(id) {
                let depth = self.map.depth_of(&parent.id).unwrap_or(0);
                by_parent.entry(parent.id.clone()).or_insert_with(|| (depth, Vec::new())).1.push(idx);
            }
        }
        let mut groups: Vec<(NodeId, usize, Vec<usize>)> = by_parent
            .into_iter()
            .map(|(pid, (d, mut idxs))| {
                idxs.sort_unstable();
                idxs.dedup();
                (pid, d, idxs)
            })
            .collect();
        groups.sort_by_key(|(_, d, _)| *d);

        for (pid, _, sel_indices) in groups {
            let Some(first_id) = self.map.find(&pid).and_then(|p| p.children.get(sel_indices[0])).map(|c| c.id.clone()) else {
                continue;
            };
            let eff = self.map.effective_numbering_kind_for(&first_id);
            let sel_idx_set: HashSet<usize> = sel_indices.iter().copied().collect();
            let Some(parent) = self.map.find_mut(&pid) else { continue };
            if eff == NumberingKind::None {
                parent.numbering = Some(NumberingKind::Number);
                for (i, ch) in parent.children.iter_mut().enumerate() {
                    if sel_idx_set.contains(&i) {
                        ch.number_mode = if i == sel_indices[0] { mode } else { NodeNumberingMode::Auto };
                        ch.number_kind = None;
                        ch.number_start = None;
                        ch.number_prefix = None;
                    } else {
                        ch.number_mode = NodeNumberingMode::Off;
                    }
                    if !ch.children.is_empty()
                        && ch.numbering.is_none()
                        && !ch.children.iter().any(|gc| sel_set.contains(&gc.id))
                    {
                        ch.numbering = Some(NumberingKind::None);
                    }
                }
            } else {
                for (pos, &idx) in sel_indices.iter().enumerate() {
                    if let Some(ch) = parent.children.get_mut(idx) {
                        ch.number_mode = if pos == 0 { mode } else { NodeNumberingMode::Auto };
                        ch.number_start = None;
                    }
                }
            }
        }

        if self.map == snap.map { return false; }
        if self.undo.len() >= MAX_HISTORY { self.undo.pop_front(); }
        self.undo.push_back(snap);
        self.redo.clear();
        true
    }

    /// Auto-trigger node numbering when the user types a leading marker:
    /// `"1. "`, `"1.1 "`, `"1.1.1 "`, `"1.1.1.1 "`, `"a. "`, `"一. "`, `"A. "` (and arbitrary starting values).
    /// Honors the exact format, prefix, and starting counter typed by the user; subsequent siblings auto-continue.
    pub fn trigger_node_numbering(&mut self, id: &str, trigger: &NumberingTrigger) -> bool {
        use super::model::{NodeNumberingMode, NumberingKind};
        if self.map.is_root(id) || self.map.is_floating_root(id) || self.map.is_summary_root(id) {
            return false;
        }
        let Some((parent_id, other_numbered)) = self.map.parent_of(id).map(|(p, idx)| {
            let other = p.children.iter().enumerate()
                .any(|(i, c)| i != idx && c.number_mode != NodeNumberingMode::Off);
            (p.id.clone(), other)
        }) else {
            return false;
        };
        let eff = self.map.effective_numbering_kind_for(id);
        let live_parent_path = self.map.numbering_path_of(&parent_id);
        let (expected_kind, expected_prefix, expected_seq) = self
            .map
            .expected_auto_slot(id)
            .unwrap_or((eff, live_parent_path.clone(), 1));

        // First numbered sibling at this level (or no active numbering yet): activate `trigger.kind` on parent
        if eff == NumberingKind::None || !other_numbered {
            let number_start = (trigger.start_index > 1).then_some(trigger.start_index);
            let number_prefix = if trigger.kind == NumberingKind::Decimal && trigger.decimal_prefix != live_parent_path {
                Some(trigger.decimal_prefix.clone())
            } else {
                None
            };
            self.checkpoint();
            if let Some((parent, idx)) = self.map.parent_of_mut(id) {
                parent.numbering = Some(trigger.kind);
                for (i, ch) in parent.children.iter_mut().enumerate() {
                    if i == idx {
                        ch.number_mode = NodeNumberingMode::Auto;
                        ch.number_kind = None;
                        ch.number_start = number_start;
                        ch.number_prefix = number_prefix.clone();
                    } else {
                        ch.number_mode = NodeNumberingMode::Off;
                    }
                }
                return true;
            }
            return false;
        }

        // Branch already has numbered peers: honor the exact kind (`1.`, `1.1..`, `a.`, `A.`, `一.`),
        // decimal prefix, and starting counter typed by the user without altering earlier peers.
        let same_kind = trigger.kind == expected_kind;
        let number_kind = if same_kind { None } else { Some(trigger.kind) };
        let number_prefix = if trigger.kind == NumberingKind::Decimal {
            let base_ref = if same_kind { &expected_prefix } else { &live_parent_path };
            if trigger.decimal_prefix != *base_ref {
                Some(trigger.decimal_prefix.clone())
            } else {
                None
            }
        } else {
            None
        };
        let (target_mode, number_start) = if same_kind && trigger.start_index == expected_seq {
            (NodeNumberingMode::Auto, None)
        } else if trigger.start_index == 1 {
            (NodeNumberingMode::Restart, None)
        } else {
            (NodeNumberingMode::Auto, Some(trigger.start_index))
        };
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.number_mode = target_mode;
            n.number_kind = number_kind;
            n.number_start = number_start;
            n.number_prefix = number_prefix;
            return true;
        }
        false
    }

    /// Set the map-wide default maximum wrap width (px) for nodes without an individual `max_width`.
    /// `None` (or `Some(DEFAULT_NODE_MAX_WIDTH)`) resets to the built-in default (280px).
    pub fn set_default_node_width(&mut self, width: Option<u16>) -> bool {
        let clamped = width
            .map(|w| w.clamp(120, 960))
            .filter(|&w| w != super::layout::DEFAULT_NODE_MAX_WIDTH);
        if self.map.default_node_width == clamped { return false; }
        self.checkpoint();
        self.map.default_node_width = clamped;
        true
    }

    pub fn set_node_max_width(&mut self, id: &str, width: Option<u16>) -> bool {
        let clamped = width.map(|w| w.clamp(100, 960));
        if self.map.find(id).is_none_or(|n| n.max_width == clamped) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.max_width = clamped; return true; }
        false
    }

    pub fn set_selected_max_width(&mut self, width: Option<u16>) -> bool {
        let clamped = width.map(|w| w.clamp(100, 960));
        let ids = self.selected_ids();
        if !self.map.any_in_set(&ids, |n| n.max_width != clamped) {
            return false;
        }
        self.checkpoint();
        let mut changed = false;
        self.map.visit_in_set_mut(&ids, |n| {
            if n.max_width != clamped {
                n.max_width = clamped;
                changed = true;
            }
        });
        changed
    }

    pub fn set_node_image_scale(&mut self, id: &str, scale_pct: u16) -> bool {
        let clamped = scale_pct.clamp(40, 220);
        let next = (clamped != 100).then_some(clamped);
        if self.map.find(id).and_then(|n| n.image.as_ref()).is_none_or(|im| im.scale_pct == next) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) && let Some(im) = &mut n.image {
            im.scale_pct = next;
            return true;
        }
        false
    }

    pub fn toggle_relationship_dashed(&mut self, rel_id: &str) -> bool {
        if !self.map.relationships.iter().any(|r| r.id == rel_id) { return false; }
        self.checkpoint();
        if let Some(r) = self.map.relationships.iter_mut().find(|r| r.id == rel_id) {
            r.dashed = !r.dashed;
            return true;
        }
        false
    }

    pub fn toggle_relationship_bidirectional(&mut self, rel_id: &str) -> bool {
        if !self.map.relationships.iter().any(|r| r.id == rel_id) { return false; }
        self.checkpoint();
        if let Some(r) = self.map.relationships.iter_mut().find(|r| r.id == rel_id) {
            r.bidirectional = !r.bidirectional;
            return true;
        }
        false
    }

    pub fn set_relationship_color(&mut self, rel_id: &str, color: Option<String>) -> bool {
        if self.map.relationships.iter().find(|r| r.id == rel_id).is_none_or(|r| r.color == color) { return false; }
        self.checkpoint();
        if let Some(r) = self.map.relationships.iter_mut().find(|r| r.id == rel_id) {
            r.color = color;
            return true;
        }
        false
    }

    pub fn set_relationship_ctrl_offset(&mut self, rel_id: &str, offset: Option<[f32; 2]>) -> bool {
        if !self.map.relationships.iter().any(|r| r.id == rel_id) { return false; }
        self.checkpoint();
        if let Some(r) = self.map.relationships.iter_mut().find(|r| r.id == rel_id) {
            r.ctrl_offset = offset;
            return true;
        }
        false
    }

    // ---- Embedded node tables ----

    pub fn set_node_table(&mut self, id: &str, table: Option<super::model::NodeTable>) -> bool {
        let normalized = table.map(|mut t| { t.normalize(); t });
        if self.map.find(id).is_none_or(|n| n.table == normalized) { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) { n.table = normalized; return true; }
        false
    }

    pub fn insert_default_table(&mut self, id: &str, rows: usize, cols: usize) -> bool {
        if self.map.find(id).is_none() { return false; }
        let mut t = super::model::NodeTable::new(rows, cols);
        for c in 0..t.ncols() {
            t.rows[0][c].text = format!("列 {}", c + 1);
        }
        self.set_node_table(id, Some(t))
    }

    pub fn set_table_cell(&mut self, id: &str, row: usize, col: usize, text: String) -> bool {
        let changed = self.map.find(id)
            .and_then(|n| n.table.as_ref())
            .is_some_and(|t| row < t.nrows() && col < t.ncols() && t.cell(row, col) != text);
        if !changed { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.set_cell(row, col, text);
        }
        false
    }

    pub fn insert_table_row_at(&mut self, id: &str, at: usize) -> bool {
        if self.map.find(id).and_then(|n| n.table.as_ref()).is_none() { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            t.insert_row(at);
            return true;
        }
        false
    }

    pub fn add_table_row(&mut self, id: &str, after_row: Option<usize>) -> bool {
        let Some(nrows) = self.map.find(id).and_then(|n| n.table.as_ref()).map(|t| t.nrows()) else { return false };
        let at = after_row.map_or(nrows, |r| (r + 1).min(nrows));
        self.insert_table_row_at(id, at)
    }

    pub fn remove_table_row(&mut self, id: &str, row: usize) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).is_some_and(|t| t.nrows() > 1 && row < t.nrows());
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.remove_row(row);
        }
        false
    }

    pub fn insert_table_col_at(&mut self, id: &str, at: usize) -> bool {
        if self.map.find(id).and_then(|n| n.table.as_ref()).is_none() { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            t.insert_col(at);
            return true;
        }
        false
    }

    pub fn add_table_col(&mut self, id: &str, after_col: Option<usize>) -> bool {
        let Some(ncols) = self.map.find(id).and_then(|n| n.table.as_ref()).map(|t| t.ncols()) else { return false };
        let at = after_col.map_or(ncols, |c| (c + 1).min(ncols));
        self.insert_table_col_at(id, at)
    }

    pub fn remove_table_col(&mut self, id: &str, col: usize) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).is_some_and(|t| t.ncols() > 1 && col < t.ncols());
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.remove_col(col);
        }
        false
    }

    pub fn move_table_row(&mut self, id: &str, row: usize, delta: isize) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).is_some_and(|t| t.can_move_row(row, delta));
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.move_row(row, delta);
        }
        false
    }

    pub fn move_table_col(&mut self, id: &str, col: usize, delta: isize) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).is_some_and(|t| t.can_move_col(col, delta));
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.move_col(col, delta);
        }
        false
    }

    pub fn merge_table_cells(&mut self, id: &str, a: (usize, usize), b: (usize, usize)) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).is_some_and(|t| t.can_merge(a, b));
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.merge(a, b);
        }
        false
    }

    pub fn unmerge_table_cell(&mut self, id: &str, row: usize, col: usize) -> bool {
        let ok = self.map.find(id).and_then(|n| n.table.as_ref()).and_then(|t| t.cell_ref(row, col)).is_some_and(|c| c.is_merged());
        if !ok { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.unmerge(row, col);
        }
        false
    }

    pub fn toggle_table_header(&mut self, id: &str) -> bool {
        if self.map.find(id).and_then(|n| n.table.as_ref()).is_none() { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            t.header_row = !t.header_row;
            return true;
        }
        false
    }

    pub fn toggle_table_header_col(&mut self, id: &str) -> bool {
        if self.map.find(id).and_then(|n| n.table.as_ref()).is_none() { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            t.header_col = !t.header_col;
            return true;
        }
        false
    }

    pub fn cycle_table_col_align(&mut self, id: &str, col: usize) -> bool {
        let Some(next) = self.map.find(id).and_then(|n| n.table.as_ref()).and_then(|t| (col < t.ncols()).then(|| t.align_of(col).next())) else { return false };
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.set_align(col, next);
        }
        false
    }

    pub fn set_table_cells_bg(&mut self, id: &str, a: (usize, usize), b: (usize, usize), bg: Option<String>) -> bool {
        let Some(tbl) = self.map.find(id).and_then(|n| n.table.as_ref()) else { return false };
        let (r0, c0, r1, c1) = tbl.expand(a, b);
        let would_change = tbl.visible_cells_in(r0, c0, r1, c1).into_iter().any(|(r, c)| tbl.rows[r][c].bg != bg);
        if !would_change { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.set_cells_bg(a, b, bg);
        }
        false
    }

    pub fn cycle_table_cells_valign(&mut self, id: &str, a: (usize, usize), b: (usize, usize)) -> bool {
        let Some(cur) = self.map.find(id).and_then(|n| n.table.as_ref()).and_then(|t| t.cell_ref(a.0, a.1)).map(|c| c.valign.unwrap_or_default()) else { return false };
        let next = cur.next();
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.set_cells_valign(a, b, Some(next));
        }
        false
    }

    pub fn set_table_col_width(&mut self, id: &str, col: usize, width: Option<u16>) -> bool {
        let Some(tbl) = self.map.find(id).and_then(|n| n.table.as_ref()) else { return false };
        if col >= tbl.ncols() { return false; }
        let val = width.map(|w| w.clamp(50, 420)).unwrap_or(0);
        if tbl.col_widths.get(col).copied().unwrap_or(0) == val { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.set_col_width(col, width);
        }
        false
    }

    pub fn clear_table_cells(&mut self, id: &str, a: (usize, usize), b: (usize, usize)) -> bool {
        let Some(tbl) = self.map.find(id).and_then(|n| n.table.as_ref()) else { return false };
        let (r0, c0, r1, c1) = tbl.expand(a, b);
        let has_text = tbl.visible_cells_in(r0, c0, r1, c1).into_iter().any(|(r, c)| !tbl.rows[r][c].text.is_empty());
        if !has_text { return false; }
        self.checkpoint();
        if let Some(t) = self.map.find_mut(id).and_then(|n| n.table.as_mut()) {
            return t.clear_cells(a, b);
        }
        false
    }

    /// Fold or unfold the body section of a MarginNote-style [`NodeShape::Card`] node.
    pub fn toggle_card_collapsed(&mut self, id: &str) -> bool {
        if self.map.find(id).is_none_or(|n| n.shape != Some(NodeShape::Card)) {
            return false;
        }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            n.card_collapsed = !n.card_collapsed;
            return true;
        }
        false
    }

    /// Convert node `id` between MarginNote-style `Card` and standard `Rounded` shape.
    pub fn toggle_card_shape(&mut self, id: &str) -> bool {
        let Some(is_card) = self.map.find(id).map(|n| n.shape == Some(NodeShape::Card)) else { return false };
        self.checkpoint();
        if let Some(n) = self.map.find_mut(id) {
            if is_card {
                n.shape = None;
                n.card_collapsed = false;
            } else {
                n.shape = Some(NodeShape::Card);
                n.card_collapsed = false;
            }
            return true;
        }
        false
    }

    /// Register an attachment (external file or library note) in `MindMap::attachments`.
    /// Deduplicates by `path` and returns the attachment ID.
    pub fn add_attachment(&mut self, name: String, path: String, kind: super::model::MapAttachmentKind) -> String {
        if let Some(existing) = self.map.attachments.iter().find(|a| a.path == path) {
            return existing.id.clone();
        }
        self.checkpoint();
        let mut idx = self.map.attachments.len() + 1;
        let id = loop {
            let cand = format!("att{idx}");
            if self.map.attachments.iter().all(|a| a.id != cand) {
                break cand;
            }
            idx += 1;
        };
        self.map.attachments.push(super::model::MapAttachment {
            id: id.clone(),
            name,
            path,
            kind,
        });
        id
    }

    /// Remove a document-level attachment and clean up all node references to it.
    pub fn remove_attachment(&mut self, attachment_id: &str) -> bool {
        let Some(pos) = self.map.attachments.iter().position(|a| a.id == attachment_id) else {
            return false;
        };
        fn clean(n: &mut MindNode, att_id: &str) {
            n.attachments.retain(|r| r.attachment_id != att_id);
            for c in &mut n.children { clean(c, att_id); }
        }
        self.checkpoint();
        self.map.attachments.remove(pos);
        clean(&mut self.map.root, attachment_id);
        for f in &mut self.map.floating { clean(&mut f.root, attachment_id); }
        true
    }

    /// Link a node to an existing attachment (optionally anchored to a `1`-based PDF page).
    pub fn link_node_attachment(
        &mut self,
        node_id: &str,
        attachment_id: &str,
        page: Option<u32>,
        label: Option<String>,
    ) -> bool {
        if self.map.attachment(attachment_id).is_none() { return false; }
        let clean_label = label.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.map.find(node_id).is_none_or(|n| {
            n.attachments.iter().any(|r| r.attachment_id == attachment_id && r.page == page && r.label == clean_label)
        }) {
            return false;
        }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(node_id) {
            if let Some(existing) = n.attachments.iter_mut().find(|r| r.attachment_id == attachment_id && r.page == page) {
                existing.label = clean_label;
            } else {
                n.attachments.push(super::model::NodeAttachmentRef {
                    attachment_id: attachment_id.to_string(),
                    page,
                    label: clean_label,
                });
            }
            return true;
        }
        false
    }

    /// Unlink a specific `(attachment_id, page)` reference from a node.
    pub fn unlink_node_attachment(&mut self, node_id: &str, attachment_id: &str, page: Option<u32>) -> bool {
        let has = self.map.find(node_id).is_some_and(|n| {
            n.attachments.iter().any(|r| r.attachment_id == attachment_id && r.page == page)
        });
        if !has { return false; }
        self.checkpoint();
        if let Some(n) = self.map.find_mut(node_id) {
            n.attachments.retain(|r| !(r.attachment_id == attachment_id && r.page == page));
            return true;
        }
        false
    }

    /// Create a new Knowledge Card child under `parent_id` pre-linked to `(attachment_id, page)`.
    pub fn add_card_from_attachment(
        &mut self,
        parent_id: &str,
        title: String,
        body: Option<String>,
        attachment_id: &str,
        page: Option<u32>,
    ) -> Option<NodeId> {
        if self.map.find(parent_id).is_none() || self.map.attachment(attachment_id).is_none() {
            return None;
        }
        self.checkpoint();
        let new_id = self.map.next_id();
        let mut card = MindNode::new(new_id.clone(), title);
        card.shape = Some(NodeShape::Card);
        card.note = body.map(|s| s.trim_end().to_string()).filter(|s| !s.trim().is_empty());
        card.attachments.push(super::model::NodeAttachmentRef {
            attachment_id: attachment_id.to_string(),
            page,
            label: None,
        });
        if let Some(p) = self.map.find_mut(parent_id) {
            p.collapsed = false;
            p.children.push(card);
        }
        self.select(&new_id);
        Some(new_id)
    }

    /// Create a new Knowledge Card child containing a cropped screenshot image (e.g. from a PDF page)
    /// and pre-linked to `(attachment_id, page)`.
    pub fn add_card_with_image_and_attachment(
        &mut self,
        parent_id: &str,
        title: String,
        image: NodeImage,
        attachment_id: &str,
        page: Option<u32>,
    ) -> Option<NodeId> {
        if self.map.find(parent_id).is_none() || self.map.attachment(attachment_id).is_none() {
            return None;
        }
        self.checkpoint();
        let new_id = self.map.next_id();
        let mut card = MindNode::new(new_id.clone(), title);
        card.shape = Some(NodeShape::Card);
        card.image = Some(image);
        card.attachments.push(super::model::NodeAttachmentRef {
            attachment_id: attachment_id.to_string(),
            page,
            label: None,
        });
        if let Some(p) = self.map.find_mut(parent_id) {
            p.collapsed = false;
            p.children.push(card);
        }
        self.select(&new_id);
        Some(new_id)
    }

    /// MarginNote-style multi-card merge: merge 2+ selected nodes into the primary selected node
    /// as a single Knowledge Card, concatenating Markdown bodies and deduplicating all attachment
    /// page references, tags, and surviving children under one undo checkpoint.
    pub fn merge_selected_cards(&mut self) -> Option<NodeId> {
        let sel_ids = self.selected_ids();
        if sel_ids.len() < 2 { return None; }
        let target_id = self.selected.clone();
        self.map.find(&target_id)?;

        let target_ancestors: std::collections::HashSet<NodeId> = self.map.ancestor_path(&target_id).into_iter().collect();
        let sources: Vec<NodeId> = sel_ids
            .into_iter()
            .filter(|id| {
                id != &target_id
                    && !self.map.is_root(id)
                    && !target_ancestors.contains(id)
                    && self.map.find(id).is_some()
            })
            .collect();
        if sources.is_empty() { return None; }

        let source_set: std::collections::HashSet<NodeId> = sources.iter().cloned().collect();
        self.checkpoint();

        let mut merged_parts: Vec<String> = vec![];
        if let Some(t) = self.map.find(&target_id)
            && let Some(existing) = t.note.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            merged_parts.push(existing.to_string());
        }
        let mut extra_atts: Vec<super::model::NodeAttachmentRef> = vec![];
        let mut extra_tags: Vec<String> = vec![];
        let mut extra_img: Option<NodeImage> = None;
        let mut orphan_children: Vec<MindNode> = vec![];

        for sid in &sources {
            let Some(sn) = self.map.find(sid).cloned() else { continue };
            let title = sn.text.trim();
            let note = sn.note.as_deref().map(str::trim).filter(|s| !s.is_empty());
            match (title.is_empty(), note) {
                (false, Some(nt)) => merged_parts.push(format!("### {title}\n{nt}")),
                (false, None) => merged_parts.push(format!("- {title}")),
                (true, Some(nt)) => merged_parts.push(nt.to_string()),
                (true, None) => {}
            }
            extra_atts.extend(sn.attachments);
            extra_tags.extend(sn.tags);
            if extra_img.is_none() && sn.image.is_some() {
                extra_img = sn.image;
            }
            for ch in sn.children {
                if !source_set.contains(&ch.id) && ch.id != target_id {
                    orphan_children.push(ch);
                }
            }
        }

        // Remove merged source nodes (and any floating trees whose root was merged)
        for sid in &sources {
            if let Some((parent, idx)) = self.map.parent_of_mut(sid) {
                parent.children.remove(idx);
            } else {
                self.map.floating.retain(|f| &f.root.id != sid);
            }
        }
        let rels = std::mem::take(&mut self.map.relationships);
        self.map.relationships = rels
            .into_iter()
            .filter(|r| self.map.find(&r.from).is_some() && self.map.find(&r.to).is_some())
            .collect();

        if let Some(t) = self.map.find_mut(&target_id) {
            t.shape = Some(NodeShape::Card);
            t.card_collapsed = false;
            if !merged_parts.is_empty() {
                t.note = Some(merged_parts.join("\n\n"));
            }
            for att in extra_atts {
                if !t.attachments.iter().any(|a| a.attachment_id == att.attachment_id && a.page == att.page) {
                    t.attachments.push(att);
                }
            }
            for tag in extra_tags {
                if !t.tags.contains(&tag) {
                    t.tags.push(tag);
                }
            }
            if t.image.is_none() {
                t.image = extra_img;
            }
            if !orphan_children.is_empty() {
                t.collapsed = false;
                t.children.extend(orphan_children);
            }
        }
        self.select(&target_id);
        Some(target_id)
    }
}

/// Parsed leading numbering marker (e.g. `"1. "`, `"3. "`, `"1.3 "`, `"1.1.1 "`, `"C. "`, `"IV. "`, `"三、 "`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberingTrigger {
    pub prefix_len: usize,
    pub kind: super::model::NumberingKind,
    /// Exact 1-based counter value typed by the user (e.g. `3` for `"3. "` / `"1.3 "` / `"C. "` / `"III. "` / `"三. "`).
    pub start_index: usize,
    /// For multi-level `NumberingKind::Decimal` markers (e.g. `"1.3 "` -> `[1]`, `"1.1.1 "` -> `[1, 1]`),
    /// the leading parent segments before `start_index`.
    pub decimal_prefix: Vec<usize>,
}

fn parse_decimal_segments(s: &str) -> Option<(Vec<usize>, usize)> {
    let parts: Vec<&str> = s.split(['.', '．', '。']).collect();
    if parts.len() < 2 {
        return None;
    }
    let mut nums = Vec::with_capacity(parts.len());
    for p in parts {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v = p.parse::<usize>().ok()?;
        if v == 0 {
            return None;
        }
        nums.push(v);
    }
    let last = nums.pop()?;
    Some((nums, last))
}

fn parse_chinese_num(s: &str) -> Option<usize> {
    let digit = |c: char| -> Option<usize> {
        match c {
            '一' => Some(1), '二' => Some(2), '三' => Some(3), '四' => Some(4), '五' => Some(5),
            '六' => Some(6), '七' => Some(7), '八' => Some(8), '九' => Some(9),
            _ => None,
        }
    };
    let chars: Vec<char> = s.chars().collect();
    match chars.as_slice() {
        [c] if *c == '十' => Some(10),
        [c] => digit(*c),
        ['十', u] => Some(10 + digit(*u)?),
        [t, '十'] => Some(digit(*t)? * 10),
        [t, '十', u] => Some(digit(*t)? * 10 + digit(*u)?),
        _ => None,
    }
}

/// Detect a leading numbering prefix at the start of a node.
/// Supported formats: `"1. "`, `"1.1 "` / `"1.1.1 "` / `"1.1.1.1 "` (any depth), `"a. "`, `"一. "`, `"A. "`
/// (tolerates accidental leading spaces, fullwidth punctuation/spaces, and IME commits like `"3. 内容"`).
pub fn parse_numbering_trigger(text: &str) -> Option<NumberingTrigger> {
    use super::model::NumberingKind;
    let first_line = text.split('\n').next()?;
    let trimmed = first_line.trim_start_matches([' ', '\u{3000}']);
    let sp_rel = trimmed.find([' ', '\u{3000}'])?;
    let head = &trimmed[..sp_rel];
    if head.is_empty() {
        return None;
    }
    let after_sp = trimmed[sp_rel..].trim_start_matches([' ', '\u{3000}']);
    let prefix_len = first_line.len() - after_sp.len();
    // Multi-level decimal without trailing dot (e.g. "1.1 ", "1.1.1 ", "1.1.1.1 ")
    if head.contains(['.', '．', '。']) && !head.ends_with(['.', '．', '。']) {
        let (decimal_prefix, start_index) = parse_decimal_segments(head)?;
        return Some(NumberingTrigger {
            prefix_len,
            kind: NumberingKind::Decimal,
            start_index,
            decimal_prefix,
        });
    }
    let tok = head
        .strip_suffix('.')
        .or_else(|| head.strip_suffix('、'))
        .or_else(|| head.strip_suffix('。'))
        .or_else(|| head.strip_suffix('．'))?;
    if tok.is_empty() {
        return None;
    }
    // Multi-level decimal with trailing dot (e.g. "1.1. ", "1.1.1. ", "1.1.1.1. ")
    if tok.contains(['.', '．', '。']) {
        let (decimal_prefix, start_index) = parse_decimal_segments(tok)?;
        return Some(NumberingTrigger {
            prefix_len,
            kind: NumberingKind::Decimal,
            start_index,
            decimal_prefix,
        });
    }
    // Arabic number: "1. ", "3. ", "10. "
    if tok.bytes().all(|b| b.is_ascii_digit()) {
        let n = tok.parse::<usize>().ok()?;
        if n >= 1 {
            return Some(NumberingTrigger {
                prefix_len,
                kind: NumberingKind::Number,
                start_index: n,
                decimal_prefix: vec![],
            });
        }
        return None;
    }
    // Single lowercase ASCII letter: "a. " .. "z. "
    if tok.len() == 1 && tok.as_bytes()[0].is_ascii_lowercase() {
        let idx = (tok.as_bytes()[0] - b'a') as usize + 1;
        return Some(NumberingTrigger {
            prefix_len,
            kind: NumberingKind::LowerAlpha,
            start_index: idx,
            decimal_prefix: vec![],
        });
    }
    // Single uppercase ASCII letter: "A. " .. "Z. "
    if tok.len() == 1 && tok.as_bytes()[0].is_ascii_uppercase() {
        let idx = (tok.as_bytes()[0] - b'A') as usize + 1;
        return Some(NumberingTrigger {
            prefix_len,
            kind: NumberingKind::Alpha,
            start_index: idx,
            decimal_prefix: vec![],
        });
    }
    // Chinese numerals: "一. " .. "九十九. " (also accepts "一、 ")
    if let Some(n) = parse_chinese_num(tok) {
        return Some(NumberingTrigger {
            prefix_len,
            kind: NumberingKind::Chinese,
            start_index: n,
            decimal_prefix: vec![],
        });
    }
    None
}

/// Case-insensitive literal replacement preserving original casing of non-matching text.
/// Returns `None` if `query` does not occur in `text`.
fn replace_case_insensitive(text: &str, query: &str, replacement: &str) -> Option<String> {
    if query.is_empty() { return None; }
    let q_lower: Vec<char> = query.to_lowercase().chars().collect();
    if q_lower.is_empty() { return None; }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let lower_chars: Vec<char> = chars.iter().flat_map(|(_, c)| c.to_lowercase()).collect();
    // Fast path when 1:1 char lowercasing holds (true for almost all CJK & Latin text)
    if lower_chars.len() == chars.len() {
        let mut out = String::with_capacity(text.len());
        let mut i = 0usize;
        let mut matched = false;
        while i + q_lower.len() <= chars.len() {
            if lower_chars[i..i + q_lower.len()] == q_lower[..] {
                out.push_str(replacement);
                i += q_lower.len();
                matched = true;
            } else {
                out.push(chars[i].1);
                i += 1;
            }
        }
        while i < chars.len() {
            out.push(chars[i].1);
            i += 1;
        }
        return matched.then_some(out);
    }
    // Exact fallback for exotic Unicode multi-char case folds
    if text.contains(query) {
        Some(text.replace(query, replacement))
    } else {
        None
    }
}
