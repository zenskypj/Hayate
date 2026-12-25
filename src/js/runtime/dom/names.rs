//! DOM names and namespace lookup. Store local names in the element and
//! consult the document's sparse namespace data only for qualified names.

use super::*;

fn forbidden(ch: char) -> bool {
    dom_space(ch) || matches!(ch, '\0' | '/' | '>')
}

pub(in crate::js::runtime) fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|ch| forbidden(ch) || ch == '=')
}

pub(super) fn valid_doctype_name(name: &str) -> bool {
    !name.contains(|ch| dom_space(ch) || matches!(ch, '\0' | '>'))
}

fn valid_element_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_alphabetic() {
        return !chars.any(forbidden);
    }
    (!first.is_ascii() || matches!(first, ':' | '_'))
        && chars.all(|ch| {
            !ch.is_ascii() || ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '_')
        })
}

pub(super) fn validate_attribute_namespace(
    namespace: Option<&AttributeNamespace>,
    name: &str,
) -> Result<(), &'static str> {
    validate(
        namespace.map(AttributeNamespace::uri),
        name,
        valid_attribute_name,
    )
    .map(drop)
}

// DOM splits only at the first colon. XML parser name productions are
// different from the rules for names passed to the DOM APIs.
fn validate<'a>(
    namespace: Option<&str>,
    name: &'a str,
    valid_local: fn(&str) -> bool,
) -> Result<(Option<&'a str>, &'a str), &'static str> {
    let (prefix, local) = name
        .split_once(':')
        .map_or((None, name), |(p, l)| (Some(p), l));
    if prefix.is_some_and(|p| p.is_empty() || p.contains(forbidden)) || !valid_local(local) {
        return Err("InvalidCharacterError");
    }
    let declares = name == "xmlns" || prefix == Some("xmlns");
    if prefix.is_some() && namespace.is_none()
        || prefix == Some("xml") && namespace != Some(AttributeNamespace::XML_URI)
        || declares != (namespace == Some(AttributeNamespace::XMLNS_URI))
    {
        return Err("NamespaceError");
    }
    Ok((prefix, local))
}

impl DomState {
    pub(super) fn html_context(&self, node: NodeId) -> bool {
        let owner = self.document.owner_document(node).unwrap_or(node);
        if owner == Document::ROOT {
            self.document.is_html()
        } else {
            !self.xml_documents.contains(&owner)
        }
    }

    pub(super) fn html_attribute_names(&self, node: NodeId) -> bool {
        self.document.node(node).namespace() == Some(Namespace::Html) && self.html_context(node)
    }
}

impl Realm {
    pub(super) fn dom_namespace(&mut self, value: Value) -> RuntimeResult<Option<String>> {
        if value.nullish() {
            return Ok(None);
        }
        let name = self.as_string(value)?.to_string_lossy();
        Ok((!name.is_empty()).then_some(name))
    }

    pub(super) fn element_name<'a>(
        &mut self,
        namespace: Option<&str>,
        name: &'a str,
    ) -> RuntimeResult<(Option<&'a str>, &'a str)> {
        match validate(namespace, name, valid_element_name) {
            Ok(parts) => Ok(parts),
            Err(error) => Err(Fault::Throw(
                self.dom_exception(error.into(), "invalid qualified element name".into())?,
            )),
        }
    }

    pub(super) fn create_element(
        &mut self,
        owner: NodeId,
        arguments: Vec<Value>,
        namespaced: bool,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        if args.len() < 1 + usize::from(namespaced) {
            return Err(Error::new(ErrorKind::Type, "element name is required").into());
        }
        let uri = if namespaced {
            self.dom_namespace(args.next().unwrap())?
        } else {
            None
        };
        let mut name = self.as_string(args.next().unwrap())?.to_string_lossy();
        let is = if let Some(options @ Value::Object(_)) = args.next() {
            let value = self.read_property(&options, &"is".into())?;
            if value == Value::Undefined {
                None
            } else {
                Some(self.as_string(value)?.to_string_lossy())
            }
        } else {
            None
        };
        let (namespace, prefix) = if namespaced {
            let (prefix, local) = self.element_name(uri.as_deref(), &name)?;
            let prefix = prefix.map(str::to_owned);
            if prefix.is_some() {
                name = local.to_owned();
            }
            (
                Namespace::from_uri(uri.as_deref().unwrap_or_default()),
                prefix,
            )
        } else {
            if !valid_element_name(&name) {
                return Err(Fault::Throw(self.dom_exception(
                    "InvalidCharacterError".into(),
                    "invalid element name".into(),
                )?));
            }
            let dom = self.dom.as_ref().unwrap();
            let namespace = if dom.html_context(owner) {
                name.make_ascii_lowercase();
                Namespace::Html
            } else if dom
                .document_mimes
                .get(&owner)
                .is_some_and(|mime| mime == "application/xhtml+xml")
            {
                Namespace::Html
            } else {
                Namespace::Other
            };
            (namespace, None)
        };
        let kind = NodeKind::Element {
            namespace,
            name,
            attributes: Vec::new(),
        };
        let element = self.create_dom_value(kind, owner)?;
        let created = self.node_id(&element)?;
        if prefix.is_some() || (namespace == Namespace::Other && uri.is_some()) {
            self.dom.as_mut().unwrap().document.set_node_namespace(
                created,
                uri.as_deref(),
                prefix.as_deref(),
            );
        }
        if let Some(name) = is {
            self.set_dom_attribute(created, "is".into(), Some(name));
        }
        let upgraded = self.upgrade_created_custom_element(created, owner)?;
        self.dom_value(Some(upgraded))
    }

    pub(super) fn create_attribute(
        &mut self,
        owner: NodeId,
        arguments: Vec<Value>,
        namespaced: bool,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        if args.len() < 1 + usize::from(namespaced) {
            return Err(Error::new(ErrorKind::Type, "attribute name is required").into());
        }
        let namespace = if namespaced {
            self.dom_namespace(args.next().unwrap())?
                .as_deref()
                .map(AttributeNamespace::from_uri)
        } else {
            None
        };
        let mut name = self.as_string(args.next().unwrap())?.to_string_lossy();
        if namespaced {
            if let Err(error) = validate_attribute_namespace(namespace.as_ref(), &name) {
                return Err(Fault::Throw(
                    self.dom_exception(error.into(), name.as_str().into())?,
                ));
            }
        } else {
            if !valid_attribute_name(&name) {
                return Err(Fault::Throw(self.dom_exception(
                    "InvalidCharacterError".into(),
                    "invalid attribute name".into(),
                )?));
            }
            if self.dom.as_ref().unwrap().html_context(owner) {
                name.make_ascii_lowercase();
            }
        }
        let state = Arc::new(std::sync::Mutex::new(crate::html::AttributeState {
            owner: None,
            document: owner,
            value: String::new(),
            script_wrapper: None,
        }));
        self.attribute_node(
            Attribute {
                namespace,
                name,
                value: String::new(),
            },
            state,
        )
    }

    pub(super) fn get_attribute_node(
        &mut self,
        node: NodeId,
        arguments: Vec<Value>,
        namespaced: bool,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        if args.len() < 1 + usize::from(namespaced) {
            return Err(Error::new(ErrorKind::Type, "attribute name is required").into());
        }
        let namespace = if namespaced {
            self.dom_namespace(args.next().unwrap())?
        } else {
            None
        };
        let mut name = self.as_string(args.next().unwrap())?.to_string_lossy();
        let dom = self.dom.as_mut().unwrap();
        if !namespaced && dom.html_attribute_names(node) {
            name.make_ascii_lowercase();
        }
        let NodeKind::Element { attributes, .. } = &dom.document.node(node).kind else {
            unreachable!()
        };
        let found = attributes.iter().find(|a| {
            if namespaced {
                a.namespace.as_ref().map(AttributeNamespace::uri) == namespace.as_deref()
                    && a.local_name() == name
            } else {
                a.name == name
            }
        });
        let Some(attribute) = found.cloned() else {
            return Ok(Value::Null);
        };
        let state = dom.document.track_attribute(node, &attribute);
        self.attribute_node(attribute, state)
    }

    pub(super) fn lookup_namespace(
        &mut self,
        receiver: Value,
        method: DomMethod,
        argument: Option<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "expected a Node").into());
        };
        if !matches!(
            self.objects[id.0].kind,
            ObjectKind::DomNode(_) | ObjectKind::DomAttribute(_)
        ) {
            return Err(Error::new(ErrorKind::Type, "expected a Node").into());
        }
        let value = self.dom_namespace(
            argument
                .ok_or_else(|| Error::new(ErrorKind::Type, "namespace argument is required"))?,
        )?;
        let doc = &self.dom.as_ref().unwrap().document;
        let element = match &self.objects[id.0].kind {
            ObjectKind::DomNode(node) => match &doc.node(*node).kind {
                NodeKind::Document => doc.document_element(*node),
                NodeKind::Element { .. } => Some(*node),
                NodeKind::Fragment | NodeKind::Doctype { .. } => None,
                _ => doc
                    .dom_parent(*node)
                    .filter(|id| doc.node(*id).name().is_some()),
            },
            ObjectKind::DomAttribute(attr) => attr.owner(),
            _ => unreachable!(),
        };
        let prefix = if method == DomMethod::IsDefaultNamespace {
            None
        } else {
            value.as_deref()
        };
        let lookup_prefix = method == DomMethod::LookupPrefix;
        let mut cost = 1usize;
        let found = element.and_then(|element| {
            if lookup_prefix {
                prefix?;
            } else {
                match prefix {
                    Some("xml") => return Some(AttributeNamespace::XML_URI),
                    Some("xmlns") => return Some(AttributeNamespace::XMLNS_URI),
                    _ => {}
                }
            }
            for node in std::iter::successors(Some(element), |&id| doc.dom_parent(id)) {
                let NodeKind::Element { attributes, .. } = &doc.node(node).kind else {
                    break;
                };
                cost = cost.saturating_add(1 + attributes.len());
                let ns = doc.node_namespace(node);
                let p = doc.node_prefix(node);
                if lookup_prefix {
                    if ns == prefix && p.is_some() {
                        return p;
                    }
                } else if p == prefix && ns.is_some() {
                    return ns;
                }
                for attr in attributes {
                    if attr.namespace != Some(AttributeNamespace::Xmlns) {
                        continue;
                    }
                    let declared = attr.name.strip_prefix("xmlns:");
                    if lookup_prefix {
                        if declared.is_some() && Some(attr.value.as_str()) == prefix {
                            return declared;
                        }
                    } else if declared == prefix {
                        return (!attr.value.is_empty()).then_some(attr.value.as_str());
                    }
                }
            }
            None
        });
        let result = if method == DomMethod::IsDefaultNamespace {
            Value::Boolean(value.as_deref() == found)
        } else {
            found.map_or(Value::Null, |s| Value::String(s.into()))
        };
        self.charge(cost)?;
        Ok(result)
    }
}

impl Realm {
    pub(super) fn install_named_node_map(&mut self, prototype: ObjectId) {
        use DomMethod::*;
        for (name, arity, method) in [
            ("item", 1, CollectionItem),
            ("getNamedItem", 1, GetAttributeNode),
            ("getNamedItemNS", 2, GetAttributeNodeNs),
            ("setNamedItem", 1, SetAttributeNode),
            ("setNamedItemNS", 1, SetAttributeNodeNs),
            ("removeNamedItem", 1, RemoveAttribute),
            ("removeNamedItemNS", 2, RemoveAttributeNs),
        ] {
            let function = self.function_builtin(name, arity, Native::NamedNodeMap(method));
            self.install_builtin_method(prototype, name, function);
        }
    }

    pub(in crate::js::runtime) fn attribute_map_call(
        &mut self,
        method: DomMethod,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use DomMethod::*;
        let wrong = || Error::new(ErrorKind::Type, "expected a NamedNodeMap");
        let Value::Object(map) = receiver else {
            return Err(wrong().into());
        };
        let ObjectKind::DomAttributes(node) = self.objects[map.0].kind else {
            return Err(wrong().into());
        };
        match method {
            CollectionItem => {
                let index = args
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "attribute index is required"))?;
                let index = super::super::to_u32(self.as_number(index)?) as usize;
                let key = super::super::PropertyKey::index(index);
                Ok(self
                    .dom_attributes_property(map, node, &key)?
                    .unwrap_or(Value::Null))
            }
            GetAttributeNode | GetAttributeNodeNs => {
                self.get_attribute_node(node, args, method == GetAttributeNodeNs)
            }
            RemoveAttribute | RemoveAttributeNs => {
                let attr = self.get_attribute_node(node, args, method == RemoveAttributeNs)?;
                if attr == Value::Null {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotFoundError".into(),
                        "attribute not found".into(),
                    )?));
                }
                let owner = self.dom_wrapper(node)?;
                self.dom_call(RemoveAttributeNode, Value::Object(owner), vec![attr])
            }
            SetAttributeNode | SetAttributeNodeNs => {
                let owner = self.dom_wrapper(node)?;
                self.dom_call(method, Value::Object(owner), args)
            }
            _ => unreachable!(),
        }
    }
}
