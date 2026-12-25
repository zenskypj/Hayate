use crate::hash::{HashMap, HashSet};

use super::{Attribute, AttributeNamespace, Document, Namespace, NodeId, NodeKind};

#[derive(Debug)]
pub(crate) enum CustomElementMutation {
    Connected(NodeId),
    Disconnected(NodeId),
    Moved(NodeId),
    Attribute {
        node: NodeId,
        name: String,
        namespace: Option<AttributeNamespace>,
        old: Option<String>,
        new: Option<String>,
    },
}

#[derive(Debug, Default)]
pub(super) struct CustomElements {
    names: HashSet<String>,
    observed: HashMap<NodeId, HashSet<String>>,
    shadows: HashMap<NodeId, NodeId>,
    hosts: HashMap<NodeId, NodeId>,
    manual: Option<Box<ManualSlots>>,
    pub(super) slots_dirty: bool,
    slot_signals: crate::hash::IndexSet<NodeId>,
    mutations: Vec<CustomElementMutation>,
}

/// Manual assignments survive detachment. Membership is checked against the
/// current light and shadow trees when an assignment is read.
#[derive(Debug, Default)]
struct ManualSlots {
    roots: HashSet<NodeId>,
    nodes: HashMap<NodeId, Vec<NodeId>>,
    slots: HashMap<NodeId, NodeId>,
}

#[derive(Clone, Copy)]
enum SlotFilter<'a> {
    Named(&'a str),
    Manual(NodeId),
    Fallback,
}

impl Document {
    pub(crate) fn register_custom_element_name(&mut self, name: String) {
        self.custom_elements
            .get_or_insert_with(Box::default)
            .names
            .insert(name);
    }

    pub(crate) fn register_custom_element_attributes(
        &mut self,
        node: NodeId,
        names: HashSet<String>,
    ) {
        if !names.is_empty() {
            self.custom_elements
                .as_mut()
                .unwrap()
                .observed
                .insert(node, names);
        }
    }

    pub(crate) fn register_custom_element_shadow_root(
        &mut self,
        host: NodeId,
        root: NodeId,
        manual: bool,
    ) {
        let state = self.custom_elements.get_or_insert_with(Box::default);
        state.shadows.insert(host, root);
        state.hosts.insert(root, host);
        state.slots_dirty = true;
        if manual {
            state
                .manual
                .get_or_insert_with(Box::default)
                .roots
                .insert(root);
        }
        self.revision += 1;
    }

    pub(crate) fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        self.custom_elements.as_ref()?.shadows.get(&host).copied()
    }

    pub(crate) fn containing_shadow_host(&self, node: NodeId) -> Option<NodeId> {
        let state = self.custom_elements.as_ref()?;
        let root = std::iter::successors(Some(node), |&id| self.dom_parent(id)).last()?;
        state.hosts.get(&root).copied()
    }

    pub(crate) fn manual_slot_assignment(&self, root: NodeId) -> bool {
        self.custom_elements
            .as_ref()
            .and_then(|s| s.manual.as_ref())
            .is_some_and(|s| s.roots.contains(&root))
    }

    pub(crate) fn assign_slot(&mut self, slot: NodeId, nodes: crate::hash::IndexSet<NodeId>) {
        let elements = self.custom_elements.get_or_insert_with(Box::default);
        elements.slots_dirty |= !elements.shadows.is_empty();
        let state = elements.manual.get_or_insert_with(Box::default);
        if let Some(old) = state.nodes.remove(&slot) {
            for id in old {
                state.slots.remove(&id);
            }
        }
        let mut previous = HashSet::default();
        for &id in &nodes {
            if let Some(old) = state.slots.insert(id, slot) {
                previous.insert(old);
            }
        }
        // Batch removals so moving many siblings between slots is linear.
        for old in previous {
            if let Some(list) = state.nodes.get_mut(&old) {
                list.retain(|node| !nodes.contains(node));
                if list.is_empty() {
                    state.nodes.remove(&old);
                }
            }
        }
        if !nodes.is_empty() {
            state.nodes.insert(slot, nodes.into_iter().collect());
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn assigned_slot(&self, child: NodeId) -> Option<(NodeId, NodeId)> {
        self.slot_for(self.dom_parent(child)?, child)
    }

    fn slot_for(&self, parent: NodeId, child: NodeId) -> Option<(NodeId, NodeId)> {
        let root = self.shadow_root(parent)?;
        if let Some(manual) = self.custom_elements.as_ref()?.manual.as_ref()
            && manual.roots.contains(&root)
        {
            let slot = *manual.slots.get(&child)?;
            return (self.containing_shadow_host(slot) == Some(parent)).then_some((slot, root));
        }
        let entry = self.node(child);
        if !matches!(entry.kind, NodeKind::Element { .. } | NodeKind::Text(_)) {
            return None;
        }
        let key = entry.attribute("slot").unwrap_or("");
        self.first_slot(root, key).map(|slot| (slot, root))
    }

    pub(crate) fn slots_dirty(&self) -> bool {
        self.custom_elements
            .as_ref()
            .is_some_and(|state| state.slots_dirty)
    }

    pub(crate) fn take_slot_signals(&mut self) -> crate::hash::IndexSet<NodeId> {
        let Some(state) = &mut self.custom_elements else {
            return Default::default();
        };
        state.slots_dirty = false;
        std::mem::take(&mut state.slot_signals)
    }

    fn first_slot(&self, root: NodeId, key: &str) -> Option<NodeId> {
        self.walk(root)
            .find(|(_, n)| {
                crate::html::forms::is_html(n, "slot") && n.attribute("name").unwrap_or("") == key
            })
            .map(|(id, _)| id)
    }

    fn slot_children(
        &self,
        slot: NodeId,
        fallback: bool,
    ) -> Option<(std::slice::Iter<'_, NodeId>, SlotFilter<'_>)> {
        let host = self.containing_shadow_host(slot)?;
        let root = self.shadow_root(host)?;
        let (nodes, filter) = if let Some(manual) = self.custom_elements.as_ref()?.manual.as_ref()
            && manual.roots.contains(&root)
        {
            (
                manual
                    .nodes
                    .get(&slot)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                SlotFilter::Manual(host),
            )
        } else {
            let key = self.node(slot).attribute("name").unwrap_or("");
            let children = if self.first_slot(root, key) == Some(slot) {
                self.dom_children(host)
            } else {
                &[]
            };
            (children, SlotFilter::Named(key))
        };
        if fallback && !nodes.iter().any(|&id| self.slottable(id, filter)) {
            Some((self.dom_children(slot).iter(), SlotFilter::Fallback))
        } else {
            Some((nodes.iter(), filter))
        }
    }

    fn slottable(&self, node: NodeId, filter: SlotFilter<'_>) -> bool {
        let entry = self.node(node);
        matches!(entry.kind, NodeKind::Element { .. } | NodeKind::Text(_))
            && match filter {
                SlotFilter::Named(key) => entry.attribute("slot").unwrap_or("") == key,
                SlotFilter::Manual(host) => entry.parent == Some(host),
                SlotFilter::Fallback => true,
            }
    }

    /// Iterate assignments in tree order. Only nested slots need a stack.
    /// :has-slotted excludes the queried slot's own fallback content.
    pub(crate) fn slotted_nodes(
        &self,
        slot: NodeId,
        flatten: bool,
        fallback: bool,
    ) -> impl Iterator<Item = NodeId> + '_ {
        let mut current = self.slot_children(slot, fallback);
        let mut stack = Vec::new();
        std::iter::from_fn(move || {
            loop {
                let (children, key) = current.as_mut()?;
                let Some(&id) = children.next() else {
                    current = stack.pop();
                    continue;
                };
                if !self.slottable(id, *key) {
                    continue;
                }
                if flatten
                    && crate::html::forms::is_html(self.node(id), "slot")
                    && let Some(inner) = self.slot_children(id, true)
                {
                    stack.push(current.replace(inner).unwrap());
                } else {
                    return Some(id);
                }
            }
        })
    }

    /// Make a private flat-tree snapshot for layout. The original parent links
    /// and selector scopes remain intact for DOM queries and event delivery.
    pub(crate) fn flat_tree(&self) -> Option<(Document, HashMap<NodeId, NodeId>)> {
        let roots = &self.custom_elements.as_ref()?.shadows;
        if roots.is_empty() {
            return None;
        }
        let mut flat = self.clone();
        flat.translations.clone_from(&self.translations);
        let mut scopes = HashMap::default();
        for (&host, &root) in roots {
            let manual = self.manual_slot_assignment(root);
            let mut assignments: HashMap<&str, Vec<NodeId>> = HashMap::default();
            for &child in &self.node(host).children {
                let node = self.node(child);
                if !manual && matches!(node.kind, NodeKind::Element { .. } | NodeKind::Text(_)) {
                    assignments
                        .entry(node.attribute("slot").unwrap_or(""))
                        .or_default()
                        .push(child);
                }
                flat.nodes[child.index()].parent = None;
            }
            flat.nodes[host.index()]
                .children
                .clone_from(&self.node(root).children);
            for &child in &self.node(root).children {
                flat.nodes[child.index()].parent = Some(host);
            }
            flat.nodes[root.index()].children.clear();
            for (id, node) in self.walk(root).skip(1) {
                scopes.insert(id, root);
                if node.namespace() != Some(Namespace::Html) || node.name() != Some("slot") {
                    continue;
                }
                // Only the first slot of a given name receives assigned nodes.
                let assigned = if manual {
                    self.slotted_nodes(id, false, false).collect()
                } else {
                    assignments
                        .remove(node.attribute("name").unwrap_or(""))
                        .unwrap_or_default()
                };
                if !assigned.is_empty() {
                    for &fallback in &node.children {
                        flat.nodes[fallback.index()].parent = None;
                    }
                    for &child in &assigned {
                        flat.nodes[child.index()].parent = Some(id);
                    }
                    flat.nodes[id.index()].children = assigned;
                }
            }
        }
        Some((flat, scopes))
    }

    pub(crate) fn take_custom_element_mutations(&mut self) -> Vec<CustomElementMutation> {
        self.custom_elements
            .as_mut()
            .map_or_else(Vec::new, |state| std::mem::take(&mut state.mutations))
    }

    pub(crate) fn custom_element_subtree(&self, root: NodeId) -> impl Iterator<Item = NodeId> {
        let mut pending = vec![root];
        std::iter::from_fn(move || {
            let id = pending.pop()?;
            pending.extend(self.dom_children(id).iter().rev().copied());
            if let Some(&shadow) = self
                .custom_elements
                .as_ref()
                .and_then(|state| state.shadows.get(&id))
            {
                pending.push(shadow);
            }
            Some(id)
        })
    }

    pub(super) fn record_custom_element_tree_change(
        &mut self,
        parent: NodeId,
        children: &[NodeId],
        connected: bool,
    ) {
        let reaction = if connected {
            CustomElementMutation::Connected
        } else {
            CustomElementMutation::Disconnected
        };
        self.record_custom_element_tree_reaction(parent, children, reaction);
    }

    pub(super) fn record_custom_element_move(&mut self, parent: NodeId, node: NodeId) {
        self.record_custom_element_tree_reaction(parent, &[node], CustomElementMutation::Moved);
    }

    fn record_custom_element_tree_reaction(
        &mut self,
        parent: NodeId,
        children: &[NodeId],
        reaction: fn(NodeId) -> CustomElementMutation,
    ) {
        let Some(state) = self.custom_elements.as_ref() else {
            return;
        };
        if children.is_empty() {
            return;
        }
        if !state.shadows.is_empty() {
            let host = state.shadows.contains_key(&parent);
            let inside = self.containing_shadow_host(parent).is_some();
            if host || inside {
                // Record the directly affected slots now, even if a later
                // mutation restores the original assignment before delivery.
                let fallback = inside
                    && crate::html::forms::is_html(self.node(parent), "slot")
                    && self.slotted_nodes(parent, false, false).next().is_none();
                self.custom_elements.as_mut().unwrap().slots_dirty = true;
                if host || fallback {
                    for &child in children {
                        if !self.slottable(child, SlotFilter::Fallback) {
                            continue;
                        }
                        let slot = if fallback {
                            Some(parent)
                        } else {
                            self.slot_for(parent, child).map(|p| p.0)
                        };
                        if let Some(slot) = slot {
                            self.custom_elements
                                .as_mut()
                                .unwrap()
                                .slot_signals
                                .insert(slot);
                        }
                    }
                }
            }
        }
        let state = self.custom_elements.as_ref().unwrap();
        if state.names.is_empty() {
            return;
        }
        // Text changes and the HTML parser's template fragments cannot contain elements.
        let roots = children
            .iter()
            .copied()
            .filter(|&node| matches!(self.node(node).kind, NodeKind::Element { .. }))
            .collect::<Vec<_>>();
        if roots.is_empty()
            || !std::iter::successors(Some(parent), |&node| {
                self.dom_parent(node)
                    .or_else(|| state.hosts.get(&node).copied())
            })
            .any(|node| matches!(self.node(node).kind, NodeKind::Document))
        {
            return;
        }
        let mutations = roots
            .into_iter()
            .flat_map(|root| self.custom_element_subtree(root))
            .filter_map(|node| {
                let entry = self.node(node);
                if entry.namespace() != Some(Namespace::Html)
                    || !(entry.name().is_some_and(|name| state.names.contains(name))
                        || entry
                            .attribute("is")
                            .is_some_and(|name| state.names.contains(name)))
                {
                    return None;
                }
                Some(reaction(node))
            })
            .collect::<Vec<_>>();
        self.custom_elements
            .as_mut()
            .unwrap()
            .mutations
            .extend(mutations);
    }
}

impl CustomElements {
    pub(super) fn observes_attribute(&self, node: NodeId, name: &str) -> bool {
        self.observed
            .get(&node)
            .is_some_and(|names| names.contains(name))
    }

    pub(super) fn record_attribute(
        &mut self,
        node: NodeId,
        attribute: Attribute,
        old: Option<String>,
        removed: bool,
    ) {
        let name = attribute.local_name().to_owned();
        self.mutations.push(CustomElementMutation::Attribute {
            node,
            name,
            namespace: attribute.namespace,
            old,
            new: (!removed).then_some(attribute.value),
        });
    }
}
