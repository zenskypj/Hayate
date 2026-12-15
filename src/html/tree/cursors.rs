//! Live DOM positions. The document keeps only weak registrations so retaining
//! a document does not retain otherwise unreachable Range/NodeIterator objects.
use std::sync::{Arc, Mutex};

use super::{Document, NodeId, NodeKind};

#[derive(Debug)]
pub(crate) enum LiveCursor {
    Range {
        start: (NodeId, usize),
        end: (NodeId, usize),
    },
    Iterator {
        root: NodeId,
        reference: (NodeId, bool),
        candidate: Option<(NodeId, bool)>,
    },
}

impl Document {
    pub(crate) fn register_cursor(&mut self, cursor: &Arc<Mutex<LiveCursor>>) {
        // Sweep before growing the allocation, rather than rescanning every
        // live range on every registration. Mutations also sweep dead entries.
        if self.cursors.len() == self.cursors.capacity() {
            self.cursors.retain(|entry| entry.strong_count() != 0);
        }
        self.cursors.push(Arc::downgrade(cursor));
    }

    fn live_cursors(&mut self) -> Vec<Arc<Mutex<LiveCursor>>> {
        self.cursors.retain(|entry| entry.strong_count() != 0);
        self.cursors
            .iter()
            .filter_map(|entry| entry.upgrade())
            .collect()
    }

    pub(crate) fn includes_node(&self, ancestor: NodeId, node: NodeId) -> bool {
        std::iter::successors(Some(node), |id| self.dom_parent(*id)).any(|id| id == ancestor)
    }

    pub(crate) fn following_subtree(&self, mut node: NodeId, root: NodeId) -> Option<NodeId> {
        while node != root {
            let parent = self.dom_parent(node)?;
            if let Some(&next) = self.sibling_slices(node).1.first() {
                return Some(next);
            }
            node = parent;
        }
        None
    }

    fn adjust_pointer(
        &self,
        pointer: &mut (NodeId, bool),
        root: NodeId,
        removed: NodeId,
        parent: NodeId,
        index: usize,
    ) {
        if !self.includes_node(removed, pointer.0) || self.includes_node(removed, root) {
            return;
        }
        if pointer.1
            && let Some(next) = self.following_subtree(removed, root)
        {
            *pointer = (next, true);
            return;
        }
        let previous = self
            .dom_children(parent)
            .get(index.wrapping_sub(1))
            .copied();
        let mut node = previous.unwrap_or(parent);
        if previous.is_some() {
            while let Some(&last) = self.dom_children(node).last() {
                node = last;
            }
        }
        *pointer = (node, false);
    }

    /// Must run before changing the removed node's parent or sibling list.
    pub(super) fn cursor_remove(&mut self, node: NodeId, parent: NodeId, index: usize) {
        for entry in self.live_cursors() {
            let mut cursor = entry.lock().unwrap();
            match &mut *cursor {
                LiveCursor::Range { start, end } => {
                    for point in [start, end] {
                        if self.includes_node(node, point.0) {
                            *point = (parent, index);
                        } else if point.0 == parent && point.1 > index {
                            point.1 -= 1;
                        }
                    }
                }
                LiveCursor::Iterator {
                    root,
                    reference,
                    candidate,
                } => {
                    self.adjust_pointer(reference, *root, node, parent, index);
                    if let Some(candidate) = candidate {
                        self.adjust_pointer(candidate, *root, node, parent, index);
                    }
                }
            }
        }
    }

    pub(super) fn cursor_insert(&mut self, parent: NodeId, index: usize, count: usize) {
        if count == 0 {
            return;
        }
        for entry in self.live_cursors() {
            if let LiveCursor::Range { start, end } = &mut *entry.lock().unwrap() {
                for point in [start, end] {
                    if point.0 == parent && point.1 > index {
                        point.1 += count;
                    }
                }
            }
        }
    }

    pub(super) fn cursor_replace_data(
        &mut self,
        node: NodeId,
        offset: usize,
        count: usize,
        added: usize,
    ) {
        for entry in self.live_cursors() {
            if let LiveCursor::Range { start, end } = &mut *entry.lock().unwrap() {
                for point in [start, end] {
                    if point.0 == node && point.1 > offset {
                        if point.1 <= offset + count {
                            point.1 = offset;
                        } else {
                            point.1 = point.1 - count + added;
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn cursor_split(&mut self, node: NodeId, tail: NodeId, offset: usize) {
        let Some(parent) = self.dom_parent(node) else {
            return;
        };
        let index = self
            .dom_children(parent)
            .iter()
            .position(|&id| id == node)
            .unwrap();
        for entry in self.live_cursors() {
            if let LiveCursor::Range { start, end } = &mut *entry.lock().unwrap() {
                for point in [start, end] {
                    if point.0 == node && point.1 > offset {
                        *point = (tail, point.1 - offset);
                    } else if point.0 == parent && point.1 == index + 1 {
                        point.1 += 1;
                    }
                }
            }
        }
    }

    pub(crate) fn cursor_merge(&mut self, node: NodeId, target: NodeId, offset: usize) {
        let Some(parent) = self.dom_parent(node) else {
            return;
        };
        let index = self
            .dom_children(parent)
            .iter()
            .position(|&id| id == node)
            .unwrap();
        for entry in self.live_cursors() {
            if let LiveCursor::Range { start, end } = &mut *entry.lock().unwrap() {
                for point in [start, end] {
                    if point.0 == node {
                        *point = (target, point.1 + offset);
                    } else if point.0 == parent && point.1 == index {
                        *point = (target, offset);
                    }
                }
            }
        }
    }

    /// CharacterData replacement uses UTF-16 offsets, like Range boundaries.
    pub(crate) fn replace_character_data(
        &mut self,
        node: NodeId,
        offset: usize,
        count: usize,
        value: &str,
    ) {
        let old = match &self.node(node).kind {
            NodeKind::Text(text)
            | NodeKind::Comment(text)
            | NodeKind::ProcessingInstruction { data: text, .. } => text.clone(),
            _ => return,
        };
        let units: Vec<u16> = old.encode_utf16().collect();
        let count = count.min(units.len().saturating_sub(offset));
        let updated: Vec<u16> = units[..offset]
            .iter()
            .copied()
            .chain(value.encode_utf16())
            .chain(units[offset + count..].iter().copied())
            .collect();
        self.cursor_replace_data(node, offset, count, value.encode_utf16().count());
        // `replace_text` would apply a second, full-data range adjustment.
        match &mut self.nodes[node.index()].kind {
            NodeKind::Text(text)
            | NodeKind::Comment(text)
            | NodeKind::ProcessingInstruction { data: text, .. } => {
                *text = String::from_utf16_lossy(&updated)
            }
            _ => unreachable!(),
        }
        self.revision += 1;
        self.note_svg_change(node);
        self.invalidate_stylesheet_ancestors(node);
        self.queue_mutation(node, super::Mutation::CharacterData, Some(old));
    }
}
