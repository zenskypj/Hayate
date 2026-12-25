use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    Collection, Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
};
use crate::{
    html::{Mutation, MutationRecord, ObserverKey, ObserverOptions},
    js::runtime::{properties::Attributes, symbols::WellKnown},
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor(ObjectId),
    RecordConstructor,
    Observe,
    Disconnect,
    TakeRecords,
    RecordField(usize),
}

const FIELDS: [&str; 9] = [
    "type",
    "target",
    "addedNodes",
    "removedNodes",
    "previousSibling",
    "nextSibling",
    "attributeName",
    "attributeNamespace",
    "oldValue",
];

pub(super) struct Interfaces {
    pub realm: u64,
    pub record_prototype: ObjectId,
    pub notification_queued: bool,
}

impl Realm {
    pub(super) fn install_mutation_observers(&mut self) -> Interfaces {
        static NEXT_REALM: AtomicU64 = AtomicU64::new(1);
        let observer_prototype = self.builtin(ObjectKind::Ordinary);
        let record_prototype = self.builtin(ObjectKind::Ordinary);
        for (name, prototype, length, method) in [
            (
                "MutationObserver",
                observer_prototype,
                1,
                Method::Constructor(observer_prototype),
            ),
            (
                "MutationRecord",
                record_prototype,
                0,
                Method::RecordConstructor,
            ),
        ] {
            let constructor = self.function_builtin(name, length, Native::MutationObserver(method));
            self.link_constructor(constructor, prototype);
            let tag = self.symbol_key(WellKnown::ToStringTag);
            self.objects[prototype.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[prototype.0]
                .descriptors
                .insert(tag, Attributes::data(false, false, true));
            self.define_global(name, constructor);
        }
        for (name, length, method) in [
            ("observe", 2, Method::Observe),
            ("disconnect", 0, Method::Disconnect),
            ("takeRecords", 0, Method::TakeRecords),
        ] {
            let function = self.function_builtin(name, length, Native::MutationObserver(method));
            self.install_builtin_method(observer_prototype, name, function);
        }
        for (index, name) in FIELDS.into_iter().enumerate() {
            let getter = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::MutationObserver(Method::RecordField(index)),
            );
            self.objects[record_prototype.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(getter), Value::Undefined),
            );
        }
        Interfaces {
            realm: NEXT_REALM.fetch_add(1, Ordering::Relaxed),
            record_prototype,
            notification_queued: false,
        }
    }

    pub(in crate::js::runtime) fn construct_mutation_observer(
        &mut self,
        prototype: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let callback = arguments
            .into_iter()
            .next()
            .filter(|callback| self.callable(callback))
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Type,
                    "MutationObserver callback must be callable",
                )
            })?;
        let id = self.object(ObjectKind::MutationObserver(callback))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn mutation_observer_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor(_) | Method::RecordConstructor) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "Illegal invocation").into());
        };
        if let Method::RecordField(index) = method {
            let ObjectKind::MutationRecord(fields) = &self.objects[id.0].kind else {
                return Err(Error::new(ErrorKind::Type, "MutationRecord receiver required").into());
            };
            return Ok(fields[index].clone());
        }
        if !matches!(self.objects[id.0].kind, ObjectKind::MutationObserver(_)) {
            return Err(Error::new(ErrorKind::Type, "MutationObserver receiver required").into());
        }
        let key = ObserverKey {
            realm: self.dom.as_ref().unwrap().mutation_observers.realm,
            object: id.0,
        };
        match method {
            Method::Observe => {
                let [node, options, ..] = arguments.as_slice() else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "observe requires a target and options",
                    )
                    .into());
                };
                let node = self.node_id(node)?;
                let options = self.mutation_observer_options(options)?;
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .observe(key, node, options);
            }
            Method::Disconnect => self.dom.as_mut().unwrap().document.disconnect_observer(key),
            Method::TakeRecords => {
                let records = self
                    .dom
                    .as_mut()
                    .unwrap()
                    .document
                    .take_mutation_records(key, false);
                return self.mutation_record_array(records);
            }
            _ => unreachable!(),
        }
        Ok(Value::Undefined)
    }

    fn mutation_observer_options(&mut self, options: &Value) -> RuntimeResult<ObserverOptions> {
        if !options.nullish() && !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "observer options must be an object").into());
        }
        let read = |realm: &mut Self, key: &str| {
            if options.nullish() {
                Ok(Value::Undefined)
            } else {
                realm.read_property(options, &key.into())
            }
        };
        let filter = read(self, "attributeFilter")?;
        let attribute_filter = if filter == Value::Undefined {
            None
        } else {
            if !matches!(filter, Value::Object(_)) {
                return Err(
                    Error::new(ErrorKind::Type, "attributeFilter must be a sequence").into(),
                );
            }
            let mut result = Vec::new();
            let mut iter = self.iterate(filter)?;
            while let Some(value) = iter.next(self)? {
                match self.as_string(value) {
                    Ok(value) => result.push(value.to_string_lossy()),
                    Err(error) => {
                        let _ = iter.close(self);
                        return Err(error);
                    }
                }
            }
            Some(result)
        };
        let attribute_old_value = read(self, "attributeOldValue")?;
        let attributes = read(self, "attributes")?;
        let character_data = read(self, "characterData")?;
        let character_data_old_value = read(self, "characterDataOldValue")?;
        let child_list = read(self, "childList")?.truthy();
        let subtree = read(self, "subtree")?.truthy();

        let attributes = if attributes == Value::Undefined {
            attribute_old_value != Value::Undefined || attribute_filter.is_some()
        } else {
            attributes.truthy()
        };
        let character_data = if character_data == Value::Undefined {
            character_data_old_value != Value::Undefined
        } else {
            character_data.truthy()
        };
        let attribute_old_value = attribute_old_value.truthy();
        let character_data_old_value = character_data_old_value.truthy();
        if !(attributes || character_data || child_list)
            || (!attributes && (attribute_old_value || attribute_filter.is_some()))
            || (!character_data && character_data_old_value)
        {
            return Err(
                Error::new(ErrorKind::Type, "inconsistent MutationObserver options").into(),
            );
        }
        Ok(ObserverOptions {
            attributes,
            attribute_old_value,
            attribute_filter,
            character_data,
            character_data_old_value,
            child_list,
            subtree,
        })
    }

    pub(in crate::js::runtime) fn reset_mutation_observer_notification(&mut self) {
        if let Some(dom) = &mut self.dom {
            dom.mutation_observers.notification_queued = false;
        }
    }

    pub(in crate::js::runtime) fn schedule_mutation_observers(&mut self) -> RuntimeResult<()> {
        if let Some(dom) = &self.dom
            && !dom.mutation_observers.notification_queued
            && (dom
                .document
                .has_pending_observers(dom.mutation_observers.realm)
                || (!dom.shadows.is_empty() && dom.document.slots_dirty()))
        {
            self.enqueue_mutation_observers()?;
            self.dom
                .as_mut()
                .unwrap()
                .mutation_observers
                .notification_queued = true;
        }
        Ok(())
    }

    pub(in crate::js::runtime) fn notify_mutation_observers(&mut self) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        dom.mutation_observers.notification_queued = false;
        // Snapshot signals before invoking observers. Mutations inside a
        // callback queue a separate compound microtask.
        let changes = (!dom.shadows.is_empty() && dom.document.slots_dirty())
            .then(|| dom.take_slot_changes());
        let keys = dom.document.pending_observers(dom.mutation_observers.realm);
        for key in keys {
            let records = self
                .dom
                .as_mut()
                .unwrap()
                .document
                .take_mutation_records(key, true);
            if records.is_empty() {
                continue;
            }
            let id = ObjectId::new(key.object);
            let ObjectKind::MutationObserver(callback) = &self.objects[id.0].kind else {
                unreachable!("observer registration must refer to a MutationObserver");
            };
            let callback = callback.clone();
            let records = self.mutation_record_array(records)?;
            let observer = Value::Object(id);
            if let Err(fault) = self.call(callback, observer.clone(), vec![records, observer]) {
                let error = self.public_error(fault);
                if error.kind == ErrorKind::Limit {
                    return Err(error.into());
                }
                self.dom.as_mut().unwrap().errors.push(error);
            }
        }
        for slot in changes.into_iter().flatten() {
            let id = self.dom_wrapper(slot)?;
            self.fire_event(id, "slotchange", true, None, &[], true);
        }
        Ok(())
    }

    fn mutation_record_array(&mut self, records: Vec<MutationRecord>) -> RuntimeResult<Value> {
        let mut entries = Vec::with_capacity(records.len());
        for record in records {
            let target = Value::Object(self.dom_wrapper(record.target)?);
            let mut added = Vec::new();
            let mut removed = Vec::new();
            let mut previous = None;
            let mut next = None;
            let mut name = Value::Null;
            let mut namespace = Value::Null;
            let kind = match record.mutation.as_ref() {
                Mutation::Attributes {
                    name: local,
                    namespace: uri,
                } => {
                    name = Value::String(local.as_str().into());
                    namespace = uri
                        .as_ref()
                        .map_or(Value::Null, |uri| Value::String(uri.uri().into()));
                    "attributes"
                }
                Mutation::CharacterData => "characterData",
                Mutation::ChildList {
                    added: new_nodes,
                    removed: old_nodes,
                    previous: prev,
                    next: following,
                } => {
                    added.clone_from(new_nodes);
                    removed.clone_from(old_nodes);
                    previous = *prev;
                    next = *following;
                    "childList"
                }
            };
            let added = Value::Object(self.new_dom_collection(Collection::Static(added))?);
            let removed = Value::Object(self.new_dom_collection(Collection::Static(removed))?);
            let mut node_value = |node: Option<NodeId>| -> RuntimeResult<Value> {
                Ok(node
                    .map(|node| self.dom_wrapper(node).map(Value::Object))
                    .transpose()?
                    .unwrap_or(Value::Null))
            };
            let previous = node_value(previous)?;
            let next = node_value(next)?;
            let old_value = record
                .old_value
                .as_deref()
                .map_or(Value::Null, |value| Value::String(value.into()));
            let fields = [
                Value::String(kind.into()),
                target,
                added,
                removed,
                previous,
                next,
                name,
                namespace,
                old_value,
            ];
            let id = self.object(ObjectKind::MutationRecord(Box::new(fields)))?;
            self.objects[id.0].prototype = Some(
                self.dom
                    .as_ref()
                    .unwrap()
                    .mutation_observers
                    .record_prototype,
            );
            entries.push(Value::Object(id));
        }
        self.array_values(entries.into_iter())
    }
}
