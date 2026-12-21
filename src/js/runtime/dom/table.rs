//! HTML table DOM. The table's rows have a defined order that can differ
//! from child order, and must never include rows belonging to nested tables.
use super::{
    Collection, Document, Error, ErrorKind, Fault, InsertPosition, Namespace, Native, NodeId,
    NodeKind, ObjectId, ObjectKind, Realm, RuntimeResult, TreeError, Value, forms,
};
use crate::html::numbers::non_negative_integer;
use crate::js::runtime::to_u32;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) struct Method {
    tags: &'static [&'static str],
    name: &'static str,
    write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::js::runtime) enum List {
    Rows,
    Bodies,
    Cells,
}

impl List {
    fn items(self, doc: &Document, root: NodeId) -> Vec<NodeId> {
        let children = doc.dom_children(root).iter().copied();
        let is = |node, tag| forms::is_html(doc.node(node), tag);
        match self {
            Self::Cells => children.filter(|&n| is(n, "td") || is(n, "th")).collect(),
            Self::Bodies => children.filter(|&n| is(n, "tbody")).collect(),
            Self::Rows if !is(root, "table") => children.filter(|&n| is(n, "tr")).collect(),
            Self::Rows => {
                let mut head = Vec::new();
                let mut body = Vec::new();
                let mut foot = Vec::new();
                for n in children {
                    let rows = if is(n, "thead") {
                        &mut head
                    } else if is(n, "tfoot") {
                        &mut foot
                    } else if is(n, "tbody") {
                        &mut body
                    } else {
                        if is(n, "tr") {
                            body.push(n);
                        }
                        continue;
                    };
                    rows.extend(doc.dom_children(n).iter().copied().filter(|&n| is(n, "tr")));
                }
                head.extend(body);
                head.extend(foot);
                head
            }
        }
    }
}

fn table_child(doc: &Document, parent: NodeId, tag: &str) -> Option<NodeId> {
    doc.dom_children(parent)
        .iter()
        .copied()
        .find(|&id| forms::is_html(doc.node(id), tag))
}

fn part(name: &str) -> Option<&'static str> {
    match name {
        "tHead" | "createTHead" | "deleteTHead" => Some("thead"),
        "tFoot" | "createTFoot" | "deleteTFoot" => Some("tfoot"),
        "caption" | "createCaption" | "deleteCaption" => Some("caption"),
        "createTBody" => Some("tbody"),
        _ => None,
    }
}

fn attribute(name: &str) -> String {
    match name {
        "ch" => "char".into(),
        "chOff" => "charoff".into(),
        _ => name.to_ascii_lowercase(),
    }
}

impl Realm {
    pub(super) fn install_table_api(&mut self, prototype: ObjectId, tags: &'static [&'static str]) {
        let (attrs, operations): (&[&str], &[&str]) = match tags.first().copied() {
            Some("table") => (
                &[
                    "caption",
                    "tHead",
                    "tFoot",
                    "tBodies",
                    "rows",
                    "align",
                    "bgColor",
                    "border",
                    "cellPadding",
                    "cellSpacing",
                    "frame",
                    "rules",
                    "summary",
                    "width",
                ],
                &[
                    "insertRow",
                    "deleteRow",
                    "createCaption",
                    "deleteCaption",
                    "createTHead",
                    "deleteTHead",
                    "createTFoot",
                    "deleteTFoot",
                    "createTBody",
                ],
            ),
            Some("tr") => (
                &[
                    "rowIndex",
                    "sectionRowIndex",
                    "cells",
                    "align",
                    "ch",
                    "chOff",
                    "vAlign",
                    "bgColor",
                ],
                &["insertCell", "deleteCell"],
            ),
            Some("thead" | "tbody" | "tfoot") => (
                &["rows", "align", "ch", "chOff", "vAlign"],
                &["insertRow", "deleteRow"],
            ),
            Some("td" | "th") => (
                &[
                    "cellIndex",
                    "colSpan",
                    "rowSpan",
                    "headers",
                    "scope",
                    "abbr",
                    "align",
                    "axis",
                    "height",
                    "width",
                    "ch",
                    "chOff",
                    "noWrap",
                    "vAlign",
                    "bgColor",
                ],
                &[],
            ),
            Some("col" | "colgroup") => (&["span", "align", "ch", "chOff", "vAlign", "width"], &[]),
            Some("caption") => (&["align"], &[]),
            _ => return,
        };
        let native = |name, write| Native::Table(Method { tags, name, write });
        for &name in attrs {
            let get = self.function_builtin(&format!("get {name}"), 0, native(name, false));
            let set = (!matches!(
                name,
                "rows" | "cells" | "tBodies" | "rowIndex" | "sectionRowIndex" | "cellIndex"
            ))
            .then(|| {
                Value::Object(self.function_builtin(&format!("set {name}"), 1, native(name, true)))
            });
            self.define_accessor(prototype, name, Value::Object(get), set, true);
        }
        for &name in operations {
            let arity = u8::from(matches!(name, "deleteRow" | "deleteCell"));
            let id = self.function_builtin(name, arity, native(name, false));
            self.install_builtin_method(prototype, name, id);
        }
    }

    pub(super) fn table_collection_item(
        &mut self,
        id: ObjectId,
        index: Option<usize>,
    ) -> RuntimeResult<(Option<NodeId>, usize)> {
        let doc = &self.dom.as_ref().unwrap().document;
        let ObjectKind::DomCollection(Collection::Table(root, kind, cache)) =
            &mut self.objects[id.0].kind
        else {
            unreachable!()
        };
        if cache.as_ref().is_none_or(|(rev, _)| *rev != doc.revision) {
            *cache = Some((doc.revision, kind.items(doc, *root)));
            let cost = 1 + doc.dom_children(*root).len() + cache.as_ref().unwrap().1.len();
            self.charge(cost)?;
        }
        let ObjectKind::DomCollection(Collection::Table(_, _, Some((_, items)))) =
            &self.objects[id.0].kind
        else {
            unreachable!()
        };
        Ok((
            index.and_then(|index| items.get(index).copied()),
            items.len(),
        ))
    }

    fn table_list(&mut self, node: NodeId, kind: List) -> RuntimeResult<Value> {
        let key = (node, kind);
        if let Some(&id) = self.dom.as_ref().unwrap().table_collections.get(&key) {
            return Ok(Value::Object(id));
        }
        let id = self.new_dom_collection(Collection::Table(node, kind, None))?;
        self.dom.as_mut().unwrap().table_collections.insert(key, id);
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn table_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let doc = &self.dom.as_ref().unwrap().document;
        let element = doc.node(node);
        if !method.tags.iter().any(|tag| forms::is_html(element, tag)) {
            return Err(Error::new(ErrorKind::Type, "Incompatible HTML table receiver").into());
        }
        let name = method.name;
        let arg = args.first().cloned().unwrap_or(Value::Undefined);
        if let Some(tag) = part(name) {
            let old = table_child(doc, node, tag);
            if method.write {
                let target = if arg.nullish() {
                    None
                } else {
                    Some(self.node_id(&arg)?)
                };
                if let Some(target) = target
                    && !forms::is_html(doc.node(target), tag)
                {
                    if tag == "caption"
                        || !matches!(doc.node(target).name(), Some("thead" | "tbody" | "tfoot"))
                    {
                        return Err(Error::new(ErrorKind::Type, "Invalid table child").into());
                    }
                    self.dom_tree_result(Err(TreeError::Hierarchy))?;
                }
                if let Some(old) = old {
                    self.dom.as_mut().unwrap().document.detach(old);
                }
                if let Some(target) = target {
                    self.place_table_part(node, target, tag)?;
                }
                return Ok(Value::Undefined);
            }
            if name.starts_with("delete") {
                if let Some(old) = old {
                    self.dom.as_mut().unwrap().document.detach(old);
                }
                return Ok(Value::Undefined);
            }
            if name.starts_with("create") && (old.is_none() || tag == "tbody") {
                let target = self.new_table_node(node, tag)?;
                self.place_table_part(node, target, tag)?;
                return self.dom_value(Some(target));
            }
            return self.dom_value(old);
        }
        match name {
            "tBodies" => self.table_list(node, List::Bodies),
            "rows" => self.table_list(node, List::Rows),
            "cells" => self.table_list(node, List::Cells),
            "rowIndex" | "sectionRowIndex" | "cellIndex" => {
                let cell = name == "cellIndex";
                let owner = element.parent.and_then(|parent| {
                    let parent_node = doc.node(parent);
                    if cell {
                        return forms::is_html(parent_node, "tr").then_some(parent);
                    }
                    if forms::is_html(parent_node, "table") {
                        return Some(parent);
                    }
                    if !matches!(parent_node.name(), Some("thead" | "tfoot" | "tbody")) {
                        return None;
                    }
                    if name == "sectionRowIndex" {
                        return Some(parent);
                    }
                    parent_node
                        .parent
                        .filter(|&p| forms::is_html(doc.node(p), "table"))
                });
                let items = owner
                    .map(|owner| if cell { List::Cells } else { List::Rows }.items(doc, owner))
                    .unwrap_or_default();
                self.charge(items.len())?;
                Ok(Value::Number(
                    items
                        .iter()
                        .position(|&id| id == node)
                        .map_or(-1.0, |n| n as f64),
                ))
            }
            "deleteCell" | "deleteRow" | "insertCell" | "insertRow" => {
                let insert = name.starts_with("insert");
                if !insert && args.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "Missing table index").into());
                }
                let index = if insert && arg == Value::Undefined {
                    -1
                } else {
                    to_u32(self.as_number(arg)?) as i32
                };
                self.edit_table(node, name.ends_with("Cell"), insert, index)
            }
            _ if method.write => {
                let text = match name {
                    "noWrap" => arg.truthy().then(String::new),
                    "colSpan" | "rowSpan" | "span" => {
                        let n = to_u32(self.as_number(arg)?);
                        let invalid = n > i32::MAX as u32 || n == 0 && name != "rowSpan";
                        Some(if invalid { 1 } else { n }.to_string())
                    }
                    "bgColor" | "cellPadding" | "cellSpacing" if arg == Value::Null => {
                        Some(String::new())
                    }
                    _ => Some(self.as_string(arg)?.to_string_lossy()),
                };
                self.set_dom_attribute(node, attribute(name), text);
                Ok(Value::Undefined)
            }
            _ => {
                let attr = element.attribute(&attribute(name));
                Ok(match name {
                    "noWrap" => Value::Boolean(attr.is_some()),
                    "colSpan" | "rowSpan" | "span" => {
                        let n = attr.and_then(non_negative_integer).unwrap_or(1);
                        Value::Number(f64::from(if name == "rowSpan" {
                            n.min(65534)
                        } else {
                            n.clamp(1, 1000)
                        }))
                    }
                    "scope" => {
                        let value = attr.unwrap_or_default().to_ascii_lowercase();
                        Value::String(
                            if matches!(value.as_str(), "row" | "col" | "rowgroup" | "colgroup") {
                                value
                            } else {
                                String::new()
                            }
                            .as_str()
                            .into(),
                        )
                    }
                    _ => Value::String(attr.unwrap_or_default().into()),
                })
            }
        }
    }

    fn new_table_node(&mut self, parent: NodeId, tag: &str) -> RuntimeResult<NodeId> {
        let doc = &self.dom.as_ref().unwrap().document;
        let owner = doc.owner_document(parent).unwrap_or(Document::ROOT);
        self.create_dom_node(
            NodeKind::Element {
                namespace: Namespace::Html,
                name: tag.into(),
                attributes: Vec::new(),
            },
            owner,
        )
    }

    fn place_table_part(&mut self, table: NodeId, part: NodeId, tag: &str) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        let children = doc.dom_children(table);
        let before = match tag {
            "caption" => children.first().copied(),
            "thead" => children.iter().copied().find(|&id| {
                doc.node(id)
                    .name()
                    .is_some_and(|tag| !matches!(tag, "caption" | "colgroup"))
            }),
            "tbody" => children
                .iter()
                .rposition(|&n| forms::is_html(doc.node(n), "tbody"))
                .and_then(|i| children.get(i + 1))
                .copied(),
            _ => None,
        };
        self.dom_insert(table, Some(part), InsertPosition::Before(before))
    }

    fn edit_table(
        &mut self,
        node: NodeId,
        cell: bool,
        insert: bool,
        index: i32,
    ) -> RuntimeResult<Value> {
        let doc = &self.dom.as_ref().unwrap().document;
        let rows = if cell { List::Cells } else { List::Rows }.items(doc, node);
        let table = forms::is_html(doc.node(node), "table");
        let count = rows.len() as i64;
        if index < -1 || i64::from(index) > count || !insert && i64::from(index) == count {
            return Err(Fault::Throw(self.dom_exception(
                "IndexSizeError".into(),
                "Invalid table index".into(),
            )?));
        }
        let index = if index < 0 {
            rows.len().saturating_sub(usize::from(!insert))
        } else {
            index as usize
        };
        let reference = rows.get(index).copied();
        self.charge(1 + rows.len())?;
        if !insert {
            if let Some(id) = reference {
                self.dom.as_mut().unwrap().document.detach(id);
            }
            return Ok(Value::Undefined);
        }
        let doc = &self.dom.as_ref().unwrap().document;
        let mut new_body = false;
        let parent = if !table {
            node
        } else if let Some(&row) = rows.get(index).or_else(|| rows.last()) {
            doc.node(row).parent.unwrap()
        } else if let Some(&body) = List::Bodies.items(doc, node).last() {
            body
        } else {
            new_body = true;
            self.new_table_node(node, "tbody")?
        };
        let id = self.new_table_node(parent, if cell { "td" } else { "tr" })?;
        self.dom_insert(parent, Some(id), InsertPosition::Before(reference))?;
        if new_body {
            self.dom_insert(node, Some(parent), InsertPosition::Before(None))?;
        }
        self.dom_value(Some(id))
    }
}
