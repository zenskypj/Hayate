use std::collections::HashSet;

use super::{
    Document, Error, ErrorKind, NodeId, NodeKind, ObjectKind, Realm, RuntimeResult, Value,
};

const DISCONNECTED: u8 = 1;
const PRECEDING: u8 = 2;
const FOLLOWING: u8 = 4;
const CONTAINS: u8 = 8;
const CONTAINED_BY: u8 = 16;
const IMPLEMENTATION_SPECIFIC: u8 = 32;

pub(super) const POSITION_FLAGS: [(&str, u8); 6] = [
    ("DOCUMENT_POSITION_DISCONNECTED", DISCONNECTED),
    ("DOCUMENT_POSITION_PRECEDING", PRECEDING),
    ("DOCUMENT_POSITION_FOLLOWING", FOLLOWING),
    ("DOCUMENT_POSITION_CONTAINS", CONTAINS),
    ("DOCUMENT_POSITION_CONTAINED_BY", CONTAINED_BY),
    (
        "DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC",
        IMPLEMENTATION_SPECIFIC,
    ),
];

impl Realm {
    pub(super) fn is_equal_node(
        &mut self,
        receiver: &Value,
        other: Option<&Value>,
    ) -> RuntimeResult<Value> {
        let node = |value: &Value| -> RuntimeResult<_> {
            match value {
                Value::Object(id)
                    if matches!(
                        self.objects[id.0].kind,
                        ObjectKind::DomNode(_) | ObjectKind::DomAttribute(..)
                    ) =>
                {
                    Ok(*id)
                }
                _ => Err(Error::new(ErrorKind::Type, "isEqualNode requires a Node").into()),
            }
        };
        let receiver = node(receiver)?;
        let Some(other) = other else {
            return Err(Error::new(ErrorKind::Type, "isEqualNode requires an argument").into());
        };
        if other.nullish() {
            return Ok(Value::Boolean(false));
        }
        let other = node(other)?;
        if receiver == other {
            return Ok(Value::Boolean(true));
        }
        let dom = self.dom.as_ref().unwrap();
        let document = &dom.document;
        match (&self.objects[receiver.0].kind, &self.objects[other.0].kind) {
            (ObjectKind::DomNode(a), ObjectKind::DomNode(b)) => {
                let mut pending = vec![(*a, *b)];
                while let Some((a, b)) = pending.pop() {
                    self.charge(1)?;
                    if a == b {
                        continue;
                    }
                    let dom = self.dom.as_ref().unwrap();
                    let doc = &dom.document;
                    let a_node = doc.node(a);
                    let b_node = doc.node(b);
                    let a_children = doc.dom_children(a);
                    let b_children = doc.dom_children(b);
                    if a_children.len() != b_children.len()
                        || dom.shadow_hosts.contains_key(&a) != dom.shadow_hosts.contains_key(&b)
                    {
                        return Ok(Value::Boolean(false));
                    }
                    let (equal, work) = equal_node_kinds(&a_node.kind, &b_node.kind);
                    if !equal {
                        return Ok(Value::Boolean(false));
                    }
                    pending.extend(a_children.iter().copied().zip(b_children.iter().copied()));
                    self.charge(work)?;
                }
                Ok(Value::Boolean(true))
            }
            (
                ObjectKind::DomAttribute(a, a_name, a_old),
                ObjectKind::DomAttribute(b, b_name, b_old),
            ) => {
                let attribute = |owner: Option<NodeId>, name: &str| {
                    let NodeKind::Element { attributes, .. } = &document.node(owner?).kind else {
                        return None;
                    };
                    attributes.iter().find(|attr| attr.name == name)
                };
                let a = attribute(*a, a_name);
                let b = attribute(*b, b_name);
                Ok(Value::Boolean(
                    a.and_then(|attr| attr.namespace.as_ref())
                        == b.and_then(|attr| attr.namespace.as_ref())
                        && a.map_or(a_name.as_str(), |attr| attr.local_name())
                            == b.map_or(b_name.as_str(), |attr| attr.local_name())
                        && a.map_or(a_old.as_str(), |attr| attr.value.as_str())
                            == b.map_or(b_old.as_str(), |attr| attr.value.as_str()),
                ))
            }
            _ => Ok(Value::Boolean(false)),
        }
    }

    pub(super) fn compare_document_position(
        &mut self,
        reference: &Value,
        other: &Value,
    ) -> RuntimeResult<Value> {
        let (Value::Object(reference), Value::Object(other)) = (reference, other) else {
            return Err(
                Error::new(ErrorKind::Type, "compareDocumentPosition requires a Node").into(),
            );
        };
        let doc = &self.dom.as_ref().unwrap().document;
        let (reference_node, reference_attr) =
            associated_node(doc, &self.objects[reference.0].kind)?;
        let (other_node, other_attr) = associated_node(doc, &self.objects[other.0].kind)?;
        if reference == other {
            return Ok(Value::Number(0.0));
        }

        let (flags, work) = match (reference_node, other_node) {
            (Some(reference_node), Some(other_node)) => {
                compare(doc, reference_node, reference_attr, other_node, other_attr)
            }
            _ => (DISCONNECTED, 1),
        };
        self.charge(work)?;
        let flags = if flags == DISCONNECTED {
            let order = if other.0 < reference.0 {
                PRECEDING
            } else {
                FOLLOWING
            };
            DISCONNECTED | IMPLEMENTATION_SPECIFIC | order
        } else {
            flags
        };
        Ok(Value::Number(f64::from(flags)))
    }
}

fn equal_node_kinds(a: &NodeKind, b: &NodeKind) -> (bool, usize) {
    let (
        NodeKind::Element {
            namespace: a_ns,
            name: a_name,
            attributes: a_attributes,
        },
        NodeKind::Element {
            namespace: b_ns,
            name: b_name,
            attributes: b_attributes,
        },
    ) = (a, b)
    else {
        return (a == b, 0);
    };
    if a_ns != b_ns || a_name != b_name || a_attributes.len() != b_attributes.len() {
        return (false, 0);
    }
    if a_attributes == b_attributes {
        return (true, a_attributes.len());
    }
    fn key(attribute: &crate::html::Attribute) -> (Option<&str>, &str, &str) {
        (
            attribute
                .namespace
                .as_ref()
                .map(|namespace| namespace.uri()),
            attribute.local_name(),
            &attribute.value,
        )
    }
    let attributes: HashSet<_> = b_attributes.iter().map(key).collect();
    (
        a_attributes
            .iter()
            .all(|attribute| attributes.contains(&key(attribute))),
        a_attributes.len() + b_attributes.len(),
    )
}

fn associated_node<'a>(
    doc: &Document,
    kind: &'a ObjectKind,
) -> RuntimeResult<(Option<NodeId>, Option<&'a str>)> {
    match kind {
        ObjectKind::DomNode(node) => Ok((Some(*node), None)),
        ObjectKind::DomAttribute(owner, name, _) => Ok((
            owner.filter(|&id| doc.node(id).attribute(name).is_some()),
            Some(name.as_str()),
        )),
        _ => Err(Error::new(ErrorKind::Type, "compareDocumentPosition requires a Node").into()),
    }
}

fn compare(
    doc: &Document,
    reference: NodeId,
    reference_attr: Option<&str>,
    other: NodeId,
    other_attr: Option<&str>,
) -> (u8, usize) {
    if reference == other {
        return match (reference_attr, other_attr) {
            (Some(a), Some(b)) if a == b => (0, 1),
            (Some(a), Some(b)) => {
                let NodeKind::Element { attributes, .. } = &doc.node(reference).kind else {
                    unreachable!();
                };
                let other_first = attributes
                    .iter()
                    .find(|attr| attr.name == a || attr.name == b)
                    .is_some_and(|attr| attr.name == b);
                let order = if other_first { PRECEDING } else { FOLLOWING };
                (IMPLEMENTATION_SPECIFIC | order, attributes.len())
            }
            (Some(_), None) => (CONTAINS | PRECEDING, 1),
            (None, Some(_)) => (CONTAINED_BY | FOLLOWING, 1),
            (None, None) => (0, 1),
        };
    }

    let path =
        |node| std::iter::successors(Some(node), |&id| doc.dom_parent(id)).collect::<Vec<_>>();
    let a = path(reference);
    let b = path(other);
    let work = a.len() + b.len();
    let shared = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if shared == 0 {
        return (DISCONNECTED, work);
    }
    if shared == a.len() {
        return (
            FOLLOWING
                | if reference_attr.is_none() {
                    CONTAINED_BY
                } else {
                    0
                },
            work,
        );
    }
    if shared == b.len() {
        return (
            PRECEDING | if other_attr.is_none() { CONTAINS } else { 0 },
            work,
        );
    }
    let siblings = doc.dom_children(a[a.len() - shared]);
    let first_a = a[a.len() - shared - 1];
    let first_b = b[b.len() - shared - 1];
    let other_first = siblings
        .iter()
        .find(|&&id| id == first_a || id == first_b)
        .is_some_and(|&id| id == first_b);
    (
        if other_first { PRECEDING } else { FOLLOWING },
        work + siblings.len(),
    )
}
