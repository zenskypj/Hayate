//! Private storage used by the Range/NodeIterator prelude. No JavaScript
//! callbacks run while the cursor mutex is held.
use std::sync::{Arc, Mutex};

use super::{Document, Error, ErrorKind, NodeKind, ObjectKind, Realm, RuntimeResult, Value};
use crate::html::LiveCursor;

impl Realm {
    pub(super) fn live_cursor_native(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let operation = super::super::to_u32(self.as_number(arg(0))?);
        // Operations 9–13 read the current tree without materializing
        // intermediate JS wrappers or live childNodes collections.
        if (9..=13).contains(&operation) {
            let node = self.node_id(&arg(1))?;
            let dom = self.dom.as_ref().unwrap();
            let doc = &dom.document;
            let result = match operation {
                9 => return Ok(Value::Number(doc.sibling_slices(node).0.len() as f64)),
                10 => Some(dom.tree_root(node, false)),
                11 => {
                    return Ok(Value::Boolean(
                        doc.includes_node(node, self.node_id(&arg(2))?),
                    ));
                }
                12 => return Ok(Value::Number(doc.dom_children(node).len() as f64)),
                _ => {
                    let root = self.node_id(&arg(2))?;
                    if arg(3).truthy() {
                        if node == root {
                            None
                        } else if let Some(&previous) = doc.sibling_slices(node).0.last() {
                            let mut last = previous;
                            while let Some(&child) = doc.dom_children(last).last() {
                                last = child;
                            }
                            Some(last)
                        } else {
                            doc.dom_parent(node)
                        }
                    } else {
                        doc.dom_children(node)
                            .first()
                            .copied()
                            .or_else(|| doc.following_subtree(node, root))
                    }
                }
            };
            return self.dom_value(result);
        }
        if (20..=25).contains(&operation) {
            let extra = arguments.get(2..).unwrap_or_default();
            return self.svg_native(operation - 20, arg(1), extra);
        }
        // The client rectangles of part of a text node.
        if operation == 14 {
            let node = self.node_id(&arg(1))?;
            let [start, end] = [
                super::super::to_u32(self.as_number(arg(2))?) as usize,
                super::super::to_u32(self.as_number(arg(3))?) as usize,
            ];
            let rects = self.text_client_rects(node, start, end)?;
            return self.rect_list(rects);
        }
        if matches!(operation, 0 | 1 | 7 | 8) {
            let node = self.node_id(&arg(1))?;
            if operation == 8
                && !matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                )
            {
                return Err(Error::new(ErrorKind::Type, "Document receiver required").into());
            }
            if operation >= 7 {
                return Ok(arg(1));
            }
            let state = if operation == 0 {
                LiveCursor::Range {
                    start: (node, 0),
                    end: (node, 0),
                }
            } else {
                LiveCursor::Iterator {
                    root: node,
                    reference: (node, true),
                    candidate: None,
                }
            };
            let cursor = Arc::new(Mutex::new(state));
            let object = self.object(ObjectKind::DomCursor(cursor.clone()))?;
            self.dom.as_mut().unwrap().document.register_cursor(&cursor);
            return Ok(Value::Object(object));
        }
        let Value::Object(id) = arg(1) else {
            return Err(Error::new(ErrorKind::Type, "DOM cursor required").into());
        };
        let ObjectKind::DomCursor(cursor) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "DOM cursor required").into());
        };
        let cursor = cursor.clone();
        match operation {
            2 => {
                let field = super::super::to_u32(self.as_number(arg(2))?);
                let node = {
                    let state = cursor.lock().unwrap();
                    match &*state {
                        LiveCursor::Range { start, end } => match field {
                            0 => Some(start.0),
                            1 => return Ok(Value::Number(start.1 as f64)),
                            2 => Some(end.0),
                            _ => return Ok(Value::Number(end.1 as f64)),
                        },
                        LiveCursor::Iterator {
                            root,
                            reference,
                            candidate,
                        } => match field {
                            0 => Some(reference.0),
                            1 => return Ok(Value::Boolean(reference.1)),
                            2 => candidate.map(|point| point.0),
                            3 => return Ok(Value::Boolean(candidate.is_some_and(|point| point.1))),
                            _ => Some(*root),
                        },
                    }
                };
                self.dom_value(node)
            }
            3 => {
                let start = (
                    self.node_id(&arg(2))?,
                    super::super::to_u32(self.as_number(arg(3))?) as usize,
                );
                let end = (
                    self.node_id(&arg(4))?,
                    super::super::to_u32(self.as_number(arg(5))?) as usize,
                );
                *cursor.lock().unwrap() = LiveCursor::Range { start, end };
                Ok(Value::Undefined)
            }
            4..=6 => {
                let node = if operation == 5 {
                    Some(self.node_id(&arg(2))?)
                } else {
                    None
                };
                if let LiveCursor::Iterator {
                    reference,
                    candidate,
                    ..
                } = &mut *cursor.lock().unwrap()
                {
                    match operation {
                        4 => *candidate = Some(*reference),
                        5 => *candidate = Some((node.unwrap(), arg(3).truthy())),
                        _ => {
                            if arg(2).truthy()
                                && let Some(point) = *candidate
                            {
                                *reference = point;
                            }
                            *candidate = None;
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            _ => Err(Error::new(ErrorKind::Type, "invalid DOM cursor operation").into()),
        }
    }

    pub(super) fn split_text_node(
        &mut self,
        node: crate::html::NodeId,
        value: Value,
    ) -> RuntimeResult<Value> {
        let text = match &self.dom.as_ref().unwrap().document.node(node).kind {
            NodeKind::Text(text) => text.clone(),
            _ => return Err(Error::new(ErrorKind::Type, "Text receiver required").into()),
        };
        let length = text.encode_utf16().count();
        let offset = self.character_data_offset(value, length)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let owner = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .owner_document(node)
            .unwrap_or(Document::ROOT);
        let tail = self.create_dom_node(
            NodeKind::Text(String::from_utf16_lossy(&units[offset..])),
            owner,
        )?;
        if let Some(parent) = self.dom.as_ref().unwrap().document.dom_parent(node) {
            let children = self.dom.as_ref().unwrap().document.dom_children(parent);
            let index = children.iter().position(|&id| id == node).unwrap();
            let next = children.get(index + 1).copied();
            self.dom_insert(parent, Some(tail), super::InsertPosition::Before(next))?;
            self.dom
                .as_mut()
                .unwrap()
                .document
                .cursor_split(node, tail, offset);
        }
        self.dom.as_mut().unwrap().document.replace_character_data(
            node,
            offset,
            length - offset,
            "",
        );
        self.dom_value(Some(tail))
    }
}
