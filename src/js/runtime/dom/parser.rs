//! `DOMParser` builds a detached document from a string and hands it to script.

use super::{Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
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
        let mut pending = vec![(Document::ROOT, root)];
        while let Some((from, onto)) = pending.pop() {
            for &child in &source.node(from).children {
                let node = self.create_dom_node(source.node(child).kind.clone(), onto)?;
                if let Some(uri) = source.node_namespace(child) {
                    self.dom
                        .as_mut()
                        .unwrap()
                        .document
                        .set_node_namespace(node, uri);
                }
                let insert = self.dom.as_mut().unwrap().document.insert_dom(
                    onto,
                    Some(node),
                    InsertPosition::Before(None),
                );
                self.dom_tree_result(insert)?;
                pending.push((child, node));
            }
        }
        self.dom_wrapper(root)
    }
}
