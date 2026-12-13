//! The legacy HTMLAllCollection is callable and falsy, but is still a
//! SameObject collection. Named subcollections are ordinary HTMLCollections.
use super::{
    Collection, Error, ErrorKind, Namespace, NodeKind, ObjectId, ObjectKind, Realm, RuntimeResult,
    Value,
};

pub(super) fn reflects_name(node: &crate::html::Node) -> bool {
    node.namespace() == Some(Namespace::Html)
        && matches!(
            node.name(),
            Some(
                "a" | "button"
                    | "embed"
                    | "form"
                    | "frame"
                    | "frameset"
                    | "iframe"
                    | "img"
                    | "input"
                    | "map"
                    | "meta"
                    | "object"
                    | "select"
                    | "textarea"
            )
        )
}

pub(super) fn matches(node: &crate::html::Node, name: &str) -> bool {
    node.attribute("id") == Some(name)
        || reflects_name(node) && node.attribute("name") == Some(name)
}

impl Realm {
    pub(in crate::js::runtime) fn document_all(&mut self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        if !matches!(dom.document.node(node).kind, NodeKind::Document) {
            return Err(Error::new(ErrorKind::Type, "Document receiver required").into());
        }
        if let Some(&id) = dom.all_collections.get(&node) {
            return Ok(Value::Object(id));
        }
        let id = self
            .new_dom_collection(Collection::All(node))?
            .with_html_dda();
        self.dom.as_mut().unwrap().all_collections.insert(node, id);
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn all_item(
        &mut self,
        id: ObjectId,
        argument: Option<Value>,
        named: bool,
    ) -> RuntimeResult<Value> {
        let Some(value) = argument else {
            if named {
                return Err(Error::new(ErrorKind::Type, "a name is required").into());
            }
            return Ok(Value::Null);
        };
        if !named && value == Value::Undefined {
            return Ok(Value::Null);
        }
        let key = self.as_string(value)?;
        if !named && let Some(index) = super::super::array_index(key.units()) {
            let (node, _) = self.dom_collection_lookup(id, Some(index as usize))?;
            return self.dom_value(node);
        }
        self.all_named(id, &key.to_string_lossy())
    }

    pub(super) fn all_named(&mut self, id: ObjectId, name: &str) -> RuntimeResult<Value> {
        if name.is_empty() {
            return Ok(Value::Null);
        }
        let ObjectKind::DomCollection(Collection::All(root)) = self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "HTMLAllCollection receiver required").into());
        };
        self.charge(self.dom.as_ref().unwrap().document.node_count())?;
        let (first, multiple) = {
            let mut nodes = self
                .dom
                .as_ref()
                .unwrap()
                .document
                .walk(root)
                .skip(1)
                .filter_map(|(id, node)| matches(node, name).then_some(id));
            (nodes.next(), nodes.next().is_some())
        };
        if multiple {
            Ok(Value::Object(self.new_dom_collection(
                Collection::AllNamed(root, name.to_owned()),
            )?))
        } else {
            self.dom_value(first)
        }
    }
}
