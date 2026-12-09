//! Small, self-contained additions to the standard library that several
//! frameworks and benchmark suites rely on (structured clone, weak references,
//! grouping helpers).

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult, Value,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    StructuredClone,
    WeakRef,
    FinalizationRegister,
    FinalizationUnregister,
    GroupBy,
    MapGroupBy(ObjectId),
    WithResolvers,
}

const WEAK_TARGET: &str = "\u{0}weak-target";

impl Realm {
    pub(super) fn install_modern(&mut self) -> RuntimeResult<()> {
        // Deserialization uses the receiving realm's intrinsic prototypes,
        // even when page code replaces globals or changes a source prototype.
        for name in [
            "Map",
            "Set",
            "Date",
            "Error",
            "EvalError",
            "RangeError",
            "ReferenceError",
            "SyntaxError",
            "TypeError",
            "URIError",
            "AggregateError",
        ] {
            let constructor = self.property(&Value::Object(ObjectId(0)), &name.into());
            if let Value::Object(prototype) = self.property(&constructor, &"prototype".into()) {
                self.clone_prototypes.insert(name, prototype);
            }
        }
        let clone = self.function_builtin(
            "structuredClone",
            1,
            Native::Modern(Method::StructuredClone),
        );
        self.define_global("structuredClone", clone);

        let weak_ref_prototype = self.builtin(ObjectKind::Ordinary);
        let weak_ref = self.function_builtin("WeakRef", 1, Native::Modern(Method::WeakRef));
        self.link_constructor(weak_ref, weak_ref_prototype);
        let deref = self.function_builtin("deref", 0, Native::Modern(Method::WeakRef));
        self.install_builtin_method(weak_ref_prototype, "deref", deref);
        self.define_global("WeakRef", weak_ref);

        let registry_prototype = self.builtin(ObjectKind::Ordinary);
        let registry =
            self.function_builtin("FinalizationRegistry", 1, Native::Modern(Method::WeakRef));
        self.link_constructor(registry, registry_prototype);
        for (name, method) in [
            ("register", Method::FinalizationRegister),
            ("unregister", Method::FinalizationUnregister),
        ] {
            let function = self.function_builtin(name, 2, Native::Modern(method));
            self.install_builtin_method(registry_prototype, name, function);
        }
        self.define_global("FinalizationRegistry", registry);

        let global = Value::Object(ObjectId(0));
        let object = self.read_property(&global, &"Object".into())?;
        if let Value::Object(id) = object {
            let group = self.function_builtin("groupBy", 2, Native::Modern(Method::GroupBy));
            self.install_builtin_method(id, "groupBy", group);
        }
        let map = self.read_property(&global, &"Map".into())?;
        if let Value::Object(id) = map {
            let Value::Object(prototype) = self.read_property(&map, &"prototype".into())? else {
                unreachable!("the intrinsic Map prototype is installed first")
            };
            // Keep the intrinsic prototype: overwriting globalThis.Map or
            // Map.prototype.set must not affect Map.groupBy's result.
            let group =
                self.function_builtin("groupBy", 2, Native::Modern(Method::MapGroupBy(prototype)));
            self.install_builtin_method(id, "groupBy", group);
        }
        let promise = self.read_property(&global, &"Promise".into())?;
        if let Value::Object(id) = promise {
            let with_resolvers =
                self.function_builtin("withResolvers", 0, Native::Modern(Method::WithResolvers));
            self.set_property(id, "withResolvers".into(), Value::Object(with_resolvers))?;
        }
        Ok(())
    }

    pub(super) fn construct_weak_ref(
        &mut self,
        constructor: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let target = arguments.into_iter().next().unwrap_or(Value::Undefined);
        let target = callable_target(&target)?;
        let object = self.object(ObjectKind::Ordinary)?;
        if let Some(Value::Object(prototype)) =
            self.object_property(constructor, &"prototype".into())
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        self.set_property(object, WEAK_TARGET.into(), target)?;
        Ok(Value::Object(object))
    }

    pub(in crate::js::runtime) fn modern_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
        construct: bool,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::StructuredClone => self.structured_clone(argument(0), argument(1)),
            Method::WeakRef if construct => {
                self.construct_weak_ref(receiver_object(&receiver), arguments)
            }
            Method::WeakRef => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "WeakRef receiver required").into());
                };
                Ok(self.objects[id.0]
                    .properties
                    .get(&PropertyKey::from(WEAK_TARGET))
                    .cloned()
                    .unwrap_or(Value::Undefined))
            }
            Method::FinalizationRegister | Method::FinalizationUnregister => Ok(Value::Undefined),
            Method::GroupBy | Method::MapGroupBy(_) => {
                self.group_by(argument(0), argument(1), method)
            }
            Method::WithResolvers => {
                let promise = self.object(ObjectKind::Promise(super::promises::State::Pending(
                    Vec::new(),
                )))?;
                self.objects[promise.0].prototype = self.promises.prototype;
                let (resolve, reject) = self.resolvers(promise)?;
                let result = self.object(ObjectKind::Ordinary)?;
                self.set_property(result, "promise".into(), Value::Object(promise))?;
                self.set_property(result, "resolve".into(), resolve)?;
                self.set_property(result, "reject".into(), reject)?;
                Ok(Value::Object(result))
            }
        }
    }

    /// ECMA-262 GroupBy: consume the iterator incrementally, coercing each
    /// Object key exactly once. Insertion-ordered hashing avoids rescanning
    /// every earlier key when a page produces many distinct groups.
    fn group_by(&mut self, items: Value, callback: Value, method: Method) -> RuntimeResult<Value> {
        if items.nullish() {
            return Err(Error::new(ErrorKind::Type, "groupBy items are null or undefined").into());
        }
        if !self.callable(&callback) {
            return Err(Error::new(ErrorKind::Type, "groupBy callback is not callable").into());
        }
        let property_keys = matches!(method, Method::GroupBy);
        let mut groups: indexmap::IndexMap<super::collections::Key, (Value, ObjectId)> =
            indexmap::IndexMap::new();
        let mut iterator = self.iterate(items)?;
        let mut index = 0_u64;
        loop {
            if index >= 9_007_199_254_740_991 {
                let error = Error::new(ErrorKind::Type, "groupBy iteration limit exceeded");
                let _ = iterator.close(self);
                return Err(error.into());
            }
            // An abrupt IteratorStepValue completion does not call return().
            let Some(value) = iterator.next(self)? else {
                break;
            };
            let inserted = (|| {
                let raw = self.call(
                    callback.clone(),
                    Value::Undefined,
                    vec![value.clone(), Value::Number(index as f64)],
                )?;
                let key = if property_keys {
                    match self.to_property_key(raw)? {
                        PropertyKey::String(name) => Value::String(name),
                        PropertyKey::Symbol(symbol) => Value::Symbol(symbol),
                    }
                } else if raw == Value::Number(0.0) {
                    Value::Number(0.0)
                } else {
                    raw
                };
                let hashed = super::collections::Key::from(&key);
                let group = match groups.get(&hashed) {
                    Some((_, group)) => *group,
                    None => {
                        let group = self.object(ObjectKind::Array(0))?;
                        groups.insert(hashed, (key, group));
                        group
                    }
                };
                let length = self.array_like_length(group)?;
                self.set_property(group, length.to_string().as_str().into(), value)
            })();
            if let Err(error) = inserted {
                // IteratorClose preserves an already-thrown completion even
                // when obtaining or invoking return() throws another value.
                let _ = iterator.close(self);
                return Err(error);
            }
            index += 1;
        }
        if let Method::MapGroupBy(prototype) = method {
            return self.map_from_groups(prototype, groups.into_values());
        }
        let result = self.object(ObjectKind::Ordinary)?;
        self.objects[result.0].prototype = None;
        for (key, group) in groups.into_values() {
            let key = match key {
                Value::String(name) => PropertyKey::String(name),
                Value::Symbol(symbol) => PropertyKey::Symbol(symbol),
                _ => unreachable!("Object.groupBy keys were already coerced"),
            };
            self.create_data_property(result, key, Value::Object(group))?;
        }
        Ok(Value::Object(result))
    }
}

fn receiver_object(receiver: &Value) -> ObjectId {
    match receiver {
        Value::Object(id) => *id,
        _ => ObjectId(0),
    }
}

fn callable_target(value: &Value) -> RuntimeResult<Value> {
    match value {
        Value::Object(_) => Ok(value.clone()),
        _ => Err(Error::new(ErrorKind::Type, "WeakRef target must be an object").into()),
    }
}
