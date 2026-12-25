//! Separate realm records share an agent heap, job queue, symbol registry
//! and allocation budget. Object IDs never change as control crosses a realm.
use super::{
    Error, ErrorKind, Fault, ObjectId, ObjectKind, Realm, RuntimeResult, Scope, ScopeId, Value,
    binary, error_name, gc::Mark,
};
use crate::hash::HashMap;

pub(super) struct Intrinsics {
    pub(super) id: u32,
    pub(super) global: ObjectId,
    pub(super) scope: ScopeId,
    pub(super) shared_prototype: Option<ObjectId>,
    pub(super) promise_constructor: Option<ObjectId>,
    pub(super) promise_prototype: Option<ObjectId>,
    pub(super) weak_prototypes: [Option<ObjectId>; 2],
    pub(super) by_constructor: HashMap<ObjectId, ObjectId>,
    names: HashMap<ObjectId, String>,
    originals: HashMap<String, ObjectId>,
    pub(super) object_prototype: Option<ObjectId>,
    pub(super) function_prototype: Option<ObjectId>,
    pub(super) array_prototype: Option<ObjectId>,
    pub(super) collection_iterator_prototype: Option<ObjectId>,
    pub(super) url_prototypes: Option<[ObjectId; 3]>,
    pub(super) rect_factory: Option<ObjectId>,
    pub(super) form_data_prototype: Option<ObjectId>,
    pub(super) stream_prototypes: Option<[ObjectId; 3]>,
    pub(super) error_constructors: HashMap<&'static str, ObjectId>,
    pub(super) primitive_prototypes: [Option<ObjectId>; 5],
    pub(super) iterator_prototype: Option<ObjectId>,
    pub(super) iterator_constructor: Option<ObjectId>,
    pub(super) generator_prototype: Option<ObjectId>,
    pub(super) cursor_prototype: Option<ObjectId>,
    pub(super) regexp_cursor_prototype: Option<ObjectId>,
    pub(super) web_cursor_prototype: Option<ObjectId>,
    pub(super) helper_prototype: Option<ObjectId>,
    pub(super) iterator_wrapper_prototype: Option<ObjectId>,
    pub(super) temporal_instant_prototype: Option<ObjectId>,
    pub(super) temporal_duration_prototype: Option<ObjectId>,
    pub(super) date_prototype: Option<ObjectId>,
    pub(super) temporal_plain_date_prototype: Option<ObjectId>,
    pub(super) temporal_plain_time_prototype: Option<ObjectId>,
    pub(super) temporal_plain_date_time_prototype: Option<ObjectId>,
    pub(super) temporal_plain_year_month_prototype: Option<ObjectId>,
    pub(super) temporal_plain_month_day_prototype: Option<ObjectId>,
    pub(super) temporal_zoned_date_time_prototype: Option<ObjectId>,
    pub(super) fetch_headers_prototype: Option<ObjectId>,
    pub(super) fetch_responses_prototype: Option<ObjectId>,
    pub(super) fetch_request_prototype: Option<ObjectId>,
    pub(super) message_port_prototype: Option<ObjectId>,
    pub(super) point_prototypes: [ObjectId; 2],
    pub(super) regexp_constructor: Option<ObjectId>,
    pub(super) regexp_prototype: Option<ObjectId>,
    pub(super) regexp_match: Option<Box<super::regexp::LegacyMatch>>,
    pub(super) locale_prototype: Option<ObjectId>,
    pub(super) number_format_prototype: Option<ObjectId>,
    pub(super) segments_prototype: Option<ObjectId>,
    pub(super) module_source_constructor: Option<ObjectId>,
    pub(super) wasm_constructors: Option<[ObjectId; 5]>,
    pub(super) binary_prototypes: [Option<ObjectId>; binary::Element::COUNT + 1],
    pub(super) clone_prototypes: HashMap<&'static str, ObjectId>,
    pub(super) data_view_prototype: Option<ObjectId>,
}
impl Intrinsics {
    pub(super) fn new(id: u32, global: ObjectId, scope: ScopeId) -> Self {
        Self {
            id,
            global,
            scope,
            shared_prototype: None,
            promise_constructor: None,
            promise_prototype: None,
            weak_prototypes: [None; 2],
            by_constructor: HashMap::default(),
            names: HashMap::default(),
            originals: HashMap::default(),
            object_prototype: None,
            function_prototype: None,
            array_prototype: None,
            collection_iterator_prototype: None,
            url_prototypes: None,
            form_data_prototype: None,
            stream_prototypes: None,
            rect_factory: None,
            error_constructors: HashMap::default(),
            primitive_prototypes: [None; 5],
            iterator_prototype: None,
            iterator_constructor: None,
            generator_prototype: None,
            cursor_prototype: None,
            regexp_cursor_prototype: None,
            web_cursor_prototype: None,
            helper_prototype: None,
            iterator_wrapper_prototype: None,
            temporal_instant_prototype: None,
            temporal_duration_prototype: None,
            date_prototype: None,
            temporal_plain_date_prototype: None,
            temporal_plain_time_prototype: None,
            temporal_plain_date_time_prototype: None,
            temporal_plain_year_month_prototype: None,
            temporal_plain_month_day_prototype: None,
            temporal_zoned_date_time_prototype: None,
            fetch_headers_prototype: None,
            fetch_responses_prototype: None,
            fetch_request_prototype: None,
            message_port_prototype: None,
            point_prototypes: [ObjectId::GLOBAL; 2],
            regexp_constructor: None,
            regexp_prototype: None,
            regexp_match: None,
            locale_prototype: None,
            number_format_prototype: None,
            segments_prototype: None,
            module_source_constructor: None,
            wasm_constructors: None,
            binary_prototypes: [None; binary::Element::COUNT + 1],
            clone_prototypes: HashMap::default(),
            data_view_prototype: None,
        }
    }
    pub(super) fn trace(&self, mark: &mut Mark) {
        mark.object(self.global);
        mark.scope(self.scope);
        for id in [
            self.object_prototype,
            self.function_prototype,
            self.array_prototype,
            self.collection_iterator_prototype,
            self.iterator_prototype,
            self.iterator_constructor,
            self.generator_prototype,
            self.cursor_prototype,
            self.regexp_cursor_prototype,
            self.web_cursor_prototype,
            self.helper_prototype,
            self.iterator_wrapper_prototype,
            self.module_source_constructor,
            self.temporal_instant_prototype,
            self.temporal_duration_prototype,
            self.date_prototype,
            self.temporal_plain_date_prototype,
            self.temporal_plain_time_prototype,
            self.temporal_plain_date_time_prototype,
            self.temporal_plain_year_month_prototype,
            self.temporal_plain_month_day_prototype,
            self.temporal_zoned_date_time_prototype,
            self.fetch_headers_prototype,
            self.fetch_responses_prototype,
            self.fetch_request_prototype,
            self.rect_factory,
            self.message_port_prototype,
            self.regexp_constructor,
            self.regexp_prototype,
            self.locale_prototype,
            self.number_format_prototype,
            self.segments_prototype,
            self.data_view_prototype,
            self.promise_constructor,
            self.promise_prototype,
            self.shared_prototype,
        ]
        .into_iter()
        .flatten()
        .chain(self.primitive_prototypes.into_iter().flatten())
        .chain(self.weak_prototypes.into_iter().flatten())
        .chain(self.binary_prototypes.into_iter().flatten())
        .chain(self.point_prototypes)
        .chain(self.url_prototypes.into_iter().flatten())
        .chain(self.form_data_prototype)
        .chain(self.stream_prototypes.into_iter().flatten())
        .chain(self.wasm_constructors.into_iter().flatten())
        .chain(self.error_constructors.values().copied())
        .chain(self.clone_prototypes.values().copied())
        .chain(self.by_constructor.keys().copied())
        .chain(self.by_constructor.values().copied())
        {
            mark.object(id);
        }
    }
}

impl Realm {
    pub(super) fn realm_record(&self, id: u32) -> &Intrinsics {
        if id == self.intrinsics.id {
            &self.intrinsics
        } else {
            self.inactive_realms[id as usize]
                .as_deref()
                .expect("inactive realm has a record")
        }
    }

    pub(super) fn global_scope_of(&self, id: ObjectId) -> Option<ScopeId> {
        if id == ObjectId::GLOBAL {
            return Some(0);
        }
        if self.inactive_realms.is_empty() || !matches!(self.objects[id.0].kind, ObjectKind::Global)
        {
            return None;
        }
        Some(self.realm_record(self.objects[id.0].realm).scope)
    }

    /// Preserve the intrinsic prototype even if JS later replaces a global.
    /// Only multi-realm hosts need the lookup across different records.
    pub(super) fn record_intrinsics(&mut self) {
        let record = &mut self.intrinsics;
        for (name, binding) in &self.scopes[record.scope].bindings {
            let Some(Value::Object(constructor)) = binding.value else {
                continue;
            };
            if let Some(Value::Object(prototype)) = self.objects[constructor.0]
                .properties
                .get(&crate::js::value::PropertyKey::from("prototype"))
            {
                record.names.insert(*prototype, name.clone());
                record.originals.insert(name.clone(), *prototype);
                record.by_constructor.insert(constructor, *prototype);
            }
        }
    }

    fn switch_realm(&mut self, id: u32) {
        let next = self.inactive_realms[id as usize]
            .take()
            .expect("enter an inactive realm");
        let old = std::mem::replace(&mut self.intrinsics, next);
        let index = old.id as usize;
        self.inactive_realms[index] = Some(old);
    }

    pub(super) fn in_realm(
        &mut self,
        id: u32,
        operation: impl FnOnce(&mut Self) -> RuntimeResult<Value>,
    ) -> RuntimeResult<Value> {
        let previous = self.intrinsics.id;
        if previous == id {
            return operation(self);
        }
        self.switch_realm(id);
        let result = match operation(self) {
            // A native TypeError must keep its realm's prototype when caught
            // by code in another realm. Interpreter limits remain uncatchable.
            Err(Fault::Error(error)) if error.kind != ErrorKind::Limit => self
                .error_object(error_name(error.kind), &error.message)
                .and_then(|value| Err(Fault::Throw(value))),
            outcome => outcome,
        };
        self.switch_realm(previous);
        result
    }

    pub(super) fn create_realm(&mut self) -> RuntimeResult<Value> {
        debug_assert!(self.test_host.is_some());
        if self.inactive_realms.is_empty() {
            self.inactive_realms.push(None)
        }
        if self.inactive_realms.len() >= 64 {
            return Err(
                Error::new(ErrorKind::Limit, "too many independent JavaScript realms").into(),
            );
        }
        let id = self.inactive_realms.len() as u32;
        let global = self.object(ObjectKind::Global)?;
        self.objects[global.0].realm = id;
        let scope = self.scopes.len();
        self.scopes.push(Scope {
            outer: None,
            variable_scope: scope,
            bindings: Default::default(),
            this: Some(Value::Object(global)),
            new_target: Some(Value::Undefined),
            method: None,
            object: None,
            captured: true,
        });
        self.inactive_realms
            .push(Some(Box::new(Intrinsics::new(id, global, scope))));
        self.in_realm(id, |realm| {
            let installing = std::mem::replace(&mut realm.installing, true);
            realm.install_intrinsics();
            let host = realm.install_test_host();
            realm.installing = installing;
            Ok(Value::Object(host))
        })
    }

    pub(super) fn prototype_with_default(
        &mut self,
        target: ObjectId,
        default: Option<ObjectId>,
    ) -> RuntimeResult<Option<ObjectId>> {
        if let Value::Object(prototype) =
            self.read_property(&Value::Object(target), &"prototype".into())?
        {
            return Ok(Some(prototype));
        }
        let Some(default) = default else {
            return Ok(None);
        };
        let mut target = target;
        loop {
            match &self.objects[target.0].kind {
                ObjectKind::BoundFunction(bound) => {
                    let Value::Object(id) = bound.target else {
                        break;
                    };
                    target = id
                }
                ObjectKind::Proxy {
                    target: id,
                    handler,
                } => {
                    if handler.nullish() {
                        return Err(Error::new(ErrorKind::Type, "revoked proxy").into());
                    }
                    target = *id;
                }
                _ => break,
            }
            self.charge(1)?;
        }
        let owner = self.objects[target.0].realm;
        if owner != self.intrinsics.id
            && let Some(name) = self.intrinsics.names.get(&default)
            && let Some(&proto) = self.realm_record(owner).originals.get(name)
        {
            return Ok(Some(proto));
        }
        Ok(Some(default))
    }
}
