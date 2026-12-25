//! Bounded, document-local lookup storage. Neither index owns DOM nodes or
//! attribute strings. Snapshots start cold and tree edits discard both lists.
use super::{Document, Namespace, NodeId};
use std::{
    cell::RefCell,
    hash::{BuildHasher, RandomState},
};

#[derive(Default, Debug)]
pub(super) struct Queries {
    ids: RefCell<Option<Box<Ids>>>,
    elements: RefCell<Option<Box<Elements>>>,
}

#[derive(Debug)]
struct Ids {
    root: NodeId,
    namespace_aware: bool,
    hasher: RandomState,
    entries: hashbrown::HashTable<NodeId>,
}

#[derive(Debug)]
struct Elements {
    root: NodeId,
    // None represents direct element children, Some a descendant tag query.
    tag: Option<String>,
    html: bool,
    nodes: Vec<NodeId>,
}

impl Queries {
    pub(super) fn clear(&mut self) {
        self.clear_ids();
        *self.elements.get_mut() = None;
    }

    pub(super) fn clear_ids(&mut self) {
        *self.ids.get_mut() = None;
    }
}

impl Document {
    pub(crate) fn find_id(
        &self,
        root: NodeId,
        value: &str,
        namespace_aware: bool,
    ) -> Option<NodeId> {
        let key = |id: NodeId| {
            let entry = self.node(id);
            if namespace_aware {
                entry.attribute_ns(None, "id")
            } else {
                entry.attribute("id")
            }
        };
        let direct = || {
            self.walk(root)
                .skip(1)
                .find_map(|(id, _)| (key(id) == Some(value)).then_some(id))
        };
        if self.node_count() < 64 {
            return direct();
        }
        let mut cache = self.queries.ids.borrow_mut();
        if !cache
            .as_ref()
            .is_some_and(|ids| ids.root == root && ids.namespace_aware == namespace_aware)
        {
            *cache = Some(Box::new(Ids {
                root,
                namespace_aware,
                hasher: RandomState::new(),
                entries: hashbrown::HashTable::new(),
            }));
            // Do not index the whole document for a one-off lookup.
            return direct();
        }
        let ids = cache.as_mut().unwrap();
        if ids.entries.capacity() == 0 {
            // Even a tree without any IDs can cache negative lookups.
            ids.entries = hashbrown::HashTable::with_capacity(1);
            for (id, _) in self.walk(root).skip(1) {
                if let Some(name) = key(id) {
                    // Retain the first occurrence in tree order for duplicate IDs.
                    ids.entries
                        .entry(
                            ids.hasher.hash_one(name),
                            |&old| key(old) == Some(name),
                            |&old| ids.hasher.hash_one(key(old).unwrap()),
                        )
                        .or_insert(id);
                }
            }
        }
        ids.entries
            .find(ids.hasher.hash_one(value), |&id| key(id) == Some(value))
            .copied()
    }

    pub(crate) fn live_elements(
        &self,
        root: NodeId,
        tag: Option<&str>,
        html: bool,
        index: Option<usize>,
        snapshot: Option<&mut Vec<NodeId>>,
    ) -> (Option<NodeId>, usize) {
        let mut cache = self.queries.elements.borrow_mut();
        if !cache.as_ref().is_some_and(|list| {
            list.root == root && list.html == html && list.tag.as_deref() == tag
        }) {
            // Reading the first few items after every mutation should not
            // materialize the entire list.
            let early = index.filter(|&i| snapshot.is_none() && i < 8);
            let nodes = if let Some(tag) = tag {
                let html_tag = tag.to_ascii_lowercase();
                let mut matches = self.walk(root).skip(1).filter_map(|(id, node)| {
                    let name = node.name()?;
                    if tag == "*" {
                        return Some(id);
                    }
                    let qualified = if html && node.namespace() == Some(Namespace::Html) {
                        html_tag.as_str()
                    } else {
                        tag
                    };
                    let local = match self.node_prefix(id) {
                        Some(prefix) => qualified.strip_prefix(prefix)?.strip_prefix(':')?,
                        None => qualified,
                    };
                    (name == local).then_some(id)
                });
                if let Some(i) = early {
                    return (matches.nth(i), 0);
                }
                matches.collect()
            } else {
                let mut matches = self
                    .dom_children(root)
                    .iter()
                    .copied()
                    .filter(|&id| self.node(id).name().is_some());
                if let Some(i) = early {
                    return (matches.nth(i), 0);
                }
                matches.collect()
            };
            *cache = Some(Box::new(Elements {
                root,
                tag: tag.map(str::to_owned),
                html,
                nodes,
            }));
        }
        let nodes = &cache.as_ref().unwrap().nodes;
        if let Some(out) = snapshot {
            out.extend_from_slice(nodes);
        }
        (index.and_then(|i| nodes.get(i)).copied(), nodes.len())
    }
}
