use crate::hash::HashMap;
use std::{rc::Rc, sync::Arc};

use super::{
    BindingKind, Closure, Error, ErrorKind, Expr, Function, ObjectId, ObjectKind, PropertyKey,
    Realm, Reference, RuntimeResult, ScopeId, Value,
    parser::{Class, ClassElementValue},
    properties::Attributes,
};

#[derive(Clone)]
pub(super) struct Constructor {
    pub(super) source: (Arc<str>, std::ops::Range<usize>),
    prototype: ObjectId,
    derived: bool,
    default: bool,
    fields: Rc<[Initialization]>,
    private_methods: Rc<[(PrivateName, PrivateElement)]>,
}

impl Constructor {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.prototype);
        for field in self.fields.iter() {
            if let Initialization::Field(ClassKey::Public(key), _) = field {
                mark.property_key(key);
            }
        }
        for (_, element) in self.private_methods.iter() {
            element.trace(mark);
        }
    }
}

enum Initialization {
    Field(ClassKey, Option<Arc<Expr>>),
    Block(Arc<[super::Stmt]>),
}

enum ClassKey {
    Public(PropertyKey),
    Private(PrivateName),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PrivateName(usize);

#[derive(Clone)]
enum PrivateElement {
    Field(Value),
    Method(Value),
    Accessor {
        getter: Option<Value>,
        setter: Option<Value>,
    },
}

impl PrivateElement {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Field(value) | Self::Method(value) => mark.value(value),
            Self::Accessor { getter, setter } => {
                for value in [getter, setter].into_iter().flatten() {
                    mark.value(value);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PrivateElements {
    next: usize,
    names: HashMap<ScopeId, HashMap<String, PrivateName>>,
    elements: HashMap<ObjectId, HashMap<PrivateName, PrivateElement>>,
}

impl PrivateElements {
    pub(super) fn associate(&self, mark: &mut super::gc::Mark) {
        for &id in self.elements.keys() {
            mark.associate(id);
        }
    }

    pub(super) fn trace_object(&self, id: ObjectId, mark: &mut super::gc::Mark) {
        if let Some(elements) = self.elements.get(&id) {
            for element in elements.values() {
                element.trace(mark);
            }
        }
    }

    pub(super) fn retain(&mut self, objects: &[bool], scopes: &[bool]) {
        self.elements
            .retain(|id, _| objects.get(id.0).copied().unwrap_or(false));
        self.names
            .retain(|id, _| scopes.get(*id).copied().unwrap_or(false));
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MethodScope {
    pub(super) home: ObjectId,
    pub(super) derived: Option<(ObjectId, ObjectId)>,
}

impl MethodScope {
    pub(super) fn trace(self, mark: &mut super::gc::Mark) {
        mark.object(self.home);
        if let Some((instance, constructor)) = self.derived {
            mark.object(instance);
            mark.object(constructor);
        }
    }
}

impl Realm {
    pub(super) fn evaluate_class(
        &mut self,
        outer: ScopeId,
        class: &Class,
        inferred: &str,
    ) -> RuntimeResult<Value> {
        let scope = self.class_scope(outer, class)?;
        let parent = class
            .heritage
            .as_ref()
            .map(|base| self.eval(scope, base))
            .transpose()?;
        self.finish_class(scope, class, inferred, parent)
    }

    pub(super) fn class_scope(&mut self, outer: ScopeId, class: &Class) -> RuntimeResult<ScopeId> {
        let scope = self.scope(outer, None)?;
        if let Some(name) = &class.name {
            self.bind(scope, name, BindingKind::Const, None)?;
        }
        Ok(scope)
    }

    pub(super) fn finish_class(
        &mut self,
        scope: ScopeId,
        class: &Class,
        inferred: &str,
        parent: Option<Value>,
    ) -> RuntimeResult<Value> {
        let (static_parent, instance_parent) = if let Some(value) = parent {
            match value {
                Value::Null => (self.intrinsics.function_prototype, None),
                Value::Object(parent) if self.class_superclass(parent)? => {
                    let prototype =
                        self.read_property(&Value::Object(parent), &"prototype".into())?;
                    let prototype = match prototype {
                        Value::Object(prototype) => Some(prototype),
                        Value::Null => None,
                        _ => {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "superclass prototype must be an object or null",
                            )
                            .into());
                        }
                    };
                    (Some(parent), prototype)
                }
                _ => {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "superclass must be a constructor or null",
                    )
                    .into());
                }
            }
        } else {
            (
                self.intrinsics.function_prototype,
                self.intrinsics.object_prototype,
            )
        };
        self.declare_private_names(scope, class)?;
        let function = class.constructor.clone().unwrap_or_else(|| {
            Arc::new(Function {
                source: class.source.clone(),
                offset: 0,
                name: None,
                parameters: Vec::new(),
                rest: None,
                body: Arc::from([]),
                arrow: false,
                strict: true,
                constructible: true,
                needs_arguments: false,
                kind: crate::js::parser::FunctionKind::Ordinary,
            })
        });
        let Value::Object(id) = self.function_object(Closure { function, scope })? else {
            unreachable!()
        };
        let Value::Object(prototype) = self.own_property(id, &"prototype".into()).unwrap() else {
            unreachable!()
        };
        self.objects[id.0].prototype = static_parent;
        self.objects[prototype.0].prototype = instance_parent;
        self.objects[id.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.objects[id.0].properties.insert(
            "name".into(),
            Value::String(class.name.as_deref().unwrap_or(inferred).into()),
        );
        let mut fields = Vec::new();
        let mut static_fields = Vec::new();
        let mut methods = Vec::new();
        let mut static_methods = Vec::new();
        for element in &class.elements {
            let owner = if element.is_static { id } else { prototype };
            if let ClassElementValue::StaticBlock(body) = &element.value {
                static_fields.push(Initialization::Block(Arc::clone(body)));
                continue;
            }
            let (key, name) = match &element.key {
                Expr::PrivateName(name) => (
                    ClassKey::Private(self.private_name(scope, name)?),
                    format!("#{name}"),
                ),
                expression => {
                    let key = self.eval(scope, expression)?;
                    let key = self.to_property_key(key)?;
                    let name = match &key {
                        PropertyKey::String(name) => name.to_string_lossy(),
                        PropertyKey::Symbol(symbol) => {
                            symbol.description().map_or_else(String::new, |name| {
                                format!("[{}]", name.to_string_lossy())
                            })
                        }
                    };
                    (ClassKey::Public(key), name)
                }
            };
            let (method, accessor) = match &element.value {
                ClassElementValue::Method(method, accessor) => (method, *accessor),
                ClassElementValue::Field(initializer) => {
                    let field = Initialization::Field(key, initializer.clone());
                    if element.is_static {
                        static_fields.push(field);
                    } else {
                        fields.push(field);
                    }
                    continue;
                }
                ClassElementValue::StaticBlock(_) => unreachable!(),
            };
            let name = match accessor {
                Some(true) => format!("get {name}"),
                Some(false) => format!("set {name}"),
                None => name,
            };
            let function = Arc::new(Function {
                source: method.source.clone(),
                offset: 0,
                name: Some(name),
                parameters: method.parameters.clone(),
                rest: method.rest.clone(),
                body: Arc::clone(&method.body),
                arrow: false,
                strict: true,
                constructible: false,
                needs_arguments: method.needs_arguments,
                kind: method.kind,
            });
            let Value::Object(value) = self.function_object(Closure { function, scope })? else {
                unreachable!()
            };
            self.method_homes.insert(value, owner);
            let key = match key {
                ClassKey::Private(name) => {
                    let target = if element.is_static {
                        &mut static_methods
                    } else {
                        &mut methods
                    };
                    Self::declare_private_method(target, name, accessor, Value::Object(value));
                    continue;
                }
                ClassKey::Public(key) => key,
            };
            if let Some(get) = accessor {
                self.class_accessor(owner, key, get, Value::Object(value))?;
            } else {
                if !self
                    .own_attributes(owner, &key)
                    .is_some_and(|property| !property.configurable)
                {
                    self.set_property(owner, key.clone(), Value::Object(value))?;
                    self.objects[owner.0]
                        .descriptors
                        .insert(key, Attributes::data(true, false, true));
                } else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot redefine non-configurable class property",
                    )
                    .into());
                }
            }
        }
        if let Some(name) = &class.name {
            self.scopes[scope].bindings[name].value = Some(Value::Object(id));
        }
        self.classes.insert(
            id,
            Constructor {
                source: class.source.clone(),
                prototype,
                derived: class.heritage.is_some(),
                default: class.constructor.is_none(),
                fields: fields.into(),
                private_methods: methods.into(),
            },
        );
        self.initialize_class_elements(
            scope,
            id,
            Value::Object(id),
            &static_methods,
            &static_fields,
        )?;
        Ok(Value::Object(id))
    }

    pub(super) fn class_superclass(&mut self, id: ObjectId) -> RuntimeResult<bool> {
        self.is_constructible(id)
    }

    pub(super) fn constructor_prototype(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<Option<ObjectId>> {
        self.prototype_with_default(id, self.intrinsics.object_prototype)
    }

    pub(super) fn construct_class(
        &mut self,
        id: ObjectId,
        target: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        self.charge(1)?;
        if self.call_depth >= self.limits.call_depth {
            return Err(Error::new(ErrorKind::Limit, "call depth limit exceeded").into());
        }
        self.call_depth += 1;
        let result = self.run_class_constructor(id, target, arguments);
        self.call_depth -= 1;
        result
    }

    fn run_class_constructor(
        &mut self,
        id: ObjectId,
        target: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let constructor = self.classes[&id].clone();
        let ObjectKind::Function(closure) = &self.objects[id.0].kind else {
            unreachable!()
        };
        let closure = closure.clone();
        if constructor.derived {
            if constructor.default {
                let value = self.construct_superclass(id, target, arguments)?;
                self.initialize_class_elements(
                    closure.scope,
                    constructor.prototype,
                    value.clone(),
                    &constructor.private_methods,
                    &constructor.fields,
                )?;
                return Ok(value);
            }
            let method = MethodScope {
                home: constructor.prototype,
                derived: Some((id, target)),
            };
            return self.call_closure(
                &closure,
                id,
                Value::Undefined,
                arguments,
                Some(method),
                Some(target),
            );
        }
        let prototype = self.constructor_prototype(target)?;
        let receiver = self.object(ObjectKind::Ordinary)?;
        self.objects[receiver.0].prototype = prototype;
        let receiver = Value::Object(receiver);
        self.initialize_class_elements(
            closure.scope,
            constructor.prototype,
            receiver.clone(),
            &constructor.private_methods,
            &constructor.fields,
        )?;
        let method = MethodScope {
            home: constructor.prototype,
            derived: None,
        };
        let result = self.call_closure(
            &closure,
            id,
            receiver.clone(),
            arguments,
            Some(method),
            Some(target),
        )?;
        Ok(if matches!(result, Value::Object(_)) {
            result
        } else {
            receiver
        })
    }

    fn construct_superclass(
        &mut self,
        id: ObjectId,
        target: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let superclass = self.objects[id.0]
            .prototype
            .map_or(Value::Null, Value::Object);
        self.construct_as(superclass, arguments, Some(target))
    }

    fn method_scope(&self, mut scope: ScopeId) -> Option<(ScopeId, MethodScope)> {
        loop {
            let entry = &self.scopes[scope];
            if let Some(method) = entry.method {
                return Some((scope, method));
            }
            if entry.this.is_some() {
                return None;
            }
            scope = entry.outer?;
        }
    }

    pub(super) fn call_super(&mut self, scope: ScopeId, args: &[Expr]) -> RuntimeResult<Value> {
        let (owner, (constructor, target)) = self
            .method_scope(scope)
            .and_then(|(scope, method)| method.derived.map(|derived| (scope, derived)))
            .ok_or_else(|| Error::new(ErrorKind::Reference, "super() is not available here"))?;
        let arguments = self.arguments(scope, args)?;
        let value = self.construct_superclass(constructor, target, arguments)?;
        if self.scopes[owner].this != Some(Value::Undefined) {
            return Err(
                Error::new(ErrorKind::Reference, "super() has already initialized this").into(),
            );
        }
        self.scopes[owner].this = Some(value.clone());
        let class = self.classes[&constructor].clone();
        let ObjectKind::Function(closure) = &self.objects[constructor.0].kind else {
            unreachable!()
        };
        self.initialize_class_elements(
            closure.scope,
            class.prototype,
            value.clone(),
            &class.private_methods,
            &class.fields,
        )?;
        Ok(value)
    }

    fn initialize_class_elements(
        &mut self,
        outer: ScopeId,
        home: ObjectId,
        receiver: Value,
        private_methods: &[(PrivateName, PrivateElement)],
        fields: &[Initialization],
    ) -> RuntimeResult<()> {
        if fields.is_empty() && private_methods.is_empty() {
            return Ok(());
        }
        let Value::Object(object) = receiver else {
            return Err(Error::new(ErrorKind::Type, "class fields require an object").into());
        };
        for (name, element) in private_methods {
            self.add_private_element(object, *name, element.clone())?;
        }
        for element in fields {
            match element {
                Initialization::Field(key, initializer) => {
                    let value = if let Some(initializer) = initializer {
                        let scope = self.class_initializer_scope(outer, home, object)?;
                        self.eval(scope, initializer)?
                    } else {
                        Value::Undefined
                    };
                    match key {
                        ClassKey::Public(key) => {
                            self.create_data_property(object, key.clone(), value)?
                        }
                        ClassKey::Private(name) => {
                            self.add_private_element(object, *name, PrivateElement::Field(value))?
                        }
                    }
                }
                Initialization::Block(body) => {
                    let scope = self.class_initializer_scope(outer, home, object)?;
                    self.scopes[scope].variable_scope = scope;
                    self.instantiate(scope, body, true)?;
                    self.execute_list(scope, body)?;
                }
            }
        }
        Ok(())
    }

    fn class_initializer_scope(
        &mut self,
        outer: ScopeId,
        home: ObjectId,
        object: ObjectId,
    ) -> RuntimeResult<ScopeId> {
        let scope = self.scope(outer, Some(Value::Object(object)))?;
        self.scopes[scope].method = Some(MethodScope {
            home,
            derived: None,
        });
        self.scopes[scope].new_target = Some(Value::Undefined);
        Ok(scope)
    }

    fn declare_private_names(&mut self, scope: ScopeId, class: &Class) -> RuntimeResult<()> {
        let mut names = HashMap::default();
        for element in &class.elements {
            if let Expr::PrivateName(name) = &element.key
                && !names.contains_key(name)
            {
                self.allocate()?;
                names.insert(name.clone(), PrivateName(self.private_elements.next));
                self.private_elements.next += 1;
            }
        }
        if !names.is_empty() {
            self.capture_scope(scope);
            self.private_elements.names.insert(scope, names);
        }
        Ok(())
    }

    fn declare_private_method(
        methods: &mut Vec<(PrivateName, PrivateElement)>,
        name: PrivateName,
        accessor: Option<bool>,
        value: Value,
    ) {
        match accessor {
            None => methods.push((name, PrivateElement::Method(value))),
            Some(get) => {
                if let Some((_, PrivateElement::Accessor { getter, setter })) =
                    methods.iter_mut().find(|(key, _)| *key == name)
                {
                    *if get { getter } else { setter } = Some(value);
                } else {
                    let element = if get {
                        PrivateElement::Accessor {
                            getter: Some(value),
                            setter: None,
                        }
                    } else {
                        PrivateElement::Accessor {
                            getter: None,
                            setter: Some(value),
                        }
                    };
                    methods.push((name, element));
                }
            }
        }
    }

    fn add_private_element(
        &mut self,
        object: ObjectId,
        name: PrivateName,
        element: PrivateElement,
    ) -> RuntimeResult<()> {
        if matches!(
            self.objects[object.0].kind,
            ObjectKind::ModuleNamespace { .. }
        ) {
            return Err(Error::new(
                ErrorKind::Type,
                "private elements are forbidden on module namespaces",
            )
            .into());
        }
        self.allocate()?;
        use std::collections::hash_map::Entry;
        match self
            .private_elements
            .elements
            .entry(object)
            .or_default()
            .entry(name)
        {
            Entry::Vacant(entry) => {
                entry.insert(element);
                Ok(())
            }
            Entry::Occupied(_) => {
                Err(Error::new(ErrorKind::Type, "private element already exists on object").into())
            }
        }
    }

    pub(super) fn private_name(&self, scope: ScopeId, name: &str) -> RuntimeResult<PrivateName> {
        std::iter::successors(Some(scope), |&scope| self.scopes[scope].outer)
            .find_map(|scope| self.private_elements.names.get(&scope)?.get(name).copied())
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Syntax,
                    format!("private name #{name} is not declared"),
                )
                .into()
            })
    }

    pub(super) fn has_private_element(
        &self,
        scope: ScopeId,
        name: &str,
        receiver: Value,
    ) -> RuntimeResult<Value> {
        let Value::Object(object) = receiver else {
            return Err(Error::new(
                ErrorKind::Type,
                "right-hand side of private 'in' must be an object",
            )
            .into());
        };
        let key = self.private_name(scope, name)?;
        Ok(Value::Boolean(
            self.private_elements
                .elements
                .get(&object)
                .is_some_and(|entries| entries.contains_key(&key)),
        ))
    }

    pub(super) fn get_private_element(
        &mut self,
        receiver: &Value,
        name: PrivateName,
    ) -> RuntimeResult<Value> {
        let Value::Object(object) = *receiver else {
            return Err(private_brand_error());
        };
        let element = self
            .private_elements
            .elements
            .get(&object)
            .and_then(|entries| entries.get(&name))
            .cloned()
            .ok_or_else(private_brand_error)?;
        match element {
            PrivateElement::Field(value) | PrivateElement::Method(value) => Ok(value),
            PrivateElement::Accessor {
                getter: Some(getter),
                ..
            } => self.call(getter, receiver.clone(), Vec::new()),
            PrivateElement::Accessor { getter: None, .. } => {
                Err(Error::new(ErrorKind::Type, "private accessor does not have a getter").into())
            }
        }
    }

    pub(super) fn set_private_element(
        &mut self,
        receiver: Value,
        name: PrivateName,
        value: Value,
    ) -> RuntimeResult<()> {
        let Value::Object(object) = receiver else {
            return Err(private_brand_error());
        };
        let element = self
            .private_elements
            .elements
            .get_mut(&object)
            .and_then(|entries| entries.get_mut(&name))
            .ok_or_else(private_brand_error)?;
        match element {
            PrivateElement::Field(field) => {
                *field = value;
                Ok(())
            }
            PrivateElement::Accessor {
                setter: Some(setter),
                ..
            } => {
                let setter = setter.clone();
                self.call(setter, receiver, vec![value]).map(|_| ())
            }
            PrivateElement::Method(_) | PrivateElement::Accessor { setter: None, .. } => {
                Err(Error::new(ErrorKind::Type, "private element is read-only").into())
            }
        }
    }

    pub(super) fn super_reference(
        &mut self,
        scope: ScopeId,
        key: &Expr,
    ) -> RuntimeResult<Reference> {
        let receiver = self.this(scope)?;
        let key = self.eval(scope, key)?;
        let key = self.to_property_key(key)?;
        let base = self
            .method_scope(scope)
            .and_then(|(_, method)| self.objects[method.home.0].prototype)
            .ok_or_else(|| Error::new(ErrorKind::Type, "super prototype is null or unavailable"))?;
        Ok(Reference::Super(receiver, base, key))
    }
}

fn private_brand_error() -> super::Fault {
    Error::new(
        ErrorKind::Type,
        "receiver does not have the private element",
    )
    .into()
}

#[cfg(test)]
mod source_tests {
    use crate::js::{Limits, Realm, Value};
    #[test]
    fn classes_with_private_names_retain_factory_bindings_across_calls() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(
            realm
                .evaluate(
                    r#"
                    function factory(base) {
                        const step = 2;
                        return class {
                            #value;
                            constructor({count = 1} = {}) { this.#value = base + count; }
                            next() { return this.#value += step; }
                        };
                    }
                    const First = factory(5);
                    const Second = factory(40);
                    const first = new First(), second = new Second({ count: 3 });
                    first.next() === 8 && second.next() === 45 && first.next() === 10
                    "#,
                )
                .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn class_source_survives_feature_detection() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(
            realm
                .evaluate(
                    r#"
            class Base { /* 元 */ constructor() {} }
            const derived = class extends Base {};
            /\bclass\b/.test(class{}.toString()) &&
                Base.toString() === 'class Base { /* 元 */ constructor() {} }' &&
                Function.prototype.toString.call(derived) === 'class extends Base {}'
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
    }
}
