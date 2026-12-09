use std::collections::HashMap;

use super::{
    Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Set,
    Map,
    WeakSet,
    WeakMap,
}

impl Kind {
    fn is_map(self) -> bool {
        matches!(self, Self::Map | Self::WeakMap)
    }

    fn is_weak(self) -> bool {
        matches!(self, Self::WeakSet | Self::WeakMap)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Iteration {
    Keys,
    Values,
    Entries,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    Size,
    Add,
    Get,
    Has,
    Delete,
    Clear,
    ForEach,
    Iterate(Iteration),
}

#[derive(Hash, Eq, PartialEq, Debug)]
pub(super) enum Key {
    Undefined,
    Null,
    Boolean(bool),
    Number(u64),
    BigInt(crate::js::BigInt),
    String(JsString),
    Symbol(crate::js::Symbol),
    Object(ObjectId),
}

impl From<&Value> for Key {
    fn from(value: &Value) -> Self {
        match value {
            Value::Undefined => Self::Undefined,
            Value::Null => Self::Null,
            Value::Boolean(value) => Self::Boolean(*value),
            Value::Number(value) => Self::Number(match *value {
                0.0 => 0,
                value if value.is_nan() => f64::NAN.to_bits(),
                value => value.to_bits(),
            }),
            Value::BigInt(value) => Self::BigInt(value.clone()),
            Value::String(value) => Self::String(value.clone()),
            Value::Symbol(value) => Self::Symbol(value.clone()),
            Value::Object(value) => Self::Object(*value),
        }
    }
}

#[derive(Debug)]
pub(super) struct Collection {
    pub(super) kind: Kind,
    indices: HashMap<Key, usize>,
    // A removed item retains its position so active iterators can see later insertions.
    entries: Vec<Option<(Value, Value)>>,
}

#[derive(Debug)]
pub(super) struct Cursor {
    source: ObjectId,
    position: usize,
    mode: Iteration,
    exhausted: bool,
}

impl Collection {
    pub(super) fn clone_entries(&self) -> Option<Vec<(Value, Value)>> {
        (!self.kind.is_weak()).then(|| self.entries.iter().flatten().cloned().collect())
    }

    pub(super) fn from_clone(kind: Kind, entries: Vec<(Value, Value)>) -> Self {
        let indices = entries
            .iter()
            .enumerate()
            .map(|(index, (key, _))| (Key::from(key), index))
            .collect();
        Self {
            kind,
            indices,
            entries: entries.into_iter().map(Some).collect(),
        }
    }

    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for (key, value) in self.entries.iter().flatten() {
            match self.kind {
                Kind::WeakSet => {}
                Kind::WeakMap => mark.ephemeron(key, value),
                Kind::Map | Kind::Set => {
                    mark.value(key);
                    mark.value(value);
                }
            }
        }
    }

    pub(super) fn heap_cost(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn sweep_weak(&mut self, mark: &super::gc::Mark) {
        if !self.kind.is_weak() {
            return;
        }
        self.entries
            .retain(|entry| entry.as_ref().is_some_and(|(key, _)| mark.live_value(key)));
        self.indices.clear();
        for (index, (key, _)) in self.entries.iter().flatten().enumerate() {
            self.indices.insert(Key::from(key), index);
        }
    }
}

impl Cursor {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.source);
    }
}

impl Realm {
    pub(super) fn install_collections(&mut self) {
        use Method::*;
        let iterator = self.builtin(ObjectKind::Ordinary);
        self.objects[iterator.0].prototype = self.iterator_prototype;
        let next = self.builtin(ObjectKind::Native(Native::CollectionNext));
        self.collection_function(next, "next", 0.0);
        self.install_builtin_method(iterator, "next", next);
        self.collection_iterator_prototype = Some(iterator);

        for (name, kind, add) in [
            ("Set", Kind::Set, "add"),
            ("Map", Kind::Map, "set"),
            ("WeakSet", Kind::WeakSet, "add"),
            ("WeakMap", Kind::WeakMap, "set"),
        ] {
            let constructor =
                self.builtin(ObjectKind::Native(Native::Collection(kind, Constructor)));
            let prototype = self.builtin(ObjectKind::Ordinary);
            self.collection_function(constructor, name, 0.0);
            self.link_constructor(constructor, prototype);
            self.objects[constructor.0]
                .descriptors
                .insert("prototype".into(), Attributes::data(false, false, false));
            self.define_global(name, constructor);

            self.symbol_property(
                prototype,
                self.symbol_key(super::symbols::WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            if kind.is_weak() {
                for (name, method, length) in [
                    (add, Add, if kind.is_map() { 2.0 } else { 1.0 }),
                    ("has", Has, 1.0),
                    ("delete", Delete, 1.0),
                    ("get", Get, 1.0),
                ] {
                    if !kind.is_map() && matches!(method, Get) {
                        continue;
                    }
                    let function =
                        self.builtin(ObjectKind::Native(Native::Collection(kind, method)));
                    self.collection_function(function, name, length);
                    self.install_builtin_method(prototype, name, function);
                }
                continue;
            }

            let getter = self.builtin(ObjectKind::Native(Native::Collection(kind, Size)));
            self.collection_function(getter, "get size", 0.0);
            let mut descriptor = Attributes::getter(Value::Object(getter));
            descriptor.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert("size".into(), descriptor);

            for (name, method, length) in [
                (add, Add, if kind == Kind::Map { 2.0 } else { 1.0 }),
                ("has", Has, 1.0),
                ("delete", Delete, 1.0),
                ("clear", Clear, 0.0),
                ("forEach", ForEach, 1.0),
                ("keys", Iterate(Iteration::Keys), 0.0),
                ("values", Iterate(Iteration::Values), 0.0),
                ("entries", Iterate(Iteration::Entries), 0.0),
            ] {
                if kind == Kind::Set && name == "keys" {
                    continue;
                }
                let function = self.builtin(ObjectKind::Native(Native::Collection(kind, method)));
                self.collection_function(function, name, length);
                self.install_builtin_method(prototype, name, function);
                if kind == Kind::Set && name == "values" {
                    self.install_builtin_method(prototype, "keys", function);
                    self.install_iterator_alias(prototype, function);
                } else if kind == Kind::Map && name == "entries" {
                    self.install_iterator_alias(prototype, function);
                }
            }
            if kind == Kind::Map {
                let function = self.builtin(ObjectKind::Native(Native::Collection(kind, Get)));
                self.collection_function(function, "get", 1.0);
                self.install_builtin_method(prototype, "get", function);
            }
        }
    }

    fn collection_function(&mut self, function: ObjectId, name: &str, length: f64) {
        let object = &mut self.objects[function.0];
        for (key, value) in [
            ("name", Value::String(name.into())),
            ("length", Value::Number(length)),
        ] {
            object.properties.insert(key.into(), value);
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, false, true));
        }
    }

    pub(super) fn construct_collection(
        &mut self,
        constructor: ObjectId,
        kind: Kind,
        input: Value,
    ) -> RuntimeResult<Value> {
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        let id = self.object(ObjectKind::Collection(Box::new(Collection {
            kind,
            indices: HashMap::new(),
            entries: Vec::new(),
        })))?;
        if let Value::Object(prototype) = prototype {
            self.objects[id.0].prototype = Some(prototype);
        }
        let result = Value::Object(id);
        if input.nullish() {
            return Ok(result);
        }
        let add = self.read_property(&result, &if kind.is_map() { "set" } else { "add" }.into())?;
        if !self.callable(&add) {
            return Err(Error::new(
                ErrorKind::Type,
                "collection insertion method is not callable",
            )
            .into());
        }
        let mut iterator = self.iterate(input)?;
        while let Some(entry) = iterator.next(self)? {
            let inserted = (|| {
                let arguments = if kind.is_map() {
                    if !matches!(entry, Value::Object(_)) {
                        return Err(
                            Error::new(ErrorKind::Type, "Map entry is not an object").into()
                        );
                    }
                    vec![
                        self.read_property(&entry, &"0".into())?,
                        self.read_property(&entry, &"1".into())?,
                    ]
                } else {
                    vec![entry]
                };
                self.call(add.clone(), result.clone(), arguments)
            })();
            if let Err(error) = inserted {
                let _ = iterator.close(self);
                return Err(error);
            }
        }
        Ok(result)
    }

    fn collection(&self, id: ObjectId) -> &Collection {
        let ObjectKind::Collection(collection) = &self.objects[id.0].kind else {
            unreachable!()
        };
        collection
    }

    fn collection_mut(&mut self, id: ObjectId) -> &mut Collection {
        let ObjectKind::Collection(collection) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        collection
    }

    /// Populate [[MapData]] without invoking a page-replaced constructor or
    /// insertion method. GroupBy has already canonicalized keys and order.
    pub(super) fn map_from_groups(
        &mut self,
        prototype: ObjectId,
        groups: impl Iterator<Item = (Value, ObjectId)>,
    ) -> RuntimeResult<Value> {
        let mut collection = Collection {
            kind: Kind::Map,
            indices: HashMap::new(),
            entries: Vec::new(),
        };
        for (key, group) in groups {
            self.allocate()?;
            collection
                .indices
                .insert(Key::from(&key), collection.entries.len());
            collection.entries.push(Some((key, Value::Object(group))));
        }
        let id = self.object(ObjectKind::Collection(Box::new(collection)))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    pub(super) fn collection_native(
        &mut self,
        kind: Kind,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Method::*;
        if matches!(method, Constructor) {
            return Err(Error::new(ErrorKind::Type, "collection constructor requires new").into());
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "invalid collection receiver").into());
        };
        if !matches!(&self.objects[id.0].kind, ObjectKind::Collection(collection) if collection.kind == kind)
        {
            return Err(Error::new(ErrorKind::Type, "incompatible collection receiver").into());
        }
        let mut arguments = arguments.into_iter();
        let first = arguments.next().unwrap_or(Value::Undefined);
        if kind.is_weak() && !self.can_hold_weak_key(&first) {
            return match method {
                Get => Ok(Value::Undefined),
                Has | Delete => Ok(Value::Boolean(false)),
                _ => Err(Error::new(ErrorKind::Type, "invalid weak collection key").into()),
            };
        }
        match method {
            Size => Ok(Value::Number(self.collection(id).indices.len() as f64)),
            Get | Has | Delete => {
                let key = Key::from(&first);
                let index = self.collection(id).indices.get(&key).copied();
                match method {
                    Get => Ok(index
                        .and_then(|index| self.collection(id).entries[index].as_ref())
                        .map_or(Value::Undefined, |(_, value)| value.clone())),
                    Has => Ok(Value::Boolean(index.is_some())),
                    _ => {
                        if let Some(index) = index {
                            let collection = self.collection_mut(id);
                            collection.indices.remove(&key);
                            if kind.is_weak() {
                                collection.entries.swap_remove(index);
                                if let Some(Some((moved, _))) = collection.entries.get(index) {
                                    collection.indices.insert(Key::from(moved), index);
                                }
                                self.allocations = self.allocations.saturating_sub(1);
                            } else {
                                collection.entries[index] = None;
                            }
                        }
                        Ok(Value::Boolean(index.is_some()))
                    }
                }
            }
            Add => {
                let key = Key::from(&first);
                let value = if kind.is_map() {
                    arguments.next().unwrap_or(Value::Undefined)
                } else if first == Value::Number(0.0) {
                    Value::Number(0.0)
                } else {
                    first.clone()
                };
                if let Some(&index) = self.collection(id).indices.get(&key) {
                    self.collection_mut(id).entries[index].as_mut().unwrap().1 = value;
                } else {
                    self.allocate()?;
                    let first = if first == Value::Number(0.0) {
                        Value::Number(0.0)
                    } else {
                        first
                    };
                    let collection = self.collection_mut(id);
                    collection.indices.insert(key, collection.entries.len());
                    collection.entries.push(Some((first, value)));
                }
                Ok(Value::Object(id))
            }
            Clear => {
                self.charge(self.collection(id).entries.len())?;
                let collection = self.collection_mut(id);
                collection.indices.clear();
                collection.entries.fill(None);
                Ok(Value::Undefined)
            }
            Iterate(mode) => Ok(Value::Object(self.new_collection_iterator(id, mode)?)),
            ForEach => {
                if !self.callable(&first) {
                    return Err(
                        Error::new(ErrorKind::Type, "collection callback is not callable").into(),
                    );
                }
                let this_arg = arguments.next().unwrap_or(Value::Undefined);
                let mut position = 0;
                while let Some((key, value)) = self.collection_entry(id, &mut position)? {
                    self.call(
                        first.clone(),
                        this_arg.clone(),
                        vec![value, key, Value::Object(id)],
                    )?;
                }
                Ok(Value::Undefined)
            }
            Constructor => unreachable!(),
        }
    }

    pub(super) fn new_collection_iterator(
        &mut self,
        source: ObjectId,
        mode: Iteration,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::CollectionIterator(Cursor {
            source,
            mode,
            position: 0,
            exhausted: false,
        }))?;
        self.objects[id.0].prototype = self.collection_iterator_prototype;
        Ok(id)
    }

    fn collection_entry(
        &mut self,
        source: ObjectId,
        position: &mut usize,
    ) -> RuntimeResult<Option<(Value, Value)>> {
        while *position < self.collection(source).entries.len() {
            self.charge(1)?;
            let next = self.collection(source).entries[*position].clone();
            *position += 1;
            if next.is_some() {
                return Ok(next);
            }
        }
        Ok(None)
    }

    pub(super) fn collection_iterator_next(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<Option<Value>> {
        let ObjectKind::CollectionIterator(cursor) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "invalid collection iterator receiver").into());
        };
        if cursor.exhausted {
            return Ok(None);
        }
        let (source, mode, mut position) = (cursor.source, cursor.mode, cursor.position);
        let values = self.collection_entry(source, &mut position)?;
        let ObjectKind::CollectionIterator(cursor) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        cursor.position = position;
        cursor.exhausted = values.is_none();
        match values {
            Some((key, _)) if matches!(mode, Iteration::Keys) => Ok(Some(key)),
            Some((_, value)) if matches!(mode, Iteration::Values) => Ok(Some(value)),
            Some((key, value)) => self.array_values([key, value].into_iter()).map(Some),
            None => Ok(None),
        }
    }

    pub(super) fn collection_next(&mut self, receiver: Value) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "invalid collection iterator receiver").into());
        };
        let value = self.collection_iterator_next(id)?;
        let result = self.object(ObjectKind::Ordinary)?;
        self.set_property(result, "done".into(), Value::Boolean(value.is_none()))?;
        self.set_property(result, "value".into(), value.unwrap_or(Value::Undefined))?;
        Ok(Value::Object(result))
    }
}
