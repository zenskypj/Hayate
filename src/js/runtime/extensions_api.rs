use std::collections::HashMap;

use url::Url;

use super::{
    Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, json,
    promises,
};
use crate::extensions::content_scripts::MatchPattern;
use crate::extensions::storage::{Local, Operation};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Manifest,
    Url,
    PlatformInfo,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum EventKind {
    WebRequestBeforeRequest,
    WebRequestBeforeSendHeaders,
    WebRequestHeadersReceived,
    WebRequestCompleted,
    WebRequestErrorOccurred,
    RuntimeMessage,
    RuntimeInstalled,
    RuntimeStartup,
    RuntimeConnect,
    ActionClicked,
    TabsCreated,
    TabsUpdated,
    TabsRemoved,
    TabsActivated,
    TabsAttached,
    TabsDetached,
    TabsHighlighted,
    TabsMoved,
    TabsReplaced,
    TabsNavigationTarget,
    StorageChanged,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum EventOperation {
    AddListener,
    RemoveListener,
    HasListener,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ApiMethod {
    I18nMessage,
    I18nUiLanguage,
    I18nAcceptLanguages,
    ActionSetBadgeText,
    ActionGetBadgeText,
    ActionSetTitle,
    ActionGetTitle,
    ActionSetIcon,
    ActionSetBadgeBackgroundColor,
    ActionEnable,
    ActionDisable,
    TabsQuery,
    TabsGet,
    TabsGetCurrent,
    TabsSendMessage,
    TabsInsertCss,
    TabsExecuteScript,
    RuntimeSendMessage,
    RuntimeConnect,
    RuntimeGetBackgroundPage,
    RuntimeReload,
    RuntimeGetBrowserInfo,
    MenusCreate,
    MenusUpdate,
    MenusRemove,
    MenusRemoveAll,
    WindowsGetAll,
    PortPostMessage,
    PortDisconnect,
    PromiseStub,
    ContentScriptsRegister,
    Stub,
}

#[derive(Clone)]
pub(super) struct Listener {
    pub(super) callback: Value,
    pub(super) urls: Option<Vec<MatchPattern>>,
    pub(super) types: Option<Vec<String>>,
    pub(super) blocking: bool,
}

impl Listener {
    fn matches(&self, url: &Url, request_type: &str) -> bool {
        if self.types.as_ref().is_some_and(|types| {
            !types
                .iter()
                .any(|kind| kind.eq_ignore_ascii_case(request_type))
        }) {
            return false;
        }
        self.urls
            .as_ref()
            .is_none_or(|urls| urls.iter().any(|pattern| pattern.matches(url)))
    }
}

pub(super) enum WebRequestDecision {
    Cancel,
    Redirect(Url),
}

impl Realm {
    pub fn extension_context(&mut self, id: &str, manifest: &str) {
        self.extension_context_with_storage(id, manifest, None);
    }

    pub(crate) fn extension_context_with_storage(
        &mut self,
        id: &str,
        manifest: &str,
        backend: Option<Local>,
    ) {
        let api = self.builtin(ObjectKind::Ordinary);
        let runtime = self.builtin(ObjectKind::Ordinary);
        self.objects[api.0]
            .properties
            .insert("runtime".into(), Value::Object(runtime));
        for (name, method) in [
            ("getManifest", Method::Manifest),
            ("getURL", Method::Url),
            ("getPlatformInfo", Method::PlatformInfo),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::ExtensionRuntime(method)));
            self.install_builtin_method(runtime, name, function);
        }
        for (name, kind) in [
            ("onMessage", EventKind::RuntimeMessage),
            ("onInstalled", EventKind::RuntimeInstalled),
            ("onStartup", EventKind::RuntimeStartup),
            ("onConnect", EventKind::RuntimeConnect),
            ("onSuspend", EventKind::RuntimeStartup),
            ("onSuspendCanceled", EventKind::RuntimeStartup),
            ("onUpdateAvailable", EventKind::RuntimeStartup),
        ] {
            let event = self.extension_event_object(kind);
            self.set_property(runtime, name.into(), Value::Object(event))
                .expect("extension event property");
        }
        for (name, method) in [
            ("sendMessage", ApiMethod::RuntimeSendMessage),
            ("connect", ApiMethod::RuntimeConnect),
            ("getBackgroundPage", ApiMethod::RuntimeGetBackgroundPage),
            ("reload", ApiMethod::RuntimeReload),
            ("getBrowserInfo", ApiMethod::RuntimeGetBrowserInfo),
        ] {
            let function = self.extension_api_function(method);
            self.install_builtin_method(runtime, name, function);
        }
        self.install_extension_web_request(api);
        self.install_extension_browser_action(api);
        self.install_extension_i18n(api);
        self.install_extension_tabs(api);
        self.install_extension_menus(api);
        self.install_extension_windows(api);
        self.install_extension_web_navigation(api);
        self.install_extension_extra_events(api);
        let extension = self.builtin(ObjectKind::Ordinary);
        let get_url = self.builtin(ObjectKind::Native(Native::ExtensionRuntime(Method::Url)));
        self.install_builtin_method(extension, "getURL", get_url);
        self.objects[api.0]
            .properties
            .insert("extension".into(), Value::Object(extension));
        self.objects[runtime.0]
            .properties
            .insert("id".into(), Value::String(id.into()));
        self.objects[runtime.0].descriptors.insert(
            "id".into(),
            super::properties::Attributes::data(false, true, false),
        );
        self.extension = Some((id.into(), manifest.into()));
        self.define_global("browser", api);
        self.define_global("chrome", api);
        if let Some(backend) = backend {
            self.install_extension_storage(api, backend);
        }
    }

    fn extension_event_object(&mut self, kind: EventKind) -> ObjectId {
        let event = self.builtin(ObjectKind::Ordinary);
        for (name, operation) in [
            ("addListener", EventOperation::AddListener),
            ("removeListener", EventOperation::RemoveListener),
            ("hasListener", EventOperation::HasListener),
        ] {
            let function =
                self.builtin(ObjectKind::Native(Native::ExtensionEvent(kind, operation)));
            self.install_builtin_method(event, name, function);
        }
        event
    }

    fn extension_api_function(&mut self, method: ApiMethod) -> ObjectId {
        self.builtin(ObjectKind::Native(Native::ExtensionApi(method)))
    }

    fn install_extension_namespace(&mut self, api: ObjectId, name: &str) -> ObjectId {
        let namespace = self.builtin(ObjectKind::Ordinary);
        self.objects[api.0]
            .properties
            .insert(name.into(), Value::Object(namespace));
        namespace
    }

    fn install_extension_web_request(&mut self, api: ObjectId) {
        let web_request = self.install_extension_namespace(api, "webRequest");
        for (name, kind) in [
            ("onBeforeRequest", EventKind::WebRequestBeforeRequest),
            (
                "onBeforeSendHeaders",
                EventKind::WebRequestBeforeSendHeaders,
            ),
            ("onHeadersReceived", EventKind::WebRequestHeadersReceived),
            ("onCompleted", EventKind::WebRequestCompleted),
            ("onErrorOccurred", EventKind::WebRequestErrorOccurred),
        ] {
            let event = self.extension_event_object(kind);
            self.set_property(web_request, name.into(), Value::Object(event))
                .expect("webRequest event");
        }
        let changed = self.extension_api_function(ApiMethod::Stub);
        self.install_builtin_method(web_request, "handlerBehaviorChanged", changed);
    }

    fn install_extension_browser_action(&mut self, api: ObjectId) {
        let action = self.install_extension_namespace(api, "browserAction");
        self.objects[api.0]
            .properties
            .insert("action".into(), Value::Object(action));
        for (name, method) in [
            ("setBadgeText", ApiMethod::ActionSetBadgeText),
            ("getBadgeText", ApiMethod::ActionGetBadgeText),
            ("setTitle", ApiMethod::ActionSetTitle),
            ("getTitle", ApiMethod::ActionGetTitle),
            ("setIcon", ApiMethod::ActionSetIcon),
            (
                "setBadgeBackgroundColor",
                ApiMethod::ActionSetBadgeBackgroundColor,
            ),
            ("enable", ApiMethod::ActionEnable),
            ("disable", ApiMethod::ActionDisable),
        ] {
            let function = self.extension_api_function(method);
            self.install_builtin_method(action, name, function);
        }
        let clicked = self.extension_event_object(EventKind::ActionClicked);
        self.set_property(action, "onClicked".into(), Value::Object(clicked))
            .expect("action event");
    }

    fn install_extension_i18n(&mut self, api: ObjectId) {
        let i18n = self.install_extension_namespace(api, "i18n");
        for (name, method) in [
            ("getMessage", ApiMethod::I18nMessage),
            ("getUILanguage", ApiMethod::I18nUiLanguage),
            ("getAcceptLanguages", ApiMethod::I18nAcceptLanguages),
        ] {
            let function = self.extension_api_function(method);
            self.install_builtin_method(i18n, name, function);
        }
    }

    fn install_extension_tabs(&mut self, api: ObjectId) {
        let tabs = self.install_extension_namespace(api, "tabs");
        for (name, method) in [
            ("query", ApiMethod::TabsQuery),
            ("get", ApiMethod::TabsGet),
            ("getCurrent", ApiMethod::TabsGetCurrent),
            ("sendMessage", ApiMethod::TabsSendMessage),
            ("insertCSS", ApiMethod::TabsInsertCss),
            ("executeScript", ApiMethod::TabsExecuteScript),
        ] {
            let function = self.extension_api_function(method);
            self.install_builtin_method(tabs, name, function);
        }
        for (name, kind) in [
            ("onCreated", EventKind::TabsCreated),
            ("onUpdated", EventKind::TabsUpdated),
            ("onRemoved", EventKind::TabsRemoved),
            ("onActivated", EventKind::TabsActivated),
            ("onAttached", EventKind::TabsAttached),
            ("onDetached", EventKind::TabsDetached),
            ("onHighlighted", EventKind::TabsHighlighted),
            ("onMoved", EventKind::TabsMoved),
            ("onReplaced", EventKind::TabsReplaced),
            ("onCreatedNavigationTarget", EventKind::TabsNavigationTarget),
        ] {
            let event = self.extension_event_object(kind);
            self.set_property(tabs, name.into(), Value::Object(event))
                .expect("tabs event");
        }
    }

    fn install_extension_menus(&mut self, api: ObjectId) {
        for namespace in ["contextMenus", "menus"] {
            let menus = self.install_extension_namespace(api, namespace);
            for (name, method) in [
                ("create", ApiMethod::MenusCreate),
                ("update", ApiMethod::MenusUpdate),
                ("remove", ApiMethod::MenusRemove),
                ("removeAll", ApiMethod::MenusRemoveAll),
            ] {
                let function = self.extension_api_function(method);
                self.install_builtin_method(menus, name, function);
            }
        }
    }

    fn install_extension_extra_events(&mut self, api: ObjectId) {
        for (namespace, events) in [
            ("commands", &["onCommand"][..]),
            ("contextMenus", &["onClicked"][..]),
            ("menus", &["onClicked"][..]),
            ("idle", &["onStateChanged"][..]),
            (
                "notifications",
                &["onClicked", "onClosed", "onButtonClicked"][..],
            ),
            ("downloads", &["onChanged", "onCreated"][..]),
        ] {
            let target = self.install_extension_namespace(api, namespace);
            for name in events {
                let event = self.extension_event_object(EventKind::RuntimeStartup);
                self.set_property(target, (*name).into(), Value::Object(event))
                    .expect("extension event");
            }
        }
        let alarms = self.install_extension_namespace(api, "alarms");
        for name in ["create", "clear", "clearAll"] {
            let method = self.extension_api_function(ApiMethod::PromiseStub);
            self.install_builtin_method(alarms, name, method);
        }
        for name in ["get", "getAll"] {
            let method = self.extension_api_function(ApiMethod::PromiseStub);
            self.install_builtin_method(alarms, name, method);
        }
        let alarm = self.extension_event_object(EventKind::RuntimeStartup);
        self.set_property(alarms, "onAlarm".into(), Value::Object(alarm))
            .expect("alarms event");
        // Extensions feature-detect privacy before configuring browser settings.
        // Expose it only once settings can actually be read and applied.
        let dns = self.install_extension_namespace(api, "dns");
        let resolve = self.extension_api_function(ApiMethod::PromiseStub);
        self.install_builtin_method(dns, "resolve", resolve);
        let content_scripts = self.install_extension_namespace(api, "contentScripts");
        let register = self.extension_api_function(ApiMethod::ContentScriptsRegister);
        self.install_builtin_method(content_scripts, "register", register);
        let windows = self.install_extension_namespace(api, "windows");
        for (name, kind) in [
            ("onCreated", EventKind::TabsCreated),
            ("onRemoved", EventKind::TabsRemoved),
            ("onFocusChanged", EventKind::TabsActivated),
        ] {
            let event = self.extension_event_object(kind);
            self.set_property(windows, name.into(), Value::Object(event))
                .expect("windows event");
        }
    }

    fn install_extension_web_navigation(&mut self, api: ObjectId) {
        let navigation = self.install_extension_namespace(api, "webNavigation");
        for (name, kind) in [
            ("onBeforeNavigate", EventKind::WebRequestBeforeSendHeaders),
            ("onCommitted", EventKind::WebRequestCompleted),
            ("onCompleted", EventKind::WebRequestCompleted),
            ("onDOMContentLoaded", EventKind::WebRequestCompleted),
            ("onErrorOccurred", EventKind::WebRequestErrorOccurred),
            ("onCreatedNavigationTarget", EventKind::TabsNavigationTarget),
            ("onReferenceFragmentUpdated", EventKind::TabsUpdated),
            ("onHistoryStateUpdated", EventKind::TabsUpdated),
        ] {
            let event = self.extension_event_object(kind);
            self.set_property(navigation, name.into(), Value::Object(event))
                .expect("webNavigation event");
        }
        let frames = self.extension_api_function(ApiMethod::TabsQuery);
        self.install_builtin_method(navigation, "getAllFrames", frames);
    }

    fn install_extension_windows(&mut self, api: ObjectId) {
        let windows = self.install_extension_namespace(api, "windows");
        let all = self.extension_api_function(ApiMethod::WindowsGetAll);
        self.install_builtin_method(windows, "getAll", all);
    }

    fn install_extension_storage(&mut self, api: ObjectId, backend: Local) {
        let storage = self.builtin(ObjectKind::Ordinary);
        let local = self.builtin(ObjectKind::Ordinary);
        self.objects[api.0]
            .properties
            .insert("storage".into(), Value::Object(storage));
        for name in ["local", "sync", "session"] {
            self.objects[storage.0]
                .properties
                .insert(name.into(), Value::Object(local));
        }
        for (name, operation) in [
            ("get", Operation::Get),
            ("set", Operation::Set),
            ("remove", Operation::Remove),
            ("clear", Operation::Clear),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::ExtensionStorage(operation)));
            self.install_builtin_method(local, name, function);
        }
        let on_changed = self.extension_event_object(EventKind::StorageChanged);
        self.set_property(storage, "onChanged".into(), Value::Object(on_changed))
            .expect("storage event");
        self.extension_storage = Some(backend);
    }

    pub(super) fn extension_event_native(
        &mut self,
        kind: EventKind,
        operation: EventOperation,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let callback = arguments.next().unwrap_or(Value::Undefined);
        if matches!(
            operation,
            EventOperation::AddListener | EventOperation::RemoveListener
        ) && !self.callable(&callback)
        {
            return Err(Error::new(ErrorKind::Type, "listener must be callable").into());
        }
        if matches!(operation, EventOperation::RemoveListener)
            && !matches!(callback, Value::Object(_))
        {
            return Ok(Value::Undefined);
        }
        match operation {
            EventOperation::AddListener => {
                let filter = arguments.next().unwrap_or(Value::Undefined);
                let extras = arguments.next().unwrap_or(Value::Undefined);
                let (urls, types) = self.web_request_filter(filter)?;
                let blocking = self.web_request_blocking(extras)?;
                self.extension_events
                    .entry(kind)
                    .or_default()
                    .push(Listener {
                        callback,
                        urls,
                        types,
                        blocking,
                    });
                Ok(Value::Undefined)
            }
            EventOperation::RemoveListener => {
                if let Some(listeners) = self.extension_events.get_mut(&kind) {
                    listeners.retain(|listener| listener.callback != callback);
                }
                Ok(Value::Undefined)
            }
            EventOperation::HasListener => Ok(Value::Boolean(
                self.extension_events.get(&kind).is_some_and(|listeners| {
                    listeners
                        .iter()
                        .any(|listener| listener.callback == callback)
                }),
            )),
        }
    }

    fn web_request_filter(
        &mut self,
        filter: Value,
    ) -> RuntimeResult<(Option<Vec<MatchPattern>>, Option<Vec<String>>)> {
        if filter.nullish() {
            return Ok((None, None));
        }
        let urls = self.object_property(
            match filter {
                Value::Object(id) => id,
                _ => {
                    return Err(
                        Error::new(ErrorKind::Type, "webRequest filter must be an object").into(),
                    );
                }
            },
            &"urls".into(),
        );
        // An explicit list with no supported patterns matches nothing.
        // Only an omitted filter can apply to every URL.
        let mut patterns = Vec::new();
        let restricted = !matches!(urls, None | Some(Value::Undefined));
        if let Some(Value::Object(urls)) = urls {
            if let ObjectKind::Array(length) = self.objects[urls.0].kind {
                for index in 0..length {
                    let key = format!("{index}");
                    let value = self.object_property(urls, &key.as_str().into());
                    if let Some(Value::String(pattern)) = value
                        && let Some(parsed) = MatchPattern::parse(&pattern.to_string_lossy())
                    {
                        patterns.push(parsed);
                    }
                }
            }
        }
        let filter_id = match filter {
            Value::Object(id) => id,
            _ => ObjectId::GLOBAL,
        };
        let types = match self.object_property(filter_id, &"types".into()) {
            Some(Value::Object(id)) => {
                let mut types = Vec::new();
                if let ObjectKind::Array(length) = self.objects[id.0].kind {
                    for index in 0..length {
                        let key = format!("{index}");
                        if let Some(Value::String(kind)) =
                            self.object_property(id, &key.as_str().into())
                        {
                            types.push(kind.to_string_lossy());
                        }
                    }
                }
                Some(types)
            }
            _ => None,
        };
        Ok((restricted.then_some(patterns), types))
    }

    fn web_request_blocking(&mut self, extras: Value) -> RuntimeResult<bool> {
        let Value::Object(id) = extras else {
            return Ok(false);
        };
        let ObjectKind::Array(length) = self.objects[id.0].kind else {
            return Ok(false);
        };
        for index in 0..length {
            let key = format!("{index}");
            if let Some(Value::String(text)) = self.object_property(id, &key.as_str().into())
                && text.to_string_lossy().eq_ignore_ascii_case("blocking")
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn dispatch_extension_event(
        &mut self,
        kind: EventKind,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Vec<Value>> {
        let listeners = self.extension_events.get(&kind).cloned();
        let Some(listeners) = listeners else {
            return Ok(Vec::new());
        };
        let mut results = Vec::new();
        for listener in listeners {
            match self.call(
                listener.callback.clone(),
                Value::Object(ObjectId::GLOBAL),
                arguments.clone(),
            ) {
                Ok(value) => results.push(value),
                Err(fault) => {
                    let error = self.public_error(fault);
                    if let Some(dom) = &mut self.dom {
                        dom.errors.push(error);
                    }
                }
            }
        }
        Ok(results)
    }

    /// Applies blocking `webRequest.onBeforeRequest` listeners for one request.
    pub(super) fn web_request_decision(
        &mut self,
        url: &Url,
        request_type: &str,
        method: &str,
    ) -> RuntimeResult<Option<WebRequestDecision>> {
        let listeners = self
            .extension_events
            .get(&EventKind::WebRequestBeforeRequest)
            .cloned();
        let Some(listeners) = listeners else {
            return Ok(None);
        };
        if listeners.is_empty() {
            return Ok(None);
        }
        let details = self.object(ObjectKind::Ordinary)?;
        for (name, value) in [
            ("url", Value::String(url.as_str().into())),
            ("method", Value::String(method.into())),
            ("type", Value::String(request_type.into())),
            ("requestId", Value::String("1".into())),
            ("tabId", Value::Number(0.0)),
            ("frameId", Value::Number(0.0)),
            ("parentFrameId", Value::Number(-1.0)),
        ] {
            self.set_property(details, name.into(), value)?;
        }
        for listener in listeners {
            if !listener.matches(url, request_type) {
                continue;
            }
            let result = self.call(
                listener.callback.clone(),
                Value::Object(ObjectId::GLOBAL),
                vec![Value::Object(details)],
            )?;
            let Value::Object(result) = result else {
                continue;
            };
            let cancel = self
                .object_property(result, &"cancel".into())
                .is_some_and(|value| truthy(&value));
            if cancel {
                return Ok(Some(WebRequestDecision::Cancel));
            }
            if let Some(Value::String(redirect)) =
                self.object_property(result, &"redirectUrl".into())
                && let Ok(target) = Url::parse(&redirect.to_string_lossy())
                && matches!(target.scheme(), "http" | "https")
            {
                return Ok(Some(WebRequestDecision::Redirect(target)));
            }
        }
        Ok(None)
    }

    pub(super) fn extension_api(
        &mut self,
        method: ApiMethod,
        _receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            ApiMethod::I18nMessage => {
                let key = arguments
                    .into_iter()
                    .next()
                    .map(|value| self.as_string(value))
                    .transpose()?
                    .map_or_else(String::new, |value| value.to_string_lossy());
                Ok(Value::String(key.as_str().into()))
            }
            ApiMethod::I18nUiLanguage => Ok(Value::String("en-US".into())),
            ApiMethod::I18nAcceptLanguages => Ok(Value::Object(
                self.resolved_array(vec![Value::String("en-US".into())])?,
            )),
            ApiMethod::ActionSetBadgeText
            | ApiMethod::ActionSetTitle
            | ApiMethod::ActionSetIcon
            | ApiMethod::ActionSetBadgeBackgroundColor => {
                let key = match method {
                    ApiMethod::ActionSetBadgeText => "text",
                    ApiMethod::ActionSetTitle => "title",
                    ApiMethod::ActionSetBadgeBackgroundColor => "color",
                    _ => "icon",
                };
                if let Some(Value::Object(id)) = arguments.first()
                    && let Some(value) = self.object_property(*id, &key.into())
                {
                    let text = self.as_string(value)?.to_string_lossy();
                    self.extension_action.insert(key.into(), text);
                }
                Ok(Value::Undefined)
            }
            ApiMethod::ActionGetBadgeText | ApiMethod::ActionGetTitle => {
                let key = if matches!(method, ApiMethod::ActionGetBadgeText) {
                    "text"
                } else {
                    "title"
                };
                let value = self.extension_action.get(key).cloned().unwrap_or_default();
                self.extension_result(Some(arguments), Value::String(value.as_str().into()))
            }
            ApiMethod::ActionEnable | ApiMethod::ActionDisable => Ok(Value::Undefined),
            ApiMethod::TabsQuery | ApiMethod::TabsGet | ApiMethod::TabsGetCurrent => {
                let tab = self.extension_tab_object()?;
                let value = if matches!(method, ApiMethod::TabsQuery) {
                    Value::Object(self.resolved_array(vec![Value::Object(tab)])?)
                } else {
                    Value::Object(tab)
                };
                self.extension_result(Some(arguments), value)
            }
            ApiMethod::TabsSendMessage | ApiMethod::RuntimeSendMessage => {
                let message = arguments.first().cloned().unwrap_or(Value::Undefined);
                let responses =
                    self.dispatch_extension_event(EventKind::RuntimeMessage, vec![message])?;
                let response = responses.into_iter().next().unwrap_or(Value::Undefined);
                self.extension_result(Some(arguments), response)
            }
            ApiMethod::TabsInsertCss | ApiMethod::TabsExecuteScript => {
                let value = Value::Object(self.resolved_array(Vec::new())?);
                self.extension_result(Some(arguments), value)
            }
            ApiMethod::RuntimeConnect => {
                let port = self.extension_port_object()?;
                Ok(Value::Object(port))
            }
            ApiMethod::RuntimeGetBackgroundPage => Ok(Value::Undefined),
            ApiMethod::RuntimeReload => Ok(Value::Undefined),
            ApiMethod::RuntimeGetBrowserInfo => {
                let info = self.object(ObjectKind::Ordinary)?;
                for (name, value) in [
                    ("name", "Firefox"),
                    ("vendor", "Mozilla"),
                    ("version", "115.0"),
                    ("buildID", "20240101000000"),
                ] {
                    self.set_property(info, name.into(), Value::String(value.into()))?;
                }
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Ok(Value::Object(info)))?;
                Ok(Value::Object(promise))
            }
            ApiMethod::MenusCreate => {
                let next = self.extension_action.len() + 1;
                self.extension_action
                    .insert(format!("menu:{next}"), String::new());
                self.extension_result(Some(arguments), Value::Number(next as f64))
            }
            ApiMethod::MenusUpdate | ApiMethod::MenusRemove | ApiMethod::MenusRemoveAll => {
                Ok(Value::Undefined)
            }
            ApiMethod::WindowsGetAll => {
                let window = self.object(ObjectKind::Ordinary)?;
                self.set_property(window, "id".into(), Value::Number(1.0))?;
                let value = Value::Object(self.resolved_array(vec![Value::Object(window)])?);
                self.extension_result(Some(arguments), value)
            }
            ApiMethod::PromiseStub => {
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Ok(Value::Undefined))?;
                Ok(Value::Object(promise))
            }
            ApiMethod::ContentScriptsRegister => {
                let handle = self.object(ObjectKind::Ordinary)?;
                let unregister = self.extension_api_function(ApiMethod::PromiseStub);
                self.install_builtin_method(handle, "unregister", unregister);
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Ok(Value::Object(handle)))?;
                Ok(Value::Object(promise))
            }
            ApiMethod::PortPostMessage | ApiMethod::PortDisconnect | ApiMethod::Stub => {
                Ok(Value::Undefined)
            }
        }
    }

    fn extension_port_object(&mut self) -> RuntimeResult<ObjectId> {
        let port = self.object(ObjectKind::Ordinary)?;
        let post = self.extension_api_function(ApiMethod::PortPostMessage);
        self.install_builtin_method(port, "postMessage", post);
        let disconnect = self.extension_api_function(ApiMethod::PortDisconnect);
        self.install_builtin_method(port, "disconnect", disconnect);
        for name in ["onMessage", "onDisconnect"] {
            let event = self.extension_event_object(EventKind::RuntimeConnect);
            self.set_property(port, name.into(), Value::Object(event))?;
        }
        Ok(port)
    }

    fn extension_tab_object(&mut self) -> RuntimeResult<ObjectId> {
        let tab = self.object(ObjectKind::Ordinary)?;
        let url = self
            .dom
            .as_ref()
            .map(|dom| dom.location.as_str().to_owned())
            .unwrap_or_default();
        for (name, value) in [
            ("id", Value::Number(1.0)),
            ("index", Value::Number(0.0)),
            ("windowId", Value::Number(1.0)),
            ("active", Value::Boolean(true)),
            ("highlighted", Value::Boolean(true)),
            ("url", Value::String(url.as_str().into())),
            ("title", Value::String(url.as_str().into())),
        ] {
            self.set_property(tab, name.into(), value)?;
        }
        Ok(tab)
    }

    fn extension_result(
        &mut self,
        arguments: Option<Vec<Value>>,
        value: Value,
    ) -> RuntimeResult<Value> {
        let callback = arguments
            .unwrap_or_default()
            .into_iter()
            .find(|value| self.callable(value));
        let promise = self.host_promise()?;
        self.settle_host_promise(promise, Ok(value))?;
        if let Some(callback) = callback {
            self.promise_native(
                promises::Method::Then,
                Value::Object(promise),
                vec![callback],
            )?;
            Ok(Value::Undefined)
        } else {
            Ok(Value::Object(promise))
        }
    }

    fn resolved_array(&mut self, values: Vec<Value>) -> RuntimeResult<ObjectId> {
        let length = values.len() as u32;
        let array = self.object(ObjectKind::Array(length))?;
        for (index, value) in values.into_iter().enumerate() {
            self.create_data_property(array, format!("{index}").as_str().into(), value)?;
        }
        Ok(array)
    }

    pub(super) fn extension_storage(
        &mut self,
        operation: Operation,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let mut input = arguments.next().unwrap_or(Value::Undefined);
        let callback =
            if self.callable(&input) && matches!(operation, Operation::Get | Operation::Clear) {
                std::mem::replace(&mut input, Value::Undefined)
            } else {
                arguments.next().unwrap_or(Value::Undefined)
            };
        if callback != Value::Undefined && !self.callable(&callback) {
            return Err(
                Error::new(ErrorKind::Type, "storage.local callback must be callable").into(),
            );
        }
        let result = (|| {
            let input = if input == Value::Undefined || matches!(operation, Operation::Clear) {
                serde_json::Value::Null
            } else {
                let Value::String(text) = self.json_native(json::Method::Stringify, vec![input])?
                else {
                    return Err(
                        Error::new(ErrorKind::Type, "Invalid storage.local argument").into(),
                    );
                };
                serde_json::from_str(&text.to_string_lossy()).map_err(|_| {
                    Error::new(ErrorKind::Type, "Invalid storage.local JSON argument")
                })?
            };
            let backend = self
                .extension_storage
                .as_ref()
                .ok_or_else(|| Error::new(ErrorKind::Type, "Extension storage is unavailable"))?;
            let result = backend
                .run(operation, input)
                .map_err(|message| Error::new(ErrorKind::Type, message))?;
            if let Some(value) = result {
                self.json_native(
                    json::Method::Parse,
                    vec![Value::String(value.to_string().as_str().into())],
                )
            } else {
                Ok(Value::Undefined)
            }
        })();
        let succeeded = result.is_ok();
        let promise = self.host_promise()?;
        self.settle_host_promise(promise, result)?;
        if succeeded && callback != Value::Undefined {
            self.promise_native(
                promises::Method::Then,
                Value::Object(promise),
                vec![callback],
            )?;
            Ok(Value::Undefined)
        } else {
            Ok(Value::Object(promise))
        }
    }

    pub(super) fn extension_runtime(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Some((id, manifest)) = &self.extension else {
            return Err(Error::new(ErrorKind::Type, "extension runtime is unavailable").into());
        };
        match method {
            Method::Manifest => {
                self.json_native(json::Method::Parse, vec![Value::String(manifest.clone())])
            }
            Method::PlatformInfo => {
                let callback = arguments.into_iter().find(|value| self.callable(value));
                let platform = self.object(ObjectKind::Ordinary)?;
                let os = match std::env::consts::OS {
                    "windows" => "win",
                    "macos" => "mac",
                    other => other,
                };
                let arch = match std::env::consts::ARCH {
                    "aarch64" => "arm64",
                    "x86" => "x86-32",
                    "x86_64" => "x86-64",
                    other => other,
                };
                for (name, value) in [("os", os), ("arch", arch)] {
                    self.set_property(platform, name.into(), Value::String(value.into()))?;
                }
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Ok(Value::Object(platform)))?;
                if let Some(callback) = callback {
                    self.promise_native(
                        promises::Method::Then,
                        Value::Object(promise),
                        vec![callback],
                    )?;
                    Ok(Value::Undefined)
                } else {
                    Ok(Value::Object(promise))
                }
            }
            Method::Url => {
                let host = crate::extensions::extension_host(&id.to_string_lossy());
                let input = arguments
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "getURL requires a path"))?;
                let path = self.as_string(input)?.to_string_lossy();
                self.charge(1 + path.len())?;
                let url = Url::parse(&format!(
                    "moz-extension://{host}/{}",
                    path.trim_start_matches('/')
                ))
                .map_err(|_| Error::new(ErrorKind::Type, "invalid extension resource URL"))?;
                Ok(Value::String(JsString::from(url.as_str())))
            }
        }
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Boolean(value) => *value,
        Value::Undefined | Value::Null => false,
        Value::Number(number) => *number != 0.0 && !number.is_nan(),
        Value::String(text) => !text.units().is_empty(),
        _ => true,
    }
}

pub(super) fn trace(events: &HashMap<EventKind, Vec<Listener>>, mark: &mut super::gc::Mark) {
    for listeners in events.values() {
        for listener in listeners {
            mark.value(&listener.callback);
        }
    }
}
