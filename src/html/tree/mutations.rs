use crate::hash::HashSet;

use super::{Document, NodeId, NodeKind, forms};

#[derive(Clone, Copy)]
pub(crate) enum InsertPosition {
    Before(Option<NodeId>),
    Move(Option<NodeId>),
    Replace(NodeId),
    ReplaceAll,
}

pub(crate) enum TreeError {
    Hierarchy,
    NotFound,
}

impl Document {
    pub(crate) fn image_generation(&self, id: NodeId) -> u64 {
        self.image_updates.get(&id).copied().unwrap_or_default()
    }

    pub(crate) fn note_image_update(&mut self, id: NodeId) {
        self.image_epoch = self.image_epoch.wrapping_add(1);
        self.image_updates.insert(id, self.image_epoch);
    }

    // Insertion into an ordinary element does not restart an image. A
    // picture's sources affect only the images *after* them, even when the
    // picture is detached from the document.
    pub(super) fn picture_child_changed(&mut self, parent: NodeId, child: NodeId) {
        if !forms::is_html(self.node(parent), "picture") {
            return;
        }
        let affected = if forms::is_html(self.node(child), "img") {
            vec![child]
        } else if forms::is_html(self.node(child), "source") {
            self.node(parent)
                .children
                .iter()
                .copied()
                .skip_while(|&id| id != child)
                .skip(1)
                .filter(|&id| forms::is_html(self.node(id), "img"))
                .collect()
        } else {
            return;
        };
        for id in affected {
            self.note_image_update(id);
            if self.script_images.len() < 512 {
                self.script_images.insert(id);
            }
        }
    }

    pub(crate) fn template_content(&self, id: NodeId) -> Option<NodeId> {
        self.node(id)
            .children
            .first()
            .copied()
            .filter(|&child| matches!(self.node(child).kind, NodeKind::Fragment))
    }

    pub(crate) fn dom_parent(&self, id: NodeId) -> Option<NodeId> {
        if matches!(self.node(id).kind, NodeKind::Fragment) {
            None
        } else {
            self.node(id).parent
        }
    }

    pub(crate) fn dom_children(&self, id: NodeId) -> &[NodeId] {
        let children = &self.node(id).children;
        &children[usize::from(self.template_content(id).is_some())..]
    }

    pub(crate) fn owner_document(&self, id: NodeId) -> Option<NodeId> {
        (!matches!(self.node(id).kind, NodeKind::Document)).then_some(self.node(id).owner)
    }

    pub(crate) fn text_mut(&mut self, id: NodeId) -> Option<&mut String> {
        match &mut self.nodes[id.index()].kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Gives a subtree a new owner document, as `Document.adoptNode` requires.
    pub(crate) fn set_owner_document(&mut self, id: NodeId, owner: NodeId) {
        let mut pending = vec![id];
        while let Some(node) = pending.pop() {
            if self.node(node).owner != owner {
                self.nodes[node.index()].owner = owner;
            }
            pending.extend(self.nodes[node.index()].children.iter().copied());
        }
    }

    pub(crate) fn create_dom_node(&mut self, kind: NodeKind, owner: NodeId) -> NodeId {
        let template = matches!(&kind, NodeKind::Element { namespace: super::Namespace::Html, name, .. } if name == "template");
        let node = self.create_node(kind);
        self.nodes[node.index()].owner = owner;
        if template {
            self.insert(node, None, NodeKind::Fragment);
        }
        node
    }

    pub(crate) fn clone_dom(
        &mut self,
        root: NodeId,
        deep: bool,
        forms: &mut forms::FormState,
    ) -> NodeId {
        let cloned = self.create_node(self.node(root).kind.clone());
        let owner = self.owner_document(root).unwrap_or(cloned);
        self.nodes[cloned.index()].owner = owner;
        let mut pending = vec![(root, cloned)];
        while let Some((original, copy)) = pending.pop() {
            forms.clone_control(original, copy);
            if let Some(style) = self.inline_styles.get(&original).cloned() {
                self.inline_styles.insert(copy, style);
            }
            if let Some(uri) = self.node_namespaces.get(&original).cloned() {
                self.node_namespaces.insert(copy, uri);
            }
            if let Some(&state) = self.option_selectedness.get(&original) {
                self.option_selectedness.insert(copy, state);
            }
            let children = if deep {
                self.node(original).children.clone()
            } else {
                self.template_content(original).into_iter().collect()
            };
            for child in children {
                let new_child = self.insert(copy, None, self.node(child).kind.clone());
                if deep {
                    pending.push((child, new_child));
                }
            }
        }
        cloned
    }

    pub(crate) fn insert_dom(
        &mut self,
        parent: NodeId,
        node: Option<NodeId>,
        position: InsertPosition,
    ) -> Result<(), TreeError> {
        let container = &self.node(parent).kind;
        if !matches!(
            container,
            NodeKind::Document | NodeKind::Element { .. } | NodeKind::Fragment
        ) {
            return Err(TreeError::Hierarchy);
        }
        let current = &self.node(parent).children;
        let insertion = match position {
            InsertPosition::Before(Some(reference))
            | InsertPosition::Move(Some(reference))
            | InsertPosition::Replace(reference) => {
                if self.dom_parent(reference) != Some(parent) {
                    return Err(TreeError::NotFound);
                }
                current
                    .iter()
                    .position(|&child| child == reference)
                    .unwrap()
            }
            InsertPosition::Before(None) | InsertPosition::Move(None) => current.len(),
            InsertPosition::ReplaceAll => usize::from(self.template_content(parent).is_some()),
        };
        // A fragment contains each of its children, so testing the incoming
        // root once also rules out cycles through any of those children.
        if let Some(node) = node
            && std::iter::successors(Some(parent), |id| self.node(*id).parent)
                .any(|ancestor| ancestor == node)
        {
            return Err(TreeError::Hierarchy);
        }
        let added = match node {
            Some(node) if matches!(self.node(node).kind, NodeKind::Fragment) => {
                self.node(node).children.clone()
            }
            Some(node) => vec![node],
            None => Vec::new(),
        };
        let document = matches!(container, NodeKind::Document);
        let preserve_state = matches!(position, InsertPosition::Move(_));
        if preserve_state
            && (added.len() != 1
                || document
                    && added.iter().any(|&id| {
                        matches!(self.node(id).kind, NodeKind::Element { .. })
                            && current.iter().any(|&child| {
                                matches!(self.node(child).kind, NodeKind::Element { .. })
                            })
                    }))
        {
            return Err(TreeError::Hierarchy);
        }
        if added.iter().any(|&id| match self.node(id).kind {
            NodeKind::Document | NodeKind::Fragment => true,
            NodeKind::Doctype { .. } => !document,
            NodeKind::Text(_) => document,
            _ => false,
        }) {
            return Err(TreeError::Hierarchy);
        }

        // Appending nodes from elsewhere leaves every existing sibling in
        // place. Defer extending the actual list until after notifications
        // and adoption, just as for a fully rebuilt child list.
        let append = !document
            && matches!(position, InsertPosition::Before(None))
            && added.iter().all(|&id| self.node(id).parent != Some(parent));
        let mut removed = Vec::new();
        let mut new_index = current.len();
        let mut children = Vec::new();
        if !append {
            let moving = added.iter().copied().collect::<HashSet<_>>();
            children.reserve(current.len() + added.len());
            for (index, &child) in current.iter().enumerate() {
                if index == insertion {
                    new_index = children.len();
                    children.extend_from_slice(&added);
                }
                if moving.contains(&child) {
                    if matches!(position, InsertPosition::ReplaceAll) {
                        removed.push(child);
                    }
                    continue;
                }
                match position {
                    InsertPosition::Replace(replaced) if child == replaced => removed.push(child),
                    InsertPosition::ReplaceAll if index >= insertion => removed.push(child),
                    _ => children.push(child),
                }
            }
            if insertion == current.len() {
                new_index = children.len();
                children.extend_from_slice(&added);
            }
        }
        if document {
            let mut element = false;
            let mut doctype = false;
            for &id in &children {
                match self.node(id).kind {
                    NodeKind::Element { .. } if !element => element = true,
                    NodeKind::Doctype { .. } if !doctype && !element => doctype = true,
                    NodeKind::Comment(_) | NodeKind::ProcessingInstruction { .. } => (),
                    _ => return Err(TreeError::Hierarchy),
                }
            }
        }

        self.queries.clear();
        let fragment = node.filter(|&node| matches!(self.node(node).kind, NodeKind::Fragment));
        if let Some(fragment) = fragment {
            // Live iterators can inspect adjacent siblings during removal.
            // With no cursors the list can instead be drained in one pass.
            let adjust = !self.cursors.is_empty();
            for &child in &added {
                if adjust {
                    self.cursor_remove(child, fragment, 0);
                }
                self.preserve_subtree_observers(fragment, child);
                self.nodes[child.index()].parent = None;
                if adjust {
                    self.nodes[fragment.index()].children.remove(0);
                }
            }
            if !adjust {
                self.nodes[fragment.index()].children.clear();
            }
            if self.observers.is_some() {
                self.queue_child_list(fragment, Vec::new(), added.clone(), None, None);
            }
        } else {
            for &id in &added {
                if !matches!(position, InsertPosition::ReplaceAll)
                    || self.dom_parent(id) != Some(parent)
                {
                    if preserve_state {
                        if let Some(old_parent) = self.dom_parent(id) {
                            self.note_svg_change(old_parent);
                        }
                        self.detach_for_move(id);
                    } else {
                        self.detach(id);
                    }
                }
            }
        }
        let adjust = !self.cursors.is_empty();
        for &child in &removed {
            self.picture_child_changed(parent, child);
            if adjust
                && let Some(index) = self.dom_children(parent).iter().position(|&id| id == child)
            {
                self.cursor_remove(child, parent, index);
            }
            self.preserve_subtree_observers(parent, child);
            self.nodes[child.index()].parent = None;
            // Only live cursors need the intermediate sibling lists.
            // The completed replacement below already excludes these nodes.
            if adjust {
                self.nodes[parent.index()]
                    .children
                    .retain(|&id| id != child);
            }
        }
        let dom_index =
            new_index.saturating_sub(usize::from(self.template_content(parent).is_some()));
        self.cursor_insert(parent, dom_index, added.len());
        self.invalidate_stylesheet_ancestors(parent);
        self.record_custom_element_tree_change(parent, &removed, false);
        if preserve_state {
            self.record_custom_element_move(parent, added[0]);
        } else {
            self.record_custom_element_tree_change(parent, &added, true);
        }
        if self.observers.is_some() {
            let (previous, next) = if matches!(position, InsertPosition::ReplaceAll) {
                (None, None)
            } else if append {
                (self.nodes[parent.index()].children.last().copied(), None)
            } else {
                (
                    new_index.checked_sub(1).map(|index| children[index]),
                    children.get(new_index + added.len()).copied(),
                )
            };
            self.queue_child_list(parent, added.clone(), removed, previous, next);
        }
        let owner = self.owner_document(parent).unwrap_or(parent);
        for &id in &added {
            self.nodes[id.index()].parent = Some(parent);
            if self.node(id).owner != owner {
                let mut pending = vec![id];
                while let Some(node) = pending.pop() {
                    let entry = &mut self.nodes[node.index()];
                    entry.owner = owner;
                    pending.extend_from_slice(&entry.children);
                }
            }
        }
        if append {
            self.nodes[parent.index()]
                .children
                .extend_from_slice(&added);
        } else {
            self.nodes[parent.index()].children = children;
        }
        for id in added {
            self.picture_child_changed(parent, id);
        }
        self.revision += 1;
        if self.is_svg_subtree(parent) {
            self.svg_epoch = self.svg_epoch.wrapping_add(1);
        }
        Ok(())
    }
}
