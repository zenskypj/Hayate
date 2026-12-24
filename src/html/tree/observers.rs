use crate::hash::HashMap;
use std::{collections::BTreeSet, sync::Arc};

use super::{AttributeNamespace, Document, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ObserverKey {
    pub realm: u64,
    pub object: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ObserverOptions {
    pub attributes: bool,
    pub attribute_old_value: bool,
    pub attribute_filter: Option<Vec<String>>,
    pub character_data: bool,
    pub character_data_old_value: bool,
    pub child_list: bool,
    pub subtree: bool,
}

#[derive(Debug)]
pub(crate) enum Mutation {
    Attributes {
        name: String,
        namespace: Option<AttributeNamespace>,
    },
    CharacterData,
    ChildList {
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct MutationRecord {
    pub target: NodeId,
    pub mutation: Arc<Mutation>,
    pub old_value: Option<Arc<str>>,
}

#[derive(Clone, Debug)]
struct Registration {
    key: ObserverKey,
    options: Arc<ObserverOptions>,
    source: Option<NodeId>,
}

#[derive(Debug, Default)]
pub(super) struct Observers {
    registrations: HashMap<NodeId, Vec<Registration>>,
    transient_nodes: HashMap<ObserverKey, BTreeSet<NodeId>>,
    records: HashMap<ObserverKey, Vec<MutationRecord>>,
    pending: BTreeSet<ObserverKey>,
}

impl ObserverOptions {
    fn keeps_old_value(&self, mutation: &Mutation) -> Option<bool> {
        match mutation {
            Mutation::Attributes { name, namespace } if self.attributes => {
                if self
                    .attribute_filter
                    .as_ref()
                    .is_some_and(|filter| namespace.is_some() || !filter.contains(name))
                {
                    return None;
                }
                Some(self.attribute_old_value)
            }
            Mutation::CharacterData if self.character_data => Some(self.character_data_old_value),
            Mutation::ChildList { .. } if self.child_list => Some(false),
            _ => None,
        }
    }
}

impl Document {
    /// Observer objects referenced by registrations, records or pending
    /// notifications. The script heap treats these as strong references.
    pub(crate) fn observer_objects(&self) -> Vec<usize> {
        let Some(state) = self.observers.as_deref() else {
            return Vec::new();
        };
        let mut objects = BTreeSet::new();
        for entries in state.registrations.values() {
            for entry in entries {
                objects.insert(entry.key.object);
            }
        }
        for key in state.records.keys().chain(state.transient_nodes.keys()) {
            objects.insert(key.object);
        }
        for key in &state.pending {
            objects.insert(key.object);
        }
        objects.into_iter().collect()
    }

    pub(crate) fn observe(&mut self, key: ObserverKey, target: NodeId, options: ObserverOptions) {
        let state = self.observers.get_or_insert_with(Box::default);
        if let Some(nodes) = state.transient_nodes.get(&key) {
            for &node in nodes {
                if let Some(registrations) = state.registrations.get_mut(&node) {
                    registrations.retain(|entry| entry.key != key || entry.source != Some(target));
                }
            }
        }
        let entries = state.registrations.entry(target).or_default();
        let options = Arc::new(options);
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.key == key && entry.source.is_none())
        {
            entry.options = options;
        } else {
            entries.push(Registration {
                key,
                options,
                source: None,
            });
        }
    }

    pub(crate) fn disconnect_observer(&mut self, key: ObserverKey) {
        if let Some(state) = self.observers.as_deref_mut() {
            state.registrations.retain(|_, entries| {
                entries.retain(|entry| entry.key != key);
                !entries.is_empty()
            });
            state.records.remove(&key);
            state.transient_nodes.remove(&key);
            state.pending.remove(&key);
        }
    }

    pub(crate) fn has_pending_observers(&self, realm: u64) -> bool {
        self.observers.as_ref().is_some_and(|state| {
            state
                .pending
                .range(ObserverKey { realm, object: 0 }..)
                .next()
                .is_some_and(|key| key.realm == realm)
        })
    }

    pub(crate) fn pending_observers(&mut self, realm: u64) -> Vec<ObserverKey> {
        let Some(state) = self.observers.as_deref_mut() else {
            return Vec::new();
        };
        let keys = state
            .pending
            .range(ObserverKey { realm, object: 0 }..)
            .take_while(|key| key.realm == realm)
            .copied()
            .collect::<Vec<_>>();
        for key in &keys {
            state.pending.remove(key);
        }
        keys
    }

    pub(crate) fn take_mutation_records(
        &mut self,
        key: ObserverKey,
        notify: bool,
    ) -> Vec<MutationRecord> {
        let Some(state) = self.observers.as_deref_mut() else {
            return Vec::new();
        };
        if notify && let Some(nodes) = state.transient_nodes.remove(&key) {
            for node in nodes {
                if let std::collections::hash_map::Entry::Occupied(mut entry) =
                    state.registrations.entry(node)
                {
                    entry
                        .get_mut()
                        .retain(|entry| entry.key != key || entry.source.is_none());
                    if entry.get().is_empty() {
                        entry.remove();
                    }
                }
            }
        }
        state.records.remove(&key).unwrap_or_default()
    }

    pub(super) fn queue_mutation(
        &mut self,
        target: NodeId,
        mutation: Mutation,
        old_value: Option<String>,
    ) {
        let Some(state) = self.observers.as_ref() else {
            return;
        };
        let mut interested = HashMap::<ObserverKey, bool>::default();
        for node in std::iter::successors(Some(target), |&id| self.dom_parent(id)) {
            for registration in state.registrations.get(&node).into_iter().flatten() {
                if (node == target || registration.options.subtree)
                    && let Some(old_value) = registration.options.keeps_old_value(&mutation)
                {
                    *interested.entry(registration.key).or_default() |= old_value;
                }
            }
        }
        if interested.is_empty() {
            return;
        }
        let state = self.observers.as_mut().unwrap();
        let mutation = Arc::new(mutation);
        let old_value = old_value.map(Arc::<str>::from);
        for (key, keep_old_value) in interested {
            state.pending.insert(key);
            state.records.entry(key).or_default().push(MutationRecord {
                target,
                mutation: mutation.clone(),
                old_value: keep_old_value.then(|| old_value.clone()).flatten(),
            });
        }
    }

    pub(super) fn queue_child_list(
        &mut self,
        target: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    ) {
        if !added.is_empty() || !removed.is_empty() {
            self.queue_mutation(
                target,
                Mutation::ChildList {
                    added,
                    removed,
                    previous,
                    next,
                },
                None,
            );
        }
    }

    pub(super) fn preserve_subtree_observers(&mut self, parent: NodeId, child: NodeId) {
        let Some(state) = self.observers.as_ref() else {
            return;
        };
        let registrations = std::iter::successors(Some(parent), |&id| self.dom_parent(id))
            .flat_map(|node| {
                state
                    .registrations
                    .get(&node)
                    .into_iter()
                    .flatten()
                    .filter(|entry| entry.options.subtree)
                    .map(move |entry| Registration {
                        key: entry.key,
                        options: entry.options.clone(),
                        source: Some(entry.source.unwrap_or(node)),
                    })
            })
            .collect::<Vec<_>>();
        if registrations.is_empty() {
            return;
        }
        let state = self.observers.as_mut().unwrap();
        let entries = state.registrations.entry(child).or_default();
        for registration in registrations {
            if !entries
                .iter()
                .any(|entry| entry.key == registration.key && entry.source == registration.source)
            {
                state.pending.insert(registration.key);
                state
                    .transient_nodes
                    .entry(registration.key)
                    .or_default()
                    .insert(child);
                entries.push(registration);
            }
        }
    }
}
