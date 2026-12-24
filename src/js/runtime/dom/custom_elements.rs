use crate::hash::{HashMap, HashSet};
use std::{collections::VecDeque, rc::Rc};

use crate::html::{CustomElementMutation, Document, Namespace, NodeId, NodeKind};

use super::{Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::js::runtime::PropertyKey;
use crate::js::runtime::{properties::Attributes, symbols::WellKnown};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Define,
    Get,
    GetName,
    WhenDefined,
    Upgrade,
}

struct Definition {
    extends: Option<String>,
    form_associated: bool,
    constructor: ObjectId,
    connected: Value,
    disconnected: Value,
    moved: Value,
    attribute_changed: Value,
    observed: HashSet<String>,
}

struct Construction {
    constructor: ObjectId,
    node: NodeId,
    entered: bool,
}

pub(super) struct Registry {
    object: ObjectId,
    definitions: HashMap<String, Rc<Definition>>,
    constructors: HashMap<ObjectId, String>,
    waiting: HashMap<String, ObjectId>,
    elements: HashMap<NodeId, Option<Rc<Definition>>>,
    constructing: Vec<Construction>,
    reactions: HashMap<NodeId, VecDeque<CustomElementMutation>>,
    defining: bool,
}

impl Registry {
    pub(super) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.object(self.object);
        for definition in self.definitions.values() {
            mark.object(definition.constructor);
            for value in [
                &definition.connected,
                &definition.disconnected,
                &definition.moved,
                &definition.attribute_changed,
            ] {
                mark.value(value);
            }
        }
        for &constructor in self.constructors.keys() {
            mark.object(constructor);
        }
        for &constructor in self.waiting.values() {
            mark.object(constructor);
        }
        for construction in &self.constructing {
            mark.object(construction.constructor);
        }
    }
}

fn valid_custom_name(name: &str) -> bool {
    if !name.starts_with(|ch: char| ch.is_ascii_lowercase()) || !name.contains('-') {
        return false;
    }
    if matches!(
        name,
        "annotation-xml"
            | "color-profile"
            | "font-face"
            | "font-face-src"
            | "font-face-uri"
            | "font-face-format"
            | "font-face-name"
            | "missing-glyph"
    ) {
        return false;
    }
    name.chars().all(|ch| {
        matches!(ch,
            '-' | '.' | '0'..='9' | '_' | 'a'..='z' | '\u{b7}'
            | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{37d}'
            | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{203f}'..='\u{2040}'
            | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
            | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}'
        )
    })
}

impl Realm {
    pub(super) fn install_custom_elements(&mut self) -> Registry {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin(
            "CustomElementRegistry",
            0,
            Native::CustomElements(Method::Constructor),
        );
        self.link_constructor(constructor, prototype);
        self.define_global("CustomElementRegistry", constructor);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("CustomElementRegistry".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        for (name, length, method) in [
            ("define", 2, Method::Define),
            ("get", 1, Method::Get),
            ("getName", 1, Method::GetName),
            ("whenDefined", 1, Method::WhenDefined),
            ("upgrade", 1, Method::Upgrade),
        ] {
            let function = self.function_builtin(name, length, Native::CustomElements(method));
            self.install_builtin_method(prototype, name, function);
        }
        let object = self.builtin(ObjectKind::Ordinary);
        self.objects[object.0].prototype = Some(prototype);
        self.define_global("customElements", object);
        Registry {
            object,
            definitions: HashMap::default(),
            constructors: HashMap::default(),
            waiting: HashMap::default(),
            elements: HashMap::default(),
            constructing: Vec::new(),
            reactions: HashMap::default(),
            defining: false,
        }
    }

    fn custom_registry(&mut self) -> &mut Registry {
        &mut self
            .dom
            .as_mut()
            .expect("custom elements require a Document")
            .custom_elements
    }

    fn custom_element_error(&mut self, name: &str, message: &str) -> RuntimeResult<Value> {
        Err(Fault::Throw(
            self.dom_exception(name.into(), message.into())?,
        ))
    }

    pub(in crate::js::runtime) fn custom_elements_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        if receiver != Value::Object(self.custom_registry().object) {
            return Err(
                Error::new(ErrorKind::Type, "CustomElementRegistry receiver required").into(),
            );
        }
        let first = arguments.first().cloned().ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                "CustomElementRegistry method requires an argument",
            )
        })?;
        match method {
            Method::Define => {
                let name = self.as_string(first)?.to_string_lossy();
                let constructor = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let mut base = None;
                if !matches!(
                    arguments.get(2),
                    None | Some(Value::Undefined | Value::Null)
                ) {
                    let extends = self.read_property(&arguments[2], &"extends".into())?;
                    if extends != Value::Undefined {
                        let tag = self.as_string(extends)?.to_string_lossy();
                        if !self
                            .dom
                            .as_ref()
                            .unwrap()
                            .element_prototypes
                            .contains_key(tag.as_str())
                        {
                            return self.custom_element_error(
                                "NotSupportedError",
                                "Unknown built-in element",
                            );
                        }
                        base = Some(tag);
                    }
                }
                self.define_custom_element(name, constructor, base)
            }
            Method::Get => {
                let name = self.as_string(first)?.to_string_lossy();
                Ok(self
                    .custom_registry()
                    .definitions
                    .get(&name)
                    .map_or(Value::Undefined, |definition| {
                        Value::Object(definition.constructor)
                    }))
            }
            Method::GetName => {
                let Value::Object(constructor) = first else {
                    return Err(Error::new(ErrorKind::Type, "a constructor is required").into());
                };
                if !self.callable(&first) {
                    return Err(Error::new(ErrorKind::Type, "a constructor is required").into());
                }
                Ok(self
                    .custom_registry()
                    .constructors
                    .get(&constructor)
                    .map_or(Value::Null, |name| Value::String(name.as_str().into())))
            }
            Method::WhenDefined => {
                let name = self.as_string(first)?.to_string_lossy();
                if let Some(&promise) = self.custom_registry().waiting.get(&name) {
                    return Ok(Value::Object(promise));
                }
                let promise = self.host_promise()?;
                if !valid_custom_name(&name) {
                    let error =
                        self.custom_element_error("SyntaxError", "Invalid custom element name");
                    self.settle_host_promise(promise, error)?;
                } else if let Some(definition) = self.custom_registry().definitions.get(&name) {
                    let constructor = definition.constructor;
                    self.settle_host_promise(promise, Ok(Value::Object(constructor)))?;
                } else {
                    self.custom_registry().waiting.insert(name, promise);
                }
                Ok(Value::Object(promise))
            }
            Method::Upgrade => {
                let root = self.node_id(&first)?;
                self.upgrade_custom_element_subtree(root, None)?;
                Ok(Value::Undefined)
            }
            Method::Constructor => unreachable!(),
        }
    }

    fn define_custom_element(
        &mut self,
        name: String,
        value: Value,
        extends: Option<String>,
    ) -> RuntimeResult<Value> {
        let Value::Object(constructor) = value else {
            return Err(Error::new(
                ErrorKind::Type,
                "custom element constructor must be a constructor",
            )
            .into());
        };
        if !self.class_superclass(constructor)? {
            return Err(Error::new(
                ErrorKind::Type,
                "custom element constructor must be a constructor",
            )
            .into());
        }
        if !valid_custom_name(&name) {
            return self.custom_element_error("SyntaxError", "Invalid custom element name");
        }
        let registry = self.custom_registry();
        if registry.defining
            || registry.definitions.contains_key(&name)
            || registry.constructors.contains_key(&constructor)
        {
            return self.custom_element_error(
                "NotSupportedError",
                "The custom element definition cannot be registered",
            );
        }
        registry.defining = true;
        let definition = self.read_custom_element_definition(constructor);
        let registry = self.custom_registry();
        registry.defining = false;
        let mut definition = definition?;
        definition.extends = extends;
        let definition = Rc::new(definition);
        registry.constructors.insert(constructor, name.clone());
        registry.definitions.insert(name.clone(), definition);
        let waiting = registry.waiting.remove(&name);
        self.dom
            .as_mut()
            .unwrap()
            .document
            .register_custom_element_name(name.clone());
        if let Some(promise) = waiting {
            self.settle_host_promise(promise, Ok(value))?;
        }
        self.upgrade_custom_element_subtree(Document::ROOT, Some(&name))?;
        Ok(Value::Undefined)
    }

    fn read_custom_element_definition(
        &mut self,
        constructor: ObjectId,
    ) -> RuntimeResult<Definition> {
        let constructor_value = Value::Object(constructor);
        let prototype = self.read_property(&constructor_value, &"prototype".into())?;
        if !matches!(prototype, Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                "custom element prototype must be an object",
            )
            .into());
        }
        let connected = self.custom_element_callback(&prototype, "connectedCallback")?;
        let disconnected = self.custom_element_callback(&prototype, "disconnectedCallback")?;
        let moved = self.custom_element_callback(&prototype, "connectedMoveCallback")?;
        let attribute_changed =
            self.custom_element_callback(&prototype, "attributeChangedCallback")?;
        let mut observed = HashSet::default();
        if attribute_changed != Value::Undefined {
            let attributes =
                self.read_property(&constructor_value, &"observedAttributes".into())?;
            if attributes != Value::Undefined {
                let mut iterator = self.iterate(attributes)?;
                while let Some(name) = iterator.next(self)? {
                    observed.insert(self.as_string(name)?.to_string_lossy());
                }
            }
        }
        Ok(Definition {
            extends: None,
            form_associated: self
                .read_property(&constructor_value, &"formAssociated".into())?
                .truthy(),
            constructor,
            connected,
            disconnected,
            moved,
            attribute_changed,
            observed,
        })
    }

    fn custom_element_callback(&mut self, prototype: &Value, name: &str) -> RuntimeResult<Value> {
        let callback = self.read_property(prototype, &name.into())?;
        if callback != Value::Undefined && !self.callable(&callback) {
            return Err(Error::new(ErrorKind::Type, format!("{name} must be callable")).into());
        }
        Ok(callback)
    }

    pub(in crate::js::runtime) fn construct_custom_html_element(
        &mut self,
        base: ObjectId,
        target: ObjectId,
    ) -> RuntimeResult<Value> {
        let html_element = self
            .dom
            .as_ref()
            .and_then(|dom| dom.methods.get("HTMLElement"))
            .is_some_and(|entry| entry.1 == base);
        let Some(name) = self.custom_registry().constructors.get(&target).cloned() else {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        };
        let definition = self.custom_registry().definitions[&name].clone();
        if let Some(tag) = &definition.extends {
            let proto = self.dom.as_ref().unwrap().element_prototypes[tag.as_str()];
            if self.property(&Value::Object(proto), &"constructor".into()) != Value::Object(base) {
                return Err(Error::new(ErrorKind::Type, "Wrong built-in constructor").into());
            }
        } else if !html_element {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let prototype = match self.read_property(&Value::Object(target), &"prototype".into())? {
            Value::Object(id) => id,
            _ => self.dom.as_ref().unwrap().html_element_prototype,
        };
        let existing = self
            .custom_registry()
            .constructing
            .iter_mut()
            .rev()
            .find(|entry| entry.constructor == target);
        let node = if let Some(entry) = existing {
            if entry.entered {
                return self.custom_element_error(
                    "InvalidStateError",
                    "Custom element already constructed",
                );
            }
            entry.entered = true;
            entry.node
        } else {
            let node = self.create_dom_node(
                NodeKind::Element {
                    namespace: Namespace::Html,
                    name: definition.extends.clone().unwrap_or_else(|| name.clone()),
                    attributes: Vec::new(),
                },
                Document::ROOT,
            )?;
            if definition.extends.is_some() {
                self.set_dom_attribute(node, "is".into(), Some(name));
            }
            self.mark_custom_element(node, definition);
            node
        };
        let wrapper = self.dom_wrapper(node)?;
        self.objects[wrapper.0].prototype = Some(prototype);
        Ok(Value::Object(wrapper))
    }

    fn mark_custom_element(&mut self, node: NodeId, definition: Rc<Definition>) {
        if definition.form_associated {
            self.dom
                .as_mut()
                .unwrap()
                .document
                .update_element_state(node, |s| s.form_associated = true);
        }
        self.dom
            .as_mut()
            .unwrap()
            .document
            .register_custom_element_attributes(node, definition.observed.clone());
        self.custom_registry()
            .elements
            .insert(node, Some(definition));
    }

    pub(super) fn custom_element_overrides(
        &self,
        node: NodeId,
        id: ObjectId,
        name: &PropertyKey,
    ) -> bool {
        let dom = self.dom.as_ref().unwrap();
        if !dom.custom_elements.elements.contains_key(&node) {
            return false;
        }
        let mut next = self.objects[id.0].prototype;
        while let Some(prototype) =
            next.filter(|&prototype| prototype != dom.html_element_prototype)
        {
            if self.own_property(prototype, name).is_some() {
                return true;
            }
            next = self.objects[prototype.0].prototype;
        }
        false
    }

    pub(super) fn upgrade_custom_element_subtree(
        &mut self,
        root: NodeId,
        name: Option<&str>,
    ) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        if dom.custom_elements.definitions.is_empty() {
            return Ok(());
        }
        let nodes = dom
            .document
            .custom_element_subtree(root)
            .filter(|&node| {
                name.is_none_or(|name| {
                    dom.document.node(node).name() == Some(name)
                        || dom.document.node(node).attribute("is") == Some(name)
                })
            })
            .collect::<Vec<_>>();
        for node in nodes {
            self.upgrade_custom_element(node, false)?;
        }
        Ok(())
    }

    pub(super) fn upgrade_created_custom_element(
        &mut self,
        node: NodeId,
        owner: NodeId,
    ) -> RuntimeResult<NodeId> {
        if owner == Document::ROOT {
            self.upgrade_custom_element(node, true)?;
            if self
                .custom_registry()
                .elements
                .get(&node)
                .is_some_and(Option::is_none)
            {
                let entry = self.dom.as_ref().unwrap().document.node(node);
                let name = entry.name().unwrap().to_owned();
                let fallback = self.create_dom_node(
                    NodeKind::Element {
                        namespace: Namespace::Html,
                        name,
                        attributes: Vec::new(),
                    },
                    owner,
                )?;
                self.custom_registry().elements.insert(fallback, None);
                return Ok(fallback);
            }
        }
        Ok(node)
    }

    pub(super) fn upgrade_detached_custom_element_fragment(
        &mut self,
        target: NodeId,
        owner: NodeId,
        children: &[NodeId],
    ) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        if owner != Document::ROOT || dom.custom_elements.definitions.is_empty() {
            return Ok(());
        }
        let root = dom.tree_root(target, true);
        let entry = dom.document.node(root);
        if matches!(entry.kind, NodeKind::Document)
            || entry
                .parent
                .is_some_and(|parent| dom.document.template_content(parent) == Some(root))
        {
            return Ok(());
        }
        for &child in children {
            self.upgrade_custom_element_subtree(child, None)?;
        }
        Ok(())
    }

    fn upgrade_custom_element(&mut self, node: NodeId, fresh: bool) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        if dom.custom_elements.elements.contains_key(&node) {
            return Ok(());
        }
        let NodeKind::Element {
            namespace: Namespace::Html,
            name,
            attributes,
        } = &dom.document.node(node).kind
        else {
            return Ok(());
        };
        let key = if name.contains('-') {
            name.as_str()
        } else {
            dom.document.node(node).attribute("is").unwrap_or("")
        };
        let Some(definition) = dom
            .custom_elements
            .definitions
            .get(key)
            .filter(|d| d.extends.as_deref().unwrap_or(key) == name)
            .cloned()
        else {
            return Ok(());
        };
        let observed = attributes
            .iter()
            .filter(|attr| definition.observed.contains(attr.local_name()))
            .cloned()
            .collect::<Vec<_>>();
        let connected = matches!(
            dom.document.node(dom.tree_root(node, true)).kind,
            NodeKind::Document
        );
        self.charge(1 + observed.len())?;
        let wrapper = self.dom_wrapper(node)?;
        let old_prototype = self.objects[wrapper.0].prototype;
        let registry = self.custom_registry();
        registry.elements.insert(node, None);
        registry.constructing.push(Construction {
            constructor: definition.constructor,
            node,
            entered: false,
        });
        let result = self.construct(Value::Object(definition.constructor), Vec::new());
        self.custom_registry().constructing.pop();
        let result = result.and_then(|value| {
            if value != Value::Object(wrapper) {
                return Err(Error::new(ErrorKind::Type, "custom element constructor returned a different object").into());
            }
            if fresh {
                let dom = self.dom.as_ref().unwrap();
                let entry = dom.document.node(node);
                if entry.parent.is_some() || !entry.children.is_empty()
                    || matches!(&entry.kind, NodeKind::Element { attributes, .. } if attributes.iter().any(|a|a.local_name()!="is"))
                {
                    return self.custom_element_error("NotSupportedError", "A custom element constructor must not add attributes or children");
                }
            }
            Ok(value)
        });
        if let Err(fault) = result {
            self.objects[wrapper.0].prototype = old_prototype;
            return self.report_custom_element_error(fault);
        }
        self.mark_custom_element(node, definition.clone());
        for attribute in observed {
            self.custom_attribute_changed(
                node,
                &definition,
                attribute.local_name().into(),
                attribute.namespace.as_ref().map(|ns| ns.uri().into()),
                None,
                Some(attribute.value),
            )?;
        }
        if connected {
            self.call_custom_element_callback(node, definition.connected.clone(), Vec::new())?;
        }
        Ok(())
    }

    pub(in crate::js::runtime) fn run_custom_element_reactions(&mut self) -> RuntimeResult<()> {
        let Some(dom) = &mut self.dom else {
            return Ok(());
        };
        let mutations = dom.document.take_custom_element_mutations();
        // A parent callback may move a descendant while its original
        // connection reaction is still pending. Nested operations must drain
        // that element's older reactions before their own disconnect/connect.
        let mut queue = Vec::with_capacity(mutations.len());
        for mutation in mutations {
            let node = match &mutation {
                CustomElementMutation::Connected(node)
                | CustomElementMutation::Disconnected(node)
                | CustomElementMutation::Moved(node)
                | CustomElementMutation::Attribute { node, .. } => *node,
            };
            queue.push(node);
            dom.custom_elements
                .reactions
                .entry(node)
                .or_default()
                .push_back(mutation);
        }
        for node in queue {
            while let Some(mutation) = self
                .custom_registry()
                .reactions
                .get_mut(&node)
                .and_then(VecDeque::pop_front)
            {
                if let Err(fault) = self.invoke_custom_element_reaction(node, mutation) {
                    self.custom_registry().reactions.clear();
                    return Err(fault);
                }
            }
            self.custom_registry().reactions.remove(&node);
        }
        Ok(())
    }

    fn invoke_custom_element_reaction(
        &mut self,
        node: NodeId,
        mutation: CustomElementMutation,
    ) -> RuntimeResult<()> {
        if let Some(definition) = self
            .custom_registry()
            .elements
            .get(&node)
            .cloned()
            .flatten()
        {
            match mutation {
                CustomElementMutation::Connected(_) => {
                    self.call_custom_element_callback(
                        node,
                        definition.connected.clone(),
                        Vec::new(),
                    )?;
                }
                CustomElementMutation::Disconnected(_) => {
                    self.call_custom_element_callback(
                        node,
                        definition.disconnected.clone(),
                        Vec::new(),
                    )?;
                }
                CustomElementMutation::Moved(_) => {
                    if definition.moved == Value::Undefined {
                        self.call_custom_element_callback(
                            node,
                            definition.disconnected.clone(),
                            Vec::new(),
                        )?;
                        self.call_custom_element_callback(
                            node,
                            definition.connected.clone(),
                            Vec::new(),
                        )?;
                    } else {
                        self.call_custom_element_callback(
                            node,
                            definition.moved.clone(),
                            Vec::new(),
                        )?;
                    }
                }
                CustomElementMutation::Attribute {
                    name,
                    namespace,
                    old,
                    new,
                    ..
                } => {
                    self.custom_attribute_changed(
                        node,
                        &definition,
                        name,
                        namespace.map(|ns| ns.uri().into()),
                        old,
                        new,
                    )?;
                }
            }
        } else if matches!(mutation, CustomElementMutation::Connected(_)) {
            self.upgrade_custom_element(node, false)?;
        }
        Ok(())
    }

    fn custom_attribute_changed(
        &mut self,
        node: NodeId,
        definition: &Definition,
        name: String,
        namespace: Option<String>,
        old: Option<String>,
        new: Option<String>,
    ) -> RuntimeResult<()> {
        let value = |text: Option<String>| {
            text.as_deref()
                .map_or(Value::Null, |text| Value::String(text.into()))
        };
        self.call_custom_element_callback(
            node,
            definition.attribute_changed.clone(),
            vec![
                Value::String(name.as_str().into()),
                value(old),
                value(new),
                value(namespace),
            ],
        )
    }

    fn call_custom_element_callback(
        &mut self,
        node: NodeId,
        callback: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<()> {
        if callback != Value::Undefined {
            let receiver = Value::Object(self.dom_wrapper(node)?);
            if let Err(fault) = self.call(callback, receiver, arguments) {
                self.report_custom_element_error(fault)?;
            }
        }
        Ok(())
    }

    fn report_custom_element_error(&mut self, fault: Fault) -> RuntimeResult<()> {
        if matches!(&fault, Fault::Error(error) if error.kind == ErrorKind::Limit) {
            return Err(fault);
        }
        let error = self.public_error(fault);
        self.dom.as_mut().unwrap().errors.push(error);
        Ok(())
    }
}
