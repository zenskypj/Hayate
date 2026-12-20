//! Proxy exotic objects: the trap plumbing lives here, while the ordinary
//! object paths in `properties.rs` consult it at their entry points.

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult, Value,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Construct,
    Revocable,
    Revoke(ObjectId),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum ReflectMethod {
    Get,
    Set,
    Has,
    DeleteProperty,
    Apply,
    Construct,
    GetPrototypeOf,
    SetPrototypeOf,
    IsExtensible,
    PreventExtensions,
    OwnKeys,
    GetOwnPropertyDescriptor,
    DefineProperty,
}

pub(super) fn key_value(key: &PropertyKey) -> Value {
    match key {
        PropertyKey::String(text) => Value::String(text.clone()),
        PropertyKey::Symbol(symbol) => Value::Symbol(symbol.clone()),
    }
}

impl Realm {
    pub(super) fn install_proxy(&mut self) {
        let constructor = self.builtin(ObjectKind::Native(Native::Proxy(Method::Construct)));
        for (name, length) in [("Proxy", 2.0)] {
            self.objects[constructor.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            self.objects[constructor.0]
                .properties
                .insert("length".into(), Value::Number(length));
        }
        let revocable = self.builtin(ObjectKind::Native(Native::Proxy(Method::Revocable)));
        self.objects[revocable.0]
            .properties
            .insert("name".into(), Value::String("revocable".into()));
        self.objects[revocable.0]
            .properties
            .insert("length".into(), Value::Number(2.0));
        self.set_property(constructor, "revocable".into(), Value::Object(revocable))
            .ok();
        self.define_global("Proxy", constructor);

        let reflect = self.builtin(ObjectKind::Ordinary);
        for (name, method, length) in [
            ("get", ReflectMethod::Get, 2),
            ("set", ReflectMethod::Set, 3),
            ("has", ReflectMethod::Has, 2),
            ("deleteProperty", ReflectMethod::DeleteProperty, 2),
            ("apply", ReflectMethod::Apply, 3),
            ("construct", ReflectMethod::Construct, 2),
            ("getPrototypeOf", ReflectMethod::GetPrototypeOf, 1),
            ("setPrototypeOf", ReflectMethod::SetPrototypeOf, 2),
            ("isExtensible", ReflectMethod::IsExtensible, 1),
            ("preventExtensions", ReflectMethod::PreventExtensions, 1),
            ("ownKeys", ReflectMethod::OwnKeys, 1),
            (
                "getOwnPropertyDescriptor",
                ReflectMethod::GetOwnPropertyDescriptor,
                2,
            ),
            ("defineProperty", ReflectMethod::DefineProperty, 3),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::Reflect(method)));
            for (key, value) in [
                ("name", Value::String(name.into())),
                ("length", Value::Number(f64::from(length))),
            ] {
                self.objects[function.0].properties.insert(
                    key.into(),
                    Value::String(if key == "name" {
                        name.into()
                    } else {
                        "".into()
                    }),
                );
                let _ = value;
            }
            self.objects[function.0]
                .properties
                .insert("length".into(), Value::Number(f64::from(length)));
            self.set_property(reflect, name.into(), Value::Object(function))
                .ok();
        }
        self.define_global("Reflect", reflect);
    }

    pub(in crate::js::runtime) fn reflect_native(
        &mut self,
        method: ReflectMethod,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let object_argument = |value: Value| -> RuntimeResult<ObjectId> {
            match value {
                Value::Object(id) => Ok(id),
                _ => Err(Error::new(ErrorKind::Type, "Reflect target must be an object").into()),
            }
        };
        match method {
            ReflectMethod::Get => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                let receiver = arguments.get(2).cloned().unwrap_or(Value::Object(target));
                if receiver == Value::Object(target) && !self.is_proxy(target) {
                    return self.get(&super::Reference::Property(receiver, key));
                }
                self.internal_get(target, &key, &receiver)
            }
            ReflectMethod::Set => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                let receiver = arguments.get(3).cloned().unwrap_or(Value::Object(target));
                self.internal_set(target, key, arg(2), receiver)
                    .map(Value::Boolean)
            }
            ReflectMethod::Has => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                self.has_property(target, &key).map(Value::Boolean)
            }
            ReflectMethod::DeleteProperty => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                self.internal_delete(target, &key).map(Value::Boolean)
            }
            ReflectMethod::Apply => {
                let target = object_argument(arg(0))?;
                let this = arg(1);
                let arguments = self.iterable_items(arg(2))?;
                self.call(Value::Object(target), this, arguments)
            }
            ReflectMethod::Construct => {
                let target = object_argument(arg(0))?;
                let arguments = self.iterable_items(arg(1))?;
                let new_target = match arg(2) {
                    Value::Undefined => target,
                    value => object_argument(value)?,
                };
                self.construct_as(Value::Object(target), arguments, Some(new_target))
            }
            ReflectMethod::GetPrototypeOf => {
                let target = object_argument(arg(0))?;
                if let Some((inner, handler)) = self.proxy_parts(target) {
                    return self.proxy_get_prototype(inner, handler);
                }
                Ok(self.objects[target.0]
                    .prototype
                    .map_or(Value::Null, Value::Object))
            }
            ReflectMethod::SetPrototypeOf => {
                let target = object_argument(arg(0))?;
                let prototype = match arg(1) {
                    Value::Object(prototype) => Some(prototype),
                    Value::Null => None,
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "prototype must be an object or null",
                        )
                        .into());
                    }
                };
                self.set_prototype_of(target, prototype).map(Value::Boolean)
            }
            ReflectMethod::IsExtensible => {
                let target = object_argument(arg(0))?;
                self.checked_extensible(target).map(Value::Boolean)
            }
            ReflectMethod::PreventExtensions => {
                let target = object_argument(arg(0))?;
                self.objects[target.0].extensible = false;
                Ok(Value::Boolean(true))
            }
            ReflectMethod::OwnKeys => {
                let target = object_argument(arg(0))?;
                let keys = self.own_keys(target, false)?;
                self.array_values(keys.into_iter().map(|key| key_value(&key)))
            }
            ReflectMethod::GetOwnPropertyDescriptor => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                self.describe_property(Value::Object(target), key)
            }
            ReflectMethod::DefineProperty => {
                let target = object_argument(arg(0))?;
                let key = self.to_property_key(arg(1))?;
                let definition = self.definition(arg(2))?;
                self.try_define_property(target, key, definition)
                    .map(Value::Boolean)
            }
        }
    }

    fn iterable_items(&mut self, value: Value) -> RuntimeResult<Vec<Value>> {
        let Value::Object(id) = value else {
            return Err(Error::new(ErrorKind::Type, "expected an array-like argument list").into());
        };
        let length = self.array_like_length(id)?.max(0);
        let mut items = Vec::new();
        for index in 0..length {
            items.push(self.read_property(&Value::Object(id), &index.to_string().as_str().into())?);
        }
        Ok(items)
    }

    pub(in crate::js::runtime) fn construct_proxy(
        &mut self,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let target = arguments.next().unwrap_or(Value::Undefined);
        let handler = arguments.next().unwrap_or(Value::Undefined);
        let Value::Object(target) = target else {
            return Err(Error::new(ErrorKind::Type, "Proxy target must be an object").into());
        };
        let Value::Object(_) = handler else {
            return Err(Error::new(ErrorKind::Type, "Proxy handler must be an object").into());
        };
        let id = self.object(ObjectKind::Proxy { target, handler })?;
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn proxy_native(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Construct => {
                Err(Error::new(ErrorKind::Type, "Proxy constructor requires new").into())
            }
            Method::Revocable => {
                let proxy = self.construct_proxy(arguments)?;
                let Value::Object(id) = proxy else {
                    unreachable!()
                };
                let revoke = self.builtin(ObjectKind::Native(Native::Proxy(Method::Revoke(id))));
                let result = self.object(ObjectKind::Ordinary)?;
                self.set_property(result, "proxy".into(), Value::Object(id))?;
                self.set_property(result, "revoke".into(), Value::Object(revoke))?;
                Ok(Value::Object(result))
            }
            Method::Revoke(id) => {
                if let ObjectKind::Proxy { handler, .. } = &mut self.objects[id.0].kind {
                    *handler = Value::Null;
                }
                Ok(Value::Undefined)
            }
        }
    }

    /// Returns `(target, handler)` for a live proxy.
    pub(super) fn proxy_parts(&self, id: ObjectId) -> Option<(ObjectId, Value)> {
        let ObjectKind::Proxy { target, handler } = &self.objects[id.0].kind else {
            return None;
        };
        Some((*target, handler.clone()))
    }

    pub(super) fn is_proxy(&self, id: ObjectId) -> bool {
        matches!(self.objects[id.0].kind, ObjectKind::Proxy { .. })
    }

    pub(super) fn proxy_trap(
        &mut self,
        handler: &Value,
        name: &str,
    ) -> RuntimeResult<Option<Value>> {
        if handler.nullish() {
            return Err(Error::new(ErrorKind::Type, "cannot operate on a revoked proxy").into());
        }
        let trap = self.read_property(handler, &name.into())?;
        if trap.nullish() {
            Ok(None)
        } else if self.callable(&trap) {
            Ok(Some(trap))
        } else {
            Err(Error::new(ErrorKind::Type, "proxy trap is not callable").into())
        }
    }

    pub(super) fn proxy_own_keys(
        &mut self,
        target: ObjectId,
        handler: Value,
    ) -> RuntimeResult<Vec<PropertyKey>> {
        let handler_for_call = handler.clone();
        if let Some(trap) = self.proxy_trap(&handler, "ownKeys")? {
            let result = self.call(trap, handler_for_call, vec![Value::Object(target)])?;
            let Value::Object(list) = result else {
                return Err(
                    Error::new(ErrorKind::Type, "ownKeys trap must return an object").into(),
                );
            };
            let length = self.array_like_length(list)?;
            let mut output = Vec::new();
            for index in 0..length {
                let item =
                    self.read_property(&Value::Object(list), &index.to_string().as_str().into())?;
                let key = match item {
                    Value::String(text) => PropertyKey::String(text),
                    Value::Symbol(symbol) => PropertyKey::Symbol(symbol),
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "ownKeys entries must be strings or symbols",
                        )
                        .into());
                    }
                };
                if output.contains(&key) {
                    return Err(
                        Error::new(ErrorKind::Type, "ownKeys returned a duplicate key").into(),
                    );
                }
                output.push(key);
            }
            // Invariants: every non-configurable key of the target must be
            // reported, and a non-extensible target reports exactly its keys.
            let target_keys = self.own_keys(target, false)?;
            if !self.objects[target.0].extensible {
                if target_keys.len() != output.len()
                    || target_keys.iter().any(|key| !output.contains(key))
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "ownKeys must match the keys of a non-extensible target",
                    )
                    .into());
                }
            } else {
                for key in &target_keys {
                    let descriptor = self.own_attributes(target, key);
                    if descriptor.is_some_and(|attributes| !attributes.configurable)
                        && !output.contains(key)
                    {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "ownKeys omitted a non-configurable property",
                        )
                        .into());
                    }
                }
            }
            return Ok(output);
        }
        self.own_keys(target, false)
    }

    pub(super) fn checked_extensible(&mut self, mut object: ObjectId) -> RuntimeResult<bool> {
        // Each isExtensible trap must agree with its target, including when
        // another proxy lies underneath. Iterate to avoid growing the Rust stack.
        let mut reported = None;
        while let Some((target, handler)) = self.proxy_parts(object) {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "isExtensible")? {
                let result = self
                    .call(trap, handler, vec![Value::Object(target)])?
                    .truthy();
                if reported.is_some_and(|previous| result != previous) {
                    return Err(
                        Error::new(ErrorKind::Type, "inconsistent isExtensible trap").into(),
                    );
                }
                reported = Some(result);
            }
            object = target;
        }
        let actual = self.is_extensible(object);
        if reported.is_some_and(|result| result != actual) {
            return Err(Error::new(ErrorKind::Type, "inconsistent isExtensible trap").into());
        }
        Ok(actual)
    }

    pub(super) fn set_prototype_of(
        &mut self,
        mut object: ObjectId,
        prototype: Option<ObjectId>,
    ) -> RuntimeResult<bool> {
        while let Some((target, handler)) = self.proxy_parts(object) {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "setPrototypeOf")? {
                let proto = prototype.map_or(Value::Null, Value::Object);
                let result = self.call(trap, handler, vec![Value::Object(target), proto])?;
                if !result.truthy() {
                    return Ok(false);
                }
                if !self.checked_extensible(target)? && self.get_prototype_of(target)? != prototype
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "invalid prototype for non-extensible target",
                    )
                    .into());
                }
                return Ok(true);
            }
            object = target;
        }
        let current = &self.objects[object.0];
        if current.prototype == prototype {
            return Ok(true);
        }
        if !current.extensible || self.realm_record(current.realm).object_prototype == Some(object)
        {
            return Ok(false);
        }
        // OrdinarySetPrototypeOf must stop at an exotic [[GetPrototypeOf]].
        let mut cursor = prototype;
        while let Some(parent) = cursor {
            self.charge(1)?;
            if parent == object {
                return Ok(false);
            }
            if self.is_proxy(parent) {
                break;
            }
            cursor = self.objects[parent.0].prototype;
        }
        self.objects[object.0].prototype = prototype;
        Ok(true)
    }

    pub(super) fn get_prototype_of(&mut self, object: ObjectId) -> RuntimeResult<Option<ObjectId>> {
        if let Some(result) = self.frame_prototype(object) {
            return result;
        }
        if let Some((target, handler)) = self.proxy_parts(object) {
            return Ok(match self.proxy_get_prototype(target, handler)? {
                Value::Object(id) => Some(id),
                _ => None,
            });
        }
        Ok(self.objects[object.0].prototype)
    }

    pub(super) fn proxy_get_prototype(
        &mut self,
        mut target: ObjectId,
        mut handler: Value,
    ) -> RuntimeResult<Value> {
        let mut expected = None;
        loop {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "getPrototypeOf")? {
                let result = self.call(trap, handler, vec![Value::Object(target)])?;
                if !matches!(result, Value::Object(_) | Value::Null) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "getPrototypeOf trap must return an object or null",
                    )
                    .into());
                }
                if self.checked_extensible(target)? {
                    return Ok(result);
                }
                if expected.as_ref().is_some_and(|value| value != &result) {
                    return Err(
                        Error::new(ErrorKind::Type, "inconsistent getPrototypeOf trap").into(),
                    );
                }
                expected = Some(result);
            }
            let Some(inner) = self.proxy_parts(target) else {
                let actual = self.objects[target.0]
                    .prototype
                    .map_or(Value::Null, Value::Object);
                if expected.is_some_and(|value| value != actual) {
                    return Err(
                        Error::new(ErrorKind::Type, "inconsistent getPrototypeOf trap").into(),
                    );
                }
                return Ok(actual);
            };
            (target, handler) = inner;
        }
    }

    pub(super) fn proxy_apply(
        &mut self,
        target: ObjectId,
        handler: Value,
        this: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if !self.callable(&Value::Object(target)) {
            return Err(Error::new(ErrorKind::Type, "proxy target is not callable").into());
        }
        let handler_for_call = handler.clone();
        if let Some(trap) = self.proxy_trap(&handler, "apply")? {
            let arguments = self.array_values(arguments.into_iter())?;
            return self.call(
                trap,
                handler_for_call,
                vec![Value::Object(target), this, arguments],
            );
        }
        self.call(Value::Object(target), this, arguments)
    }

    pub(super) fn proxy_construct(
        &mut self,
        target: ObjectId,
        handler: Value,
        arguments: Vec<Value>,
        new_target: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let handler_for_call = handler.clone();
        if let Some(trap) = self.proxy_trap(&handler, "construct")? {
            let args = self.array_values(arguments.into_iter())?;
            let new_target = new_target.map_or(Value::Object(target), Value::Object);
            let result = self.call(
                trap,
                handler_for_call,
                vec![Value::Object(target), args, new_target],
            )?;
            if !matches!(result, Value::Object(_)) {
                return Err(Error::new(
                    ErrorKind::Type,
                    "proxy construct trap must return an object",
                )
                .into());
            }
            return Ok(result);
        }
        self.construct_as(Value::Object(target), arguments, new_target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerable_proxy_keys_follow_trap_order_and_descriptors() {
        let mut realm = Realm::default();
        let result = realm.evaluate(
            r#"
            const parent = { hidden: 4, inherited: 5 };
            const target = Object.create(parent);
            const draft = new Proxy(target, {
                ownKeys() { return ['2', '1', 'hidden', 'absent']; },
                getOwnPropertyDescriptor(_, key) {
                    if (key === 'absent') return undefined;
                    return { enumerable: key !== 'hidden', configurable: true };
                },
                get(_, key) { return Number(key); }
            });
            const p = new Proxy(draft, {});
            const seen = [];
            for (const key in p) seen.push(key);
            Object.keys(p).join() === '2,1' &&
                seen.join() === '2,1,inherited' &&
                Object.entries(p).join() === '2,2,1,1' &&
                Object.values(p).join() === '2,1' &&
                Object.getOwnPropertyDescriptor(p, '2').writable === false &&
                Object.hasOwn(p, 'hidden') && !Object.hasOwn(p, 'absent') &&
                !Object.prototype.propertyIsEnumerable.call(p, 'hidden') && ({ ...p })[2] === 2 &&
                Object.assign({}, p)[1] === 1
        "#,
        );
        assert_eq!(result.unwrap(), Value::Boolean(true));
    }
}
