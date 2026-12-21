//! Descriptor-based internal methods for proxies and inherited writes.
//! Ordinary direct accesses stay on the simple paths in properties.rs.
use super::super::proxy::key_value;
use super::{
    AttributeKind, Definition, Error, ErrorKind, ObjectId, ObjectKind, PropertyKey, Realm,
    RuntimeResult, Value, same_value, typed_index,
};

impl Definition {
    fn accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    fn data(&self) -> bool {
        self.writable.is_some() || self.value.is_some()
    }
    fn complete(&mut self) {
        if self.accessor() {
            self.get.get_or_insert(Value::Undefined);
            self.set.get_or_insert(Value::Undefined);
        } else {
            self.value.get_or_insert(Value::Undefined);
            self.writable.get_or_insert(false);
        }
        self.configurable.get_or_insert(false);
        self.enumerable.get_or_insert(false);
    }

    fn compatible(&self, current: &Definition) -> bool {
        if current.configurable == Some(true) {
            return true;
        }
        if self.configurable == Some(true)
            || self.enumerable.is_some() && self.enumerable != current.enumerable
        {
            return false;
        }
        if !self.data() && !self.accessor() {
            return true;
        }
        if current.accessor() != self.accessor() {
            return false;
        }
        if current.accessor() {
            return (self.get.is_none() || self.get == current.get)
                && (self.set.is_none() || self.set == current.set);
        }
        current.writable == Some(true)
            || self.writable != Some(true)
                && self
                    .value
                    .as_ref()
                    .is_none_or(|v| current.value.as_ref().is_some_and(|old| same_value(v, old)))
    }
}

fn invariant() -> super::super::Fault {
    Error::new(
        ErrorKind::Type,
        "proxy trap violated a target property invariant",
    )
    .into()
}

impl Realm {
    pub(super) fn descriptor_value(&mut self, field: &Definition) -> RuntimeResult<Value> {
        let result = self.object(ObjectKind::Ordinary)?;
        for (name, value) in [
            ("value", field.value.clone()),
            ("writable", field.writable.map(Value::Boolean)),
            ("get", field.get.clone()),
            ("set", field.set.clone()),
            ("enumerable", field.enumerable.map(Value::Boolean)),
            ("configurable", field.configurable.map(Value::Boolean)),
        ] {
            if let Some(value) = value {
                self.set_property(result, name.into(), value)?;
            }
        }
        Ok(Value::Object(result))
    }

    pub(super) fn own_definition(
        &mut self,
        mut id: ObjectId,
        key: &PropertyKey,
    ) -> RuntimeResult<Option<Definition>> {
        let mut pending = Vec::new();
        while let Some((target, handler)) = self.proxy_parts(id) {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "getOwnPropertyDescriptor")? {
                let descriptor =
                    self.call(trap, handler, vec![Value::Object(target), key_value(key)])?;
                if !matches!(descriptor, Value::Object(_) | Value::Undefined) {
                    return Err(invariant());
                }
                pending.push((target, descriptor));
            }
            id = target;
        }
        let mut current = match self.own_attributes_for_reflection(id, key)? {
            None => None,
            Some(attrs) => {
                let mut def = Definition {
                    configurable: Some(attrs.configurable),
                    enumerable: Some(attrs.enumerable),
                    ..Default::default()
                };
                match attrs.kind {
                    AttributeKind::Data { writable } => {
                        def.value = Some(self.read_property(&Value::Object(id), key)?);
                        def.writable = Some(writable);
                    }
                    AttributeKind::Accessor { get, set } => {
                        def.get = Some(get);
                        def.set = Some(set);
                    }
                }
                Some(def)
            }
        };
        for (target, descriptor) in pending.into_iter().rev() {
            if descriptor == Value::Undefined {
                if let Some(previous) = &current
                    && (previous.configurable == Some(false) || !self.checked_extensible(target)?)
                {
                    return Err(invariant());
                }
                current = None;
                continue;
            }
            let extensible = self.checked_extensible(target)?;
            let mut next = self.definition(descriptor)?;
            next.complete();
            let locked = next.configurable == Some(false);
            match &current {
                None if !extensible || locked => return Err(invariant()),
                Some(old)
                    if !next.compatible(old)
                        || locked
                            && (old.configurable != Some(false)
                                || next.writable == Some(false) && old.writable == Some(true)) =>
                {
                    return Err(invariant());
                }
                _ => {}
            }
            current = Some(next);
        }
        Ok(current)
    }

    pub(in crate::js::runtime) fn try_define_property(
        &mut self,
        mut id: ObjectId,
        key: PropertyKey,
        field: Definition,
    ) -> RuntimeResult<bool> {
        while let Some((target, handler)) = self.proxy_parts(id) {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "defineProperty")? {
                let desc = self.descriptor_value(&field)?;
                if !self
                    .call(
                        trap,
                        handler,
                        vec![Value::Object(target), key_value(&key), desc],
                    )?
                    .truthy()
                {
                    return Ok(false);
                }
                let existing = self.own_definition(target, &key)?;
                let extensible = self.checked_extensible(target)?;
                let locked = field.configurable == Some(false);
                match existing {
                    None if !extensible || locked => return Err(invariant()),
                    Some(old)
                        if !field.compatible(&old)
                            || locked && old.configurable != Some(false)
                            || old.configurable == Some(false)
                                && old.writable == Some(true)
                                && field.writable == Some(false) =>
                    {
                        return Err(invariant());
                    }
                    _ => {}
                }
                return Ok(true);
            }
            id = target;
        }
        self.ordinary_define(id, key, field)
    }

    pub(in crate::js::runtime) fn internal_set(
        &mut self,
        mut object: ObjectId,
        name: PropertyKey,
        value: Value,
        receiver: Value,
    ) -> RuntimeResult<bool> {
        loop {
            self.charge(1)?;
            if let Some((target, handler)) = self.proxy_parts(object) {
                if let Some(trap) = self.proxy_trap(&handler, "set")? {
                    if !self
                        .call(
                            trap,
                            handler,
                            vec![
                                Value::Object(target),
                                key_value(&name),
                                value.clone(),
                                receiver,
                            ],
                        )?
                        .truthy()
                    {
                        return Ok(false);
                    }
                    if let Some(old) = self.own_definition(target, &name)?
                        && old.configurable == Some(false)
                        && (old.set == Some(Value::Undefined)
                            || old.writable == Some(false)
                                && !same_value(&value, old.value.as_ref().unwrap()))
                    {
                        return Err(invariant());
                    }
                    return Ok(true);
                }
                object = target;
                continue;
            }
            if matches!(
                self.objects[object.0].kind,
                ObjectKind::ModuleNamespace { .. }
            ) {
                return Ok(false);
            }
            if let ObjectKind::TypedArray(view) = self.objects[object.0].kind
                && let Some(index) = typed_index(&name)
            {
                if self.objects[view.buffer.0].immutable_buffer {
                    return Ok(false);
                }
                if receiver == Value::Object(object) {
                    self.write_typed_element(view, index, value)?;
                    return Ok(true);
                }
                if index >= self.view_length(view) {
                    return Ok(true);
                }
                break;
            }
            match self.own_attributes(object, &name).map(|attr| attr.kind) {
                Some(
                    AttributeKind::Accessor {
                        set: Value::Undefined,
                        ..
                    }
                    | AttributeKind::Data { writable: false },
                ) => return Ok(false),
                Some(AttributeKind::Accessor { set, .. }) => {
                    self.call(set, receiver, vec![value])?;
                    return Ok(true);
                }
                Some(AttributeKind::Data { writable: true }) => break,
                None => match self.objects[object.0].prototype {
                    Some(parent) => object = parent,
                    None => break,
                },
            }
        }
        let Value::Object(destination) = receiver else {
            return Ok(false);
        };
        let field = match self.own_definition(destination, &name)? {
            Some(current) if current.writable != Some(true) => return Ok(false),
            Some(_) => Definition {
                value: Some(value),
                ..Default::default()
            },
            None => Definition {
                value: Some(value),
                configurable: Some(true),
                enumerable: Some(true),
                writable: Some(true),
                ..Default::default()
            },
        };
        self.try_define_property(destination, name, field)
    }

    pub(in crate::js::runtime) fn internal_get(
        &mut self,
        mut object: ObjectId,
        name: &PropertyKey,
        receiver: &Value,
    ) -> RuntimeResult<Value> {
        loop {
            self.charge(1)?;
            if let Some((target, handler)) = self.proxy_parts(object) {
                if let Some(trap) = self.proxy_trap(&handler, "get")? {
                    let result = self.call(
                        trap,
                        handler,
                        vec![Value::Object(target), key_value(name), receiver.clone()],
                    )?;
                    if let Some(old) = self.own_definition(target, name)?
                        && old.configurable == Some(false)
                        && (old.get == Some(Value::Undefined) && result != Value::Undefined
                            || old.writable == Some(false)
                                && !same_value(&result, old.value.as_ref().unwrap()))
                    {
                        return Err(invariant());
                    }
                    return Ok(result);
                }
                object = target;
                continue;
            }
            if let ObjectKind::TypedArray(view) = self.objects[object.0].kind
                && let Some(index) = typed_index(name)
            {
                return Ok(self.typed_element(view, index).unwrap_or(Value::Undefined));
            }
            if let Some(attrs) = self.own_attributes_for_reflection(object, name)? {
                return match attrs.kind {
                    AttributeKind::Accessor {
                        get: Value::Undefined,
                        ..
                    } => Ok(Value::Undefined),
                    AttributeKind::Accessor { get, .. } => self.call(get, receiver.clone(), vec![]),
                    AttributeKind::Data { .. } => self.read_property(&Value::Object(object), name),
                };
            }
            let Some(parent) = self.objects[object.0].prototype else {
                return Ok(Value::Undefined);
            };
            object = parent;
        }
    }

    pub(in crate::js::runtime) fn has_property(
        &mut self,
        mut id: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<bool> {
        loop {
            if let Some(result) = self.frame_has_property(id, name) {
                return result;
            }
            self.charge(1)?;
            if let Some((target, handler)) = self.proxy_parts(id) {
                if let Some(trap) = self.proxy_trap(&handler, "has")? {
                    let present = self
                        .call(trap, handler, vec![Value::Object(target), key_value(name)])?
                        .truthy();
                    if !present
                        && let Some(desc) = self.own_definition(target, name)?
                        && (desc.configurable == Some(false) || !self.checked_extensible(target)?)
                    {
                        return Err(invariant());
                    }
                    return Ok(present);
                }
                id = target;
                continue;
            }
            if let ObjectKind::TypedArray(view) = self.objects[id.0].kind
                && let Some(index) = typed_index(name)
            {
                return Ok(index < self.view_length(view));
            }
            if matches!(self.objects[id.0].kind, ObjectKind::ModuleNamespace { .. }) {
                // [[HasProperty]] checks export names, even in the TDZ.
                self.ensure_namespace(id, Some(name))?;
                return Ok(self.own_attributes(id, name).is_some());
            }
            // DOM collections expose live indices and interface properties
            // such as length. A lookup must not make length an own data property.
            if matches!(self.objects[id.0].kind, ObjectKind::DomCollection(_))
                && self.dom_collection_has_property(id, name)?
            {
                return Ok(true);
            }
            if self.own_attributes_for_reflection(id, name)?.is_some() {
                return Ok(true);
            }
            if matches!(
                self.objects[id.0].kind,
                ObjectKind::Global
                    | ObjectKind::ComputedStyle(_)
                    | ObjectKind::InlineStyle(_)
                    | ObjectKind::CssRuleList(_)
                    | ObjectKind::CssMediaList(_)
            ) {
                return Ok(self.property_owner(id, name)?.is_some());
            }
            let Some(parent) = self.objects[id.0].prototype else {
                return Ok(false);
            };
            id = parent;
        }
    }

    pub(in crate::js::runtime) fn internal_delete(
        &mut self,
        mut id: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<bool> {
        while let Some((target, handler)) = self.proxy_parts(id) {
            self.charge(1)?;
            if let Some(trap) = self.proxy_trap(&handler, "deleteProperty")? {
                let success = self
                    .call(trap, handler, vec![Value::Object(target), key_value(name)])?
                    .truthy();
                if success
                    && let Some(remaining) = self.own_definition(target, name)?
                    && (remaining.configurable != Some(true) || !self.checked_extensible(target)?)
                {
                    return Err(invariant());
                }
                return Ok(success);
            }
            id = target;
        }
        self.ensure_namespace(id, Some(name))?;
        Ok(self.delete_key(id, name))
    }
}
