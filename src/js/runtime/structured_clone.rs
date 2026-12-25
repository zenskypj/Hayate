//! One serialized graph for structuredClone, messaging and history state.
//!
//! No source-realm object ids or prototypes cross the serialization boundary.
//! Transfer validation and the final detach step are deliberately separate: a
//! getter, unsupported value or allocation failure must not partially detach
//! the caller's buffers.

use crate::hash::{HashMap, HashSet};

use super::{
    BigInt, Error, ErrorKind, Fault, JsString, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    binary, collections, properties::Attributes,
};

mod persistent;

const MAX_CLONE_BYTES: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
const MAX_TRANSFERS: usize = 4096;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Graph {
    #[serde(skip)]
    pub(super) bytes: usize,
    root: StoredValue,
    objects: Vec<StoredObject>,
    // A queued graph owns response reservations independently of its source
    // realm. Arc permits worker delivery without carrying any JS object ids.
    #[serde(skip)]
    budgets: Vec<Option<super::fetch::BodyLease>>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum StoredValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(#[serde(with = "persistent::number")] f64),
    BigInt(#[serde(with = "crate::js::bigint::persistent")] BigInt),
    String(StoredString),
    Object(usize),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum StoredObject {
    Plain(Vec<(StoredString, StoredValue)>),
    Array(u32, Vec<(StoredString, StoredValue)>),
    Date(#[serde(with = "persistent::number")] f64),
    RegExp(#[serde(with = "persistent::pattern")] std::sync::Arc<super::regexp::Pattern>),
    Buffer(
        #[serde(with = "persistent::bytes")] Vec<u8>,
        Option<usize>,
        bool,
    ),
    Blob(
        #[serde(with = "persistent::bytes")] Vec<u8>,
        String,
        Option<(StoredString, i64)>,
    ),
    #[serde(skip)]
    Shared(std::sync::Arc<binary::shared::Shared>),
    View {
        buffer: usize,
        offset: usize,
        length: usize,
        element: binary::Element,
        tracking: bool,
        data_view: bool,
    },
    Collection(collections::Kind, Vec<(StoredValue, StoredValue)>),
    Boxed(StoredValue),
    Error {
        #[serde(deserialize_with = "persistent::error_name")]
        name: String,
        properties: Vec<(StoredString, StoredValue)>,
    },
    DomException(Box<[StoredString; 3]>),
    Point(#[serde(with = "persistent::point")] [f64; 4], bool),
    #[serde(skip)]
    Port(u64),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct StoredString {
    units: Vec<u16>,
    #[serde(skip)]
    budget: Option<super::fetch::BodyLease>,
}

impl StoredString {
    fn capture(realm: &Realm, value: &JsString) -> Self {
        Self {
            units: value.units().to_vec(),
            budget: realm.fetch_value_budget(&Value::String(value.clone())),
        }
    }

    fn restore(&self, realm: &mut Realm) -> JsString {
        let value = JsString::from_units(self.units.clone());
        if let Some(budget) = &self.budget {
            realm.retain_fetch_value(&Value::String(value.clone()), budget.clone());
        }
        value
    }
}

impl StoredValue {
    fn restore(&self, realm: &mut Realm, objects: &[ObjectId]) -> Value {
        match self {
            Self::Undefined => Value::Undefined,
            Self::Null => Value::Null,
            Self::Boolean(value) => Value::Boolean(*value),
            Self::Number(value) => Value::Number(*value),
            Self::BigInt(value) => Value::BigInt(value.clone()),
            Self::String(value) => Value::String(value.restore(realm)),
            Self::Object(index) => Value::Object(objects[*index]),
        }
    }
}

struct Builder {
    remaining: usize,
    ids: HashMap<ObjectId, usize>,
    ports: HashSet<ObjectId>,
    objects: Vec<StoredObject>,
    budgets: Vec<Option<super::fetch::BodyLease>>,
}

impl Builder {
    fn charge(&mut self, realm: &mut Realm, bytes: usize) -> RuntimeResult<()> {
        let Some(remaining) = self.remaining.checked_sub(bytes) else {
            return Err(realm.clone_error("The serialized value exceeds the size limit")?);
        };
        self.remaining = remaining;
        realm.charge(1 + bytes / 16)
    }

    fn copy(
        &mut self,
        realm: &mut Realm,
        value: Value,
        depth: usize,
    ) -> RuntimeResult<StoredValue> {
        self.charge(realm, 16)?;
        Ok(match value {
            Value::Undefined => StoredValue::Undefined,
            Value::Null => StoredValue::Null,
            Value::Boolean(value) => StoredValue::Boolean(value),
            Value::Number(value) => StoredValue::Number(value),
            Value::BigInt(value) => {
                self.charge(realm, value.bit_length().div_ceil(8))?;
                StoredValue::BigInt(value)
            }
            Value::String(value) => {
                self.charge(realm, value.units().len().saturating_mul(2))?;
                StoredValue::String(StoredString::capture(realm, &value))
            }
            Value::Symbol(_) => return Err(realm.clone_error("Symbols cannot be cloned")?),
            Value::Object(id) => {
                if let Some(&index) = self.ids.get(&id) {
                    return Ok(StoredValue::Object(index));
                }
                if depth >= MAX_DEPTH {
                    return Err(realm.clone_error("The serialized value is nested too deeply")?);
                }
                if matches!(realm.objects[id.0].kind, ObjectKind::Global)
                    || (realm.message_ports.contains_key(&id) && !self.ports.contains(&id))
                {
                    return Err(realm.clone_error("The host object cannot be cloned")?);
                }
                let extra = match &realm.objects[id.0].kind {
                    ObjectKind::ArrayBuffer(bytes) => bytes.len(),
                    ObjectKind::Blob(blob) => blob.bytes.len() + blob.mime.len(),
                    ObjectKind::RegExp { pattern, .. } => pattern.serialized_size(),
                    ObjectKind::DomException(data) => data
                        .name
                        .units()
                        .len()
                        .saturating_add(data.message.units().len())
                        .saturating_add(data.stack.units().len())
                        .saturating_mul(2),
                    _ => 0,
                };
                self.charge(realm, extra)?;
                // Reserve the index before walking children, preserving cycles
                // and repeated identity without rereading object getters.
                let index = self.objects.len();
                self.ids.insert(id, index);
                self.objects.push(StoredObject::Plain(Vec::new()));
                self.budgets
                    .push(realm.fetch_value_budget(&Value::Object(id)));
                if let Some(port) = realm.message_ports.get(&id) {
                    self.objects[index] = StoredObject::Port(port.endpoint);
                    return Ok(StoredValue::Object(index));
                }
                enum Shape {
                    Plain,
                    Array(u32),
                    Ready(StoredObject),
                    View(binary::View, bool),
                    Collection(collections::Kind, Vec<(Value, Value)>),
                    Boxed(Value),
                    Error,
                    Unsupported,
                }
                let shape = match &realm.objects[id.0].kind {
                    ObjectKind::Ordinary => Shape::Plain,
                    ObjectKind::Array(length) => Shape::Array(*length),
                    ObjectKind::Date(value) => Shape::Ready(StoredObject::Date(*value)),
                    ObjectKind::Blob(blob) => {
                        let props = &realm.objects[id.0].properties;
                        let file =
                            match (props.get(&"name".into()), props.get(&"lastModified".into())) {
                                (Some(Value::String(name)), Some(Value::Number(modified))) => {
                                    Some((StoredString::capture(realm, name), *modified as i64))
                                }
                                _ => None,
                            };
                        let data = blob.bytes.to_vec();
                        let mime = blob.mime.clone();
                        if let Some((name, _)) = &file {
                            self.charge(realm, name.units.len().saturating_mul(2))?;
                        }
                        Shape::Ready(StoredObject::Blob(data, mime, file))
                    }
                    ObjectKind::RegExp { pattern: value, .. } => {
                        Shape::Ready(StoredObject::RegExp(value.clone()))
                    }
                    ObjectKind::SharedArrayBuffer(store) => {
                        Shape::Ready(StoredObject::Shared(store.clone()))
                    }
                    ObjectKind::ArrayBuffer(value) => Shape::Ready(StoredObject::Buffer(
                        value.clone(),
                        realm.buffer_maxima.get(&id.0).copied(),
                        realm.objects[id.0].immutable_buffer,
                    )),
                    ObjectKind::DataView(view) => Shape::View(*view, true),
                    ObjectKind::TypedArray(view) => Shape::View(*view, false),
                    ObjectKind::Collection(collection) => match collection.clone_entries() {
                        Some(entries) => Shape::Collection(collection.kind, entries),
                        None => Shape::Unsupported,
                    },
                    ObjectKind::Boxed(value) => Shape::Boxed(value.clone()),
                    ObjectKind::Error(_) => Shape::Error,
                    // Web IDL serializes the internal fields, even if script
                    // has shadowed the accessors with throwing getters.
                    ObjectKind::DomException(data) => {
                        Shape::Ready(StoredObject::DomException(Box::new(
                            [&data.name, &data.message, &data.stack]
                                .map(|s| StoredString::capture(realm, s)),
                        )))
                    }
                    ObjectKind::DomPoint(value, mutable) => {
                        Shape::Ready(StoredObject::Point(*value, *mutable))
                    }
                    _ => Shape::Unsupported,
                };
                let object = match shape {
                    Shape::Plain => StoredObject::Plain(self.properties(realm, id, depth)?),
                    Shape::Array(length) => {
                        StoredObject::Array(length, self.properties(realm, id, depth)?)
                    }
                    Shape::Ready(object) => object,
                    Shape::View(view, data_view) => {
                        if realm.current_view(view).is_none() {
                            return Err(realm.clone_error("A detached view cannot be cloned")?);
                        }
                        let StoredValue::Object(buffer) =
                            self.copy(realm, Value::Object(view.buffer), depth + 1)?
                        else {
                            unreachable!()
                        };
                        StoredObject::View {
                            buffer,
                            offset: view.offset,
                            length: view.length,
                            element: view.element,
                            tracking: view.tracking,
                            data_view,
                        }
                    }
                    Shape::Collection(kind, entries) => {
                        let mut copied = Vec::with_capacity(entries.len());
                        for (key, value) in entries {
                            copied.push((
                                self.copy(realm, key, depth + 1)?,
                                self.copy(realm, value, depth + 1)?,
                            ));
                        }
                        StoredObject::Collection(kind, copied)
                    }
                    Shape::Boxed(value) => {
                        StoredObject::Boxed(self.copy(realm, value, depth + 1)?)
                    }
                    Shape::Error => {
                        let name = realm.read_property(&Value::Object(id), &"name".into())?;
                        let name = match match name {
                            Value::String(name) => Some(name.to_string_lossy()),
                            _ => None,
                        }
                        .as_deref()
                        {
                            Some("EvalError") => "EvalError",
                            Some("RangeError") => "RangeError",
                            Some("ReferenceError") => "ReferenceError",
                            Some("SyntaxError") => "SyntaxError",
                            Some("TypeError") => "TypeError",
                            Some("URIError") => "URIError",
                            _ => "Error",
                        };
                        let mut properties = Vec::new();
                        for key in ["message", "stack", "cause"] {
                            let own = realm.own_attributes(id, &key.into()).is_some();
                            let value = if key == "stack" && !own {
                                let ObjectKind::Error(trace) = &realm.objects[id.0].kind else {
                                    unreachable!()
                                };
                                Value::String(trace.clone())
                            } else if own {
                                realm.read_property(&Value::Object(id), &key.into())?
                            } else {
                                continue;
                            };
                            if key != "cause" && !matches!(value, Value::String(_)) {
                                continue;
                            }
                            properties.push((
                                StoredString {
                                    units: key.encode_utf16().collect(),
                                    budget: None,
                                },
                                self.copy(realm, value, depth + 1)?,
                            ));
                        }
                        StoredObject::Error {
                            name: name.into(),
                            properties,
                        }
                    }
                    Shape::Unsupported => {
                        return Err(realm.clone_error("The value cannot be cloned")?);
                    }
                };
                self.objects[index] = object;
                StoredValue::Object(index)
            }
        })
    }

    fn properties(
        &mut self,
        realm: &mut Realm,
        id: ObjectId,
        depth: usize,
    ) -> RuntimeResult<Vec<(StoredString, StoredValue)>> {
        let mut properties = Vec::new();
        for key in realm.enumerable_own_keys(id) {
            // Earlier getters may delete a later property. Recheck its own
            // enumerable descriptor before Get, as SerializeInternal does.
            if !realm
                .own_attributes(id, &key.clone().into())
                .is_some_and(|attr| attr.enumerable)
            {
                continue;
            }
            self.charge(realm, key.units().len().saturating_mul(2))?;
            let value = realm.read_property(&Value::Object(id), &key.clone().into())?;
            properties.push((
                StoredString::capture(realm, &key),
                self.copy(realm, value, depth + 1)?,
            ));
        }
        Ok(properties)
    }
}

impl Graph {
    pub(super) fn capture(
        realm: &mut Realm,
        value: Value,
        max_bytes: usize,
    ) -> RuntimeResult<Self> {
        Self::capture_with_ports(realm, value, max_bytes, &[])
    }

    pub(super) fn capture_with_ports(
        realm: &mut Realm,
        value: Value,
        max_bytes: usize,
        ports: &[ObjectId],
    ) -> RuntimeResult<Self> {
        let mut builder = Builder {
            remaining: max_bytes,
            ids: HashMap::default(),
            ports: ports.iter().copied().collect(),
            objects: Vec::new(),
            budgets: Vec::new(),
        };
        let root = builder.copy(realm, value, 0)?;
        Ok(Self {
            bytes: max_bytes - builder.remaining,
            root,
            objects: builder.objects,
            budgets: builder.budgets,
        })
    }

    pub(super) fn capture_for_storage(
        realm: &mut Realm,
        value: Value,
        max_bytes: usize,
    ) -> RuntimeResult<Self> {
        let graph = Self::capture(realm, value, max_bytes)?;
        if graph
            .objects
            .iter()
            .any(|o| matches!(o, StoredObject::Shared(_)))
        {
            return Err(realm.clone_error("Shared memory cannot be persisted")?);
        }
        Ok(graph)
    }

    pub(super) fn restore(&self, realm: &mut Realm) -> RuntimeResult<Value> {
        // Allocate first so every edge can refer to an already reserved slot.
        let mut objects = Vec::with_capacity(self.objects.len());
        for object in &self.objects {
            if let StoredObject::Shared(store) = object
                && !realm
                    .agent
                    .cluster
                    .as_ref()
                    .is_some_and(|token| std::sync::Arc::ptr_eq(token, &store.cluster))
            {
                return Err(realm.clone_error("Shared memory belongs to another agent cluster")?);
            }
            let id = if let StoredObject::Blob(bytes, mime, file) = object {
                let id = realm.new_blob(bytes.clone().into(), mime.clone())?;
                if let Some((name, modified)) = file {
                    if let Some(&proto) = realm.intrinsics.clone_prototypes.get("File") {
                        realm.objects[id.0].prototype = Some(proto);
                    }
                    let name = name.restore(realm);
                    for (key, value) in [
                        ("name", Value::String(name)),
                        ("lastModified", Value::Number(*modified as f64)),
                    ] {
                        realm.objects[id.0].properties.insert(key.into(), value);
                        realm.objects[id.0]
                            .descriptors
                            .insert(key.into(), Attributes::data(false, true, false));
                    }
                }
                id
            } else if let StoredObject::Port(endpoint) = object {
                match realm.message_endpoints.get(endpoint).copied() {
                    Some(id) => id,
                    None => return Err(realm.clone_error("The transferred port is unavailable")?),
                }
            } else {
                realm.object(ObjectKind::Ordinary)?
            };
            objects.push(id);
        }
        for (&id, object) in objects.iter().zip(&self.objects) {
            let (kind, prototype) = match object {
                StoredObject::Port(_) | StoredObject::Blob(..) => continue,
                StoredObject::Plain(_) => (ObjectKind::Ordinary, realm.intrinsics.object_prototype),
                StoredObject::Array(length, _) => {
                    (ObjectKind::Array(*length), realm.intrinsics.array_prototype)
                }
                StoredObject::Date(time) => (
                    ObjectKind::Date(*time),
                    realm.intrinsics.clone_prototypes.get("Date").copied(),
                ),
                StoredObject::RegExp(pattern) => (
                    ObjectKind::RegExp {
                        pattern: pattern.clone(),
                        legacy: true,
                    },
                    realm.intrinsics.regexp_prototype,
                ),
                StoredObject::Shared(store) => (
                    ObjectKind::SharedArrayBuffer(store.clone()),
                    realm.intrinsics.shared_prototype,
                ),
                StoredObject::Buffer(bytes, max, immutable) => {
                    realm.objects[id.0].immutable_buffer = *immutable;
                    if let Some(max) = max {
                        realm.buffer_maxima.insert(id.0, *max);
                    }
                    (
                        ObjectKind::ArrayBuffer(bytes.clone()),
                        realm.intrinsics.binary_prototypes[0],
                    )
                }
                StoredObject::View {
                    buffer,
                    offset,
                    length,
                    element,
                    tracking,
                    data_view,
                } => {
                    let view = binary::View {
                        buffer: objects[*buffer],
                        offset: *offset,
                        length: *length,
                        element: *element,
                        tracking: *tracking,
                    };
                    if *data_view {
                        (
                            ObjectKind::DataView(view),
                            realm.intrinsics.data_view_prototype,
                        )
                    } else {
                        (
                            ObjectKind::TypedArray(view),
                            realm.intrinsics.binary_prototypes[1 + *element as usize],
                        )
                    }
                }
                StoredObject::Collection(kind, entries) => {
                    let entries = entries
                        .iter()
                        .map(|(key, value)| {
                            (key.restore(realm, &objects), value.restore(realm, &objects))
                        })
                        .collect();
                    let name = if *kind == collections::Kind::Map {
                        "Map"
                    } else {
                        "Set"
                    };
                    (
                        ObjectKind::Collection(Box::new(collections::Collection::from_clone(
                            *kind, entries,
                        ))),
                        realm.intrinsics.clone_prototypes.get(name).copied(),
                    )
                }
                StoredObject::Boxed(value) => {
                    let value = value.restore(realm, &objects);
                    let prototype = super::primitive_kind(&value)
                        .and_then(|kind| realm.intrinsics.primitive_prototypes[kind]);
                    (ObjectKind::Boxed(value), prototype)
                }
                StoredObject::Error { name, .. } => (
                    ObjectKind::Error(name.as_str().into()),
                    realm
                        .intrinsics
                        .clone_prototypes
                        .get(name.as_str())
                        .copied(),
                ),
                StoredObject::DomException(data) => {
                    let [name, message, stack] = data.as_ref();
                    let value = super::abort::Exception {
                        name: name.restore(realm),
                        message: message.restore(realm),
                        stack: stack.restore(realm),
                    };
                    (
                        ObjectKind::DomException(Box::new(value)),
                        realm.exception_prototype(),
                    )
                }
                StoredObject::Point(value, mutable) => (
                    ObjectKind::DomPoint(*value, *mutable),
                    Some(realm.intrinsics.point_prototypes[usize::from(*mutable)]),
                ),
            };
            realm.objects[id.0].kind = kind;
            realm.objects[id.0].prototype = prototype;
            if matches!(object, StoredObject::RegExp(_)) {
                realm.initialize_regexp_index(id);
            }
        }
        for (&id, object) in objects.iter().zip(&self.objects) {
            let (properties, enumerable) = match object {
                StoredObject::Plain(properties) | StoredObject::Array(_, properties) => {
                    (properties, true)
                }
                StoredObject::Error { properties, .. } => (properties, false),
                _ => continue,
            };
            for (key, value) in properties {
                let property: super::PropertyKey = key.restore(realm).into();
                let value = value.restore(realm, &objects);
                if let ObjectKind::Error(trace) = &mut realm.objects[id.0].kind
                    && property == "stack".into()
                    && let Value::String(stack) = value
                {
                    *trace = stack;
                    continue;
                }
                realm.create_data_property(id, property.clone(), value)?;
                if !enumerable {
                    realm.objects[id.0]
                        .descriptors
                        .insert(property, Attributes::data(true, false, true));
                }
            }
        }
        for (&id, budget) in objects.iter().zip(&self.budgets) {
            if let Some(budget) = budget {
                // Attach only this object's reservation. A mixed-source graph
                // may contain children from a different fetch response.
                realm.fetch_bodies.objects.insert(id, budget.clone());
            }
        }
        Ok(self.root.restore(realm, &objects))
    }
}

impl Realm {
    pub(super) fn clone_error(&mut self, message: &str) -> RuntimeResult<Fault> {
        Ok(Fault::Throw(
            self.dom_exception("DataCloneError".into(), message.into())?,
        ))
    }

    pub(super) fn validate_buffer_transfers(
        &mut self,
        transfer: Value,
    ) -> RuntimeResult<Vec<ObjectId>> {
        if transfer == Value::Undefined {
            return Ok(Vec::new());
        }
        let mut iterator = self.iterate(transfer)?;
        let mut buffers = Vec::new();
        let mut seen = HashSet::default();
        while let Some(value) = iterator.next(self)? {
            let Value::Object(id) = value else {
                return Err(self.clone_error("A transfer item is not transferable")?);
            };
            if buffers.len() == MAX_TRANSFERS
                || !seen.insert(id)
                || self.objects[id.0].immutable_buffer
                || !matches!(self.objects[id.0].kind, ObjectKind::ArrayBuffer(_))
            {
                return Err(self.clone_error("A transfer item is invalid, detached, or repeated")?);
            }
            buffers.push(id);
        }
        Ok(buffers)
    }

    pub(super) fn commit_buffer_transfers(&mut self, buffers: &[ObjectId]) -> RuntimeResult<()> {
        // Recheck after serialization: a user getter may itself transfer one
        // of these buffers. Do not detach any of the others on that failure.
        if buffers.iter().any(|id| {
            self.objects[id.0].immutable_buffer
                || !matches!(self.objects[id.0].kind, ObjectKind::ArrayBuffer(_))
        }) {
            return Err(self.clone_error("A transfer buffer was detached during serialization")?);
        }
        for id in buffers {
            self.objects[id.0].kind = ObjectKind::DetachedArrayBuffer;
        }
        self.forget_buffer_transfers(buffers);
        Ok(())
    }

    pub(super) fn forget_buffer_transfers(&mut self, buffers: &[ObjectId]) {
        for id in buffers {
            self.fetch_bodies.objects.remove(id);
        }
        let transferred = buffers.iter().copied().collect::<HashSet<_>>();
        let objects = &self.objects;
        self.fetch_bodies.objects.retain(|id, _| {
            !matches!(&objects[id.0].kind,
                ObjectKind::TypedArray(view) | ObjectKind::DataView(view)
                    if transferred.contains(&view.buffer))
        });
    }

    pub(super) fn structured_clone(
        &mut self,
        value: Value,
        options: Value,
    ) -> RuntimeResult<Value> {
        let transfer = if options.nullish() {
            Value::Undefined
        } else if matches!(options, Value::Object(_)) {
            self.read_property(&options, &"transfer".into())?
        } else {
            return Err(
                Error::new(ErrorKind::Type, "structuredClone options must be an object").into(),
            );
        };
        let buffers = self.validate_buffer_transfers(transfer)?;
        let graph = Graph::capture(self, value, MAX_CLONE_BYTES)?;
        let result = graph.restore(self)?;
        self.commit_buffer_transfers(&buffers)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::{Limits, ScriptPage};

    #[test]
    fn structured_clone_preserves_graphs_and_intrinsic_brands() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(realm.evaluate(r#"
            let reads = 0;
            const item = Object.create({inherited: true});
            Object.defineProperty(item, "value", {enumerable: true, get() { reads++; return 9; }});
            Object.defineProperty(item, "hidden", {value: 11});
            item[Symbol("ignored")] = function () {};
            item.self = item;
            item.length = 7;
            const buffer = new ArrayBuffer(12);
            const bytes = new Uint8Array(buffer, 2, 4);
            bytes[1] = 231;
            const view = new DataView(buffer, 1, 7);
            const map = new Map([[item, item]]);
            const set = new Set([item, map]);
            const regex = /a+/gi;
            regex.lastIndex = 8;
            const source = {item, again:item, map, set, buffer, bytes, view, regex, date:new Date(1000), bigint:12345678901234567890n};
            const clone = structuredClone(source);
            const descriptor = Object.getOwnPropertyDescriptor(clone.item, "value");
            clone.item !== item && clone.item === clone.again && clone.item.self === clone.item &&
                Object.getPrototypeOf(clone.item) === Object.prototype && !clone.item.inherited &&
                !Object.hasOwn(clone.item, "hidden") && Object.getOwnPropertySymbols(clone.item).length === 0 &&
                clone.item.length === 7 && descriptor.writable && descriptor.configurable && reads === 1 &&
                clone.map.get(clone.item) === clone.item && clone.set.has(clone.item) && clone.set.has(clone.map) &&
                clone.bytes instanceof Uint8Array && clone.view instanceof DataView && clone.bytes.buffer === clone.buffer &&
                clone.view.buffer === clone.buffer && clone.bytes.byteOffset === 2 && clone.bytes.length === 4 &&
                clone.bytes[1] === 231 && clone.view.getUint8(2) === 231 && clone.buffer !== buffer &&
                clone.date instanceof Date && clone.date.getTime() === 1000 && clone.regex instanceof RegExp &&
                clone.regex.lastIndex === 0 && clone.regex.test("AAA") && clone.bigint === source.bigint;
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn structured_clone_transfers_are_atomic_and_detached_views_are_safe() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(realm.evaluate(r#"
            const buffer = new ArrayBuffer(8);
            const view = new Uint8Array(buffer, 2, 3);
            const data = new DataView(buffer);
            view[0] = 42;
            let reads = 0;
            const fails = fn => { try { fn(); } catch (error) { return error.name === "DataCloneError" && error.code === 25; } return false; };
            const duplicate = fails(() => structuredClone({get x() { reads++; }}, {transfer:[buffer, buffer]}));
            const unsupported = fails(() => structuredClone({buffer, fn() {}}, {transfer:[buffer]}));
            const symbol = fails(() => structuredClone(Symbol("x")));
            const weak = fails(() => structuredClone(new WeakMap()));
            const untouched = buffer.byteLength === 8 && view[0] === 42 && reads === 0;
            const clone = structuredClone({buffer, view, data}, {transfer:[buffer]});
            let dataThrows = false, constructThrows = false, fillThrows = false;
            try { data.getUint8(0); } catch (error) { dataThrows = error.name === "TypeError"; }
            try { new Uint8Array(buffer); } catch (error) { constructThrows = error.name === "TypeError"; }
            try { view.fill(1); } catch (error) { fillThrows = error.name === "TypeError"; }
            duplicate && unsupported && symbol && weak && untouched && dataThrows && constructThrows && fillThrows &&
                buffer.byteLength === 0 && view.length === 0 && view.byteOffset === 0 && view.byteLength === 0 &&
                view[0] === undefined && Object.keys(view).length === 0 &&
                clone.buffer.byteLength === 8 && clone.view.buffer === clone.buffer && clone.view[0] === 42 &&
                clone.data.buffer === clone.buffer && fails(() => structuredClone(buffer));
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn structured_clone_revalidates_after_getters_without_partial_detach() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(realm.evaluate(r#"
            const a = new ArrayBuffer(3), b = new ArrayBuffer(5);
            const token = {};
            let threw = false;
            try { structuredClone({get boom() { throw token; }}, {transfer:[a,b]}); }
            catch (error) { threw = error === token; }
            const before = a.byteLength === 3 && b.byteLength === 5;
            let rejected = false;
            try { structuredClone({get detach() { structuredClone(null, {transfer:[a]}); return 1; }}, {transfer:[a,b]}); }
            catch (error) { rejected = error.name === "DataCloneError"; }
            threw && before && rejected && a.byteLength === 0 && b.byteLength === 5;
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn structured_clone_graph_is_shared_by_history_and_message_ports() {
        let mut page = ScriptPage::parse("<p>clone</p>", Limits::default());
        assert_eq!(page.evaluate(r#"
            const item = {value: 17}; item.self = item;
            const graph = {item, map:new Map([[item,item]]), set:new Set([item])};
            history.pushState(graph, "");
            const restored = history.state;
            const historyOK = restored.item !== item && restored.item.self === restored.item &&
                restored.map.get(restored.item) === restored.item && restored.set.has(restored.item);
            const channel = new MessageChannel();
            const transferChannel = new MessageChannel();
            let received = false, recovered = false;
            transferChannel.port2.onmessage = e => { recovered = e.data === "alive"; };
            let failed = false;
            try { channel.port1.postMessage({fn() {}}, [transferChannel.port1]); }
            catch (error) { failed = error.name === "DataCloneError"; }
            transferChannel.port1.postMessage("alive");
            const bytes = new Uint8Array([7,8,9]);
            channel.port2.onmessage = e => {
                const x = e.data;
                received = x.item.self === x.item && x.map.get(x.item) === x.item && x.set.has(x.item) &&
                    x.bytes[1] === 8 && x.port === e.ports[0];
            };
            graph.bytes = bytes; graph.port = transferChannel.port1;
            channel.port1.postMessage(graph, [bytes.buffer, transferChannel.port1]);
            historyOK && failed && bytes.byteLength === 0;
        "#).unwrap(), Value::Boolean(true));
        for _ in 0..5 {
            page.poll_timer();
        }
        assert_eq!(
            page.evaluate("received && recovered").unwrap(),
            Value::Boolean(true)
        );
        assert!(page.errors().is_empty(), "{:?}", page.errors());
    }

    #[test]
    fn structured_clone_graph_crosses_worker_realms_and_transfers_back() {
        let mut page = ScriptPage::parse("<p>worker clone</p>", Limits::default());
        assert_eq!(page.evaluate(r#"
            let workerResult = false, workerError = "";
            const source = `onmessage = event => {
                const value = event.data;
                value.valid = value.exception instanceof DOMException && value.exception.code === DOMException.ABORT_ERR &&
                    value.item.self === value.item && value.map.get(value.item) === value.item &&
                    value.set.has(value.item) && value.bytes instanceof Uint8Array && value.bytes[1] === 41;
                value.bytes[1]++;
                postMessage(value, {transfer:[value.bytes.buffer]});
            };`;
            const url = URL.createObjectURL(new Blob([source], {type:"text/javascript"}));
            const worker = new Worker(url);
            URL.revokeObjectURL(url);
            worker.onerror = event => { workerError = event.message; };
            worker.onmessage = event => {
                const value = event.data;
                workerResult = value.valid && value.exception instanceof DOMException && value.exception.message === "cancelled" &&
                    value.item.self === value.item && value.map.get(value.item) === value.item &&
                    value.set.has(value.item) && value.bytes instanceof Uint8Array && value.bytes[1] === 42;
                worker.terminate();
            };
            const item = {value:7}; item.self = item;
            const bytes = new Uint8Array([9,41]);
            const exception = new DOMException("cancelled", "AbortError");
            worker.postMessage({item, exception, map:new Map([[item,item]]), set:new Set([item]), bytes}, [bytes.buffer]);
            bytes.byteLength === 0;
        "#).unwrap(), Value::Boolean(true));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            page.poll_timer();
            if page.evaluate("workerResult").unwrap() == Value::Boolean(true) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "worker: {:?}; page: {:?}",
                page.evaluate("workerError"),
                page.errors()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(page.errors().is_empty(), "{:?}", page.errors());
    }
}
