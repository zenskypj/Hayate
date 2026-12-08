use std::{borrow::Cow, collections::HashMap};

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
    Other,
}

pub(crate) fn is_html(node: &Node, name: &str) -> bool {
    node.namespace() == Some(Namespace::Html) && node.name() == Some(name)
}

pub(crate) fn input_type(value: Option<&str>) -> &'static str {
    const TYPES: &[&str] = &[
        "hidden", "text", "search", "tel", "url", "email", "password", "date", "month",
        "week", "time", "datetime-local", "number", "range", "color", "checkbox", "radio",
        "file", "submit", "image", "reset", "button",
    ];
    value
        .and_then(|value| TYPES.iter().copied().find(|kind| kind.eq_ignore_ascii_case(value)))
        .unwrap_or("text")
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
            .attribute("type")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("password") => Input::Password,
            Some("checkbox") => Input::Checkbox,
            Some("radio") => Input::Radio,
            Some("hidden") => Input::Hidden,
            Some("submit") => Input::Submit,
            Some("button" | "reset" | "image" | "file" | "range" | "color") => Input::Other,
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

pub(crate) fn owner(doc: &Document, node: NodeId) -> Option<NodeId> {
    if let Some(id) = doc.node(node).attribute("form") {
        return doc
            .element_by_id(id)
            .filter(|&id| is_html(doc.node(id), "form"));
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
    let mut options = Vec::new();
    let mut pending = doc
        .node(select)
        .children
        .iter()
        .rev()
        .map(|&id| (id, false))
        .collect::<Vec<_>>();
    while let Some((id, grouped)) = pending.pop() {
        let node = doc.node(id);
        if is_html(node, "option") {
            options.push(id);
            continue;
        }
        let optgroup = is_html(node, "optgroup");
        if matches!(node.kind, super::NodeKind::Fragment)
            || ["select", "hr", "datalist", "selectedcontent"]
                .iter()
                .any(|name| is_html(node, name))
            || optgroup && grouped
        {
            continue;
        }
        pending.extend(
            node.children
                .iter()
                .rev()
                .map(|&child| (child, grouped || optgroup)),
        );
    }
    options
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

pub(crate) fn option_value(doc: &Document, option: NodeId) -> String {
    doc.node(option).attribute("value").map_or_else(
        || {
            doc.text_content(option)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        },
        str::to_owned,
    )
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
        .filter(|&id| doc.node(id).attribute("selected").is_some());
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

fn select_display_size(node: &Node) -> u32 {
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
        .map_or_else(
            || {
                doc.text_content(option)
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            },
            str::to_owned,
        )
}

#[derive(Default)]
pub(crate) struct FormState {
    pub(crate) text_alignments: HashMap<NodeId, crate::layout::TextAlignment>,
    values: HashMap<NodeId, String>,
    checked: HashMap<NodeId, bool>,
    selections: HashMap<NodeId, Vec<NodeId>>,
    pub(crate) focus: Option<NodeId>,
    pub(crate) active: Option<NodeId>,
    pub(crate) modal_dialogs: Vec<(NodeId, Option<NodeId>)>,
    pub(crate) revision: u64,
}

pub(crate) fn focusable(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    if node.attribute("hidden").is_some()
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
        || is_html(node, "a") && node.attribute("href").is_some()
        || details_for_summary(doc, id).is_some()
        || matches!(
            node.name(),
            Some("input" | "button" | "select" | "textarea")
        )
}

impl FormState {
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

    pub(crate) fn selection(
        &self,
        doc: &Document,
        select: NodeId,
        options: &[NodeId],
    ) -> Vec<NodeId> {
        if let Some(selected) = self.selections.get(&select) {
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
        if let Some(value) = self.values.get(&id) {
            return Cow::Borrowed(value);
        }
        match input(node) {
            Some(Input::Textarea) => Cow::Owned(doc.text_content(id)),
            Some(Input::Checkbox | Input::Radio) => {
                Cow::Borrowed(node.attribute("value").unwrap_or("on"))
            }
            _ => Cow::Borrowed(node.attribute("value").unwrap_or("")),
        }
    }

    pub(crate) fn set_value(&mut self, doc: &Document, id: NodeId, mut value: String) {
        if matches!(input(doc.node(id)), Some(Input::Text | Input::Password)) {
            value.retain(|ch| ch != '\r' && ch != '\n');
        }
        self.values.insert(id, value);
        self.revision += 1;
    }

    pub(crate) fn set_input_type(
        &mut self,
        doc: &mut Document,
        id: NodeId,
        value: Option<String>,
    ) {
        let old_type = input_type(doc.node(id).attribute("type"));
        let new_type = input_type(value.as_deref());
        let uses_live_value = |kind| !matches!(
            kind,
            "hidden" | "submit" | "image" | "reset" | "button" | "checkbox" | "radio" | "file"
        );
        let old_live = uses_live_value(old_type);
        let new_live = uses_live_value(new_type);
        let reflected_value = (old_live && !new_live && new_type != "file")
            .then(|| self.value(doc, id).into_owned())
            .filter(|value| !value.is_empty());
        doc.set_attribute(id, "type".into(), value);
        if let Some(value) = reflected_value {
            doc.set_attribute(id, "value".into(), Some(value));
        }
        if old_live != new_live || (new_type == "file" && old_type != new_type) {
            self.values.remove(&id);
            self.revision += 1;
        }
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

    pub(crate) fn entries(
        &self,
        doc: &Document,
        form: NodeId,
        submitter: Option<NodeId>,
        encoding: &str,
    ) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        for (id, node) in doc.walk(Document::ROOT) {
            let Some(name) = node.attribute("name").filter(|name| !name.is_empty()) else {
                continue;
            };
            let kind = input(node);
            if !(kind.is_some() || is_html(node, "select") || is_html(node, "button"))
                || owner(doc, id) != Some(form)
                || disabled(doc, id)
                || ancestors(doc, id).any(|parent| is_html(doc.node(parent), "datalist"))
            {
                continue;
            }

            if is_html(node, "select") {
                let options = select_options(doc, id);
                for option in self.selection(doc, id, &options) {
                    if !option_disabled(doc, option, id) {
                        entries.push((name.to_owned(), option_value(doc, option)));
                    }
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
            entries.push((name.to_owned(), value));
        }
        entries
    }
}
