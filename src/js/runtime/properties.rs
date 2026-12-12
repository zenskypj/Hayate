use super::{
    BindingKind, Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, PropertyKey, Realm,
    RuntimeResult, Value, array_index, is_ascii, primitive_kind,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Assign,
    Define,
    DefineMany,
    Describe,
    DescribeAll,
    GetPrototype,
    PreventExtensions,
    Seal,
    Freeze,
    IsExtensible,
    IsSealed,
    IsFrozen,
    Keys,
    Values,
    Entries,
    FromEntries,
    HasOwn,
    SetPrototype,
    Create,
    Own,
    IsPrototypeOf,
    Enumerable,
    Names,
    Symbols,
}

#[derive(Clone, Debug)]
pub(super) enum AttributeKind {
    Data { writable: bool },
    Accessor { get: Value, set: Value },
}

#[derive(Clone, Debug)]
pub(super) struct Attributes {
    pub(super) kind: AttributeKind,
    pub(super) configurable: bool,
    pub(super) enumerable: bool,
}

impl Attributes {
    pub(super) fn is_accessor(&self) -> bool {
        matches!(self.kind, AttributeKind::Accessor { .. })
    }

    pub(super) fn getter(get: Value) -> Self {
        Self::accessor(get, Value::Undefined)
    }

    pub(super) fn accessor(get: Value, set: Value) -> Self {
        Self {
            kind: AttributeKind::Accessor { get, set },
            configurable: true,
            enumerable: true,
        }
    }

    pub(super) fn data(writable: bool, enumerable: bool, configurable: bool) -> Self {
        Self {
            kind: AttributeKind::Data { writable },
            configurable,
            enumerable,
        }
    }
}

#[derive(Default)]
pub(super) struct Definition {
    configurable: Option<bool>,
    enumerable: Option<bool>,
    writable: Option<bool>,
    value: Option<Value>,
    get: Option<Value>,
    set: Option<Value>,
}

impl Realm {
    pub(super) fn install_object_methods(&mut self, constructor: ObjectId, prototype: ObjectId) {
        for (id, name, method, length) in [
            (constructor, "assign", Method::Assign, 2),
            (constructor, "defineProperty", Method::Define, 3),
            (constructor, "defineProperties", Method::DefineMany, 2),
            (constructor, "getOwnPropertyDescriptor", Method::Describe, 2),
            (
                constructor,
                "getOwnPropertyDescriptors",
                Method::DescribeAll,
                1,
            ),
            (constructor, "getPrototypeOf", Method::GetPrototype, 1),
            (constructor, "setPrototypeOf", Method::SetPrototype, 2),
            (constructor, "create", Method::Create, 2),
            (
                constructor,
                "preventExtensions",
                Method::PreventExtensions,
                1,
            ),
            (constructor, "seal", Method::Seal, 1),
            (constructor, "freeze", Method::Freeze, 1),
            (constructor, "isExtensible", Method::IsExtensible, 1),
            (constructor, "isSealed", Method::IsSealed, 1),
            (constructor, "isFrozen", Method::IsFrozen, 1),
            (constructor, "keys", Method::Keys, 1),
            (constructor, "values", Method::Values, 1),
            (constructor, "entries", Method::Entries, 1),
            (constructor, "fromEntries", Method::FromEntries, 1),
            (constructor, "getOwnPropertyNames", Method::Names, 1),
            (constructor, "getOwnPropertySymbols", Method::Symbols, 1),
            (constructor, "hasOwn", Method::HasOwn, 2),
            (prototype, "hasOwnProperty", Method::Own, 1),
            (prototype, "isPrototypeOf", Method::IsPrototypeOf, 1),
            (prototype, "propertyIsEnumerable", Method::Enumerable, 1),
        ] {
            let callable = self.builtin(ObjectKind::Native(Native::ObjectProperty(method)));
            let object = &mut self.objects[callable.0];
            object
                .properties
                .insert("name".into(), Value::String(name.into()));
            object
                .properties
                .insert("length".into(), Value::Number(f64::from(length)));
            object
                .descriptors
                .insert("name".into(), Attributes::data(false, false, true));
            object
                .descriptors
                .insert("length".into(), Attributes::data(false, false, true));
            self.objects[id.0]
                .properties
                .insert(name.into(), Value::Object(callable));
            self.objects[id.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, false, true));
        }
    }

    pub(super) fn own_attributes(&self, id: ObjectId, name: &PropertyKey) -> Option<Attributes> {
        if let ObjectKind::Proxy { target, .. } = &self.objects[id.0].kind {
            return self.own_attributes(*target, name);
        }
        let object = &self.objects[id.0];
        if let Some(attributes) = object.descriptors.get(name) {
            return Some(attributes.clone());
        }
        if id == ObjectId(0)
            && let Some((_, binding)) = self.global_binding(name)
        {
            return Some(Attributes::data(
                binding.kind != BindingKind::Const,
                binding.enumerable,
                binding.deletable,
            ));
        }
        if let ObjectKind::DomCollection(super::dom::Collection::Static(nodes)) = &object.kind
            && array_index(name.units()).is_some_and(|index| (index as usize) < nodes.len())
        {
            return Some(Attributes::data(false, true, true));
        }
        self.own_property(id, name)?;
        if matches!(object.kind, ObjectKind::DomTokenList(_)) && array_index(name.units()).is_some()
        {
            return Some(Attributes::data(false, true, true));
        }

        if let ObjectKind::Boxed(Value::String(text)) = &object.kind {
            if is_ascii(name.units(), "length") {
                return Some(Attributes::data(false, false, false));
            }
            if array_index(name.units()).is_some_and(|index| (index as usize) < text.units().len())
            {
                return Some(Attributes::data(false, true, false));
            }
        }
        if matches!(object.kind, ObjectKind::Array(_)) && is_ascii(name.units(), "length") {
            return Some(Attributes::data(true, false, false));
        }
        if matches!(object.kind, ObjectKind::Function(_) | ObjectKind::Native(_))
            && (is_ascii(name.units(), "length") || is_ascii(name.units(), "name"))
        {
            return Some(Attributes::data(false, false, true));
        }
        Some(Attributes::data(true, true, true))
    }

    fn own_attributes_for_reflection(
        &mut self,
        id: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<Option<Attributes>> {
        let attributes = self.own_attributes(id, name);
        if attributes.is_none()
            && array_index(name.units()).is_some()
            && matches!(self.objects[id.0].kind, ObjectKind::DomCollection(_))
            && self.dom_collection_has_property(id, name)?
        {
            return Ok(Some(Attributes::data(false, true, true)));
        }
        Ok(attributes)
    }

    pub(super) fn property_owner(
        &mut self,
        mut id: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<Option<ObjectId>> {
        let mut named = false;
        if id == ObjectId(0)
            && !self.objects[id.0].properties.contains_key(name)
            && !self.objects[id.0].descriptors.contains_key(name)
            && self.global_binding(name).is_none()
            && let Some(name) = name.as_string()
        {
            named = self.window_named_has(&name.to_string_lossy())?;
        }
        loop {
            if let ObjectKind::DomTokenList(node) = self.objects[id.0].kind
                && array_index(name.units()).is_some()
            {
                self.charge(1 + self.class_attribute(node).len() / 8)?;
            }
            if self.own_property(id, name).is_some()
                || id == ObjectId(0) && self.global_binding(name).is_some()
                || id == ObjectId(0) && named
                || match self.objects[id.0].kind {
                    ObjectKind::CssRuleList(node) => self.css_rule_list_has_property(node, name)?,
                    ObjectKind::ComputedStyle(_) => Self::computed_style_has_property(name),
                    _ => false,
                }
                || matches!(self.objects[id.0].kind, ObjectKind::DomCollection(_))
                    && self.dom_collection_has_property(id, name)?
            {
                return Ok(Some(id));
            }
            let Some(prototype) = self.objects[id.0].prototype else {
                return Ok(None);
            };
            self.charge(1)?;
            id = prototype;
        }
    }

    pub(super) fn read_property(
        &mut self,
        receiver: &Value,
        name: &PropertyKey,
    ) -> RuntimeResult<Value> {
        if receiver.nullish() {
            return Err(Error::new(
                ErrorKind::Type,
                "cannot access a property of null or undefined",
            )
            .into());
        }
        if let Value::Object(id) = receiver
            && let Some((target, handler)) = self.proxy_parts(*id)
        {
            return self.proxy_get(target, handler, name, receiver);
        }
        if let Value::Object(id) = receiver
            && let ObjectKind::CssRuleList(node) = self.objects[id.0].kind
            && let Some(value) = self.css_rule_list_property(node, name)?
        {
            return Ok(value);
        }
        if let Value::Object(id) = receiver
            && let Some(key) = name.as_string()
            && matches!(
                self.objects[id.0].kind,
                ObjectKind::DomCollection(_)
                    | ObjectKind::DomAttributes(_)
                    | ObjectKind::DomNode(_)
            )
            && self.own_property(*id, name).is_none()
        {
            let indexed = match self.objects[id.0].kind {
                ObjectKind::DomCollection(_) => self.dom_collection_property(*id, name)?,
                ObjectKind::DomAttributes(node) => self.dom_attributes_property(node, key)?,
                ObjectKind::DomNode(node) => self.dom_select_indexed_property(node, name)?,
                _ => None,
            };
            if let Some(value) = indexed {
                return Ok(value);
            }
        }
        if let Value::Object(id) = receiver
            && let ObjectKind::ComputedStyle(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
            && let Some(value) = self.computed_style_own(node, name)?
        {
            return Ok(value);
        }
        if let Value::Object(id) = receiver
            && let ObjectKind::InlineStyle(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
            && let Some(value) = self.inline_style_own(node, name)?
        {
            return Ok(value);
        }
        if let Value::Object(id) = receiver
            && matches!(self.objects[id.0].kind, ObjectKind::Location)
            && let Some(name) = name.as_string()
        {
            use url::quirks;
            let url = &self.dom.as_ref().unwrap().location;
            let field = match name.to_string_lossy().as_str() {
                "href" => Some(quirks::href(url)),
                "protocol" => Some(quirks::protocol(url)),
                "host" => Some(quirks::host(url)),
                "hostname" => Some(quirks::hostname(url)),
                "port" => Some(quirks::port(url)),
                "pathname" => Some(quirks::pathname(url)),
                "search" => Some(quirks::search(url)),
                "hash" => Some(quirks::hash(url)),
                "origin" => return Ok(Value::String(quirks::origin(url).as_str().into())),
                _ => None,
            };
            if let Some(field) = field {
                return Ok(Value::String(field.into()));
            }
        }
        if let Value::Object(id) = receiver
            && let ObjectKind::Dataset(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
        {
            let name = name.to_string_lossy();
            let attribute = crate::js::runtime::dom::dataset_attribute(&name);
            let value = self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .attribute(&attribute)
                .map(|value| Value::String(value.into()))
                .unwrap_or(Value::Undefined);
            return Ok(value);
        }
        if let Value::String(text) = receiver
            && (is_ascii(name.units(), "length")
                || array_index(name.units())
                    .is_some_and(|index| (index as usize) < text.units().len()))
        {
            return Ok(self.property(receiver, name));
        }
        let root = match receiver {
            Value::Object(id) => Some(*id),
            _ => primitive_kind(receiver).and_then(|kind| self.primitive_prototypes[kind]),
        };
        let owner = match root {
            Some(id) => self.property_owner(id, name)?,
            None => None,
        };
        if let Some(owner) = owner.filter(|owner| Some(*owner) != root)
            && matches!(self.objects[owner.0].kind, ObjectKind::DomCollection(_))
            && let Some(value) = self.dom_collection_property(owner, name)?
        {
            return Ok(value);
        }
        let getter = owner
            .and_then(|owner| self.objects[owner.0].descriptors.get(name))
            .and_then(|attributes| match &attributes.kind {
                AttributeKind::Accessor { get, .. } => Some(get.clone()),
                _ => None,
            });
        match getter {
            Some(Value::Undefined) => Ok(Value::Undefined),
            Some(getter) => self.call(getter, receiver.clone(), Vec::new()),
            None => {
                if let Value::Object(id) = receiver
                    && *id == ObjectId(0)
                    && !self.objects[id.0].properties.contains_key(name)
                    && !self.objects[id.0].descriptors.contains_key(name)
                    && self.global_binding(name).is_none()
                    && let Some(name) = name.as_string()
                    && let Some(value) = self.window_named(&name.to_string_lossy())?
                {
                    return Ok(value);
                }
                Ok(self.property(receiver, name))
            }
        }
    }

    pub(super) fn read_super_property(
        &mut self,
        receiver: &Value,
        base: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<Value> {
        let Some(owner) = self.property_owner(base, name)? else {
            return Ok(Value::Undefined);
        };
        match self
            .own_attributes(owner, name)
            .map(|property| property.kind)
        {
            Some(AttributeKind::Accessor {
                get: Value::Undefined,
                ..
            }) => Ok(Value::Undefined),
            Some(AttributeKind::Accessor { get, .. }) => {
                self.call(get, receiver.clone(), Vec::new())
            }
            _ => Ok(self.property(&Value::Object(owner), name)),
        }
    }

    pub(super) fn assign_super_property(
        &mut self,
        receiver: Value,
        base: ObjectId,
        name: PropertyKey,
        value: Value,
    ) -> RuntimeResult<()> {
        let inherited = self
            .property_owner(base, &name)?
            .and_then(|owner| self.own_attributes(owner, &name));
        let failed = || Error::new(ErrorKind::Type, "cannot assign to super property");
        match inherited.map(|property| property.kind) {
            Some(
                AttributeKind::Data { writable: false }
                | AttributeKind::Accessor {
                    set: Value::Undefined,
                    ..
                },
            ) => return Err(failed().into()),
            Some(AttributeKind::Accessor { set, .. }) => {
                self.call(set, receiver, vec![value])?;
                return Ok(());
            }
            _ => {}
        }
        let Value::Object(receiver) = receiver else {
            return Err(failed().into());
        };
        match self.own_attributes(receiver, &name) {
            Some(property) if !matches!(property.kind, AttributeKind::Data { writable: true }) => {
                Err(failed().into())
            }
            Some(_) => self.set_property(receiver, name, value),
            None => self.apply_definition(
                receiver,
                name,
                Definition {
                    value: Some(value),
                    writable: Some(true),
                    enumerable: Some(true),
                    configurable: Some(true),
                    ..Definition::default()
                },
            ),
        }
    }

    pub(super) fn assign_property(
        &mut self,
        id: ObjectId,
        name: PropertyKey,
        value: Value,
    ) -> RuntimeResult<()> {
        self.assign_property_checked(id, name, value, false)
    }

    pub(super) fn assign_property_checked(
        &mut self,
        id: ObjectId,
        name: PropertyKey,
        value: Value,
        fail_if_readonly: bool,
    ) -> RuntimeResult<()> {
        let result = self.assign_property_inner(id, name, value, fail_if_readonly);
        self.schedule_mutation_observers()?;
        result
    }

    fn assign_property_inner(
        &mut self,
        id: ObjectId,
        name: PropertyKey,
        value: Value,
        fail_if_readonly: bool,
    ) -> RuntimeResult<()> {
        if id == ObjectId(0) && is_ascii(name.units(), "location") && self.dom.is_some() {
            return self.navigate_location(value);
        }
        let readonly = || {
            if fail_if_readonly {
                Err(Error::new(ErrorKind::Type, "cannot write a read-only property").into())
            } else {
                Ok(())
            }
        };
        if let ObjectKind::ComputedStyle(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
            && self.computed_style_own(node, name)?.is_some()
        {
            return Err(self.readonly_style_error());
        }
        if let ObjectKind::InlineStyle(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
            && self.inline_style_assign(node, name, value.clone())?
        {
            return self.run_custom_element_reactions();
        }
        if matches!(self.objects[id.0].kind, ObjectKind::Location)
            && let Some(field) = name.as_string()
        {
            let field = field.to_string_lossy();
            if field == "origin" {
                return readonly();
            }
            if field == "href" {
                return self.navigate_location(value);
            }
            if matches!(
                field.as_str(),
                "protocol" | "host" | "hostname" | "port" | "pathname" | "search" | "hash"
            ) {
                use url::quirks;
                let value = self.as_string(value)?.to_string_lossy();
                let mut url = self.dom.as_ref().unwrap().location.clone();
                let result = match field.as_str() {
                    "protocol" => quirks::set_protocol(&mut url, &value),
                    "host" => quirks::set_host(&mut url, &value),
                    "hostname" => quirks::set_hostname(&mut url, &value),
                    "port" => quirks::set_port(&mut url, &value),
                    "pathname" => {
                        quirks::set_pathname(&mut url, &value);
                        Ok(())
                    }
                    "search" => {
                        quirks::set_search(&mut url, &value);
                        Ok(())
                    }
                    "hash" => {
                        quirks::set_hash(&mut url, &value);
                        Ok(())
                    }
                    _ => unreachable!(),
                };
                let current = self.dom.as_ref().unwrap().location.clone();
                if result.is_ok() && url != current {
                    if Self::same_document(&current, &url) {
                        self.navigate_fragment(url)?;
                    } else {
                        self.queue_location_navigation(url.into());
                    }
                }
                return Ok(());
            }
        }
        if let ObjectKind::Dataset(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
        {
            let attribute = crate::js::runtime::dom::dataset_attribute(&name.to_string_lossy());
            let text = self.as_string(value)?.to_string_lossy();
            self.allocate()?;
            self.dom
                .as_mut()
                .unwrap()
                .document
                .set_attribute(node, attribute, Some(text));
            return self.run_custom_element_reactions();
        }
        if let ObjectKind::Storage(area) = &self.objects[id.0].kind
            && let Some(name) = name.as_string()
        {
            let area = area.clone();
            let value = self.as_string(value)?;
            self.charge(1 + (name.units().len() + value.units().len()) / 16)?;
            return area
                .set(name.units(), value.units())
                .map_err(|error| self.storage_error(error));
        }
        if let Some(owner) = self.property_owner(id, &name)?
            && let Some(attributes) = self.own_attributes(owner, &name)
        {
            match attributes.kind {
                AttributeKind::Accessor {
                    set: Value::Undefined,
                    ..
                }
                | AttributeKind::Data { writable: false } => return readonly(),
                AttributeKind::Accessor { set, .. } => {
                    self.call(set, Value::Object(id), vec![value])?;
                    return Ok(());
                }
                _ => {}
            }
        }
        if matches!(self.objects[id.0].kind, ObjectKind::DomTokenList(_))
            && array_index(name.units()).is_some()
        {
            return readonly();
        }
        if self.array_index_blocked(id, &name)
            || (!self.is_extensible(id) && self.own_property(id, &name).is_none())
        {
            return readonly();
        }
        self.set_property(id, name, value)
    }

    pub(super) fn enumerable_own_keys(&mut self, object: ObjectId) -> Vec<JsString> {
        self.own_keys(object, true)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|key| match key {
                PropertyKey::String(text) => Some(text),
                PropertyKey::Symbol(_) => None,
            })
            .collect()
    }

    pub(super) fn own_keys(
        &mut self,
        object: ObjectId,
        enumerable_only: bool,
    ) -> RuntimeResult<Vec<PropertyKey>> {
        if let Some((target, handler)) = self.proxy_parts(object) {
            let keys = self.proxy_own_keys(target, handler)?;
            if !enumerable_only {
                return Ok(keys);
            }
            let mut enumerable = Vec::with_capacity(keys.len());
            for key in keys {
                if self.own_property_enumerability(object, &key)? == Some(true) {
                    enumerable.push(key);
                }
            }
            return Ok(enumerable);
        }
        let mut keys = self.own_keys_of(object, enumerable_only);
        if matches!(self.objects[object.0].kind, ObjectKind::DomCollection(ref collection)
            if !matches!(collection, super::dom::Collection::Static(_)))
        {
            let length = self.dom_collection_length(object)?;
            self.charge(length)?;
            keys.extend((0..length).map(|index| PropertyKey::from(index.to_string().as_str())));
            keys.sort_by_key(|key| {
                (
                    matches!(key, PropertyKey::Symbol(_)),
                    array_index(key.units()).unwrap_or(u32::MAX),
                )
            });
            keys.dedup();
        }
        Ok(keys)
    }

    pub(super) fn own_keys_of(&self, object: ObjectId, enumerable_only: bool) -> Vec<PropertyKey> {
        let entry = &self.objects[object.0];
        let mut keys = entry
            .properties
            .keys()
            .chain(
                entry
                    .descriptors
                    .keys()
                    .filter(|key| !entry.properties.contains_key(*key)),
            )
            .filter(|name| {
                !enumerable_only
                    || self
                        .own_attributes(object, name)
                        .is_some_and(|desc| desc.enumerable)
            })
            .cloned()
            .collect::<Vec<_>>();
        let indexed = match &entry.kind {
            ObjectKind::Boxed(Value::String(text)) => text.units().len(),
            ObjectKind::DomTokenList(node) => self.token_count(*node),
            ObjectKind::DomCollection(super::dom::Collection::Static(nodes)) => nodes.len(),
            ObjectKind::TypedArray(view) => {
                if self.buffer_attached(view.buffer) {
                    view.length
                } else {
                    0
                }
            }
            _ => 0,
        };
        keys.extend((0..indexed).map(|index| PropertyKey::from(index.to_string().as_str())));
        match &entry.kind {
            ObjectKind::Boxed(Value::String(_)) | ObjectKind::Array(_) if !enumerable_only => {
                keys.insert(0, "length".into());
            }
            ObjectKind::Function(_) | ObjectKind::Native(_) if !enumerable_only => {
                for name in ["name", "length"] {
                    let name = PropertyKey::from(name);
                    if self.own_property(object, &name).is_some() {
                        keys.insert(0, name);
                    }
                }
            }
            ObjectKind::Storage(area) => keys.extend(
                area.keys()
                    .unwrap_or_default()
                    .into_iter()
                    .map(JsString::from_units)
                    .filter(|key| self.storage_name_visible(object, key))
                    .map(PropertyKey::from),
            ),
            _ => {}
        }
        if object == ObjectId(0) && !enumerable_only {
            keys.extend(self.scopes[0].bindings.keys().filter_map(|binding| {
                let key = PropertyKey::from(binding.as_str());
                self.global_binding(&key).is_some().then_some(key)
            }));
        }
        let mut seen = std::collections::HashSet::new();
        keys.retain(|key| seen.insert(key.clone()));
        keys.sort_by_key(|key| {
            (
                matches!(key, PropertyKey::Symbol(_)),
                array_index(key.units()).unwrap_or(u32::MAX),
            )
        });
        keys
    }

    pub(super) fn is_extensible(&self, id: ObjectId) -> bool {
        self.objects[id.0].extensible
    }

    pub(super) fn set_integrity(&mut self, target: Value, method: Method) -> RuntimeResult<Value> {
        let Value::Object(id) = target else {
            return Ok(target);
        };
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::DomCollection(_) | ObjectKind::DomTokenList(_) | ObjectKind::Storage(_)
        ) {
            return Err(Error::new(ErrorKind::Type, "cannot prevent extensions").into());
        }
        self.objects[id.0].extensible = false;
        if matches!(method, Method::PreventExtensions) {
            return Ok(target);
        }
        let frozen = matches!(method, Method::Freeze);
        let typed_length = match self.objects[id.0].kind {
            ObjectKind::TypedArray(view) => {
                if self.buffer_attached(view.buffer) {
                    view.length
                } else {
                    0
                }
            }
            _ => 0,
        };
        if frozen && typed_length > 0 {
            return Err(
                Error::new(ErrorKind::Type, "cannot freeze a typed array with elements").into(),
            );
        }
        let keys = self.own_keys(id, false)?;
        self.charge(keys.len())?;
        for key in keys {
            if array_index(key.units()).is_some_and(|index| (index as usize) < typed_length) {
                continue;
            }
            if let Some(mut attributes) = self.own_attributes(id, &key) {
                attributes.configurable = false;
                if frozen && let AttributeKind::Data { writable } = &mut attributes.kind {
                    *writable = false;
                }
                self.objects[id.0].descriptors.insert(key, attributes);
            }
        }
        Ok(target)
    }

    fn test_integrity(&mut self, target: Value, frozen: bool) -> RuntimeResult<Value> {
        let Value::Object(id) = target else {
            return Ok(Value::Boolean(true));
        };
        if self.is_extensible(id) {
            return Ok(Value::Boolean(false));
        }
        let typed_length = match self.objects[id.0].kind {
            ObjectKind::TypedArray(view) => {
                if self.buffer_attached(view.buffer) {
                    view.length
                } else {
                    0
                }
            }
            _ => 0,
        };
        if frozen && typed_length > 0 {
            return Ok(Value::Boolean(false));
        }
        let keys = self.own_keys(id, false)?;
        self.charge(keys.len())?;
        Ok(Value::Boolean(keys.into_iter().all(|key| {
            array_index(key.units()).is_some_and(|index| (index as usize) < typed_length)
                || self.own_attributes(id, &key).is_some_and(|property| {
                    !property.configurable
                        && (!frozen
                            || !matches!(property.kind, AttributeKind::Data { writable: true }))
                })
        })))
    }

    pub(super) fn array_index_blocked(&self, id: ObjectId, name: &PropertyKey) -> bool {
        matches!(self.objects[id.0].kind, ObjectKind::Array(length)
            if array_index(name.units()).is_some_and(|index| index >= length))
            && matches!(
                self.objects[id.0]
                    .descriptors
                    .get(&"length".into())
                    .map(|a| &a.kind),
                Some(AttributeKind::Data { writable: false })
            )
    }

    pub(super) fn literal_accessor(
        &mut self,
        object: ObjectId,
        key: PropertyKey,
        get: bool,
        function: Value,
    ) -> RuntimeResult<()> {
        let definition = Definition {
            get: get.then(|| function.clone()),
            set: (!get).then_some(function),
            configurable: Some(true),
            enumerable: Some(true),
            ..Definition::default()
        };
        self.apply_definition(object, key, definition)
    }

    pub(super) fn class_accessor(
        &mut self,
        object: ObjectId,
        key: PropertyKey,
        get: bool,
        function: Value,
    ) -> RuntimeResult<()> {
        self.apply_definition(
            object,
            key,
            Definition {
                get: get.then(|| function.clone()),
                set: (!get).then_some(function),
                configurable: Some(true),
                enumerable: Some(false),
                ..Definition::default()
            },
        )
    }

    pub(super) fn create_data_property(
        &mut self,
        object: ObjectId,
        key: PropertyKey,
        value: Value,
    ) -> RuntimeResult<()> {
        self.apply_definition(
            object,
            key,
            Definition {
                value: Some(value),
                writable: Some(true),
                enumerable: Some(true),
                configurable: Some(true),
                ..Definition::default()
            },
        )
    }

    pub(super) fn definition(&mut self, object: Value) -> RuntimeResult<Definition> {
        let Value::Object(id) = object else {
            return Err(
                Error::new(ErrorKind::Type, "property descriptor must be an object").into(),
            );
        };
        let field = |realm: &mut Self, name: &str| {
            let key = PropertyKey::from(name);
            if realm.property_owner(id, &key)?.is_some() {
                realm.read_property(&object, &key).map(Some)
            } else {
                Ok(None)
            }
        };
        let accessor_field = |realm: &mut Self, name| -> RuntimeResult<Option<Value>> {
            let value = field(realm, name)?;
            if value
                .as_ref()
                .is_some_and(|value| *value != Value::Undefined && !realm.callable(value))
            {
                return Err(
                    Error::new(ErrorKind::Type, "property accessor must be callable").into(),
                );
            }
            Ok(value)
        };
        let definition = Definition {
            enumerable: field(self, "enumerable")?.map(|value| value.truthy()),
            configurable: field(self, "configurable")?.map(|value| value.truthy()),
            value: field(self, "value")?,
            writable: field(self, "writable")?.map(|value| value.truthy()),
            get: accessor_field(self, "get")?,
            set: accessor_field(self, "set")?,
        };
        let accessor = definition.get.is_some() || definition.set.is_some();
        if accessor && (definition.value.is_some() || definition.writable.is_some()) {
            return Err(Error::new(
                ErrorKind::Type,
                "property descriptor cannot combine data with accessors",
            )
            .into());
        }
        Ok(definition)
    }

    fn define_properties(&mut self, target: ObjectId, properties: Value) -> RuntimeResult<()> {
        let source = self.to_object(properties)?;
        let keys = self.own_keys(source, false)?;
        self.charge(keys.len())?;
        let receiver = Value::Object(source);
        let mut definitions = Vec::new();
        for key in keys {
            if self
                .own_attributes(source, &key)
                .is_some_and(|attribute| attribute.enumerable)
            {
                let descriptor = self.read_property(&receiver, &key)?;
                definitions.push((key, self.definition(descriptor)?));
            }
        }
        // Descriptor reads and conversions finish before any target properties are defined.
        for (key, definition) in definitions {
            self.apply_definition(target, key, definition)?;
        }
        Ok(())
    }

    pub(super) fn define_accessor(
        &mut self,
        id: ObjectId,
        name: &str,
        getter: Value,
        setter: Option<Value>,
        enumerable: bool,
    ) {
        let mut attributes = Attributes::accessor(getter, setter.unwrap_or(Value::Undefined));
        attributes.enumerable = enumerable;
        self.objects[id.0]
            .descriptors
            .insert(name.into(), attributes);
    }

    pub(super) fn apply_definition(
        &mut self,
        id: ObjectId,
        name: PropertyKey,
        mut field: Definition,
    ) -> RuntimeResult<()> {
        if matches!(self.objects[id.0].kind, ObjectKind::Storage(_)) && name.as_string().is_some() {
            if field.get.is_some()
                || field.set.is_some()
                || field.configurable == Some(false)
                || field.writable == Some(false)
                || field.enumerable == Some(false)
            {
                return Err(
                    Error::new(ErrorKind::Type, "Invalid Storage property descriptor").into(),
                );
            }
            return self.assign_property(id, name, field.value.unwrap_or(Value::Undefined));
        }
        if matches!(self.objects[id.0].kind, ObjectKind::DomTokenList(_))
            && array_index(name.units()).is_some()
        {
            return Err(Error::new(ErrorKind::Type, "DOMTokenList indices are read-only").into());
        }
        let array_length = if matches!(self.objects[id.0].kind, ObjectKind::Array(_))
            && is_ascii(name.units(), "length")
            && let Some(value) = field.value.take()
        {
            let length = self.array_length(value)?;
            field.value = Some(Value::Number(f64::from(length)));
            Some(length)
        } else {
            None
        };
        let previous = self.own_attributes(id, &name);
        if previous.is_none() && !self.is_extensible(id) {
            return Err(Error::new(ErrorKind::Type, "Cannot extend object").into());
        }
        let mut attributes = previous
            .clone()
            .unwrap_or_else(|| Attributes::data(false, false, false));
        let old_value = if id == ObjectId(0) {
            self.property(&Value::Object(id), &name)
        } else {
            self.own_property(id, &name).unwrap_or(Value::Undefined)
        };
        let mut value = old_value.clone();
        if let Some(configurable) = field.configurable {
            attributes.configurable = configurable;
        }
        if let Some(enumerable) = field.enumerable {
            attributes.enumerable = enumerable;
        }
        if field.get.is_some() || field.set.is_some() {
            let (old_get, old_set) = match attributes.kind {
                AttributeKind::Accessor { get, set } => (get, set),
                _ => (Value::Undefined, Value::Undefined),
            };
            attributes.kind = AttributeKind::Accessor {
                get: field.get.unwrap_or(old_get),
                set: field.set.unwrap_or(old_set),
            };
        } else if field.value.is_some() || field.writable.is_some() {
            let writable = match attributes.kind {
                AttributeKind::Data { writable } => writable,
                _ => {
                    value = Value::Undefined;
                    false
                }
            };
            attributes.kind = AttributeKind::Data {
                writable: field.writable.unwrap_or(writable),
            };
            value = field.value.unwrap_or(value);
        }
        if let Some(previous) = previous.as_ref().filter(|old| !old.configurable) {
            let allowed = match (&previous.kind, &attributes.kind) {
                (AttributeKind::Data { writable: true }, AttributeKind::Data { .. }) => true,
                (
                    AttributeKind::Data { writable: false },
                    AttributeKind::Data { writable: false },
                ) => same_value(&old_value, &value),
                (
                    AttributeKind::Accessor { get, set },
                    AttributeKind::Accessor {
                        get: new_get,
                        set: new_set,
                    },
                ) => get == new_get && set == new_set,
                _ => false,
            };
            if !allowed || attributes.configurable || attributes.enumerable != previous.enumerable {
                return Err(Error::new(
                    ErrorKind::Type,
                    "cannot redefine a non-configurable property",
                )
                .into());
            }
        }
        if self.array_index_blocked(id, &name) {
            return Err(Error::new(ErrorKind::Type, "array length is not writable").into());
        }
        if attributes.is_accessor() {
            if previous.is_none() {
                self.allocate()?;
            }
            let object = &mut self.objects[id.0];
            if let ObjectKind::Array(length) = &mut object.kind
                && let Some(index) = array_index(name.units())
            {
                *length = (*length).max(index + 1);
            }
            object.properties.insert(name.clone(), Value::Undefined);
        } else if let Some(requested) = array_length {
            let fully_applied = self.resize_array(id, requested)?;
            self.objects[id.0].descriptors.insert(name, attributes);
            if !fully_applied {
                return Err(Error::new(
                    ErrorKind::Type,
                    "array length would remove a non-configurable index",
                )
                .into());
            }
            return Ok(());
        } else {
            self.set_property(id, name.clone(), value)?;
        }
        self.objects[id.0].descriptors.insert(name, attributes);
        Ok(())
    }

    fn proxy_descriptor(
        &mut self,
        mut object: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<(ObjectId, Option<Value>)> {
        while let Some((target, handler)) = self.proxy_parts(object) {
            if let Some(trap) = self.proxy_trap(&handler, "getOwnPropertyDescriptor")? {
                let key = super::proxy::key_value(name);
                let descriptor = self.call(trap, handler, vec![Value::Object(target), key])?;
                return Ok((target, Some(descriptor)));
            }
            object = target;
        }
        Ok((object, None))
    }

    pub(super) fn own_property_enumerability(
        &mut self,
        object: ObjectId,
        name: &PropertyKey,
    ) -> RuntimeResult<Option<bool>> {
        let (target, descriptor) = self.proxy_descriptor(object, name)?;
        match descriptor {
            Some(Value::Undefined) => Ok(None),
            Some(descriptor) => Ok(Some(
                self.definition(descriptor)?.enumerable.unwrap_or(false),
            )),
            None => Ok(self
                .own_attributes_for_reflection(target, name)?
                .map(|attributes| attributes.enumerable)),
        }
    }

    /// `Object.getOwnPropertyDescriptor` / `Reflect.getOwnPropertyDescriptor`.
    pub(super) fn describe_property(
        &mut self,
        target: Value,
        name: PropertyKey,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = target else {
            return Err(Error::new(
                ErrorKind::Type,
                "getOwnPropertyDescriptor expects an object",
            )
            .into());
        };
        let (id, descriptor) = self.proxy_descriptor(id, &name)?;
        if let Some(descriptor) = descriptor {
            if descriptor == Value::Undefined {
                return Ok(Value::Undefined);
            }
            let definition = self.definition(descriptor)?;
            let result = self.object(ObjectKind::Ordinary)?;
            if definition.get.is_some() || definition.set.is_some() {
                self.set_property(
                    result,
                    "get".into(),
                    definition.get.unwrap_or(Value::Undefined),
                )?;
                self.set_property(
                    result,
                    "set".into(),
                    definition.set.unwrap_or(Value::Undefined),
                )?;
            } else {
                self.set_property(
                    result,
                    "value".into(),
                    definition.value.unwrap_or(Value::Undefined),
                )?;
                self.set_property(
                    result,
                    "writable".into(),
                    Value::Boolean(definition.writable.unwrap_or(false)),
                )?;
            }
            self.set_property(
                result,
                "enumerable".into(),
                Value::Boolean(definition.enumerable.unwrap_or(false)),
            )?;
            self.set_property(
                result,
                "configurable".into(),
                Value::Boolean(definition.configurable.unwrap_or(false)),
            )?;
            return Ok(Value::Object(result));
        }
        let Some(attributes) = self.own_attributes_for_reflection(id, &name)? else {
            return Ok(Value::Undefined);
        };
        let result = self.object(ObjectKind::Ordinary)?;
        self.set_property(
            result,
            "configurable".into(),
            Value::Boolean(attributes.configurable),
        )?;
        self.set_property(
            result,
            "enumerable".into(),
            Value::Boolean(attributes.enumerable),
        )?;
        match attributes.kind {
            AttributeKind::Data { writable } => {
                let value = self.read_property(&Value::Object(id), &name)?;
                self.set_property(result, "value".into(), value)?;
                self.set_property(result, "writable".into(), Value::Boolean(writable))?;
            }
            AttributeKind::Accessor { get, set } => {
                self.set_property(result, "get".into(), get)?;
                self.set_property(result, "set".into(), set)?;
            }
        }
        Ok(Value::Object(result))
    }

    pub(super) fn object_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Assign => {
                let target = self.to_object(arg(0))?;
                for source in args.into_iter().skip(1).filter(|value| !value.nullish()) {
                    let source = self.to_object(source)?;
                    for key in self.own_keys(source, false)? {
                        self.charge(1)?;
                        if self.own_property_enumerability(source, &key)? == Some(true) {
                            let value = self.read_property(&Value::Object(source), &key)?;
                            self.assign_property_checked(target, key, value, true)?;
                        }
                    }
                }
                Ok(Value::Object(target))
            }
            Method::IsPrototypeOf => {
                let Value::Object(object) = arg(0) else {
                    return Ok(Value::Boolean(false));
                };
                if receiver.nullish() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot convert null or undefined to object",
                    )
                    .into());
                }
                let Value::Object(prototype) = receiver else {
                    return Ok(Value::Boolean(false));
                };
                self.prototype_chain_contains(object, prototype)
                    .map(Value::Boolean)
            }
            Method::Define => {
                let Value::Object(id) = arg(0) else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Object.defineProperty expects an object",
                    )
                    .into());
                };
                let name = self.to_property_key(arg(1))?;
                let field = self.definition(arg(2))?;
                self.apply_definition(id, name, field)?;
                Ok(Value::Object(id))
            }
            Method::DefineMany => {
                let Value::Object(target) = arg(0) else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Object.defineProperties expects an object",
                    )
                    .into());
                };
                self.define_properties(target, arg(1))?;
                Ok(Value::Object(target))
            }
            Method::DescribeAll => {
                let target = self.to_object(arg(0))?;
                let keys = self.own_keys(target, false)?;
                let result = self.object(ObjectKind::Ordinary)?;
                for key in keys {
                    let descriptor = self.describe_property(Value::Object(target), key.clone())?;
                    if descriptor != Value::Undefined {
                        self.create_data_property(result, key, descriptor)?;
                    }
                }
                Ok(Value::Object(result))
            }
            Method::Describe | Method::Own | Method::Enumerable | Method::HasOwn => {
                let take_target = matches!(method, Method::Describe | Method::HasOwn);
                let target = if take_target { arg(0) } else { receiver };
                let name = self.to_property_key(arg(usize::from(take_target)))?;
                if let Value::Object(id) = target
                    && self.is_proxy(id)
                {
                    if matches!(method, Method::Describe) {
                        return self.describe_property(target, name);
                    }
                    let enumerable = self.own_property_enumerability(id, &name)?;
                    return Ok(Value::Boolean(if matches!(method, Method::Enumerable) {
                        enumerable == Some(true)
                    } else {
                        enumerable.is_some()
                    }));
                }
                let own = match &target {
                    Value::Object(id) => self.own_attributes_for_reflection(*id, &name)?,
                    Value::String(text) if is_ascii(name.units(), "length") => {
                        Some(Attributes::data(false, false, false))
                    }
                    Value::String(text)
                        if array_index(name.units())
                            .is_some_and(|index| (index as usize) < text.units().len()) =>
                    {
                        Some(Attributes::data(false, true, false))
                    }
                    _ if target.nullish() => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "cannot convert null or undefined to object",
                        )
                        .into());
                    }
                    _ => None,
                };
                match method {
                    Method::Own | Method::HasOwn => Ok(Value::Boolean(own.is_some())),
                    Method::Enumerable => Ok(Value::Boolean(
                        own.is_some_and(|attributes| attributes.enumerable),
                    )),
                    _ => {
                        let Some(attributes) = own else {
                            return Ok(Value::Undefined);
                        };
                        let result = self.object(ObjectKind::Ordinary)?;
                        self.set_property(
                            result,
                            "configurable".into(),
                            Value::Boolean(attributes.configurable),
                        )?;
                        self.set_property(
                            result,
                            "enumerable".into(),
                            Value::Boolean(attributes.enumerable),
                        )?;
                        match attributes.kind {
                            AttributeKind::Data { writable } => {
                                let value = self.read_property(&target, &name)?;
                                self.set_property(result, "value".into(), value)?;
                                self.set_property(
                                    result,
                                    "writable".into(),
                                    Value::Boolean(writable),
                                )?;
                            }
                            AttributeKind::Accessor { get, set } => {
                                self.set_property(result, "get".into(), get)?;
                                self.set_property(result, "set".into(), set)?;
                            }
                        }
                        Ok(Value::Object(result))
                    }
                }
            }
            Method::Keys | Method::Values | Method::Entries => {
                self.enumerate_properties(arg(0), method)
            }
            Method::FromEntries => self.object_from_entries(arg(0)),
            Method::Names | Method::Symbols => {
                let target = arg(0);
                let id = self.to_object(target)?;
                let keys = self.own_keys(id, false)?;
                self.charge(keys.len())?;
                self.array_values(keys.into_iter().filter_map(|key| match key {
                    PropertyKey::String(text) if !matches!(method, Method::Symbols) => {
                        Some(Value::String(text))
                    }
                    PropertyKey::Symbol(symbol) if !matches!(method, Method::Names) => {
                        Some(Value::Symbol(symbol))
                    }
                    _ => None,
                }))
            }
            Method::IsExtensible => Ok(Value::Boolean(
                matches!(arg(0), Value::Object(id) if self.is_extensible(id)),
            )),
            Method::PreventExtensions | Method::Seal | Method::Freeze => {
                self.set_integrity(arg(0), method)
            }
            Method::IsSealed | Method::IsFrozen => {
                self.test_integrity(arg(0), matches!(method, Method::IsFrozen))
            }
            Method::GetPrototype => {
                let prototype = match arg(0) {
                    Value::Object(id) if self.is_proxy(id) => {
                        let (target, handler) = self.proxy_parts(id).unwrap();
                        return self.proxy_get_prototype(target, handler);
                    }
                    Value::Object(id) => self.objects[id.0].prototype,
                    value if !value.nullish() => {
                        primitive_kind(&value).and_then(|kind| self.primitive_prototypes[kind])
                    }
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "cannot convert null or undefined to object",
                        )
                        .into());
                    }
                };
                Ok(prototype.map_or(Value::Null, Value::Object))
            }
            Method::SetPrototype => {
                let target = arg(0);
                if target.nullish() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot convert null or undefined to object",
                    )
                    .into());
                }
                let prototype = prototype_arg(arg(1))?;
                if let Value::Object(id) = target {
                    if !self.is_extensible(id) && self.objects[id.0].prototype != prototype {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "Cannot change prototype of non-extensible object",
                        )
                        .into());
                    }
                    let mut cursor = prototype;
                    while let Some(parent) = cursor {
                        self.charge(1)?;
                        if parent == id {
                            return Err(
                                Error::new(ErrorKind::Type, "cyclic prototype chain").into()
                            );
                        }
                        cursor = self.objects[parent.0].prototype;
                    }
                    self.objects[id.0].prototype = prototype;
                }
                Ok(target)
            }
            Method::Create => {
                let prototype = prototype_arg(arg(0))?;
                let result = self.object(ObjectKind::Ordinary)?;
                self.objects[result.0].prototype = prototype;
                if let Some(properties) = args.get(1).filter(|value| **value != Value::Undefined) {
                    self.define_properties(result, properties.clone())?;
                }
                Ok(Value::Object(result))
            }
        }
    }

    fn object_from_entries(&mut self, iterable: Value) -> RuntimeResult<Value> {
        let result = self.object(ObjectKind::Ordinary)?;
        let mut iterator = self.iterate(iterable)?;
        while let Some(entry) = iterator.next(self)? {
            let add = (|| {
                if !matches!(entry, Value::Object(_)) {
                    return Err(
                        Error::new(ErrorKind::Type, "iterator entry must be an object").into(),
                    );
                }
                let key = self.read_property(&entry, &"0".into())?;
                let value = self.read_property(&entry, &"1".into())?;
                let key = self.to_property_key(key)?;
                self.create_data_property(result, key, value)
            })();
            if let Err(error) = add {
                let _ = iterator.close(self);
                return Err(error);
            }
        }
        Ok(Value::Object(result))
    }

    fn enumerate_properties(&mut self, target: Value, method: Method) -> RuntimeResult<Value> {
        let keys = match &target {
            Value::Object(id) => self
                .own_keys(*id, !self.is_proxy(*id))?
                .into_iter()
                .filter_map(|key| match key {
                    PropertyKey::String(text) => Some(text),
                    PropertyKey::Symbol(_) => None,
                })
                .collect(),
            Value::String(text) => {
                let length = text.units().len();
                self.charge(length)?;
                (0..length)
                    .map(|index| JsString::from(index.to_string().as_str()))
                    .collect()
            }
            Value::Null | Value::Undefined => {
                return Err(Error::new(
                    ErrorKind::Type,
                    "cannot convert null or undefined to object",
                )
                .into());
            }
            _ => Vec::new(),
        };
        self.charge(keys.len())?;
        let mut result = Vec::with_capacity(keys.len());
        for key in keys {
            let property = PropertyKey::from(key.clone());
            if let Value::Object(id) = target
                && self.own_property_enumerability(id, &property)? != Some(true)
            {
                continue;
            }
            if matches!(method, Method::Keys) {
                result.push(Value::String(key));
                continue;
            }
            let value = self.read_property(&target, &property)?;
            if matches!(method, Method::Entries) {
                result.push(self.array_values([Value::String(key), value].into_iter())?);
            } else {
                result.push(value);
            }
        }
        self.array_values(result.into_iter())
    }
}

fn prototype_arg(value: Value) -> RuntimeResult<Option<ObjectId>> {
    match value {
        Value::Object(id) => Ok(Some(id)),
        Value::Null => Ok(None),
        _ => Err(Error::new(ErrorKind::Type, "prototype must be an object or null").into()),
    }
}

pub(super) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits()
        }
        _ => a == b,
    }
}
