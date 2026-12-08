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
    MapGroupBy,
    WithResolvers,
}

const WEAK_TARGET: &str = "\u{0}weak-target";

impl Realm {
    pub(super) fn install_modern(&mut self) -> RuntimeResult<()> {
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
        let registry = self.function_builtin(
            "FinalizationRegistry",
            1,
            Native::Modern(Method::WeakRef),
        );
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
            self.set_property(id, "groupBy".into(), Value::Object(group))?;
        }
        let map = self.read_property(&global, &"Map".into())?;
        if let Value::Object(id) = map {
            let group = self.function_builtin("groupBy", 2, Native::Modern(Method::MapGroupBy));
            self.set_property(id, "groupBy".into(), Value::Object(group))?;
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
            Method::StructuredClone => {
                let mut seen = Vec::new();
                self.structured_clone(argument(0), &mut seen)
            }
            Method::WeakRef if construct => self.construct_weak_ref(receiver_object(&receiver), arguments),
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
            Method::GroupBy | Method::MapGroupBy => {
                let callback = argument(1);
                if !self.callable(&callback) {
                    return Err(
                        Error::new(ErrorKind::Type, "groupBy callback is not callable").into(),
                    );
                }
                let values = self.iterable_values(argument(0))?;
                let grouped = matches!(method, Method::MapGroupBy);
                let mut keys: Vec<Value> = Vec::new();
                let mut groups: Vec<ObjectId> = Vec::new();
                for (index, value) in values.into_iter().enumerate() {
                    let raw = self.call(
                        callback.clone(),
                        Value::Undefined,
                        vec![value.clone(), Value::Number(index as f64)],
                    )?;
                    let slot = match keys.iter().position(|existing| {
                        if grouped {
                            super::properties::same_value(existing, &raw)
                        } else {
                            self.to_property_key(existing.clone()).ok()
                                == self.to_property_key(raw.clone()).ok()
                        }
                    }) {
                        Some(slot) => groups[slot],
                        None => {
                            let array = self.object(ObjectKind::Array(0))?;
                            keys.push(raw);
                            groups.push(array);
                            array
                        }
                    };
                    let length = self.array_like_length(slot)?;
                    self.set_property(slot, length.to_string().as_str().into(), value)?;
                }
                if grouped {
                    let map = self.read_property(&Value::Object(ObjectId(0)), &"Map".into())?;
                    let map = self.construct(map, Vec::new())?;
                    let set = self.read_property(&map, &"set".into())?;
                    for (key, group) in keys.into_iter().zip(groups) {
                        self.call(set.clone(), map.clone(), vec![key, Value::Object(group)])?;
                    }
                    return Ok(map);
                }
                let result = self.object(ObjectKind::Ordinary)?;
                for (key, group) in keys.into_iter().zip(groups) {
                    let key = self.to_property_key(key)?;
                    self.set_property(result, key, Value::Object(group))?;
                }
                Ok(Value::Object(result))
            }
            Method::WithResolvers => {
                let promise =
                    self.object(ObjectKind::Promise(super::promises::State::Pending(Vec::new())))?;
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

    fn iterable_values(&mut self, value: Value) -> RuntimeResult<Vec<Value>> {
        let Value::Object(id) = value else {
            return Err(Error::new(ErrorKind::Type, "value is not iterable").into());
        };
        let length = self.array_like_length(id)?.max(0);
        let mut values = Vec::new();
        for index in 0..length {
            values.push(self.read_property(
                &Value::Object(id),
                &index.to_string().as_str().into(),
            )?);
        }
        Ok(values)
    }

    fn structured_clone(
        &mut self,
        value: Value,
        seen: &mut Vec<(ObjectId, ObjectId)>,
    ) -> RuntimeResult<Value> {
        self.charge(1)?;
        let Value::Object(id) = value else {
            return Ok(value);
        };
        if let Some((_, existing)) = seen.iter().find(|(source, _)| *source == id) {
            return Ok(Value::Object(*existing));
        }
        if let ObjectKind::DomPoint(coordinates, mutable) = self.objects[id.0].kind {
            let Value::Object(copy) = self.new_point(coordinates, mutable)? else { unreachable!() };
            seen.push((id, copy));
            return Ok(Value::Object(copy));
        }
        enum Shape {
            Array(u32),
            Date(f64),
            RegExp(Box<super::regexp::Pattern>),
            Buffer(Vec<u8>),
            Plain,
            Error,
            Other,
        }
        let shape = match &self.objects[id.0].kind {
            ObjectKind::Array(length) => Shape::Array(*length),
            ObjectKind::Date(time) => Shape::Date(*time),
            ObjectKind::RegExp(pattern) => Shape::RegExp(pattern.clone()),
            ObjectKind::ArrayBuffer(bytes) => Shape::Buffer(bytes.clone()),
            ObjectKind::Error => Shape::Error,
            ObjectKind::Ordinary => Shape::Plain,
            _ => Shape::Other,
        };
        let (kind, clone_properties) = match shape {
            Shape::Array(length) => (ObjectKind::Array(length), true),
            Shape::Date(time) => (ObjectKind::Date(time), false),
            Shape::RegExp(pattern) => (ObjectKind::RegExp(pattern), false),
            Shape::Buffer(bytes) => (ObjectKind::ArrayBuffer(bytes), false),
            Shape::Error => (ObjectKind::Error, true),
            Shape::Plain => (ObjectKind::Ordinary, true),
            Shape::Other => {
                return Err(Error::new(ErrorKind::Type, "the value could not be cloned").into());
            }
        };
        let copy = self.object(kind)?;
        seen.push((id, copy));
        self.copy_prototype(id, copy);
        if clone_properties {
            for key in self.own_keys_of(id, false) {
                if key
                    .as_string()
                    .is_some_and(|name| name.to_string_lossy() == "length")
                {
                    continue;
                }
                let item = self.read_property(&Value::Object(id), &key)?;
                let cloned = self.structured_clone(item, seen)?;
                self.set_property(copy, key, cloned)?;
            }
        }
        Ok(Value::Object(copy))
    }

    fn copy_prototype(&mut self, from: ObjectId, to: ObjectId) {
        let prototype = self.objects[from.0].prototype;
        self.objects[to.0].prototype = prototype;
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
