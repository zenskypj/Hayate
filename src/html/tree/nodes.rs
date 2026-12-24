//! Node storage shared between a document and its rendering snapshots.
//! A snapshot copies references. Changing a node copies that node only, so
//! layout can also recognize untouched nodes by their address.
use std::{
    ops::{Index, IndexMut},
    sync::Arc,
};

use super::Node;
use crate::layout::GENERATED;

#[derive(Clone, Debug, Default)]
pub(crate) struct Nodes {
    list: Vec<Arc<Node>>,
    /// Boxes that only the layout tree has. Their indices start at
    /// `GENERATED`.
    generated: Vec<Arc<Node>>,
}

impl Nodes {
    /// The number of real nodes.
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    pub(super) fn get(&self, index: usize) -> Option<&Node> {
        self.shared(index).map(Arc::as_ref)
    }

    pub(crate) fn shared(&self, index: usize) -> Option<&Arc<Node>> {
        if index < GENERATED {
            self.list.get(index)
        } else {
            self.generated.get(index - GENERATED)
        }
    }

    pub(super) fn push(&mut self, node: Node) {
        self.list.push(Arc::new(node));
    }

    pub(super) fn set(&mut self, index: usize, node: Node) {
        self.list[index] = Arc::new(node);
    }

    /// Unused positions share one placeholder.
    pub(super) fn grow(&mut self, length: usize, placeholder: impl FnOnce() -> Node) {
        if self.list.len() < length {
            self.list.resize(length, Arc::new(placeholder()));
        }
    }

    pub(super) fn place_generated(&mut self, index: usize, node: Node) {
        let index = index - GENERATED;
        let node = Arc::new(node);
        if self.generated.len() <= index {
            self.generated.resize(index + 1, Arc::clone(&node));
        }
        self.generated[index] = node;
    }
}

impl Index<usize> for Nodes {
    type Output = Node;

    fn index(&self, index: usize) -> &Node {
        if index < GENERATED {
            &self.list[index]
        } else {
            &self.generated[index - GENERATED]
        }
    }
}

impl IndexMut<usize> for Nodes {
    fn index_mut(&mut self, index: usize) -> &mut Node {
        Arc::make_mut(if index < GENERATED {
            &mut self.list[index]
        } else {
            &mut self.generated[index - GENERATED]
        })
    }
}
