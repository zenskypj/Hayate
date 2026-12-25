//! `DOMParser` builds a detached document from a string and hands it to script.

use super::{Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::html::{Document, InsertPosition, Namespace, NodeKind};
use crate::js::runtime::properties::Attributes;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor(ObjectId),
    ParseFromString,
}

impl Realm {
    pub(super) fn install_dom_parser(&mut self) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin(
            "DOMParser",
            0,
            Native::DomParser(Method::Constructor(prototype)),
        );
        self.link_constructor(constructor, prototype);
        let parse = self.function_builtin(
            "parseFromString",
            2,
            Native::DomParser(Method::ParseFromString),
        );
        self.install_builtin_method(prototype, "parseFromString", parse);
        let tag = self.symbol_key(super::super::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("DOMParser".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        self.define_global("DOMParser", constructor);
    }

    pub(in crate::js::runtime) fn construct_dom_parser(
        &mut self,
        prototype: ObjectId,
    ) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::Ordinary)?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn dom_parser_native(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor(_)) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let mut arguments = arguments.into_iter();
        let source = self.as_string(arguments.next().unwrap_or(Value::Undefined))?;
        let kind = self.as_string(arguments.next().unwrap_or(Value::Undefined))?;
        let kind = kind.to_string_lossy();
        let source = source.to_string_lossy();
        self.charge(1 + source.len() / 8)?;
        let parsed = match kind.as_str() {
            "text/html" => crate::html::parse_input(&source, None, true),
            "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml" => {
                match crate::html::parse_xhtml(&source) {
                    Ok(document) => document,
                    Err(crate::html::XhtmlError::Syntax(roxmltree::Error::NoRootNode))
                        if source.contains("<?") || source.contains("<!--") =>
                    {
                        // Preserve a well-formed XML prolog on a missing-root
                        // error, including its processing instructions.
                        let mut recovered = source;
                        recovered.push_str(r#"<parsererror xmlns="http://www.mozilla.org/newlayout/xml/parsererror.xml">No root element</parsererror>"#);
                        match crate::html::parse_xhtml(&recovered) {
                            Ok(document) => document,
                            Err(error) => return self.parser_error_document(&error.to_string()),
                        }
                    }
                    Err(error) => return self.parser_error_document(&error.to_string()),
                }
            }
            _ => {
                return Err(
                    Error::new(ErrorKind::Type, "unsupported document type for DOMParser").into(),
                );
            }
        };
        let document = self.import_document(&parsed, &kind)?;
        Ok(Value::Object(document))
    }

    fn parser_error_document(&mut self, message: &str) -> RuntimeResult<Value> {
        let root = self.create_dom_node(NodeKind::Document, Document::ROOT)?;
        let element = self.create_dom_node(
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "parsererror".to_owned(),
                attributes: Vec::new(),
            },
            root,
        )?;
        let insert = self.dom.as_mut().unwrap().document.insert_dom(
            root,
            Some(element),
            InsertPosition::Before(None),
        );
        self.dom_tree_result(insert)?;
        let text = self.create_dom_node(NodeKind::Text(message.to_owned()), root)?;
        let insert = self.dom.as_mut().unwrap().document.insert_dom(
            element,
            Some(text),
            InsertPosition::Before(None),
        );
        self.dom_tree_result(insert)?;
        self.dom_wrapper(root).map(Value::Object)
    }

    fn import_document(&mut self, source: &Document, mime: &str) -> RuntimeResult<ObjectId> {
        let root = self.create_dom_node(NodeKind::Document, Document::ROOT)?;
        let dom = self.dom.as_mut().unwrap();
        dom.document_mimes.insert(root, mime.to_owned());
        if !source.is_html() {
            dom.xml_documents.insert(root);
        }
        self.reconcile_document(root, source)?;
        self.dom_wrapper(root)
    }

    pub(super) fn open_html_stream(&mut self, root: NodeId) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        let result = dom
            .document
            .insert_dom(root, None, InsertPosition::ReplaceAll);
        self.dom_tree_result(result)?;
        let dom = self.dom.as_mut().unwrap();
        dom.document_writes.insert(root, String::new());
        if root == Document::ROOT {
            dom.ready = super::ReadyState::Loading;
            dom.document.quirks_mode = false;
            dom.document.limited_quirks_mode = false;
        } else {
            dom.document_modes.remove(&root);
        }
        Ok(())
    }

    pub(super) fn write_html_stream(&mut self, root: NodeId, text: &str) -> RuntimeResult<()> {
        if !self
            .dom
            .as_ref()
            .unwrap()
            .document_writes
            .contains_key(&root)
        {
            self.open_html_stream(root)?;
        }
        let stream = self
            .dom
            .as_mut()
            .unwrap()
            .document_writes
            .get_mut(&root)
            .unwrap();
        stream.push_str(text);
        // A token may straddle calls. Reparse the bounded stream and keep
        // existing prefix nodes so wrappers survive subsequent writes.
        let length = stream.len();
        self.charge(1 + length / 4)?;
        let source = crate::html::parse_input(
            &self.dom.as_ref().unwrap().document_writes[&root],
            None,
            true,
        );
        self.reconcile_document(root, &source)
    }

    pub(super) fn close_html_stream(&mut self, root: NodeId) -> RuntimeResult<()> {
        let Some(stream) = self.dom.as_mut().unwrap().document_writes.remove(&root) else {
            return Ok(());
        };
        if stream.is_empty() {
            self.reconcile_document(root, &crate::html::parse_input("", None, true))?;
        }
        if root == Document::ROOT {
            self.dom.as_mut().unwrap().ready = super::ReadyState::Interactive;
        }
        let document = self.dom_wrapper(root)?;
        self.dispatch_listeners(document, "DOMContentLoaded", true);
        if self
            .dom
            .as_ref()
            .unwrap()
            .document_writes
            .contains_key(&root)
        {
            return Ok(());
        }
        if root == Document::ROOT {
            self.dom.as_mut().unwrap().ready = super::ReadyState::Complete;
            self.dispatch_listeners(ObjectId::GLOBAL, "load", false);
        } else if let Value::Object(proxy) = self.blank_frame_view(document)
            && self.blank_document_frame(root).is_some()
        {
            self.dispatch_listeners(proxy, "load", false);
        }
        Ok(())
    }

    fn reconcile_document(&mut self, root: NodeId, source: &Document) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        if root == Document::ROOT {
            dom.document.quirks_mode = source.quirks_mode;
            dom.document.limited_quirks_mode = source.limited_quirks_mode;
        } else {
            dom.document_modes
                .insert(root, (source.quirks_mode, source.limited_quirks_mode));
        }
        let mut pending = vec![(Document::ROOT, root)];
        while let Some((from, onto)) = pending.pop() {
            let document = &self.dom.as_ref().unwrap().document;
            let existing = document.dom_children(onto).to_vec();
            let children = source.dom_children(from);
            self.charge(existing.len() + children.len() + 1)?;
            let document = &self.dom.as_ref().unwrap().document;
            let common = existing
                .iter()
                .zip(children)
                .take_while(|(old, new)| document.node(**old).kind == source.node(**new).kind)
                .count();
            for &id in &existing[common..] {
                self.dom.as_mut().unwrap().document.remove_child(onto, id);
            }
            for (index, &child) in children.iter().enumerate() {
                let node = if index < common {
                    existing[index]
                } else {
                    self.create_dom_node(source.node(child).kind.clone(), root)?
                };
                if source.node(child).name().is_some() {
                    self.dom.as_mut().unwrap().document.set_node_namespace(
                        node,
                        source.node_namespace(child),
                        source.node_prefix(child),
                    );
                }
                if index >= common {
                    let insert = self.dom.as_mut().unwrap().document.insert_dom(
                        onto,
                        Some(node),
                        InsertPosition::Before(None),
                    );
                    self.dom_tree_result(insert)?;
                }
                let target = self
                    .dom
                    .as_ref()
                    .unwrap()
                    .document
                    .template_content(node)
                    .unwrap_or(node);
                pending.push((source.template_content(child).unwrap_or(child), target));
            }
        }
        Ok(())
    }
}
