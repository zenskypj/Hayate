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
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "PerformanceObserver receiver required",
                    )
                    .into());
                };
                let callback = match &self.objects[id.0].kind {
                    ObjectKind::PerformanceObserver(callback) => callback.clone(),
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "PerformanceObserver receiver required",
                        )
                        .into());
                    }
                };
                let mut types = Vec::new();
                let init = argument(0);
                if matches!(init, Value::Object(_)) {
                    let single = self.read_property(&init, &"type".into())?;
                    if !single.nullish() {
                        types.push(self.as_string(single)?.to_string_lossy());
                    }
                    let list = self.read_property(&init, &"entryTypes".into())?;
                    if let Value::Object(list_id) = list {
                        let length = self.array_like_length(list_id)?;
                        for index in 0..length.min(64) {
                            let item =
                                self.read_property(&list, &index.to_string().as_str().into())?;
                            types.push(self.as_string(item)?.to_string_lossy());
                        }
                    }
                }
                if types.is_empty() {
                    types.push("navigation".into());
                }
                // Deliver the buffered entries a task later.
                let mut entries = Vec::new();
                for kind in &types {
                    entries.extend(self.performance_entries(kind));
                }
                let entries = self.array_values(entries.into_iter())?;
                self.host_promise_then(entries, callback)?;
                Ok(Value::Undefined)
            }
            Method::Disconnect => {
                if let Value::Object(id) = &receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::PerformanceObserver(_))
                {
                    self.objects[id.0].kind = ObjectKind::PerformanceObserver(Value::Undefined);
                }
                Ok(Value::Undefined)
            }
            Method::TakeRecords => self.array_values(std::iter::empty()),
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
                            Some(ObjectId(index))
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

    fn performance_entries(&mut self, kind: &str) -> Vec<Value> {
        let name = match kind {
            "navigation" => "navigation",
            "paint" => "first-contentful-paint",
            other => other,
        };
        let Ok(entry) = self.object(ObjectKind::Ordinary) else {
            return Vec::new();
        };
        for (property, value) in [
            ("name", Value::String(name.into())),
            ("entryType", Value::String(kind.into())),
            ("startTime", Value::Number(0.0)),
            ("duration", Value::Number(0.0)),
        ] {
            let _ = self.set_property(entry, property.into(), value);
        }
        vec![Value::Object(entry)]
    }
}
