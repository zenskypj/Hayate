//! Small Web APIs that sites feature-detect or use directly:
//! `PerformanceObserver`, `Notification`, `BroadcastChannel`,
//! `navigator.share`/`canShare` and `document.startViewTransition`.

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    PerformanceObserver,
    Observe,
    Disconnect,
    TakeRecords,
    GetObserverEntries,
    GetObserverEntriesByName,
    GetObserverEntriesByType,
    Notification,
    RequestPermission,
    NotificationPermission,
    Close,
    Share,
    CanShare,
    StartViewTransition,
    SkipTransition,
    BroadcastChannel,
    PostMessage,
}

impl Realm {
    pub(super) fn install_misc_api(&mut self, target: ObjectId) {
        // PerformanceObserver
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target);
        let constructor = self.function_builtin(
            "PerformanceObserver",
            1,
            Native::Misc(Method::PerformanceObserver),
        );
        self.link_constructor(constructor, prototype);
        self.define_global("PerformanceObserver", constructor);
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("PerformanceObserver".into()),
            Attributes::data(false, false, true),
        );
        for (name, method) in [
            ("observe", Method::Observe),
            ("disconnect", Method::Disconnect),
            ("takeRecords", Method::TakeRecords),
        ] {
            let function = self.function_builtin(name, 1, Native::Misc(method));
            self.install_builtin_method(prototype, name, function);
        }

        let types = ["mark", "measure", "navigation"];
        let supported = self.array_values(types.into_iter().map(|kind| Value::String(kind.into())));
        if let Ok(supported) = supported {
            self.objects[constructor.0]
                .properties
                .insert("supportedEntryTypes".into(), supported);
        }

        // Notification
        let notification_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[notification_prototype.0].prototype = Some(target);
        let notification =
            self.function_builtin("Notification", 1, Native::Misc(Method::Notification));
        self.link_constructor(notification, notification_prototype);
        self.define_global("Notification", notification);
        self.symbol_property(
            notification_prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("Notification".into()),
            Attributes::data(false, false, true),
        );
        for (name, value) in [("maxActions", Value::Number(2.0))] {
            for owner in [notification, notification_prototype] {
                self.objects[owner.0]
                    .properties
                    .insert(name.into(), value.clone());
                self.objects[owner.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, true));
            }
        }
        let permission = self.function_builtin(
            "get permission",
            0,
            Native::Misc(Method::NotificationPermission),
        );
        self.objects[notification.0].descriptors.insert(
            "permission".into(),
            Attributes::getter(Value::Object(permission)),
        );
        let request_permission = self.function_builtin(
            "requestPermission",
            0,
            Native::Misc(Method::RequestPermission),
        );
        self.objects[notification.0].properties.insert(
            "requestPermission".into(),
            Value::Object(request_permission),
        );
        let close = self.function_builtin("close", 0, Native::Misc(Method::Close));
        self.install_builtin_method(notification_prototype, "close", close);

        // BroadcastChannel
        let channel_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[channel_prototype.0].prototype = Some(target);
        let channel = self.function_builtin(
            "BroadcastChannel",
            1,
            Native::Misc(Method::BroadcastChannel),
        );
        self.link_constructor(channel, channel_prototype);
        self.define_global("BroadcastChannel", channel);
        self.symbol_property(
            channel_prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("BroadcastChannel".into()),
            Attributes::data(false, false, true),
        );
        for (name, method) in [
            ("postMessage", Method::PostMessage),
            ("close", Method::Close),
        ] {
            let function = self.function_builtin(name, 1, Native::Misc(method));
            self.install_builtin_method(channel_prototype, name, function);
        }

        // `document.startViewTransition` is resolved by the document property
        // dispatcher from this function object.
        let start = self.function_builtin(
            "startViewTransition",
            1,
            Native::Misc(Method::StartViewTransition),
        );
        self.start_view_transition = Some(start);
    }

    pub(super) fn misc_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::PerformanceObserver => {
                let callback = argument(0);
                if !self.callable(&callback) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "PerformanceObserver requires a callback",
                    )
                    .into());
                }
                let object = self.object(ObjectKind::PerformanceObserver(callback))?;
                if let Value::Object(id) = &receiver
                    && let Value::Object(prototype) =
                        self.read_property(&Value::Object(*id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(prototype);
                }
                Ok(Value::Object(object))
            }
            Method::Observe => {
                let id = self.performance_observer(&receiver)?;
                let init = argument(0);
                let single = self.read_property(&init, &"type".into())?;
                let multiple = self.read_property(&init, &"entryTypes".into())?;
                let buffered = self.read_property(&init, &"buffered".into())?;
                if single == Value::Undefined && multiple == Value::Undefined
                    || single != Value::Undefined && multiple != Value::Undefined
                    || multiple != Value::Undefined && buffered != Value::Undefined
                {
                    return Err(
                        Error::new(ErrorKind::Type, "Invalid PerformanceObserver options").into(),
                    );
                }
                let single_type = single != Value::Undefined;
                let mut types = Vec::new();
                if single_type {
                    types.push(self.as_string(single)?.to_string_lossy());
                } else if let Value::Object(list) = multiple {
                    let length = self.array_like_length(list)?;
                    for index in 0..length.min(64) {
                        let item =
                            self.read_property(&multiple, &index.to_string().as_str().into())?;
                        types.push(self.as_string(item)?.to_string_lossy());
                    }
                } else {
                    return Err(Error::new(ErrorKind::Type, "entryTypes must be a sequence").into());
                }
                types.retain(|kind| matches!(kind.as_str(), "navigation" | "mark" | "measure"));
                if types.is_empty() {
                    return Ok(Value::Undefined);
                }
                if self
                    .timers
                    .observers
                    .get(&id)
                    .is_some_and(|current| current.single_type != single_type)
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Cannot change PerformanceObserver mode",
                    )
                    .into());
                }
                if !self.timers.observers.contains_key(&id) && self.timers.observers.len() >= 128 {
                    return Err(
                        Error::new(ErrorKind::Range, "Too many PerformanceObservers").into(),
                    );
                }
                let mut records = Vec::new();
                if single_type && buffered.truthy() {
                    records = self.buffered_performance_entries(&types[0]);
                    records.truncate(1024);
                }
                let observation = self.timers.observers.entry(id).or_default();
                observation.single_type = single_type;
                if !single_type {
                    observation.types.clear();
                }
                for kind in types {
                    if !observation.types.contains(&kind) {
                        observation.types.push(kind);
                    }
                }
                let remaining = 1024usize.saturating_sub(observation.records.len());
                observation
                    .records
                    .extend(records.into_iter().take(remaining));
                self.schedule_performance_observers();
                Ok(Value::Undefined)
            }
            Method::Disconnect => {
                let id = self.performance_observer(&receiver)?;
                self.timers.observers.remove(&id);
                Ok(Value::Undefined)
            }
            Method::TakeRecords => {
                let id = self.performance_observer(&receiver)?;
                let entries = self
                    .timers
                    .observers
                    .get_mut(&id)
                    .map(|observation| std::mem::take(&mut observation.records))
                    .unwrap_or_default();
                self.array_values(entries.into_iter().map(|(_, object)| Value::Object(object)))
            }
            Method::GetObserverEntries
            | Method::GetObserverEntriesByName
            | Method::GetObserverEntriesByType => {
                let Value::Object(list) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "Invalid observer entry list").into());
                };
                let ObjectKind::PerformanceObserverEntryList(entries) = &self.objects[list.0].kind
                else {
                    return Err(Error::new(ErrorKind::Type, "Invalid observer entry list").into());
                };
                let entries = entries.clone();
                let name = if matches!(method, Method::GetObserverEntriesByName) {
                    Some(self.as_string(argument(0))?)
                } else {
                    None
                };
                let kind = if matches!(method, Method::GetObserverEntriesByType) {
                    Some(self.as_string(argument(0))?)
                } else if name.is_some() && argument(1) != Value::Undefined {
                    Some(self.as_string(argument(1))?)
                } else {
                    None
                };
                let mut selected = Vec::new();
                for entry in entries {
                    let entry = Value::Object(entry);
                    if let Some(ref name) = name
                        && self.read_property(&entry, &"name".into())?
                            != Value::String(name.clone())
                    {
                        continue;
                    }
                    if let Some(ref kind) = kind
                        && self.read_property(&entry, &"entryType".into())?
                            != Value::String(kind.clone())
                    {
                        continue;
                    }
                    selected.push(entry);
                }
                self.array_values(selected.into_iter())
            }
            Method::Notification => {
                let object = self.object(ObjectKind::Notification)?;
                if let Value::Object(id) = &receiver
                    && let Value::Object(prototype) =
                        self.read_property(&Value::Object(*id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(prototype);
                }
                for (name, value) in [
                    ("title", argument(0)),
                    ("body", Value::String("".into())),
                    ("onclick", Value::Null),
                    ("onclose", Value::Null),
                    ("onerror", Value::Null),
                    ("onshow", Value::Null),
                ] {
                    self.objects[object.0].properties.insert(name.into(), value);
                }
                let options = argument(1);
                if matches!(options, Value::Object(_)) {
                    let body = self.read_property(&options, &"body".into())?;
                    if let Value::String(_) = body {
                        self.objects[object.0]
                            .properties
                            .insert("body".into(), body);
                    }
                }
                let title = self.read_property(&Value::Object(object), &"title".into())?;
                let body = self.read_property(&Value::Object(object), &"body".into())?;
                self.notify_site(object, title, body)?;
                Ok(Value::Object(object))
            }
            Method::NotificationPermission => Ok(Value::String(
                self.notification_decision().notification().into(),
            )),
            Method::RequestPermission => self.request_notifications(argument(0)),
            Method::Close => {
                if let Value::Object(id) = &receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::Notification)
                {
                    self.fire_event(*id, "close", false, None, &[], true);
                }
                Ok(Value::Undefined)
            }
            Method::BroadcastChannel => {
                let name = self.as_string(argument(0))?.to_string_lossy();
                let object = self.object(ObjectKind::BroadcastChannel { name: name.clone() })?;
                if let Value::Object(id) = &receiver
                    && let Value::Object(prototype) =
                        self.read_property(&Value::Object(*id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(prototype);
                }
                self.objects[object.0]
                    .properties
                    .insert("name".into(), Value::String(name.as_str().into()));
                self.objects[object.0]
                    .properties
                    .insert("onmessage".into(), Value::Null);
                self.objects[object.0]
                    .properties
                    .insert("onmessageerror".into(), Value::Null);
                Ok(Value::Object(object))
            }
            Method::PostMessage => {
                let Value::Object(id) = &receiver else {
                    return Err(
                        Error::new(ErrorKind::Type, "BroadcastChannel receiver required").into(),
                    );
                };
                let ObjectKind::BroadcastChannel { name } = &self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "BroadcastChannel receiver required").into(),
                    );
                };
                let name = name.clone();
                let data = argument(0);
                let targets: Vec<ObjectId> = self
                    .objects
                    .iter()
                    .enumerate()
                    .filter_map(|(index, object)| match &object.kind {
                        ObjectKind::BroadcastChannel { name: other } if *other == name => {
                            Some(ObjectId::new(index))
                        }
                        _ => None,
                    })
                    .filter(|channel| channel != id)
                    .collect();
                for channel in targets {
                    self.pending_broadcasts.push((channel, data.clone()));
                    let deliver = self.function_builtin(
                        "BroadcastChannel onmessage",
                        1,
                        Native::MiscDeliver(self.pending_broadcasts.len() - 1),
                    );
                    self.host_promise_then(Value::Undefined, Value::Object(deliver))?;
                }
                Ok(Value::Undefined)
            }
            Method::Share => {
                let promise = self.host_promise()?;
                let error = self
                    .dom_exception("NotAllowedError".into(), "sharing is not available".into())?;
                self.settle(promise, error, true);
                Ok(Value::Object(promise))
            }
            Method::CanShare => Ok(Value::Boolean(false)),
            Method::StartViewTransition => {
                let callback = argument(0);
                if self.callable(&callback) {
                    self.call(callback, Value::Undefined, Vec::new())?;
                }
                let transition = self.builtin(ObjectKind::Ordinary);
                for name in ["updateCallbackDone", "ready", "finished"] {
                    let promise = self.host_promise()?;
                    self.settle(promise, Value::Undefined, false);
                    self.objects[transition.0]
                        .properties
                        .insert(name.into(), Value::Object(promise));
                }
                let skip = self.function_builtin(
                    "skipTransition",
                    0,
                    Native::Misc(Method::SkipTransition),
                );
                self.objects[transition.0]
                    .properties
                    .insert("skipTransition".into(), Value::Object(skip));
                Ok(Value::Object(transition))
            }
            Method::SkipTransition => Ok(Value::Undefined),
        }
    }

    fn performance_observer(&self, value: &Value) -> RuntimeResult<ObjectId> {
        if let Value::Object(id) = value
            && matches!(self.objects[id.0].kind, ObjectKind::PerformanceObserver(_))
        {
            return Ok(*id);
        }
        Err(Error::new(ErrorKind::Type, "PerformanceObserver receiver required").into())
    }

    pub(super) fn deliver_performance_observer(
        &mut self,
        id: ObjectId,
        mut records: Vec<(f64, ObjectId)>,
    ) -> RuntimeResult<()> {
        let ObjectKind::PerformanceObserver(callback) = &self.objects[id.0].kind else {
            return Ok(());
        };
        let callback = callback.clone();
        records.sort_by(|left, right| left.0.total_cmp(&right.0));
        let list = self.object(ObjectKind::PerformanceObserverEntryList(
            records.into_iter().map(|(_, id)| id).collect(),
        ))?;
        self.gc_protect(Value::Object(list));
        for (name, method) in [
            ("getEntries", Method::GetObserverEntries),
            ("getEntriesByName", Method::GetObserverEntriesByName),
            ("getEntriesByType", Method::GetObserverEntriesByType),
        ] {
            let function = self.function_builtin(
                name,
                if name == "getEntries" { 0 } else { 1 },
                Native::Misc(method),
            );
            self.install_builtin_method(list, name, function);
        }
        self.call(
            callback,
            Value::Object(id),
            vec![Value::Object(list), Value::Object(id)],
        )
        .map(|_| ())
    }
}
