//! Finds the elements whose matched rules can differ from the previous
//! layout. Every answer errs towards matching again: a needless match costs
//! time, a missing one shows a stale style.
use crate::hash::{HashMap, HashSet};

use super::selectors::Subject;
use crate::html::{Document, Node, NodeId, NodeKind, forms::FormState};

/// How far a change at an element carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    #[default]
    None,
    /// Rules that select the element itself.
    Node,
    /// Also rules that mention it on the way to another element.
    Tree,
}

/// Elements that can match one kind of condition, by the most specific name
/// next to that condition in the selector.
#[derive(Debug, Default)]
pub(super) struct Keys {
    ids: HashMap<String, Reach>,
    classes: HashMap<String, Reach>,
    tags: HashMap<String, Reach>,
    attributes: HashMap<String, Reach>,
    other: Reach,
}

impl Keys {
    fn add(&mut self, key: Option<Subject<'_>>, reach: Reach) {
        let (map, name) = match key {
            Some(Subject::Id(name)) => (&mut self.ids, name),
            Some(Subject::Class(name)) => (&mut self.classes, name),
            Some(Subject::Tag(name)) => (&mut self.tags, name),
            Some(Subject::Attribute(name)) => (&mut self.attributes, name),
            None => {
                self.other = self.other.max(reach);
                return;
            }
        };
        let entry = map.entry(name.to_ascii_lowercase()).or_default();
        *entry = (*entry).max(reach);
    }

    fn reach(&self, node: &Node) -> Reach {
        let NodeKind::Element {
            name, attributes, ..
        } = &node.kind
        else {
            return Reach::None;
        };
        fn find(map: &HashMap<String, Reach>, name: &str) -> Reach {
            if map.is_empty() {
                return Reach::None;
            }
            if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
                map.get(&name.to_ascii_lowercase())
            } else {
                map.get(name)
            }
            .copied()
            .unwrap_or_default()
        }
        let mut reach = self.other.max(find(&self.tags, name));
        for attribute in attributes {
            match attribute.name.as_str() {
                "id" => reach = reach.max(find(&self.ids, &attribute.value)),
                "class" if !self.classes.is_empty() => {
                    for class in attribute.value.split_ascii_whitespace() {
                        reach = reach.max(find(&self.classes, class));
                    }
                }
                _ => {}
            }
            reach = reach.max(find(&self.attributes, attribute.local_name()));
        }
        reach
    }
}

/// What the selectors of one cascade look at beyond the element they select.
#[derive(Debug, Default)]
pub(super) struct Dependencies {
    // Names mentioned anywhere except on the selected element.
    pub(super) ids: HashSet<String>,
    pub(super) classes: HashSet<String>,
    pub(super) attributes: HashSet<String>,
    /// Position among siblings, sibling combinators and `:empty`.
    pub(super) structure: Keys,
    /// Pointer and focus.
    pub(super) interaction: Keys,
    /// Form values, validity, directionality and similar distant inputs.
    pub(super) controls: Keys,
    /// `:has()` can look at every descendant and following sibling.
    pub(super) relational: Keys,
}

#[derive(Clone, Copy)]
pub(super) enum Condition {
    Structure,
    Interaction,
    Controls,
    Relational,
}

impl Dependencies {
    pub(super) fn add(&mut self, condition: Condition, key: Option<Subject<'_>>, reach: Reach) {
        match condition {
            Condition::Structure => &mut self.structure,
            Condition::Interaction => &mut self.interaction,
            Condition::Controls => &mut self.controls,
            Condition::Relational => &mut self.relational,
        }
        .add(key, reach);
    }

    fn traits(&self, node: &Node) -> Traits {
        Traits([
            self.structure.reach(node),
            self.interaction.reach(node),
            self.controls.reach(node),
            self.relational.reach(node),
        ])
    }

    /// Compares the attributes of one element. The flag reports a change that
    /// form state or presentational hints elsewhere may read.
    fn attributes(&self, old: &Node, new: &Node) -> (Reach, bool) {
        let (
            NodeKind::Element {
                name,
                namespace,
                attributes: old_attributes,
            },
            NodeKind::Element {
                name: new_name,
                namespace: new_namespace,
                attributes: new_attributes,
            },
        ) = (&old.kind, &new.kind)
        else {
            return (Reach::Tree, true);
        };
        if name != new_name || namespace != new_namespace {
            return (Reach::Tree, true);
        }
        let mut reach = Reach::None;
        let mut distant = false;
        let mut compare = |name: &str, old: Option<&str>, new: Option<&str>| {
            if old == new {
                return;
            }
            reach = reach.max(Reach::Node);
            let lower = |name: &str| name.to_ascii_lowercase();
            let local = name.rsplit(':').next().unwrap_or(name);
            if self.attributes.contains(&lower(local)) || self.attributes.contains(&lower(name)) {
                reach = Reach::Tree;
            }
            let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
            match name {
                "style" => {}
                "id" => {
                    if self.ids.contains(&lower(old)) || self.ids.contains(&lower(new)) {
                        reach = Reach::Tree;
                    }
                }
                "class" => {
                    let has = |list: &str, name: &str| {
                        list.split_ascii_whitespace().any(|item| item == name)
                    };
                    let changed = old
                        .split_ascii_whitespace()
                        .filter(|class| !has(new, class))
                        .chain(
                            new.split_ascii_whitespace()
                                .filter(|class| !has(old, class)),
                        );
                    for class in changed {
                        if self.classes.contains(&lower(class)) {
                            reach = Reach::Tree;
                        }
                    }
                }
                _ if name.starts_with("data-") || name.starts_with("aria-") => {}
                _ => {
                    reach = Reach::Tree;
                    distant = true;
                }
            }
        };
        let find = |list: &'_ [crate::html::Attribute], name: &str| {
            list.iter()
                .position(|attribute| attribute.name == name)
        };
        for attribute in old_attributes {
            let new = find(new_attributes, &attribute.name);
            compare(
                &attribute.name,
                Some(&attribute.value),
                new.map(|index| new_attributes[index].value.as_str()),
            );
        }
        for attribute in new_attributes {
            if find(old_attributes, &attribute.name).is_none() {
                compare(&attribute.name, None, Some(&attribute.value));
            }
        }
        // CSSOM can change the parsed declarations behind the same text.
        if new.attribute("style").is_some() {
            reach = reach.max(Reach::Node);
        }
        (reach, distant)
    }
}

/// Conditions an element can take part in, in the order of `Condition`.
#[derive(Clone, Copy, Debug, Default)]
struct Traits([Reach; 4]);

#[derive(Debug, Default, PartialEq)]
struct Interaction {
    focused: Vec<NodeId>,
    hovered: Vec<NodeId>,
    active: Vec<NodeId>,
    pointer_focus: bool,
    modal: Vec<NodeId>,
}

impl Interaction {
    fn new(document: &Document, forms: &FormState) -> Self {
        let chain = |id: Option<NodeId>| {
            id.map_or_else(Vec::new, |id| {
                std::iter::once(id)
                    .chain(crate::html::forms::ancestors(document, id))
                    .collect()
            })
        };
        Self {
            focused: chain(forms.focused(document)),
            hovered: chain(forms.hovered),
            active: chain(forms.active),
            pointer_focus: forms.pointer_focus,
            modal: forms.modal_dialogs.iter().map(|entry| entry.0).collect(),
        }
    }

    /// Elements whose own state can differ from the earlier one. Whether the
    /// focus shows also depends on `controls`, but only where the focus is.
    fn changed(&self, earlier: &Self, controls: bool) -> HashSet<NodeId> {
        let mut changed = HashSet::default();
        for (new, old) in [
            (&self.focused, &earlier.focused),
            (&self.hovered, &earlier.hovered),
            (&self.active, &earlier.active),
            (&self.modal, &earlier.modal),
        ] {
            if new != old {
                changed.extend(new.iter().filter(|id| !old.contains(id)));
                changed.extend(old.iter().filter(|id| !new.contains(id)));
                // An element can lose the focus to its own descendant.
                changed.extend(new.first());
                changed.extend(old.first());
            }
        }
        if controls || self.pointer_focus != earlier.pointer_focus {
            changed.extend(self.focused.first());
        }
        changed
    }
}

/// The document as the previous layout saw it.
#[derive(Debug, Default)]
pub(super) struct Snapshot {
    nodes: crate::html::Nodes,
    traits: Vec<Traits>,
    interaction: Interaction,
    forms: u64,
    target: Option<NodeId>,
    design_mode: HashSet<NodeId>,
    selected_options: HashMap<NodeId, (bool, bool)>,
}

/// Decides, parents before children, which elements need matching again.
pub(crate) struct Changes<'a> {
    document: &'a Document,
    traits: &'a [Traits],
    /// Nothing is known about an earlier layout.
    complete: bool,
    own: Vec<Reach>,
    /// Children were added, removed or reordered, or a text child changed.
    contents: Vec<bool>,
    /// Elements that gained or lost the pointer or the focus.
    interacted: HashSet<NodeId>,
    controls: bool,
    any: bool,
    reach: Vec<Reach>,
}

impl Snapshot {
    pub(super) fn update<'a>(
        &'a mut self,
        dependencies: &Dependencies,
        document: &'a Document,
        forms: &FormState,
    ) -> Changes<'a> {
        let nodes = document.shared_nodes();
        let count = nodes.len();
        let complete = self.nodes.len() == 0
            || self.nodes.len() > count
            || self.target != document.target
            || self.design_mode != document.design_mode
            || !document.registered_properties.is_empty();
        let mut own = vec![Reach::None; count];
        let mut contents = vec![false; count];
        let mut any = false;
        let mut controls = false;
        self.traits.resize(count, Traits::default());
        for index in 0..count {
            let new = nodes.shared(index).unwrap();
            let old = self.nodes.shared(index);
            if old.is_some_and(|old| std::sync::Arc::ptr_eq(old, new)) {
                continue;
            }
            any = true;
            let Some(old) = old else {
                own[index] = Reach::Tree;
                controls = true;
                self.traits[index] = dependencies.traits(new);
                continue;
            };
            if old.platform != new.platform {
                own[index] = Reach::Tree;
                controls = true;
            }
            if old.parent != new.parent {
                own[index] = Reach::Tree;
                controls = true;
            }
            if old.children != new.children {
                contents[index] = true;
                controls = true;
            }
            match (&old.kind, &new.kind) {
                (NodeKind::Text(old), NodeKind::Text(new_text)) => {
                    if old != new_text {
                        controls = true;
                        if let Some(parent) = new.parent {
                            contents[parent.index()] = true;
                        }
                    }
                }
                (NodeKind::Element { .. }, NodeKind::Element { .. }) => {
                    let (reach, distant) = dependencies.attributes(old, new);
                    own[index] = own[index].max(reach);
                    controls |= distant;
                    if reach != Reach::None {
                        self.traits[index] = dependencies.traits(new);
                    }
                }
                _ => {}
            }
        }
        self.nodes = nodes.clone();
        let interaction = Interaction::new(document, forms);
        controls |= self.forms != forms.revision
            || self.selected_options != document.option_selectedness;
        let interacted = interaction.changed(&self.interaction, controls);
        self.interaction = interaction;
        self.forms = forms.revision;
        self.target = document.target;
        if self.design_mode != document.design_mode {
            self.design_mode.clone_from(&document.design_mode);
        }
        if self.selected_options != document.option_selectedness {
            self.selected_options
                .clone_from(&document.option_selectedness);
        }
        Changes {
            document,
            traits: &self.traits,
            complete,
            own,
            contents,
            any: any || !interacted.is_empty() || controls,
            interacted,
            controls,
            reach: vec![Reach::None; count],
        }
    }
}

impl Changes<'_> {
    fn own(&self, id: NodeId) -> Reach {
        let index = id.index();
        let Traits([structure, interaction, controls, relational]) = self.traits[index];
        let mut reach = self.own[index];
        if self.contents[index] {
            reach = reach.max(structure);
        }
        if self.interacted.contains(&id) {
            reach = reach.max(interaction);
        }
        if self.controls {
            reach = reach.max(controls);
            // Automatic direction reads text at any depth.
            if reach == Reach::None && automatic(self.document.node(id)) {
                reach = Reach::Node;
            }
        }
        if self.any {
            reach = reach.max(relational);
        }
        reach
    }

    /// Whether the rules of an element must be matched again. Call it for
    /// each element after its parent.
    pub(crate) fn visit(&mut self, id: NodeId) -> bool {
        if self.complete {
            return true;
        }
        let index = id.index();
        let inherited = self.reach[index];
        let children = &self.document.node(id).children;
        if inherited == Reach::Tree {
            for child in children {
                self.reach[child.index()] = Reach::Tree;
            }
            return true;
        }
        let mut structure = self.contents[index];
        for &child in children {
            let own = self.own(child);
            structure |= own == Reach::Tree;
            self.reach[child.index()] = own;
        }
        if structure {
            for child in children {
                let entry = &mut self.reach[child.index()];
                *entry = (*entry).max(self.traits[child.index()].0[0]);
            }
        }
        inherited != Reach::None
    }
}

/// Hints and directions that depend on more than the element's ancestors.
fn automatic(node: &Node) -> bool {
    match node.name() {
        Some("bdi" | "img" | "picture" | "source") => true,
        _ => node.attribute("dir").is_some(),
    }
}

impl std::ops::BitOrAssign for Reach {
    fn bitor_assign(&mut self, other: Self) {
        *self = (*self).max(other);
    }
}
