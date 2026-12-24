use crate::hash::{HashMap, HashSet};
use std::{borrow::Cow, sync::Arc};

pub(crate) mod multipart;
mod validation;
mod values;
pub(crate) use validation::{Validity, will_validate};
pub(crate) use values::{numeric_value, stepped_value, temporal_string};

use super::{Document, Namespace, Node, NodeId};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input {
    Text,
    Password,
    Textarea,
    Checkbox,
    Radio,
    Hidden,
    Submit,
    File,
    Other,
}

pub(crate) fn is_html(node: &Node, name: &str) -> bool {
    node.namespace() == Some(Namespace::Html) && node.name() == Some(name)
}

pub(crate) fn input_type(value: Option<&str>) -> &'static str {
    const TYPES: &[&str] = &[
        "hidden",
        "text",
        "search",
        "tel",
        "url",
        "email",
        "password",
        "date",
        "month",
        "week",
        "time",
        "datetime-local",
        "number",
        "range",
        "color",
        "checkbox",
        "radio",
        "file",
        "submit",
        "image",
        "reset",
        "button",
    ];
    value
        .and_then(|value| {
            TYPES
                .iter()
                .copied()
                .find(|kind| kind.eq_ignore_ascii_case(value))
        })
        .unwrap_or("text")
}

/// Whether this HTML control can present a placeholder. The generic Input::Text
/// bucket also contains date/time controls, which don't present this hint.
pub(crate) fn supports_placeholder(node: &Node) -> bool {
    is_html(node, "textarea")
        || (is_html(node, "input")
            && matches!(
                input_type(node.attribute_ns(None, "type")),
                "text" | "search" | "url" | "tel" | "email" | "password" | "number"
            ))
}

pub(crate) fn read_write(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    // Form controls don't inherit an editing host's mutability. A checkbox
    // can be toggled, for example, but it isn't an editable text control.
    if is_html(node, "input") || is_html(node, "textarea") {
        return (is_html(node, "textarea")
            || matches!(
                input_type(node.attribute_ns(None, "type")),
                "text"
                    | "search"
                    | "url"
                    | "tel"
                    | "email"
                    | "password"
                    | "date"
                    | "month"
                    | "week"
                    | "time"
                    | "datetime-local"
                    | "number"
            ))
            && node.attribute_ns(None, "readonly").is_none()
            && !disabled(doc, id);
    }

    content_editable(doc, id)
}

pub(crate) fn content_editable(doc: &Document, id: NodeId) -> bool {
    // Unrecognized contenteditable values inherit (including on detached
    // trees). A false state or a non-editable foreign element ends inheritance.
    for current in std::iter::once(id).chain(ancestors(doc, id)) {
        let node = doc.node(current);
        if doc.design_mode.contains(&current) {
            return true;
        }
        match (node.namespace(), node.name()) {
            (Some(Namespace::Html), _) => {
                if let Some(state) = node.attribute_ns(None, "contenteditable") {
                    if state.is_empty()
                        || state.eq_ignore_ascii_case("true")
                        || state.eq_ignore_ascii_case("plaintext-only")
                    {
                        return true;
                    }
                    if state.eq_ignore_ascii_case("false") {
                        return false;
                    }
                }
            }
            (Some(Namespace::Svg), Some("svg")) | (Some(Namespace::MathMl), Some("math")) => {}
            _ => return false,
        }
    }
    false
}

pub(crate) fn supports_selection(node: &Node) -> bool {
    is_html(node, "textarea")
        || (is_html(node, "input")
            && matches!(
                input_type(node.attribute("type")),
                "text" | "search" | "url" | "tel" | "password"
            ))
}

pub(crate) fn input(node: &Node) -> Option<Input> {
    if is_html(node, "textarea") {
        return Some(Input::Textarea);
    }
    if !is_html(node, "input") {
        return None;
    }
    Some(
        match node
            .attribute_ns(None, "type")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("password") => Input::Password,
            Some("checkbox") => Input::Checkbox,
            Some("radio") => Input::Radio,
            Some("hidden") => Input::Hidden,
            Some("submit") => Input::Submit,
            Some("file") => Input::File,
            Some("button" | "reset" | "image" | "range" | "color") => Input::Other,
            _ => Input::Text,
        },
    )
}

pub(crate) fn ancestors(doc: &Document, node: NodeId) -> impl Iterator<Item = NodeId> {
    std::iter::successors(doc.node(node).parent, |&id| doc.node(id).parent)
}

pub(crate) fn dialog_submission(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> bool {
    submitter
        .and_then(|id| doc.node(id).attribute("formmethod"))
        .or_else(|| doc.node(form).attribute("method"))
        .is_some_and(|method| method.eq_ignore_ascii_case("dialog"))
}

pub(crate) fn label_control(doc: &Document, label: NodeId) -> Option<NodeId> {
    let labelable = |node: &Node| {
        node.namespace() == Some(Namespace::Html)
            && match node.name() {
                Some("input") => input(node) != Some(Input::Hidden),
                Some("button" | "meter" | "output" | "progress" | "select" | "textarea") => true,
                _ => false,
            }
    };
    if let Some(target) = doc.node(label).attribute("for") {
        let root = ancestors(doc, label).last().unwrap_or(label);
        doc.walk(root)
            .find(|(_, node)| node.attribute("id") == Some(target))
            .and_then(|(id, node)| labelable(node).then_some(id))
    } else {
        doc.walk(label)
            .find_map(|(id, node)| labelable(node).then_some(id))
    }
}

pub(crate) fn details_for_summary(doc: &Document, summary: NodeId) -> Option<NodeId> {
    if !is_html(doc.node(summary), "summary") {
        return None;
    }
    doc.node(summary).parent.filter(|&parent| {
        let details = doc.node(parent);
        is_html(details, "details")
            && details
                .children
                .iter()
                .copied()
                .find(|&id| is_html(doc.node(id), "summary"))
                == Some(summary)
    })
}

fn tree_root(doc: &Document, node: NodeId) -> NodeId {
    ancestors(doc, node).last().unwrap_or(node)
}

fn form_in_tree(doc: &Document, root: NodeId, name: &str) -> Option<NodeId> {
    if name.is_empty() {
        return None;
    }
    doc.walk(root)
        .find(|(_, element)| element.attribute_ns(None, "id") == Some(name))
        .filter(|(_, element)| is_html(element, "form"))
        .map(|(id, _)| id)
}

pub(crate) fn listed_controls(doc: &Document, form: NodeId) -> impl Iterator<Item = NodeId> {
    let root = tree_root(doc, form);
    let name = doc
        .node(form)
        .attribute_ns(None, "id")
        .filter(|name| form_in_tree(doc, root, name) == Some(form));
    doc.walk(root).filter_map(move |(id, node)| {
        if node.namespace() != Some(Namespace::Html)
            || !node.platform.as_ref().is_some_and(|s| s.form_associated)
                && !matches!(
                    node.name(),
                    Some(
                        "button"
                            | "fieldset"
                            | "input"
                            | "object"
                            | "output"
                            | "select"
                            | "textarea"
                    )
                )
            || is_image_submitter(node)
        {
            return None;
        }
        let belongs = if let Some(target) = node.attribute_ns(None, "form") {
            name == Some(target)
        } else {
            ancestors(doc, id).find(|&ancestor| is_html(doc.node(ancestor), "form")) == Some(form)
        };
        belongs.then_some(id)
    })
}

pub(crate) fn owner(doc: &Document, node: NodeId) -> Option<NodeId> {
    if let Some(id) = doc.node(node).attribute_ns(None, "form") {
        return form_in_tree(doc, tree_root(doc, node), id);
    }
    ancestors(doc, node).find(|&id| is_html(doc.node(id), "form"))
}

pub(crate) fn disabled(doc: &Document, id: NodeId) -> bool {
    doc.node(id).attribute("disabled").is_some()
        || ancestors(doc, id).any(|fieldset| {
            let node = doc.node(fieldset);
            is_html(node, "fieldset")
                && node.attribute("disabled").is_some()
                && !node
                    .children
                    .iter()
                    .copied()
                    .find(|&child| is_html(doc.node(child), "legend"))
                    .is_some_and(|legend| ancestors(doc, id).any(|ancestor| ancestor == legend))
        })
}

pub(crate) fn is_image_submitter(node: &Node) -> bool {
    is_html(node, "input")
        && node
            .attribute("type")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("image"))
}

pub(crate) fn is_submitter(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    input(node) == Some(Input::Submit)
        || is_html(node, "button")
            && match node
                .attribute("type")
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("submit") => true,
                Some("button" | "reset") => false,
                _ => {
                    node.attribute("command").is_none()
                        && node.attribute("commandfor").is_none()
                        && !node
                            .parent
                            .is_some_and(|parent| is_html(doc.node(parent), "select"))
                }
            }
}

pub(crate) fn select_options(doc: &Document, select: NodeId) -> Vec<NodeId> {
    option_iter(doc, select).collect()
}

// Keep only ancestors on the stack. Flat selects need no traversal allocation.
fn option_iter(doc: &Document, select: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let mut stack = Vec::new();
    let mut children = doc.node(select).children.iter();
    let mut grouped = false;
    std::iter::from_fn(move || {
        loop {
            let Some(&id) = children.next() else {
                (children, grouped) = stack.pop()?;
                continue;
            };
            let node = doc.node(id);
            if is_html(node, "option") {
                return Some(id);
            }
            if node.children.is_empty() {
                continue;
            }
            let group = is_html(node, "optgroup");
            if matches!(node.kind, super::NodeKind::Fragment)
                || ["select", "hr", "datalist", "selectedcontent"]
                    .iter()
                    .any(|name| is_html(node, name))
                || group && grouped
            {
                continue;
            }
            stack.push((children.clone(), grouped));
            children = node.children.iter();
            grouped |= group;
        }
    })
}

pub(crate) fn option_disabled(doc: &Document, option: NodeId, select: NodeId) -> bool {
    doc.node(option).attribute("disabled").is_some()
        || ancestors(doc, option)
            .take_while(|&parent| parent != select)
            .any(|parent| {
                let group = doc.node(parent);
                is_html(group, "optgroup") && group.attribute("disabled").is_some()
            })
}

impl Document {
    pub(crate) fn reset_option(&mut self, node: NodeId) {
        self.option_selectedness.remove(&node);
    }

    pub(crate) fn option_selected(&self, node: NodeId) -> bool {
        self.option_selectedness.get(&node).map_or_else(
            || self.node(node).attribute("selected").is_some(),
            |&(selected, _)| selected,
        )
    }

    pub(crate) fn set_option_selected(&mut self, node: NodeId, selected: bool, dirty: bool) {
        self.option_selectedness.insert(node, (selected, dirty));
    }
}

/// The text of an option, without scripts and with collapsed white space.
pub(crate) fn option_text(doc: &Document, option: NodeId) -> String {
    let mut text = String::new();
    let mut pending = vec![option];
    while let Some(id) = pending.pop() {
        let node = doc.node(id);
        match &node.kind {
            super::NodeKind::Text(value) => text.push_str(value),
            _ if node.name() != Some("script") => pending.extend(node.children.iter().rev()),
            _ => {}
        }
    }
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// The select element whose list contains this option.
pub(crate) fn option_select(doc: &Document, option: NodeId) -> Option<NodeId> {
    ancestors(doc, option)
        .find(|&id| is_html(doc.node(id), "select"))
        .filter(|&select| option_iter(doc, select).any(|id| id == option))
}

pub(crate) fn option_value(doc: &Document, option: NodeId) -> String {
    doc.node(option)
        .attribute("value")
        .map_or_else(|| option_text(doc, option), str::to_owned)
}

pub(crate) fn initially_selected(
    doc: &Document,
    select: NodeId,
    options: &[NodeId],
) -> Vec<NodeId> {
    let node = doc.node(select);
    let selected = options
        .iter()
        .copied()
        .filter(|&id| doc.option_selected(id));
    if node.attribute("multiple").is_some() {
        return selected.collect();
    }
    selected
        .last()
        .or_else(|| {
            (select_display_size(node) == 1)
                .then(|| {
                    options
                        .iter()
                        .copied()
                        .find(|&id| !option_disabled(doc, id, select))
                })
                .flatten()
        })
        .into_iter()
        .collect()
}

fn size_attribute(node: &Node) -> Option<u32> {
    let size = node
        .attribute("size")?
        .trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    let size = size.strip_prefix('+').unwrap_or(size);
    let digits = size.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| size[..digits].parse::<u32>().unwrap_or(u32::MAX))
}

pub(crate) const DEFAULT_INPUT_SIZE: u32 = 20;
pub(crate) const MAX_REFLECTED_INPUT_SIZE: u32 = i32::MAX as u32;

pub(crate) fn input_size(node: &Node) -> u32 {
    size_attribute(node)
        .filter(|size| (1..=MAX_REFLECTED_INPUT_SIZE).contains(size))
        .unwrap_or(DEFAULT_INPUT_SIZE)
}

pub(crate) fn is_range(node: &Node) -> bool {
    is_html(node, "input") && input_type(node.attribute("type")) == "range"
}

/// The minimum and maximum of a slider, with the defaults of HTML.
pub(crate) fn range_limits(node: &Node) -> [f64; 2] {
    let number = |name| {
        node.attribute(name)
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite())
    };
    let min = number("min").unwrap_or(0.0);
    [min, number("max").unwrap_or(100.0).max(min)]
}

/// The value an arrow or paging key gives a slider, before it is limited and
/// aligned to its steps. `backwards` reverses the horizontal arrows.
pub(crate) fn range_key(node: &Node, value: f64, key: &str, backwards: bool) -> Option<f64> {
    let [min, max] = range_limits(node);
    let step = node.attribute("step").map(str::trim);
    let step = if step.is_some_and(|step| step.eq_ignore_ascii_case("any")) {
        (max - min) / 100.0
    } else {
        step.and_then(|step| step.parse::<f64>().ok())
            .filter(|step| step.is_finite() && *step > 0.0)
            .unwrap_or(1.0)
    };
    let page = ((max - min) / 10.0).max(step);
    let along = if backwards { -step } else { step };
    Some(match key {
        "ArrowRight" => value + along,
        "ArrowLeft" => value - along,
        "ArrowUp" => value + step,
        "ArrowDown" => value - step,
        "PageUp" => value + page,
        "PageDown" => value - page,
        "Home" => min,
        "End" => max,
        _ => return None,
    })
}

/// Controls that the space bar presses while they have the focus.
pub(crate) fn pressed_by_space(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    is_html(node, "button")
        || is_html(node, "select")
        || details_for_summary(doc, id).is_some()
        || match input(node) {
            Some(Input::Checkbox | Input::Radio | Input::File) => true,
            Some(Input::Other) => !is_range(node),
            _ => false,
        }
}

/// The radio button an arrow key moves to: the next enabled one of the same
/// group, wrapping around at its ends.
pub(crate) fn arrow_radio(doc: &Document, id: NodeId, key: &str) -> Option<NodeId> {
    let forward = match key {
        "ArrowRight" | "ArrowDown" => true,
        "ArrowLeft" | "ArrowUp" => false,
        _ => return None,
    };
    if input(doc.node(id)) != Some(Input::Radio) {
        return None;
    }
    let name = doc.node(id).attribute("name").filter(|n| !n.is_empty())?;
    let form = owner(doc, id);
    let group: Vec<_> = doc
        .walk(tree_root(doc, id))
        .filter(|&(other, node)| {
            input(node) == Some(Input::Radio)
                && node.attribute("name") == Some(name)
                && owner(doc, other) == form
                && (other == id || !disabled(doc, other))
        })
        .map(|(other, _)| other)
        .collect();
    let index = group.iter().position(|&other| other == id)?;
    let step = if forward { 1 } else { group.len() - 1 };
    Some(group[(index + step) % group.len()]).filter(|&next| next != id)
}

/// The option an arrow key chooses in a closed drop-down list.
pub(crate) fn arrow_option(
    doc: &Document,
    select: NodeId,
    current: Option<NodeId>,
    key: &str,
) -> Option<NodeId> {
    if !is_dropdown(doc.node(select)) {
        return None;
    }
    let options: Vec<_> = select_options(doc, select)
        .into_iter()
        .filter(|&option| Some(option) == current || !option_disabled(doc, option, select))
        .collect();
    let index = options.iter().position(|&option| Some(option) == current);
    let next = match key {
        "ArrowDown" | "ArrowRight" => index.map_or(0, |index| index + 1),
        "ArrowUp" | "ArrowLeft" => index?.checked_sub(1)?,
        "Home" => 0,
        "End" => options.len().checked_sub(1)?,
        _ => return None,
    };
    options
        .get(next)
        .copied()
        .filter(|&option| Some(option) != current)
}

pub(crate) fn select_display_size(node: &Node) -> u32 {
    size_attribute(node).unwrap_or(if node.attribute("multiple").is_some() {
        4
    } else {
        1
    })
}

pub(crate) fn is_dropdown(node: &Node) -> bool {
    is_html(node, "select")
        && node.attribute("multiple").is_none()
        && select_display_size(node) == 1
}

pub(crate) fn option_label(doc: &Document, option: NodeId) -> String {
    doc.node(option)
        .attribute("label")
        .filter(|value| !value.is_empty())
        .map_or_else(|| option_text(doc, option), str::to_owned)
}

#[derive(Default)]
pub(crate) struct FormState {
    pub(crate) image_clicks: HashMap<NodeId, [u32; 2]>,
    // Character offsets, independent of the platform widget toolkit.
    pub(crate) caret: Option<(NodeId, usize, usize)>,
    // Preserve JS offsets even when a UTF-16 boundary splits a surrogate pair.
    pub(crate) text_ranges: HashMap<NodeId, (usize, usize, &'static str)>,
    pub(crate) text_alignments: HashMap<NodeId, crate::layout::TextAlignment>,
    values: HashMap<NodeId, String>,
    checked: HashMap<NodeId, bool>,
    pub(crate) indeterminate: HashSet<NodeId>,
    pub(crate) pointer_focus: bool,
    selections: HashMap<NodeId, Vec<NodeId>>,
    files: HashMap<NodeId, Vec<SelectedFile>>,
    pub(crate) custom_validity: HashMap<NodeId, String>,
    pub(crate) user_edited: HashSet<NodeId>,
    pub(crate) focus: Option<NodeId>,
    pub(crate) active: Option<NodeId>,
    pub(crate) hovered: Option<NodeId>,
    hover_revision: u64,
    pub(crate) modal_dialogs: Vec<(NodeId, Option<NodeId>)>,
    pub(crate) revision: u64,
}

pub(crate) fn focusable(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    if node.attribute("hidden").is_some()
        || std::iter::once(id).chain(ancestors(doc, id)).any(|id| {
            let node = doc.node(id);
            node.namespace() == Some(Namespace::Html) && node.attribute("inert").is_some()
        })
        || !ancestors(doc, id).any(|parent| parent == Document::ROOT)
        || disabled(doc, id)
        || input(node) == Some(Input::Hidden)
    {
        return false;
    }
    node.attribute("tabindex")
        .is_some_and(|index| index.trim().parse::<i32>().is_ok())
        || node
            .attribute("contenteditable")
            .is_some_and(|value| value != "false")
        || matches!(node.name(), Some("audio" | "video")) && node.attribute("controls").is_some()
        || is_html(node, "a") && node.attribute("href").is_some()
        || details_for_summary(doc, id).is_some()
        || matches!(
            node.name(),
            Some("input" | "button" | "select" | "textarea")
        )
}

impl FormState {
    // Hover must repaint :hover, but moving onto a confirmation button does not edit a form.
    pub(crate) fn set_hovered(&mut self, hovered: Option<NodeId>) -> bool {
        if self.hovered == hovered {
            return false;
        }
        self.hovered = hovered;
        self.revision = self.revision.wrapping_add(1);
        self.hover_revision = self.hover_revision.wrapping_add(1);
        true
    }

    pub(crate) fn interaction_revision(&self) -> u64 {
        self.revision.wrapping_sub(self.hover_revision)
    }

    pub(crate) fn has_unsaved_changes(&self) -> bool {
        !self.values.is_empty()
            || !self.checked.is_empty()
            || !self.selections.is_empty()
            || !self.files.is_empty()
            || !self.user_edited.is_empty()
    }

    pub(crate) fn focused(&self, doc: &Document) -> Option<NodeId> {
        self.focus.filter(|&id| focusable(doc, id))
    }
}

impl FormState {
    pub(crate) fn clone_control(&mut self, source: NodeId, target: NodeId) {
        if let Some(value) = self.values.get(&source).cloned() {
            self.values.insert(target, value);
        }
        if let Some(&checked) = self.checked.get(&source) {
            self.checked.insert(target, checked);
        }
    }

    pub(crate) fn first_selected(&self, doc: &Document, select: NodeId) -> Option<(usize, NodeId)> {
        let mut options = option_iter(doc, select).enumerate();
        if let Some(selected) = self.selections.get(&select) {
            if selected.is_empty() {
                return None;
            }
            if selected.len() > 16 {
                let ids: HashSet<_> = selected.iter().copied().collect();
                return options.find(|(_, id)| ids.contains(id));
            }
            return options.find(|(_, id)| selected.contains(id));
        }
        let node = doc.node(select);
        if node.attribute("multiple").is_some() {
            return options.find(|&(_, id)| doc.option_selected(id));
        }
        let mut fallback = None;
        let mut selected = None;
        let single = select_display_size(node) == 1;
        for pair in options {
            if doc.option_selected(pair.1) {
                selected = Some(pair);
            } else if single
                && selected.is_none()
                && fallback.is_none()
                && !option_disabled(doc, pair.1, select)
            {
                fallback = Some(pair);
            }
        }
        selected.or(fallback)
    }

    pub(crate) fn selection(
        &self,
        doc: &Document,
        select: NodeId,
        options: &[NodeId],
    ) -> Vec<NodeId> {
        if let Some(selected) = self.selections.get(&select) {
            if selected.len() > 16 {
                let ids: HashSet<_> = selected.iter().copied().collect();
                return options
                    .iter()
                    .copied()
                    .filter(|id| ids.contains(id))
                    .collect();
            }
            options
                .iter()
                .copied()
                .filter(|option| selected.contains(option))
                .collect()
        } else {
            initially_selected(doc, select, options)
        }
    }

    pub(crate) fn select(&mut self, select: NodeId, options: Vec<NodeId>) {
        self.selections.insert(select, options);
        self.revision += 1;
    }

    pub(crate) fn changed_selections(&self) -> impl Iterator<Item = (NodeId, Option<NodeId>)> + '_ {
        self.selections
            .iter()
            .map(|(&select, options)| (select, options.first().copied()))
    }

    pub(crate) fn value<'a>(&'a self, doc: &'a Document, id: NodeId) -> Cow<'a, str> {
        let node = doc.node(id);
        if input(node) == Some(Input::File) {
            return Cow::Owned(
                self.files(id)
                    .first()
                    .map_or_else(String::new, |file| format!("C:\\fakepath\\{}", file.name)),
            );
        }
        if let Some(value) = self.values.get(&id) {
            return Cow::Borrowed(value);
        }
        match input(node) {
            Some(Input::Textarea) => Cow::Owned(doc.child_text_content(id)),
            Some(Input::Checkbox | Input::Radio) => {
                Cow::Borrowed(node.attribute("value").unwrap_or("on"))
            }
            _ if is_html(node, "input") => {
                values::sanitize(node, node.attribute("value").unwrap_or(""))
            }
            _ => Cow::Borrowed(node.attribute("value").unwrap_or("")),
        }
    }

    pub(crate) fn set_value(&mut self, doc: &Document, id: NodeId, mut value: String) {
        if input(doc.node(id)) == Some(Input::File) {
            if value.is_empty() {
                self.files.remove(&id);
                self.revision += 1;
            }
            return;
        }
        self.user_edited.remove(&id);
        if is_html(doc.node(id), "input") {
            match values::sanitize(doc.node(id), &value) {
                Cow::Owned(clean) => value = clean,
                Cow::Borrowed(clean) if clean != value => value = clean.to_owned(),
                _ => {}
            }
        }
        self.values.insert(id, value);
        self.revision += 1;
    }

    pub(crate) fn set_input_type(&mut self, doc: &mut Document, id: NodeId, value: Option<String>) {
        let old_type = input_type(doc.node(id).attribute_ns(None, "type"));
        let new_type = input_type(value.as_deref());
        let uses_live_value = |kind| {
            !matches!(
                kind,
                "hidden" | "submit" | "image" | "reset" | "button" | "checkbox" | "radio" | "file"
            )
        };
        let old_live = uses_live_value(old_type);
        let new_live = uses_live_value(new_type);
        let reflected_value = (old_live && !new_live && new_type != "file")
            .then(|| self.value(doc, id).into_owned())
            .filter(|value| !value.is_empty());
        if let Some(value) = value {
            doc.set_attribute_ns(
                id,
                crate::html::Attribute {
                    name: "type".into(),
                    value,
                    namespace: None,
                },
            );
        } else {
            doc.remove_attribute_ns(id, None, "type");
        }
        if let Some(value) = reflected_value {
            doc.set_attribute(id, "value".into(), Some(value));
        }
        if old_type != new_type
            && old_live
            && new_live
            && let Some(previous) = self.values.remove(&id)
        {
            self.set_value(doc, id, previous);
        }
        if old_live != new_live || (new_type == "file" && old_type != new_type) {
            self.values.remove(&id);
            self.files.remove(&id);
            self.user_edited.remove(&id);
            self.revision += 1;
        }
    }

    pub(crate) fn reset_control(&mut self, id: NodeId) {
        self.values.remove(&id);
        self.checked.remove(&id);
        self.selections.remove(&id);
        self.files.remove(&id);
        self.user_edited.remove(&id);
        self.text_ranges.remove(&id);
        if self.caret.is_some_and(|(node, _, _)| node == id) {
            self.caret = None;
        }
        // Custom validity and the indeterminate flag are independent of defaults.
        self.revision += 1;
    }

    pub(crate) fn radio_state(&self, doc: &Document, id: NodeId) -> (bool, bool) {
        let node = doc.node(id);
        let Some(name) = node.attribute("name").filter(|n| !n.is_empty()) else {
            return (node.attribute("required").is_some(), self.checked(doc, id));
        };
        let form = owner(doc, id);
        let (mut required, mut checked) = (false, false);
        for (other, entry) in doc.walk(tree_root(doc, id)) {
            if input(entry) == Some(Input::Radio)
                && entry.attribute("name") == Some(name)
                && owner(doc, other) == form
            {
                required |= entry.attribute("required").is_some();
                checked |= self.checked(doc, other);
            }
        }
        (required, checked)
    }

    pub(crate) fn checked(&self, doc: &Document, id: NodeId) -> bool {
        self.checked
            .get(&id)
            .copied()
            .unwrap_or_else(|| doc.node(id).attribute("checked").is_some())
    }

    pub(crate) fn set_checked(
        &mut self,
        doc: &Document,
        id: NodeId,
        checked: bool,
    ) -> Option<NodeId> {
        let node = doc.node(id);
        let mut previous_radio = None;
        if checked
            && input(node) == Some(Input::Radio)
            && let Some(name) = node.attribute("name").filter(|name| !name.is_empty())
        {
            // Only radios in the same tree, with the same form owner and name, form a group.
            let root = ancestors(doc, id).last().unwrap_or(id);
            let form = owner(doc, id);
            for (other, node) in doc.walk(root) {
                if other != id
                    && input(node) == Some(Input::Radio)
                    && node.attribute("name") == Some(name)
                    && owner(doc, other) == form
                    && self.checked(doc, other)
                {
                    self.checked.insert(other, false);
                    previous_radio = Some(other);
                }
            }
        }
        self.checked.insert(id, checked);
        self.revision += 1;
        previous_radio
    }

    pub(crate) fn entry_list(
        &self,
        doc: &Document,
        form: NodeId,
        submitter: Option<NodeId>,
        encoding: &str,
    ) -> Vec<(String, FormEntry)> {
        let mut entries = Vec::new();
        for (id, node) in doc.walk(tree_root(doc, form)) {
            let kind = input(node);
            if !(kind.is_some()
                || is_html(node, "select")
                || is_html(node, "button")
                || node.platform.as_ref().is_some_and(|s| s.form_associated))
                || owner(doc, id) != Some(form)
                || disabled(doc, id)
                || ancestors(doc, id).any(|parent| is_html(doc.node(parent), "datalist"))
            {
                continue;
            }

            let name = node.attribute("name").unwrap_or("");
            if is_image_submitter(node) && Some(id) == submitter {
                let [x, y] = self.image_clicks.get(&id).copied().unwrap_or_default();
                for (coordinate, value) in [("x", x), ("y", y)] {
                    let key = if name.is_empty() {
                        coordinate.into()
                    } else {
                        format!("{name}.{coordinate}")
                    };
                    entries.push((key, FormEntry::Text(value.to_string())));
                }
                continue;
            }
            if name.is_empty() {
                continue;
            }

            if let Some(state) = node.platform.as_ref().filter(|s| s.form_associated) {
                if let Some(value) = &state.form_value {
                    entries.push((name.to_owned(), FormEntry::Text(value.clone())));
                }
                continue;
            }
            if is_html(node, "select") {
                let options = select_options(doc, id);
                for option in self.selection(doc, id, &options) {
                    if !option_disabled(doc, option, id) {
                        entries.push((name.to_owned(), FormEntry::Text(option_value(doc, option))));
                    }
                }
                continue;
            }

            if kind == Some(Input::File) {
                if self.files(id).is_empty() {
                    entries.push((name.to_owned(), FormEntry::File(SelectedFile::empty())));
                } else {
                    entries.extend(
                        self.files(id)
                            .iter()
                            .cloned()
                            .map(|file| (name.to_owned(), FormEntry::File(file))),
                    );
                }
                continue;
            }
            if matches!(kind, Some(Input::Checkbox | Input::Radio)) && !self.checked(doc, id)
                || kind == Some(Input::Other)
                || (kind == Some(Input::Submit) || is_html(node, "button")) && Some(id) != submitter
            {
                continue;
            }
            let value = if kind == Some(Input::Hidden) && name.eq_ignore_ascii_case("_charset_") {
                encoding.into()
            } else {
                self.value(doc, id).into_owned()
            };
            entries.push((name.to_owned(), FormEntry::Text(value)));
        }
        entries
    }
}

pub(crate) const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_SELECTED_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_SELECTED_FILES: usize = 64;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct SelectedFile {
    pub name: String,
    pub mime: String,
    pub modified: u64,
    #[serde(with = "file_bytes")]
    pub bytes: Arc<[u8]>,
}

impl SelectedFile {
    pub(crate) fn empty() -> Self {
        Self {
            name: String::new(),
            mime: "application/octet-stream".into(),
            modified: 0,
            bytes: Arc::from([]),
        }
    }
}

mod file_bytes {
    use super::*;
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<[u8]>, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > MAX_FILE_BYTES.div_ceil(3) * 4 {
            return Err(serde::de::Error::custom("selected file exceeds 8 MiB"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(serde::de::Error::custom)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(serde::de::Error::custom("selected file exceeds 8 MiB"));
        }
        Ok(bytes.into())
    }
}

#[derive(Clone)]
pub(crate) enum FormEntry {
    Text(String),
    File(SelectedFile),
}

impl FormState {
    pub(crate) fn files(&self, id: NodeId) -> &[SelectedFile] {
        self.files.get(&id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn set_files(
        &mut self,
        doc: &Document,
        id: NodeId,
        files: Vec<SelectedFile>,
    ) -> Result<(), &'static str> {
        if input(doc.node(id)) != Some(Input::File) || disabled(doc, id) {
            return Err("file input is unavailable");
        }
        if files.len() > MAX_SELECTED_FILES
            || (files.len() > 1 && doc.node(id).attribute("multiple").is_none())
        {
            return Err("too many selected files");
        }
        let mut total = self
            .files
            .iter()
            .filter(|(node, _)| **node != id)
            .flat_map(|(_, files)| files)
            .map(|file| file.bytes.len())
            .sum::<usize>();
        for file in &files {
            if file.bytes.len() > MAX_FILE_BYTES
                || file.name.len() > 4096
                || file.name.contains(['/', '\\', '\0', '\r', '\n'])
                || file.mime.len() > 256
                || !file
                    .mime
                    .bytes()
                    .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
            {
                return Err("invalid or oversized selected file");
            }
            total = total.saturating_add(file.bytes.len());
            if total > MAX_SELECTED_BYTES {
                return Err("selected files exceed the 16 MiB tab limit");
            }
        }
        self.files.insert(id, files);
        self.revision += 1;
        Ok(())
    }

    pub(crate) fn entries(
        &self,
        doc: &Document,
        form: NodeId,
        submitter: Option<NodeId>,
        encoding: &str,
    ) -> Vec<(String, String)> {
        self.entry_list(doc, form, submitter, encoding)
            .into_iter()
            .map(|(name, value)| {
                (
                    name,
                    match value {
                        FormEntry::Text(text) => text,
                        FormEntry::File(file) => file.name,
                    },
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_discard_protection_covers_text_checks_selection_and_files() {
        let doc = super::super::parse(
            "<input id=t><input id=c type=checkbox><select id=s><option id=o>A</select><input id=f type=file>",
        );
        let id = |name| doc.element_by_id(name).unwrap();
        assert!(!FormState::default().has_unsaved_changes());
        let mut text = FormState::default();
        text.set_value(&doc, id("t"), "draft".into());
        assert!(text.has_unsaved_changes());
        let mut checked = FormState::default();
        checked.set_checked(&doc, id("c"), true);
        assert!(checked.has_unsaved_changes());
        let mut selected = FormState::default();
        selected.select(id("s"), vec![id("o")]);
        assert!(selected.has_unsaved_changes());
        let mut files = FormState::default();
        files
            .set_files(
                &doc,
                id("f"),
                vec![SelectedFile {
                    name: "draft.txt".into(),
                    mime: "text/plain".into(),
                    modified: 0,
                    bytes: b"draft".as_slice().into(),
                }],
            )
            .unwrap();
        assert!(files.has_unsaved_changes());
    }

    #[test]
    fn forms_file_rejection_keeps_the_previous_selection_and_enforces_aggregate_budget() {
        let doc = super::super::parse(
            "<input id=a type=file multiple><input id=b type=file multiple><input id=c type=file>",
        );
        let id = |name| doc.element_by_id(name).unwrap();
        let make = |name: &str, size| SelectedFile {
            name: name.into(),
            mime: "text/plain".into(),
            modified: 0,
            bytes: vec![b'a'; size].into(),
        };
        let mut forms = FormState::default();
        forms
            .set_files(&doc, id("a"), vec![make("kept.txt", 5)])
            .unwrap();
        assert!(
            forms
                .set_files(&doc, id("a"), vec![make("../secret", 1)])
                .is_err()
        );
        assert!(
            forms
                .set_files(&doc, id("a"), vec![make("large", MAX_FILE_BYTES + 1)])
                .is_err()
        );
        assert_eq!(forms.files(id("a"))[0].name, "kept.txt");
        forms
            .set_files(
                &doc,
                id("b"),
                vec![make("one", MAX_FILE_BYTES), make("two", MAX_FILE_BYTES - 5)],
            )
            .unwrap();
        assert!(
            forms
                .set_files(&doc, id("c"), vec![make("over", 1)])
                .is_err()
        );
        forms.set_value(&doc, id("a"), String::new());
        forms
            .set_files(&doc, id("c"), vec![make("fits", 1)])
            .unwrap();
        assert!(
            forms
                .set_files(&doc, id("c"), vec![make("one", 1), make("two", 1)])
                .is_err()
        );
    }
}
