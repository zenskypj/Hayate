//! Navigator surface that scripts feature-detect before talking to remote
//! services: UA client hints, permissions, storage, credentials, media
//! capabilities, locks and friends. Behaviour is honest about what the engine
//! can do (no devices, no service worker) but the interfaces exist and answer
//! with the shapes the platform defines.

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::browser::settings::DeviceIdentity;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    PermissionsQuery,
    StorageEstimate,
    StoragePersist,
    StoragePersisted,
    CredentialsGet,
    CredentialsStore,
    CredentialsCreate,
    CredentialsPreventSilentAccess,
    SendBeacon,
    ClipboardReadText,
    ClipboardWriteText,
    ClipboardRead,
    ClipboardWrite,
    ClipboardItemConstructor,
    ClipboardItemTypes,
    ClipboardItemGetType,
    ClipboardItemSupports,
    GeoGetCurrentPosition,
    GeoWatchPosition,
    GeoClearWatch,
    MediaEnumerateDevices,
    MediaGetUserMedia,
    GetGamepads,
    MediaCapabilitiesDecoding,
    MediaCapabilitiesEncoding,
    LocksRequest,
    SchedulingIsInputPending,
    UaGetHighEntropyValues,
    UaToJSON,
    ServiceWorkerRegister,
    PluginRefresh,
}

impl Realm {
    pub(super) fn install_navigator_extras(
        &mut self,
        navigator: ObjectId,
        identity: &DeviceIdentity,
    ) {
        // plugins / mimeTypes: a browser without bundled plugins reports none.
        for (name, element) in [("plugins", "PluginArray"), ("mimeTypes", "MimeTypeArray")] {
            let list = self.builtin(ObjectKind::Array(0));
            let tag = self.symbol_key(super::symbols::WellKnown::ToStringTag);
            self.objects[list.0]
                .properties
                .insert(tag.clone(), Value::String(element.into()));
            self.objects[list.0]
                .descriptors
                .insert(tag, Attributes::data(false, false, true));
            for (member, length) in [("item", 1u8), ("namedItem", 1u8), ("refresh", 0u8)] {
                let function =
                    self.function_builtin(member, length, Native::Navigator(Method::PluginRefresh));
                self.set_property(list, member.into(), Value::Object(function))
                    .ok();
            }
            self.objects[list.0]
                .properties
                .insert("length".into(), Value::Number(0.0));
            self.objects[navigator.0]
                .properties
                .insert(name.into(), Value::Object(list));
            self.objects[navigator.0]
                .descriptors
                .insert(name.into(), Attributes::data(false, true, true));
        }

        if identity.chromium_version.is_some() {
            let user_agent_data = self.builtin(ObjectKind::Ordinary);
            let _ = self.write_identity_hints(user_agent_data, identity);
            for (name, length, native) in [
                ("getHighEntropyValues", 1u8, Method::UaGetHighEntropyValues),
                ("toJSON", 0u8, Method::UaToJSON),
            ] {
                let function = self.function_builtin(name, length, Native::Navigator(native));
                self.set_property(user_agent_data, name.into(), Value::Object(function))
                    .ok();
            }
            self.objects[navigator.0]
                .properties
                .insert("userAgentData".into(), Value::Object(user_agent_data));
            self.objects[navigator.0]
                .descriptors
                .insert("userAgentData".into(), Attributes::data(false, true, true));
        }

        let connection = self.builtin(ObjectKind::Ordinary);
        for (name, value) in [
            ("type", Value::String("wifi".into())),
            ("effectiveType", Value::String("4g".into())),
            ("downlink", Value::Number(10.0)),
            ("downlinkMax", Value::Number(f64::INFINITY)),
            ("rtt", Value::Number(50.0)),
            ("saveData", Value::Boolean(false)),
            ("onchange", Value::Null),
        ] {
            self.set_property(connection, name.into(), value).ok();
        }
        for name in ["addEventListener", "removeEventListener", "dispatchEvent"] {
            let function = self.function_builtin(name, 2, Native::Navigator(Method::PluginRefresh));
            self.set_property(connection, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("connection".into(), Value::Object(connection));
        self.objects[navigator.0]
            .descriptors
            .insert("connection".into(), Attributes::data(false, true, true));

        let permissions = self.builtin(ObjectKind::Ordinary);
        let query =
            self.function_builtin("query", 1u8, Native::Navigator(Method::PermissionsQuery));
        self.set_property(permissions, "query".into(), Value::Object(query))
            .ok();
        self.objects[navigator.0]
            .properties
            .insert("permissions".into(), Value::Object(permissions));
        self.objects[navigator.0]
            .descriptors
            .insert("permissions".into(), Attributes::data(false, true, true));

        let storage = self.builtin(ObjectKind::Ordinary);
        for (name, native) in [
            ("estimate", Method::StorageEstimate),
            ("persist", Method::StoragePersist),
            ("persisted", Method::StoragePersisted),
        ] {
            let function = self.function_builtin(name, 0u8, Native::Navigator(native));
            self.set_property(storage, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("storage".into(), Value::Object(storage));
        self.objects[navigator.0]
            .descriptors
            .insert("storage".into(), Attributes::data(false, true, true));

        let credentials = self.builtin(ObjectKind::Ordinary);
        for (name, length, native) in [
            ("get", 1u8, Method::CredentialsGet),
            ("store", 1u8, Method::CredentialsStore),
            ("create", 1u8, Method::CredentialsCreate),
            (
                "preventSilentAccess",
                0u8,
                Method::CredentialsPreventSilentAccess,
            ),
        ] {
            let function = self.function_builtin(name, length, Native::Navigator(native));
            self.set_property(credentials, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("credentials".into(), Value::Object(credentials));
        self.objects[navigator.0]
            .descriptors
            .insert("credentials".into(), Attributes::data(false, true, true));

        let clipboard = self.builtin(ObjectKind::Ordinary);
        for (name, length, native) in [
            ("readText", 0u8, Method::ClipboardReadText),
            ("writeText", 1u8, Method::ClipboardWriteText),
            ("read", 0u8, Method::ClipboardRead),
            ("write", 1u8, Method::ClipboardWrite),
        ] {
            let function = self.function_builtin(name, length, Native::Navigator(native));
            self.set_property(clipboard, name.into(), Value::Object(function))
                .ok();
        }
        // ClipboardItem carries the MIME-typed payloads `clipboard.write`
        // accepts; sites construct them before calling write.
        let item_prototype = self.builtin(ObjectKind::Ordinary);
        let item = self.function_builtin(
            "ClipboardItem",
            1,
            Native::Navigator(Method::ClipboardItemConstructor),
        );
        self.link_constructor(item, item_prototype);
        self.define_global("ClipboardItem", item);
        self.clipboard_item_prototype = Some(item_prototype);
        let tag = self.symbol_key(super::symbols::WellKnown::ToStringTag);
        self.objects[item_prototype.0]
            .properties
            .insert(tag.clone(), Value::String("ClipboardItem".into()));
        self.objects[item_prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        let types = self.function_builtin(
            "get types",
            0u8,
            Native::Navigator(Method::ClipboardItemTypes),
        );
        self.objects[item_prototype.0]
            .descriptors
            .insert("types".into(), Attributes::getter(Value::Object(types)));
        let get_type = self.function_builtin(
            "getType",
            1u8,
            Native::Navigator(Method::ClipboardItemGetType),
        );
        self.set_property(item_prototype, "getType".into(), Value::Object(get_type))
            .ok();
        let supports = self.function_builtin(
            "supports",
            1u8,
            Native::Navigator(Method::ClipboardItemSupports),
        );
        self.set_property(item, "supports".into(), Value::Object(supports))
            .ok();
        self.objects[navigator.0]
            .properties
            .insert("clipboard".into(), Value::Object(clipboard));
        self.objects[navigator.0]
            .descriptors
            .insert("clipboard".into(), Attributes::data(false, true, true));

        let geolocation = self.builtin(ObjectKind::Ordinary);
        for (name, length, native) in [
            ("getCurrentPosition", 1u8, Method::GeoGetCurrentPosition),
            ("watchPosition", 1u8, Method::GeoWatchPosition),
            ("clearWatch", 1u8, Method::GeoClearWatch),
        ] {
            let function = self.function_builtin(name, length, Native::Navigator(native));
            self.set_property(geolocation, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("geolocation".into(), Value::Object(geolocation));
        self.objects[navigator.0]
            .descriptors
            .insert("geolocation".into(), Attributes::data(false, true, true));

        let media_devices = self.builtin(ObjectKind::Ordinary);
        for (name, native) in [
            ("enumerateDevices", Method::MediaEnumerateDevices),
            ("getUserMedia", Method::MediaGetUserMedia),
        ] {
            let function = self.function_builtin(name, 0u8, Native::Navigator(native));
            self.set_property(media_devices, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("mediaDevices".into(), Value::Object(media_devices));
        self.objects[navigator.0]
            .descriptors
            .insert("mediaDevices".into(), Attributes::data(false, true, true));

        let capabilities = self.builtin(ObjectKind::Ordinary);
        for (name, native) in [
            ("decodingInfo", Method::MediaCapabilitiesDecoding),
            ("encodingInfo", Method::MediaCapabilitiesEncoding),
        ] {
            let function = self.function_builtin(name, 1u8, Native::Navigator(native));
            self.set_property(capabilities, name.into(), Value::Object(function))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("mediaCapabilities".into(), Value::Object(capabilities));
        self.objects[navigator.0].descriptors.insert(
            "mediaCapabilities".into(),
            Attributes::data(false, true, true),
        );

        let locks = self.builtin(ObjectKind::Ordinary);
        let request =
            self.function_builtin("request", 1u8, Native::Navigator(Method::LocksRequest));
        self.set_property(locks, "request".into(), Value::Object(request))
            .ok();
        self.set_property(locks, "query".into(), Value::Object(request))
            .ok();
        self.objects[navigator.0]
            .properties
            .insert("locks".into(), Value::Object(locks));
        self.objects[navigator.0]
            .descriptors
            .insert("locks".into(), Attributes::data(false, true, true));

        let scheduling = self.builtin(ObjectKind::Ordinary);
        let is_input_pending = self.function_builtin(
            "isInputPending",
            0u8,
            Native::Navigator(Method::SchedulingIsInputPending),
        );
        self.set_property(
            scheduling,
            "isInputPending".into(),
            Value::Object(is_input_pending),
        )
        .ok();
        self.objects[navigator.0]
            .properties
            .insert("scheduling".into(), Value::Object(scheduling));
        self.objects[navigator.0]
            .descriptors
            .insert("scheduling".into(), Attributes::data(false, true, true));

        let service_worker = self.builtin(ObjectKind::Ordinary);
        let register = self.function_builtin(
            "register",
            1u8,
            Native::Navigator(Method::ServiceWorkerRegister),
        );
        self.set_property(service_worker, "register".into(), Value::Object(register))
            .ok();
        self.set_property(service_worker, "controller".into(), Value::Null)
            .ok();
        self.set_property(service_worker, "oncontrollerchange".into(), Value::Null)
            .ok();
        if let Ok(ready) = self.host_promise() {
            self.set_property(service_worker, "ready".into(), Value::Object(ready))
                .ok();
        }
        self.objects[navigator.0]
            .properties
            .insert("serviceWorker".into(), Value::Object(service_worker));
        self.objects[navigator.0]
            .descriptors
            .insert("serviceWorker".into(), Attributes::data(false, true, true));

        let activation = self.builtin(ObjectKind::Ordinary);
        self.set_property(activation, "isActive".into(), Value::Boolean(true))
            .ok();
        self.set_property(activation, "hasBeenActive".into(), Value::Boolean(true))
            .ok();
        self.objects[navigator.0]
            .properties
            .insert("userActivation".into(), Value::Object(activation));
        self.objects[navigator.0]
            .descriptors
            .insert("userActivation".into(), Attributes::data(false, true, true));

        for (name, value) in [
            ("doNotTrack", Value::Null),
            ("appMinorVersion", Value::Null),
        ] {
            self.objects[navigator.0]
                .properties
                .insert(name.into(), value);
            self.objects[navigator.0]
                .descriptors
                .insert(name.into(), Attributes::data(false, true, true));
        }

        for (name, native) in [
            ("share", super::misc::Method::Share),
            ("canShare", super::misc::Method::CanShare),
        ] {
            let function = self.function_builtin(name, 1, Native::Misc(native));
            self.objects[navigator.0]
                .properties
                .insert(name.into(), Value::Object(function));
            self.objects[navigator.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, true, true));
        }
        let function =
            self.function_builtin("sendBeacon", 1u8, Native::Navigator(Method::SendBeacon));
        self.objects[navigator.0]
            .properties
            .insert("sendBeacon".into(), Value::Object(function));
        self.objects[navigator.0]
            .descriptors
            .insert("sendBeacon".into(), Attributes::data(true, true, true));
        let function =
            self.function_builtin("getGamepads", 0u8, Native::Navigator(Method::GetGamepads));
        self.objects[navigator.0]
            .properties
            .insert("getGamepads".into(), Value::Object(function));
    }

    pub(super) fn navigator_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::PermissionsQuery => {
                let name = self.read_property(&argument(0), &"name".into())?;
                let name = self.as_string(name)?.to_string_lossy();
                let known = [
                    "geolocation",
                    "notifications",
                    "push",
                    "midi",
                    "camera",
                    "microphone",
                    "background-sync",
                    "ambient-light-sensor",
                    "accelerometer",
                    "gyroscope",
                    "magnetometer",
                    "clipboard-read",
                    "clipboard-write",
                    "persistent-storage",
                    "payment-handler",
                ];
                if !known.contains(&name.as_str()) {
                    return Err(Fault::Throw(self.dom_exception(
                        "TypeError".into(),
                        "unknown permission name".into(),
                    )?));
                }
                let status = self.object(ObjectKind::Ordinary)?;
                self.set_property(status, "name".into(), Value::String(name.as_str().into()))?;
                self.set_property(status, "state".into(), Value::String("prompt".into()))?;
                self.set_property(status, "onchange".into(), Value::Null)?;
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Object(status))?;
                Ok(Value::Object(promise))
            }
            Method::StorageEstimate => {
                let estimate = self.object(ObjectKind::Ordinary)?;
                self.set_property(estimate, "quota".into(), Value::Number(1_073_741_824.0))?;
                self.set_property(estimate, "usage".into(), Value::Number(0.0))?;
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Object(estimate))?;
                Ok(Value::Object(promise))
            }
            Method::StoragePersist | Method::StoragePersisted => {
                // Saving localStorage is not a persistent-bucket grant. Until
                // a browser-side permission and eviction policy exists, do
                // not promise that storage is protected from eviction.
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Boolean(false))?;
                Ok(Value::Object(promise))
            }
            Method::CredentialsGet | Method::CredentialsStore | Method::CredentialsCreate => {
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Null)?;
                Ok(Value::Object(promise))
            }
            Method::CredentialsPreventSilentAccess => {
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Undefined)?;
                Ok(Value::Object(promise))
            }
            Method::SendBeacon => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "sendBeacon requires a URL").into());
                }
                let input = self.as_string(argument(0))?.to_string_lossy();
                let parsed = match &self.dom {
                    Some(dom) => {
                        crate::browser::document_base(&dom.document, &dom.location).join(&input)
                    }
                    None => url::Url::parse(&input),
                }
                .map_err(|_| Error::new(ErrorKind::Type, "invalid beacon URL"))?;
                if !matches!(parsed.scheme(), "http" | "https") {
                    return Err(Error::new(ErrorKind::Type, "beacon URL must use HTTP(S)").into());
                }
                // A true result commits to queuing a keepalive request. No
                // such queue is connected yet; false lets callers fall back.
                Ok(Value::Boolean(false))
            }
            Method::ClipboardReadText | Method::ClipboardRead => self.clipboard_unavailable(),
            Method::ClipboardWriteText => {
                let _text = self.as_string(argument(0))?;
                self.clipboard_unavailable()
            }
            Method::ClipboardWrite => {
                // Retain argument validation even while permission is denied.
                let items = argument(0);
                if let Value::Object(list) = &items {
                    let length = self.array_like_length(*list)?;
                    for index in 0..length {
                        let item =
                            self.read_property(&items, &index.to_string().as_str().into())?;
                        if !matches!(&item, Value::Object(id)
                            if matches!(self.objects[id.0].kind, ObjectKind::ClipboardItem(_)))
                        {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "clipboard.write requires ClipboardItem values",
                            )
                            .into());
                        }
                    }
                } else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "clipboard.write requires a sequence of ClipboardItem",
                    )
                    .into());
                }
                self.clipboard_unavailable()
            }
            Method::ClipboardItemSupports => Ok(Value::Boolean(true)),
            Method::ClipboardItemConstructor => {
                let Value::Object(input) = argument(0) else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "ClipboardItem requires an items object",
                    )
                    .into());
                };
                let keys = self.own_keys(input, true)?;
                let mut entries = Vec::new();
                for key in keys {
                    let Some(kind) = key.as_string() else {
                        continue;
                    };
                    let kind = kind.to_string_lossy();
                    let value = self.read_property(&Value::Object(input), &key)?;
                    entries.push((kind, value));
                }
                if entries.is_empty() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "ClipboardItem requires at least one type",
                    )
                    .into());
                }
                let object = self.object(ObjectKind::ClipboardItem(entries))?;
                if let Some(prototype) = self.clipboard_item_prototype {
                    self.objects[object.0].prototype = Some(prototype);
                }
                Ok(Value::Object(object))
            }
            Method::ClipboardItemTypes => {
                let Value::Object(id) = &receiver else {
                    return Err(
                        Error::new(ErrorKind::Type, "ClipboardItem receiver required").into(),
                    );
                };
                let ObjectKind::ClipboardItem(entries) = &self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "ClipboardItem receiver required").into(),
                    );
                };
                let values = entries
                    .iter()
                    .map(|(kind, _)| Value::String(kind.as_str().into()))
                    .collect::<Vec<_>>();
                self.array_values(values.into_iter())
            }
            Method::ClipboardItemGetType => {
                let Value::Object(id) = &receiver else {
                    return Err(
                        Error::new(ErrorKind::Type, "ClipboardItem receiver required").into(),
                    );
                };
                let kind = self.as_string(argument(0))?.to_string_lossy();
                let ObjectKind::ClipboardItem(entries) = &self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "ClipboardItem receiver required").into(),
                    );
                };
                let value = entries
                    .iter()
                    .find(|(name, _)| *name == kind)
                    .map(|(_, value)| value.clone());
                let Some(value) = value else {
                    let promise = self.host_promise()?;
                    let error = self.dom_exception(
                        "NotFoundError".into(),
                        "the requested type is absent".into(),
                    )?;
                    self.settle(promise, error, true);
                    return Ok(Value::Object(promise));
                };
                let promise = self.host_promise()?;
                self.resolve_host(promise, value)?;
                Ok(Value::Object(promise))
            }
            Method::GeoGetCurrentPosition | Method::GeoWatchPosition => {
                let error_callback = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                if self.callable(&error_callback) {
                    let error = self.object(ObjectKind::Ordinary)?;
                    self.set_property(error, "code".into(), Value::Number(1.0))?;
                    self.set_property(
                        error,
                        "message".into(),
                        Value::String("User denied Geolocation".into()),
                    )?;
                    self.set_property(error, "PERMISSION_DENIED".into(), Value::Number(1.0))?;
                    self.set_property(error, "POSITION_UNAVAILABLE".into(), Value::Number(2.0))?;
                    self.set_property(error, "TIMEOUT".into(), Value::Number(3.0))?;
                    self.call(error_callback, Value::Undefined, vec![Value::Object(error)])?;
                }
                Ok(Value::Number(
                    if matches!(method, Method::GeoWatchPosition) {
                        1.0
                    } else {
                        0.0
                    },
                ))
            }
            Method::GeoClearWatch => Ok(Value::Undefined),
            Method::MediaEnumerateDevices | Method::GetGamepads => {
                let promise = self.host_promise()?;
                let array = self.array_values(std::iter::empty())?;
                if matches!(method, Method::GetGamepads) {
                    return Ok(array);
                }
                self.resolve_host(promise, array)?;
                Ok(Value::Object(promise))
            }
            Method::MediaGetUserMedia => {
                let promise = self.host_promise()?;
                let error = self.dom_exception(
                    "NotAllowedError".into(),
                    "no media devices are available".into(),
                )?;
                self.settle(promise, error, true);
                Ok(Value::Object(promise))
            }
            Method::MediaCapabilitiesDecoding | Method::MediaCapabilitiesEncoding => {
                let capabilities = self.object(ObjectKind::Ordinary)?;
                self.set_property(capabilities, "supported".into(), Value::Boolean(true))?;
                self.set_property(capabilities, "smooth".into(), Value::Boolean(true))?;
                self.set_property(capabilities, "powerEfficient".into(), Value::Boolean(false))?;
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Object(capabilities))?;
                Ok(Value::Object(promise))
            }
            Method::LocksRequest => {
                let callback = if self.callable(&argument(0)) {
                    argument(0)
                } else {
                    argument(1)
                };
                let promise = self.host_promise()?;
                if self.callable(&callback) {
                    let lock = self.object(ObjectKind::Ordinary)?;
                    self.set_property(lock, "name".into(), Value::String("".into()))?;
                    self.set_property(lock, "mode".into(), Value::String("exclusive".into()))?;
                    match self.call(callback, Value::Undefined, vec![Value::Object(lock)]) {
                        Ok(value) => self.resolve_host(promise, value)?,
                        Err(fault) => {
                            let reason = self.rejection_reason(fault)?;
                            self.settle(promise, reason, true);
                        }
                    }
                } else {
                    self.resolve_host(promise, Value::Undefined)?;
                }
                Ok(Value::Object(promise))
            }
            Method::SchedulingIsInputPending => Ok(Value::Boolean(false)),
            Method::UaGetHighEntropyValues => {
                let identity = self.web_preferences.platform.identity(&self.web_user_agent);
                let hints = self.object(ObjectKind::Ordinary)?;
                self.write_identity_hints(hints, &identity)?;
                for (name, value) in [
                    ("architecture", Value::String(identity.architecture.into())),
                    ("bitness", Value::String(identity.bitness.into())),
                    ("model", Value::String("".into())),
                    ("platformVersion", Value::String("".into())),
                    (
                        "uaFullVersion",
                        Value::String(
                            identity
                                .chromium_version
                                .as_deref()
                                .unwrap_or_default()
                                .into(),
                        ),
                    ),
                    ("wow64", Value::Boolean(false)),
                ] {
                    self.set_property(hints, name.into(), value)?;
                }
                let versions = self.brand_list(identity.brands(true))?;
                self.set_property(hints, "fullVersionList".into(), versions)?;
                let promise = self.host_promise()?;
                self.resolve_host(promise, Value::Object(hints))?;
                Ok(Value::Object(promise))
            }
            Method::UaToJSON => {
                let identity = self.web_preferences.platform.identity(&self.web_user_agent);
                let data = self.object(ObjectKind::Ordinary)?;
                self.write_identity_hints(data, &identity)?;
                Ok(Value::Object(data))
            }
            Method::ServiceWorkerRegister => {
                let promise = self.host_promise()?;
                let error = self.dom_exception(
                    "NotSupportedError".into(),
                    "service workers are not supported".into(),
                )?;
                self.settle(promise, error, true);
                Ok(Value::Object(promise))
            }
            Method::PluginRefresh => Ok(Value::Undefined),
        }
    }

    fn clipboard_unavailable(&mut self) -> RuntimeResult<Value> {
        // The page process has no clipboard broker or permission grant. A
        // fulfilled promise would falsely report a system clipboard change.
        let promise = self.host_promise()?;
        let error = self.dom_exception(
            "NotAllowedError".into(),
            "system clipboard access is not available".into(),
        )?;
        self.settle(promise, error, true);
        Ok(Value::Object(promise))
    }

    fn write_identity_hints(
        &mut self,
        target: ObjectId,
        identity: &DeviceIdentity,
    ) -> RuntimeResult<()> {
        let brands = self.brand_list(identity.brands(false))?;
        self.set_property(target, "brands".into(), brands)?;
        self.set_property(target, "mobile".into(), Value::Boolean(identity.mobile))?;
        self.set_property(
            target,
            "platform".into(),
            Value::String(identity.platform.into()),
        )?;
        Ok(())
    }

    fn brand_list(&mut self, brands: [(&str, &str); 3]) -> RuntimeResult<Value> {
        let mut entries = Vec::with_capacity(brands.len());
        for (brand, version) in brands {
            let entry = self.object(ObjectKind::Ordinary)?;
            self.set_property(entry, "brand".into(), Value::String(brand.into()))?;
            self.set_property(entry, "version".into(), Value::String(version.into()))?;
            entries.push(Value::Object(entry));
        }
        self.array_values(entries.into_iter())
    }

    fn resolve_host(&mut self, promise: ObjectId, value: Value) -> RuntimeResult<()> {
        self.settle(promise, value, false);
        Ok(())
    }
}
