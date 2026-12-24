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
    mutations: Vec<CustomElementMutation>,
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

    pub(crate) fn register_custom_element_shadow_root(&mut self, host: NodeId, root: NodeId) {
        let state = self.custom_elements.get_or_insert_with(Box::default);
        state.shadows.insert(host, root);
        state.hosts.insert(root, host);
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
            let mut assignments: HashMap<&str, Vec<NodeId>> = HashMap::default();
            for &child in &self.node(host).children {
                let node = self.node(child);
                if matches!(node.kind, NodeKind::Element { .. } | NodeKind::Text(_)) {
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
                if let Some(assigned) = assignments.remove(node.attribute("name").unwrap_or("")) {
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
        if state.names.is_empty() || children.is_empty() {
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
