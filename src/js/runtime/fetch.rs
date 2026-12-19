use std::{collections::VecDeque, sync::mpsc::TryRecvError};

use indexmap::IndexMap;
use ureq::http::{HeaderMap, HeaderName, HeaderValue, Method as HttpMethod};
use url::Url;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::browser::fetch::{
    Credentials, FetchBudgetGuard, FetchContext, FetchRequest, FetchResponse, FetchTask, Redirect,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Fetch,
    Text,
    Json,
    ArrayBuffer,
    Bytes,
    HeaderGet,
    HeaderHas,
    HeaderForEach,
    HeadersConstructor,
    HeadersAppend,
    HeadersSet,
    HeadersDelete,
    HeadersGetSetCookie,
    HeadersKeys,
    HeadersValues,
    HeadersEntries,
    ResponseConstructor,
    RequestConstructor,
    CloneRequest,
    CloneResponse,
}

#[derive(Debug)]
pub(super) struct Response {
    pub(super) body: Option<ObjectId>,
}

/// A response reservation follows its data into the JS heap. These tables do
/// not root objects or strings; GC and weak string references release leases.
/// The reservation measures response bytes, not all derived JS allocations.
pub(super) type BodyLease = std::sync::Arc<FetchBudgetGuard>;

#[derive(Default)]
pub(super) struct BodyBytes {
    pub bytes: Vec<u8>,
    pub budget: Option<BodyLease>,
}

#[derive(Default)]
pub(super) struct RetainedBodies {
    pub objects: std::collections::HashMap<ObjectId, BodyLease>,
    strings: Vec<(std::sync::Weak<[u16]>, BodyLease)>,
}

impl RetainedBodies {
    pub(super) fn collect(&mut self, marked: &[bool]) {
        self.objects
            .retain(|id, _| marked.get(id.0).copied().unwrap_or(false));
        self.collect_strings();
    }

    fn collect_strings(&mut self) {
        self.strings.retain(|(text, _)| text.strong_count() != 0);
    }

    pub(super) fn for_string(&self, text: &JsString) -> Option<BodyLease> {
        let target = text.weak_units();
        self.strings
            .iter()
            .find(|(value, _)| value.ptr_eq(&target))
            .map(|(_, lease)| lease.clone())
    }
}

// Bound transport concurrency independently from the number of promises
// a page can create in one turn. Requests retain their original signal and
// resolved URL while queued.
const ACTIVE_REQUESTS: usize = 8;
const QUEUED_BYTES: usize = 16 * 1024 * 1024;
struct Queued {
    promise: ObjectId,
    url: Url,
    request: FetchRequest,
    signal: Option<ObjectId>,
    bytes: usize,
}

struct Pending {
    task: FetchTask,
    signal: Option<ObjectId>,
}

pub(super) struct Host {
    transport: FetchContext,
    pending: IndexMap<ObjectId, Pending>,
    queued: VecDeque<Queued>,
    queued_bytes: usize,
    requests_left: usize,
}

impl Host {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for entry in &self.queued {
            mark.object(entry.promise);
            if let Some(signal) = entry.signal {
                mark.object(signal)
            }
        }
        for (&promise, pending) in &self.pending {
            mark.object(promise);
            if let Some(signal) = pending.signal {
                mark.object(signal);
            }
        }
    }
}

fn type_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Type, message)
}

fn forbidden_header(name: &str, value: &HeaderValue) -> bool {
    name.starts_with("proxy-")
        || name.starts_with("sec-")
        || matches!(
            name,
            "accept-charset"
                | "accept-encoding"
                | "access-control-request-headers"
                | "access-control-request-method"
                | "connection"
                | "content-length"
                | "cookie"
                | "cookie2"
                | "date"
                | "dnt"
                | "expect"
                | "host"
                | "keep-alive"
                | "origin"
                | "referer"
                | "set-cookie"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "via"
        )
        || matches!(
            name,
            "x-http-method" | "x-http-method-override" | "x-method-override"
        ) && value.as_bytes().split(|&byte| byte == b',').any(|token| {
            [b"CONNECT".as_slice(), b"TRACE", b"TRACK"]
                .iter()
                .any(|method| token.trim_ascii().eq_ignore_ascii_case(method))
        })
}

impl super::dom::ScriptPage {
    pub(crate) fn update_fetch_preferences(
        &mut self,
        settings: std::sync::Arc<crate::browser::settings::Settings>,
    ) {
        if let Some(host) = &mut self.realm.fetch {
            host.transport.set_preferences(settings);
        }
    }
}

impl Realm {
    pub(super) fn update_fetch_source(&mut self, url: &url::Url) {
        if let Some(host) = &mut self.fetch {
            host.transport.set_document_url(url);
        }
    }

    pub(super) fn install_fetch_objects(&mut self) {
        let responses = self.builtin(ObjectKind::Ordinary);
        let request = self.builtin(ObjectKind::Ordinary);
        let headers = self.builtin(ObjectKind::Ordinary);
        for (owner, name, method, length) in [
            (None, "fetch", Method::Fetch, 1),
            (Some(request), "clone", Method::CloneRequest, 0),
            (Some(responses), "clone", Method::CloneResponse, 0),
            (Some(request), "text", Method::Text, 0),
            (Some(request), "json", Method::Json, 0),
            (Some(request), "arrayBuffer", Method::ArrayBuffer, 0),
            (Some(request), "bytes", Method::Bytes, 0),
            (Some(responses), "text", Method::Text, 0),
            (Some(responses), "json", Method::Json, 0),
            (Some(responses), "arrayBuffer", Method::ArrayBuffer, 0),
            (Some(responses), "bytes", Method::Bytes, 0),
            (Some(headers), "get", Method::HeaderGet, 1),
            (Some(headers), "has", Method::HeaderHas, 1),
            (Some(headers), "forEach", Method::HeaderForEach, 1),
        ] {
            let id = self.builtin(ObjectKind::Native(Native::Fetch(method)));
            let function = &mut self.objects[id.0];
            function
                .properties
                .insert("name".into(), Value::String(name.into()));
            function
                .properties
                .insert("length".into(), Value::Number(f64::from(length)));
            for property in ["name", "length"] {
                function
                    .descriptors
                    .insert(property.into(), Attributes::data(false, false, true));
            }
            if let Some(owner) = owner {
                self.objects[owner.0]
                    .properties
                    .insert(name.into(), Value::Object(id));
                self.objects[owner.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(true, true, true));
            } else {
                self.define_global(name, id);
            }
        }
        for (name, length, method) in [
            ("append", 2, Method::HeadersAppend),
            ("set", 2, Method::HeadersSet),
            ("delete", 1, Method::HeadersDelete),
            ("getSetCookie", 0, Method::HeadersGetSetCookie),
            ("keys", 0, Method::HeadersKeys),
            ("values", 0, Method::HeadersValues),
            ("entries", 0, Method::HeadersEntries),
        ] {
            let id = self.function_builtin(name, length, Native::Fetch(method));
            self.install_builtin_method(headers, name, id);
        }
        {
            let id = self.function_builtin("@@iterator", 0, Native::Fetch(Method::HeadersEntries));
            self.symbol_property(
                headers,
                self.symbol_key(super::symbols::WellKnown::Iterator),
                Value::Object(id),
                Attributes::data(true, false, true),
            );
            self.symbol_property(
                headers,
                self.symbol_key(super::symbols::WellKnown::ToStringTag),
                Value::String("Headers".into()),
                Attributes::data(false, false, true),
            );
        }
        let constructor =
            self.function_builtin("Headers", 0, Native::Fetch(Method::HeadersConstructor));
        self.link_constructor(constructor, headers);
        self.define_global("Headers", constructor);
        let constructor =
            self.function_builtin("Response", 0, Native::Fetch(Method::ResponseConstructor));
        self.link_constructor(constructor, responses);
        self.define_global("Response", constructor);
        let constructor =
            self.function_builtin("Request", 1, Native::Fetch(Method::RequestConstructor));
        self.link_constructor(constructor, request);
        self.define_global("Request", constructor);
        self.symbol_property(
            request,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("Request".into()),
            Attributes::data(false, false, true),
        );
        self.symbol_property(
            responses,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("Response".into()),
            Attributes::data(false, false, true),
        );
        self.intrinsics.fetch_headers_prototype = Some(headers);
        self.intrinsics.fetch_responses_prototype = Some(responses);
        self.intrinsics.fetch_request_prototype = Some(request);
    }

    pub(super) fn install_fetch(&mut self, transport: FetchContext) {
        self.fetch = Some(Host {
            transport,
            pending: IndexMap::new(),
            queued: VecDeque::new(),
            queued_bytes: 0,
            requests_left: 160,
        });
    }

    pub(super) fn has_pending_fetch(&self) -> bool {
        self.has_pending_websockets()
            || self
                .fetch
                .as_ref()
                .is_some_and(|host| !host.pending.is_empty() || !host.queued.is_empty())
    }

    pub(super) fn fetch_worker_script(
        &self,
        address: &str,
    ) -> Result<(Url, FetchTask), &'static str> {
        let host = self
            .fetch
            .as_ref()
            .ok_or("Worker script requires an HTTP document")?;
        let document = &self
            .dom
            .as_ref()
            .ok_or("Worker script requires a document")?
            .document;
        let url = host.transport.resolve(Some(document), address, true)?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "accept",
            HeaderValue::from_static("text/javascript, application/javascript, */*;q=0.1"),
        );
        let task = host.transport.start(
            url.clone(),
            FetchRequest {
                method: HttpMethod::GET,
                headers,
                body: None,
                credentials: Credentials::SameOrigin,
                same_origin_only: true,
                redirect: Redirect::Follow,
            },
        )?;
        Ok((url, task))
    }

    /// A fetch context rooted at the worker script, handed to the worker
    /// thread so `fetch`, `XMLHttpRequest` and `importScripts` can reach the
    /// network with the script's origin.
    pub(super) fn worker_context(&self, url: &Url) -> Option<FetchContext> {
        let host = self.fetch.as_ref()?;
        let mut context = host.transport.fork();
        context.set_document_url(url);
        Some(context)
    }

    pub(super) fn worker_base_url(&self) -> Option<Url> {
        self.fetch
            .as_ref()
            .map(|host| host.transport.document_url().clone())
    }

    pub(super) fn poll_fetch(&mut self) -> (bool, Vec<Error>) {
        let mut changed = false;
        let mut errors = Vec::new();
        let Some(host) = &self.fetch else {
            return self.poll_websockets();
        };
        let promises = host.pending.keys().copied().collect::<Vec<_>>();
        for promise in promises {
            let host = self.fetch.as_mut().unwrap();
            let Some(pending) = host.pending.get(&promise) else {
                continue;
            };
            let signal = pending.signal;
            let result = match pending.task.receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err("Fetch worker stopped"),
            };
            host.pending.shift_remove(&promise);
            self.reset_budget();
            let result = result
                .map_err(|message| Fault::from(type_error(message)))
                .and_then(|response| self.fetch_response(response, signal));
            if let Err(fault) = self.settle_host_promise(promise, result) {
                errors.push(self.public_error(fault));
            }
            errors.extend(self.microtask_checkpoint());
            changed = true;
        }
        while let Some(host) = self.fetch.as_mut()
            && host.pending.len() < ACTIVE_REQUESTS
            && let Some(entry) = host.queued.pop_front()
        {
            host.queued_bytes -= entry.bytes;
            match host.transport.start(entry.url, entry.request) {
                Ok(task) => {
                    host.pending.insert(
                        entry.promise,
                        Pending {
                            task,
                            signal: entry.signal,
                        },
                    );
                }
                Err(message) => {
                    self.reset_budget();
                    if let Err(fault) =
                        self.settle_host_promise(entry.promise, Err(type_error(message).into()))
                    {
                        errors.push(self.public_error(fault));
                    }
                    errors.extend(self.microtask_checkpoint());
                    changed = true;
                }
            }
        }
        let (socket_changed, socket_errors) = self.poll_websockets();
        (
            changed || socket_changed,
            errors.into_iter().chain(socket_errors).collect(),
        )
    }

    pub(super) fn abort_fetches(&mut self, signal: ObjectId, reason: &Value) {
        let Some(host) = &mut self.fetch else { return };
        let mut aborted = Vec::new();
        host.pending.retain(|promise, pending| {
            if pending.signal == Some(signal) {
                aborted.push(*promise);
                false
            } else {
                true
            }
        });
        host.queued.retain(|entry| {
            if entry.signal == Some(signal) {
                host.queued_bytes -= entry.bytes;
                aborted.push(entry.promise);
                false
            } else {
                true
            }
        });
        for promise in aborted {
            self.settle(promise, reason.clone(), true);
        }
    }

    pub(super) fn fetch_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let first = arguments.next().unwrap_or(Value::Undefined);
        match method {
            Method::CloneRequest | Method::CloneResponse => {
                self.clone_fetch_object(receiver, matches!(method, Method::CloneRequest))
            }
            Method::Fetch => {
                let promise = self.host_promise()?;
                if self.fetch.is_none() {
                    self.settle_host_promise(
                        promise,
                        Err(type_error("fetch is not available in this context").into()),
                    )?;
                    return Ok(Value::Object(promise));
                }
                let result =
                    self.start_fetch(promise, first, arguments.next().unwrap_or(Value::Undefined));
                if let Err(fault) = result {
                    self.settle_host_promise(promise, Err(fault))?;
                }
                Ok(Value::Object(promise))
            }
            Method::Text | Method::Json | Method::ArrayBuffer | Method::Bytes => {
                let promise = self.host_promise()?;
                let result = self.consume_response(receiver, method);
                self.settle_host_promise(promise, result)?;
                Ok(Value::Object(promise))
            }
            Method::HeaderForEach => {
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let ObjectKind::FetchHeaders(headers) = &self.objects[id.0].kind else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                if !self.callable(&first) {
                    return Err(type_error("Headers.forEach requires a callback").into());
                }
                let mut names = headers.keys().cloned().collect::<Vec<_>>();
                names.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
                let this = arguments.next().unwrap_or(Value::Undefined);
                for name in names {
                    let key = Value::String(name.as_str().into());
                    let value =
                        self.fetch_native(Method::HeaderGet, receiver.clone(), vec![key.clone()])?;
                    self.call(
                        first.clone(),
                        this.clone(),
                        vec![value, key, receiver.clone()],
                    )?;
                }
                Ok(Value::Undefined)
            }
            Method::HeadersConstructor
            | Method::ResponseConstructor
            | Method::RequestConstructor => Err(type_error("Constructor requires new").into()),
            Method::HeadersAppend | Method::HeadersSet => {
                let value = arguments.next().unwrap_or(Value::Undefined);
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let mut map = self.take_header_map(id)?;
                let result = self.fetch_header_name(first).and_then(|name| {
                    if matches!(method, Method::HeadersSet) {
                        map.remove(&name);
                    }
                    self.headers_append_named(&mut map, name, value)
                });
                self.objects[id.0].kind = ObjectKind::FetchHeaders(map);
                result.map(|()| Value::Undefined)
            }
            Method::HeadersDelete => {
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let mut map = self.take_header_map(id)?;
                let result = self.fetch_header_name(first).map(|name| {
                    map.remove(&name);
                });
                self.objects[id.0].kind = ObjectKind::FetchHeaders(map);
                result.map(|()| Value::Undefined)
            }
            Method::HeadersGetSetCookie => {
                let Value::Object(id) = &receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let cookies: Vec<Value> = match &self.objects[id.0].kind {
                    ObjectKind::FetchHeaders(map) => map
                        .get_all("set-cookie")
                        .iter()
                        .map(|value| {
                            Value::String(String::from_utf8_lossy(value.as_bytes()).as_ref().into())
                        })
                        .collect(),
                    _ => return Err(type_error("Invalid Headers receiver").into()),
                };
                self.array_values(cookies.into_iter())
            }
            Method::HeadersKeys | Method::HeadersValues | Method::HeadersEntries => {
                let entries: Vec<(String, String)> = {
                    let Value::Object(id) = &receiver else {
                        return Err(type_error("Invalid Headers receiver").into());
                    };
                    let ObjectKind::FetchHeaders(map) = &self.objects[id.0].kind else {
                        return Err(type_error("Invalid Headers receiver").into());
                    };
                    let mut names: Vec<String> =
                        map.keys().map(|name| name.as_str().to_owned()).collect();
                    names.sort_unstable();
                    names
                        .into_iter()
                        .map(|name| {
                            let joined = map
                                .get_all(name.as_str())
                                .iter()
                                .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
                                .collect::<Vec<_>>()
                                .join(", ");
                            (name, joined)
                        })
                        .collect()
                };
                let items: Vec<Value> = match method {
                    Method::HeadersKeys => entries
                        .iter()
                        .map(|(name, _)| Value::String(name.as_str().into()))
                        .collect(),
                    Method::HeadersValues => entries
                        .iter()
                        .map(|(_, value)| Value::String(value.as_str().into()))
                        .collect(),
                    _ => {
                        let mut pairs = Vec::with_capacity(entries.len());
                        for (name, value) in &entries {
                            pairs.push(
                                self.array_values(
                                    [
                                        Value::String(name.as_str().into()),
                                        Value::String(value.as_str().into()),
                                    ]
                                    .into_iter(),
                                )?,
                            );
                        }
                        pairs
                    }
                };
                let array = self.array_values(items.into_iter())?;
                let iterator = self.iterate(array)?;
                Ok(Value::Object(iterator.object))
            }
            Method::HeaderGet | Method::HeaderHas => {
                if let Value::Object(id) = receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::FetchHeaders(_))
                {
                    let name = self.fetch_header_name(first)?;
                    let ObjectKind::FetchHeaders(headers) = &self.objects[id.0].kind else {
                        unreachable!()
                    };
                    if matches!(method, Method::HeaderHas) {
                        return Ok(Value::Boolean(headers.contains_key(name)));
                    }
                    let values = headers.get_all(name);
                    let mut values = values.iter();
                    let Some(first) = values.next() else {
                        return Ok(Value::Null);
                    };
                    let mut bytes = first.as_bytes().to_vec();
                    for value in values {
                        bytes.extend(b", ");
                        bytes.extend(value.as_bytes());
                    }
                    self.charge(bytes.len())?;
                    Ok(Value::String(JsString::from_units(
                        bytes.into_iter().map(u16::from).collect(),
                    )))
                } else {
                    Err(type_error("Invalid Headers receiver").into())
                }
            }
        }
    }

    fn start_fetch(&mut self, promise: ObjectId, url: Value, init: Value) -> RuntimeResult<()> {
        self.fetch_bodies.collect_strings();
        let mut inherited = None;
        let url = if let Value::Object(id) = &url
            && self.objects[id.0].prototype == self.intrinsics.fetch_request_prototype
            && matches!(self.objects[id.0].kind, ObjectKind::FetchResponse(_))
        {
            inherited = Some(url.clone());
            self.read_property(&url, &"url".into())?
        } else {
            url
        };
        let address = self.as_string(url)?.to_string_lossy();
        self.charge(address.len())?;
        if !matches!(init, Value::Undefined | Value::Null | Value::Object(_)) {
            return Err(type_error("Fetch options must be an object").into());
        }
        let option =
            |realm: &mut Realm, name: &str| realm.request_option(&init, inherited.as_ref(), name);
        let integrity = option(self, "integrity")?;
        let check_integrity = !matches!(integrity, Value::Undefined)
            && !self.as_string(integrity)?.units().is_empty();
        if check_integrity {
            return Err(type_error("Fetch integrity is unavailable").into());
        }
        let signal = option(self, "signal")?;
        let signal = self.signal_id(signal)?;
        let mode = option(self, "mode")?;
        let same_origin_only = if matches!(mode, Value::Undefined) {
            false
        } else {
            match self.as_string(mode)?.to_string_lossy().as_str() {
                "same-origin" => true,
                "cors" => false,
                _ => return Err(type_error("Invalid or unsupported fetch mode").into()),
            }
        };
        let method = option(self, "method")?;
        let method = if matches!(method, Value::Undefined) {
            HttpMethod::GET
        } else {
            let method = self.fetch_bytes(method)?;
            let upper = method.to_ascii_uppercase();
            match upper.as_slice() {
                b"CONNECT" | b"TRACE" | b"TRACK" => {
                    return Err(type_error("Forbidden fetch method").into());
                }
                b"DELETE" | b"GET" | b"HEAD" | b"OPTIONS" | b"POST" | b"PUT" => {
                    HttpMethod::from_bytes(&upper)
                }
                _ => HttpMethod::from_bytes(&method),
            }
            .map_err(|_| type_error("Invalid fetch method"))?
        };
        let credentials = option(self, "credentials")?;
        let credentials = if matches!(credentials, Value::Undefined) {
            Credentials::SameOrigin
        } else {
            match self.as_string(credentials)?.to_string_lossy().as_str() {
                "omit" => Credentials::Omit,
                "same-origin" => Credentials::SameOrigin,
                "include" => Credentials::Include,
                _ => return Err(type_error("Invalid fetch credentials mode").into()),
            }
        };
        let redirect = option(self, "redirect")?;
        let redirect = if matches!(redirect, Value::Undefined) {
            Redirect::Follow
        } else {
            match self.as_string(redirect)?.to_string_lossy().as_str() {
                "follow" => Redirect::Follow,
                "manual" => Redirect::Manual,
                "error" => Redirect::Error,
                _ => return Err(type_error("Invalid fetch redirect mode").into()),
            }
        };
        let mut headers = HeaderMap::new();
        let input = option(self, "headers")?;
        match input {
            Value::Undefined => (),
            Value::Object(id) => {
                self.fetch_request_headers(id, &mut headers)?;
            }
            _ => return Err(type_error("Fetch headers must be an object").into()),
        }
        let body = option(self, "body")?;
        let body = if body.nullish() {
            None
        } else {
            if matches!(method, HttpMethod::GET | HttpMethod::HEAD) {
                return Err(type_error("GET and HEAD cannot have a request body").into());
            }
            let (bytes, kind) =
                self.extract_request_body(body, inherited.as_ref(), &mut headers)?;
            self.charge(1 + bytes.len() / 16_384)?;
            if !headers.contains_key("content-type")
                && let Some(kind) = kind
            {
                headers.insert("content-type", kind);
            }
            Some(bytes)
        };
        let local = self.extension.as_ref().and_then(|(id, _)| {
            let base = self.fetch.as_ref()?.transport.document_url();
            let url = base.join(&address).ok()?;
            if !matches!(url.scheme(), "moz-extension" | "hayate-extension") {
                return None;
            }
            let host = crate::extensions::extension_host(&id.to_string_lossy());
            (url.host_str() == Some(host.as_str())).then_some(url)
        });
        if let Some(extension) = local {
            if let Some(reason) = self.abort_reason(signal) {
                return Err(Fault::Throw(reason));
            }
            let resource = self
                .fetch
                .as_ref()
                .unwrap()
                .transport
                .extension_resource(&extension);
            let result = match resource {
                Some((mime, bytes)) => {
                    let mut response_headers = HeaderMap::new();
                    response_headers.insert(
                        "content-type",
                        HeaderValue::from_str(&mime)
                            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
                    );
                    self.fetch_response(
                        FetchResponse {
                            url: extension.into(),
                            status: 200,
                            status_text: "OK",
                            redirected: false,
                            cors: false,
                            headers: response_headers,
                            body: Some(bytes),
                            budget: FetchBudgetGuard::empty(),
                        },
                        signal,
                    )
                }
                None => Err(type_error("Extension resource was not found").into()),
            };
            self.settle_host_promise(promise, result)?;
            return Ok(());
        }
        let document = self.dom.as_ref().map(|dom| &dom.document);
        let url = self
            .fetch
            .as_ref()
            .unwrap()
            .transport
            .resolve(document, &address, same_origin_only)
            .map_err(type_error)?;
        if let Some(reason) = self.abort_reason(signal) {
            return Err(Fault::Throw(reason));
        }
        let request = FetchRequest {
            method,
            headers,
            body,
            credentials,
            same_origin_only,
            redirect,
        };
        let host = self.fetch.as_mut().unwrap();
        if host.requests_left == 0 {
            return Err(type_error("Fetch request limit exceeded").into());
        }
        host.requests_left -= 1;
        if host.pending.len() < ACTIVE_REQUESTS && host.queued.is_empty() {
            let task = host.transport.start(url, request).map_err(type_error)?;
            host.pending.insert(promise, Pending { task, signal });
        } else {
            let bytes = url.as_str().len()
                + request.body.as_ref().map_or(0, Vec::len)
                + request
                    .headers
                    .iter()
                    .map(|(name, value)| name.as_str().len() + value.as_bytes().len())
                    .sum::<usize>();
            if bytes > QUEUED_BYTES - host.queued_bytes {
                return Err(type_error("Queued fetch byte limit exceeded").into());
            }
            host.queued_bytes += bytes;
            host.queued.push_back(Queued {
                promise,
                url,
                request,
                signal,
                bytes,
            });
        }
        Ok(())
    }

    fn fetch_request_headers(&mut self, id: ObjectId, output: &mut HeaderMap) -> RuntimeResult<()> {
        if let ObjectKind::FetchHeaders(headers) = &self.objects[id.0].kind {
            for (name, value) in headers {
                if !forbidden_header(name.as_str(), value) {
                    output.append(name, value.clone());
                }
            }
            return Ok(());
        }
        if let ObjectKind::Array(length) = self.objects[id.0].kind {
            if length > 128 {
                return Err(type_error("Too many fetch headers").into());
            }
            let input = Value::Object(id);
            for index in 0..length {
                let pair = self.read_property(&input, &index.to_string().as_str().into())?;
                if !matches!(pair, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::Array(2)))
                {
                    return Err(type_error("Fetch header entries must be pairs").into());
                }
                let name = self.read_property(&pair, &"0".into())?;
                let value = self.read_property(&pair, &"1".into())?;
                self.append_fetch_header(output, name, value)?;
            }
        } else {
            let keys = self.enumerable_own_keys(id);
            if keys.len() > 128 {
                return Err(type_error("Too many fetch headers").into());
            }
            let input = Value::Object(id);
            for key in keys {
                let value = self.read_property(&input, &key.clone().into())?;
                self.append_fetch_header(output, Value::String(key), value)?;
            }
        }
        Ok(())
    }

    fn fetch_bytes(&mut self, value: Value) -> RuntimeResult<Vec<u8>> {
        let string = self.as_string(value)?;
        self.charge(string.units().len())?;
        string
            .units()
            .iter()
            .map(|&unit| {
                u8::try_from(unit).map_err(|_| {
                    type_error("HTTP header or method contains non-byte characters").into()
                })
            })
            .collect()
    }

    pub(super) fn construct_request(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let input = arguments.first().cloned().unwrap_or(Value::Undefined);
        let init = arguments.get(1).cloned().unwrap_or(Value::Undefined);
        if !matches!(init, Value::Undefined | Value::Null | Value::Object(_)) {
            return Err(type_error("Request options must be an object").into());
        }
        let inherited = match &input {
            Value::Object(id)
                if matches!(self.objects[id.0].kind, ObjectKind::FetchResponse(_))
                    && self.objects[id.0].prototype == self.intrinsics.fetch_request_prototype =>
            {
                Some(&input)
            }
            _ => None,
        };
        let address = if inherited.is_some() {
            self.read_property(&input, &"url".into())?
        } else {
            input.clone()
        };
        let address = self.as_string(address)?.to_string_lossy();
        self.charge(address.len())?;
        if address.contains(|ch: char| ch.is_control()) {
            return Err(type_error("Invalid Request URL").into());
        }
        let option = |realm: &mut Realm, name: &str| realm.request_option(&init, inherited, name);
        let body = option(self, "body")?;
        let method = option(self, "method")?;
        let method = if method.nullish() {
            "GET".to_owned()
        } else {
            let text = self.fetch_bytes(method)?;
            let upper = text.to_ascii_uppercase();
            match upper.as_slice() {
                b"CONNECT" | b"TRACE" | b"TRACK" => {
                    return Err(type_error("Forbidden fetch method").into());
                }
                b"DELETE" | b"GET" | b"HEAD" | b"OPTIONS" | b"POST" | b"PUT" => {
                    String::from_utf8_lossy(&upper).into_owned()
                }
                _ => HttpMethod::from_bytes(&text)
                    .map_err(|_| type_error("Invalid fetch method"))?
                    .to_string(),
            }
        };
        let headers = option(self, "headers")?;
        let headers = if headers.nullish() {
            self.construct_headers(Vec::new())?
        } else {
            self.construct_headers(vec![headers])?
        };
        let signal = option(self, "signal")?;
        let source = self.signal_id(signal)?;
        let signal = Value::Object(self.dependent_signal(source.as_slice())?);
        let mut fields = vec![
            ("signal", signal),
            ("url", Value::String(address.as_str().into())),
            ("method", Value::String(method.as_str().into())),
            ("headers", headers.clone()),
            ("mode", Value::String("cors".into())),
            ("credentials", Value::String("same-origin".into())),
            ("cache", Value::String("default".into())),
            ("redirect", Value::String("follow".into())),
            ("referrer", Value::String("about:client".into())),
            ("referrerPolicy", Value::String("".into())),
            ("integrity", Value::String("".into())),
            ("keepalive", Value::Boolean(false)),
            ("destination", Value::String("".into())),
        ];
        for (name, default) in [
            ("mode", "cors"),
            ("credentials", "same-origin"),
            ("cache", "default"),
            ("redirect", "follow"),
            ("referrer", "about:client"),
            ("referrerPolicy", ""),
            ("integrity", ""),
        ] {
            let value = option(self, name)?;
            if !value.nullish() {
                let text = self.as_string(value)?.to_string_lossy();
                if let Some(slot) = fields.iter_mut().find(|(field, _)| *field == name) {
                    slot.1 = Value::String(text.as_str().into());
                }
            }
            let _ = default;
        }
        let stream = if body.nullish() {
            None
        } else {
            if matches!(method.as_str(), "GET" | "HEAD") {
                return Err(type_error("GET and HEAD cannot have a request body").into());
            }
            let Value::Object(header_id) = headers else {
                unreachable!()
            };
            let mut map = HeaderMap::new();
            self.fetch_request_headers(header_id, &mut map)?;
            let (bytes, kind) = self.extract_request_body(body, inherited, &mut map)?;
            if let Some(kind) = kind
                && let ObjectKind::FetchHeaders(headers) = &mut self.objects[header_id.0].kind
                && !headers.contains_key("content-type")
            {
                headers.insert("content-type", kind);
            }
            Some(self.buffered_stream(bytes, None)?)
        };
        fields.push(("body", stream.map_or(Value::Null, Value::Object)));
        let prototype = self.intrinsics.fetch_request_prototype;
        let id = self.object(ObjectKind::FetchResponse(Response { body: stream }))?;
        let object = &mut self.objects[id.0];
        object.prototype = prototype;
        object
            .descriptors
            .insert("bodyUsed".into(), Attributes::data(false, true, false));
        for (name, value) in fields {
            object.properties.insert(name.into(), value);
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, true, false));
        }
        Ok(Value::Object(id))
    }

    fn clone_fetch_object(&mut self, receiver: Value, request: bool) -> RuntimeResult<Value> {
        let prototype = if request {
            self.intrinsics.fetch_request_prototype
        } else {
            self.intrinsics.fetch_responses_prototype
        };
        let Value::Object(id) = receiver else {
            return Err(type_error("Invalid clone receiver").into());
        };
        let ObjectKind::FetchResponse(original) = &self.objects[id.0].kind else {
            return Err(type_error("Invalid clone receiver").into());
        };
        if self.objects[id.0].prototype != prototype {
            return Err(type_error("Invalid clone receiver").into());
        }
        let body = original
            .body
            .map(|stream| self.clone_buffered_body(stream))
            .transpose()?;
        let fields: &[&str] = if request {
            &[
                "url",
                "method",
                "headers",
                "mode",
                "credentials",
                "cache",
                "redirect",
                "referrer",
                "referrerPolicy",
                "integrity",
                "keepalive",
                "destination",
                "signal",
            ]
        } else {
            &[
                "url",
                "status",
                "statusText",
                "ok",
                "redirected",
                "type",
                "headers",
            ]
        };
        let mut values = vec![("body", body.map_or(Value::Null, Value::Object))];
        for &key in fields {
            let value = self
                .object_property(id, &key.into())
                .unwrap_or(Value::Undefined);
            let value = match key {
                "headers" => self.construct_headers(vec![value])?,
                "signal" => {
                    let source = self.signal_id(value)?;
                    Value::Object(self.dependent_signal(source.as_slice())?)
                }
                _ => value,
            };
            values.push((key, value));
        }
        let copy = self.object(ObjectKind::FetchResponse(Response { body }))?;
        let object = &mut self.objects[copy.0];
        object.prototype = prototype;
        for (key, value) in values {
            object.properties.insert(key.into(), value);
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, true, false));
        }
        object
            .descriptors
            .insert("bodyUsed".into(), Attributes::data(false, true, false));
        Ok(Value::Object(copy))
    }

    pub(super) fn construct_response(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let body = arguments.first().cloned().unwrap_or(Value::Undefined);
        let init = arguments.get(1).cloned().unwrap_or(Value::Undefined);
        let bytes = match &body {
            Value::Undefined | Value::Null => None,
            other => Some(self.body_bytes(other.clone())?),
        };
        let mut status = 200.0;
        let mut status_text = String::new();
        let mut headers = Value::Undefined;
        if let Value::Object(_) = &init {
            let value = self.read_property(&init, &"status".into())?;
            if value != Value::Undefined {
                status = self.as_number(value)?;
            }
            let value = self.read_property(&init, &"statusText".into())?;
            if value != Value::Undefined {
                status_text = self.as_string(value)?.to_string_lossy();
            }
            headers = self.read_property(&init, &"headers".into())?;
        }
        if !status.is_finite() || status.fract() != 0.0 || !(200.0..=599.0).contains(&status) {
            return Err(Error::new(ErrorKind::Range, "invalid Response status").into());
        }
        let headers = if headers.nullish() {
            self.construct_headers(Vec::new())?
        } else {
            self.construct_headers(vec![headers])?
        };
        let stream = match bytes {
            None => None,
            Some(bytes) => {
                if status == 204.0 || status == 205.0 || status == 304.0 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "a null body status cannot have a body",
                    )
                    .into());
                }
                Some(self.buffered_stream(bytes, None)?)
            }
        };
        let prototype = self.intrinsics.fetch_responses_prototype;
        let id = self.object(ObjectKind::FetchResponse(Response { body: stream }))?;
        if let Value::Object(headers_id) = headers {
            let object = &mut self.objects[id.0];
            object.prototype = prototype;
            for (name, value) in [
                ("url", Value::String("".into())),
                ("status", Value::Number(status)),
                ("statusText", Value::String(status_text.as_str().into())),
                ("ok", Value::Boolean((200.0..300.0).contains(&status))),
                ("redirected", Value::Boolean(false)),
                ("type", Value::String("default".into())),
                ("headers", Value::Object(headers_id)),
            ] {
                object.properties.insert(name.into(), value);
                object
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, false));
            }
            object
                .descriptors
                .insert("bodyUsed".into(), Attributes::data(false, true, false));
            object
                .properties
                .insert("body".into(), stream.map_or(Value::Null, Value::Object));
            object
                .descriptors
                .insert("body".into(), Attributes::data(false, true, false));
        }
        Ok(Value::Object(id))
    }

    fn request_option(
        &mut self,
        init: &Value,
        inherited: Option<&Value>,
        name: &str,
    ) -> RuntimeResult<Value> {
        if !init.nullish() {
            let value = self.read_property(init, &name.into())?;
            if value != Value::Undefined && !(name == "body" && value == Value::Null) {
                return Ok(value);
            }
        }
        match inherited {
            Some(request) => self.read_property(request, &name.into()),
            None => Ok(Value::Undefined),
        }
    }

    fn extract_request_body(
        &mut self,
        body: Value,
        inherited: Option<&Value>,
        headers: &mut HeaderMap,
    ) -> RuntimeResult<(Vec<u8>, Option<HeaderValue>)> {
        if let Some(Value::Object(id)) = inherited
            && let ObjectKind::FetchResponse(response) = &self.objects[id.0].kind
            && let Some(stream) = response.body
            && body == Value::Object(stream)
        {
            return Ok((self.take_buffered_body(stream)?.bytes, None));
        }
        self.request_body(body, headers)
    }

    /// Serialises a request body. Returns the bytes and the Content-Type the
    /// body implies, following Fetch's body-init rules.
    fn request_body(
        &mut self,
        body: Value,
        headers: &mut HeaderMap,
    ) -> RuntimeResult<(Vec<u8>, Option<HeaderValue>)> {
        if let Value::Object(id) = &body {
            match &self.objects[id.0].kind {
                ObjectKind::ArrayBuffer(_)
                | ObjectKind::TypedArray(_)
                | ObjectKind::DataView(_) => {
                    return Ok((self.body_bytes(body)?, None));
                }
                ObjectKind::FormData(_) => {
                    if headers.contains_key("content-type") {
                        let bytes = self.body_bytes(body.clone())?;
                        return Ok((bytes, None));
                    }
                    let Some((bytes, content_type)) = self.multipart_form_data(*id)? else {
                        return Err(type_error("invalid FormData body").into());
                    };
                    return Ok((bytes, Some(HeaderValue::from_str(&content_type).unwrap())));
                }
                ObjectKind::Blob(blob) => {
                    let kind = (!blob.mime.is_empty())
                        .then(|| HeaderValue::from_str(&blob.mime).ok())
                        .flatten();
                    return Ok((blob.bytes.to_vec(), kind));
                }
                ObjectKind::SearchParams(_) => {
                    let text = self.params_serialized(*id)?;
                    return Ok((
                        text.clone().into_bytes(),
                        Some(HeaderValue::from_static(
                            "application/x-www-form-urlencoded;charset=UTF-8",
                        )),
                    ));
                }
                _ => {}
            }
        }
        Ok((
            self.body_bytes(body)?,
            Some(HeaderValue::from_static("text/plain;charset=UTF-8")),
        ))
    }

    fn body_bytes(&mut self, body: Value) -> RuntimeResult<Vec<u8>> {
        match &body {
            Value::String(text) => {
                self.charge(1 + text.units().len())?;
                Ok(text.to_string_lossy().into_bytes())
            }
            Value::Object(id) => {
                if let ObjectKind::Blob(blob) = &self.objects[id.0].kind {
                    return Ok(blob.bytes.to_vec());
                }
                if let Some(bytes) = self.buffer_source(*id) {
                    return Ok(bytes.to_vec());
                }
                Err(type_error("Unsupported Response body").into())
            }
            _ => Err(type_error("Unsupported Response body").into()),
        }
    }

    pub(super) fn construct_headers(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let init = arguments.into_iter().next().unwrap_or(Value::Undefined);
        let mut map = HeaderMap::new();
        if !init.nullish() {
            let existing = match &init {
                Value::Object(id) => match &self.objects[id.0].kind {
                    ObjectKind::FetchHeaders(existing) => Some(existing.clone()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(existing) = existing {
                map = existing;
            } else {
                let iterator = self
                    .read_property(&init, &self.symbol_key(super::symbols::WellKnown::Iterator))?;
                if self.callable(&iterator) {
                    let mut source = self.iterate(init.clone())?;
                    while let Some(pair) = source.next(self)? {
                        let mut fields = self.iterate(pair)?;
                        let Some(name) = fields.next(self)? else {
                            return Err(type_error("Invalid header pair").into());
                        };
                        let Some(value) = fields.next(self)? else {
                            return Err(type_error("Invalid header pair").into());
                        };
                        let name = self.fetch_header_name(name)?;
                        self.headers_append_named(&mut map, name, value)?;
                    }
                } else {
                    let Value::Object(id) = init else {
                        return Err(type_error("Invalid Headers initializer").into());
                    };
                    for key in self.own_keys(id, true)? {
                        let crate::js::value::PropertyKey::String(name) = key else {
                            continue;
                        };
                        let value = self.read_property(&Value::Object(id), &name.clone().into())?;
                        let header = self.fetch_header_name(Value::String(name))?;
                        self.headers_append_named(&mut map, header, value)?;
                    }
                }
            }
        }
        let prototype = self.intrinsics.fetch_headers_prototype;
        let object = self.object(ObjectKind::FetchHeaders(map))?;
        self.objects[object.0].prototype = prototype;
        Ok(Value::Object(object))
    }

    fn take_header_map(&mut self, id: ObjectId) -> RuntimeResult<HeaderMap> {
        match std::mem::replace(&mut self.objects[id.0].kind, ObjectKind::Ordinary) {
            ObjectKind::FetchHeaders(map) => Ok(map),
            other => {
                self.objects[id.0].kind = other;
                Err(type_error("Invalid Headers receiver").into())
            }
        }
    }

    fn headers_append_named(
        &mut self,
        map: &mut HeaderMap,
        name: HeaderName,
        value: Value,
    ) -> RuntimeResult<()> {
        let bytes = self.fetch_bytes(value)?;
        let whitespace = |byte: &u8| matches!(*byte, b' ' | b'\t');
        let start = bytes
            .iter()
            .position(|byte| !whitespace(byte))
            .unwrap_or(bytes.len());
        let end = bytes
            .iter()
            .rposition(|byte| !whitespace(byte))
            .map_or(start, |end| end + 1);
        if bytes.len() > 8192 {
            return Err(type_error("Fetch header is too large").into());
        }
        let value = HeaderValue::from_bytes(&bytes[start..end])
            .map_err(|_| type_error("Invalid HTTP header value"))?;
        map.append(name, value);
        Ok(())
    }

    fn fetch_header_name(&mut self, value: Value) -> RuntimeResult<HeaderName> {
        HeaderName::from_bytes(&self.fetch_bytes(value)?)
            .map_err(|_| type_error("Invalid HTTP header name").into())
    }

    fn append_fetch_header(
        &mut self,
        headers: &mut HeaderMap,
        name: Value,
        value: Value,
    ) -> RuntimeResult<()> {
        let name = self.fetch_header_name(name)?;
        let bytes = self.fetch_bytes(value)?;
        let whitespace = |byte: &u8| matches!(*byte, b' ' | b'\t');
        let start = bytes
            .iter()
            .position(|byte| !whitespace(byte))
            .unwrap_or(bytes.len());
        let end = bytes
            .iter()
            .rposition(|byte| !whitespace(byte))
            .map_or(start, |end| end + 1);
        let bytes = &bytes[start..end];
        if bytes.len() > 8192 || name.as_str().len() > 512 {
            return Err(type_error("Fetch header is too large").into());
        }
        let value =
            HeaderValue::from_bytes(bytes).map_err(|_| type_error("Invalid HTTP header value"))?;
        if !forbidden_header(name.as_str(), &value) {
            headers.append(name, value);
        }
        Ok(())
    }

    fn fetch_response(
        &mut self,
        response: FetchResponse,
        signal: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let headers_prototype = self
            .intrinsics
            .fetch_headers_prototype
            .ok_or_else(|| type_error("fetch is not installed"))?;
        let response_prototype = self
            .intrinsics
            .fetch_responses_prototype
            .ok_or_else(|| type_error("fetch is not installed"))?;
        let headers = self.object(ObjectKind::FetchHeaders(response.headers))?;
        self.objects[headers.0].prototype = Some(headers_prototype);
        let budget = std::sync::Arc::new(response.budget);
        let body = response
            .body
            .map(|bytes| self.buffered_stream_with_budget(bytes, signal, Some(budget)))
            .transpose()?;
        let id = self.object(ObjectKind::FetchResponse(Response { body }))?;
        let object = &mut self.objects[id.0];
        object.prototype = Some(response_prototype);
        let kind = if response.status == 0 {
            "opaqueredirect"
        } else if response.cors {
            "cors"
        } else {
            "basic"
        };
        for (name, value) in [
            ("url", Value::String(response.url.as_str().into())),
            ("status", Value::Number(f64::from(response.status))),
            ("statusText", Value::String(response.status_text.into())),
            ("ok", Value::Boolean((200..300).contains(&response.status))),
            ("redirected", Value::Boolean(response.redirected)),
            ("type", Value::String(kind.into())),
            ("headers", Value::Object(headers)),
            ("body", body.map_or(Value::Null, Value::Object)),
        ] {
            object.properties.insert(name.into(), value);
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, true, false));
        }
        object
            .descriptors
            .insert("bodyUsed".into(), Attributes::data(false, true, false));
        Ok(Value::Object(id))
    }

    /// Attach a shared reservation to every independent piece of a parsed
    /// body. Keeping only a JSON child/string must not release its source body
    /// budget when the original Response or root object becomes unreachable.
    pub(super) fn retain_fetch_value(&mut self, value: &Value, budget: BodyLease) {
        let mut pending = vec![value.clone()];
        let mut seen = std::collections::HashSet::new();
        while let Some(value) = pending.pop() {
            match value {
                Value::String(text) => {
                    self.fetch_bodies
                        .strings
                        .push((text.weak_units(), budget.clone()));
                }
                Value::Object(id) if seen.insert(id) => {
                    let object = &self.objects[id.0];
                    if let ObjectKind::TypedArray(view) | ObjectKind::DataView(view) = &object.kind
                    {
                        pending.push(Value::Object(view.buffer));
                    }
                    // JSON has data properties only. Inspect slots without
                    // invoking getters or following unrelated prototypes.
                    if matches!(object.kind, ObjectKind::Ordinary | ObjectKind::Array(_)) {
                        for (key, value) in object.properties.iter() {
                            if let Some(key) = key.as_string() {
                                self.fetch_bodies
                                    .strings
                                    .push((key.weak_units(), budget.clone()));
                            }
                            pending.push(value.clone());
                        }
                    }
                    self.fetch_bodies.objects.insert(id, budget.clone());
                }
                _ => (),
            }
        }
    }

    pub(super) fn fetch_value_budget(&self, value: &Value) -> Option<BodyLease> {
        match value {
            Value::String(text) => self.fetch_bodies.for_string(text),
            Value::Object(id) => {
                let id = match &self.objects[id.0].kind {
                    ObjectKind::TypedArray(view) | ObjectKind::DataView(view) => view.buffer,
                    _ => *id,
                };
                self.fetch_bodies.objects.get(&id).cloned()
            }
            _ => None,
        }
    }

    fn consume_response(&mut self, receiver: Value, method: Method) -> RuntimeResult<Value> {
        let BodyBytes { bytes, budget } = self.consume_response_body(receiver)?;
        let value = match method {
            Method::ArrayBuffer => self.array_buffer(bytes).map(Value::Object)?,
            Method::Bytes => self.byte_array(bytes)?,
            Method::Text | Method::Json => {
                let text =
                    String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
                if matches!(method, Method::Text) {
                    Value::String(text.as_ref().into())
                } else {
                    self.parse_json(&text.as_ref().into())?
                }
            }
            _ => unreachable!(),
        };
        if let Some(budget) = budget {
            self.retain_fetch_value(&value, budget);
        }
        Ok(value)
    }

    fn consume_response_body(&mut self, receiver: Value) -> RuntimeResult<BodyBytes> {
        let Value::Object(id) = receiver else {
            return Err(type_error("Invalid Response receiver").into());
        };
        let ObjectKind::FetchResponse(response) = &self.objects[id.0].kind else {
            return Err(type_error("Invalid Response receiver").into());
        };
        let body = match response.body {
            None => BodyBytes::default(),
            Some(stream) => self.take_buffered_body(stream)?,
        };
        self.charge(1 + body.bytes.len() / 16_384)?;
        Ok(body)
    }

    pub(super) fn wasm_response_bytes(&mut self, receiver: Value) -> RuntimeResult<Vec<u8>> {
        let invalid =
            || type_error("WebAssembly streaming requires a successful application/wasm Response");
        let Value::Object(id) = receiver else {
            return Err(invalid().into());
        };
        if !matches!(self.objects[id.0].kind, ObjectKind::FetchResponse(_))
            || self.object_property(id, &"ok".into()) != Some(Value::Boolean(true))
        {
            return Err(invalid().into());
        }
        let Some(Value::Object(headers)) = self.object_property(id, &"headers".into()) else {
            unreachable!();
        };
        let ObjectKind::FetchHeaders(headers) = &self.objects[headers.0].kind else {
            unreachable!();
        };
        let mut content_types = headers.get_all("content-type").iter();
        if !content_types.next().is_some_and(|value| {
            value
                .as_bytes()
                .trim_ascii()
                .eq_ignore_ascii_case(b"application/wasm")
        }) || content_types.next().is_some()
        {
            return Err(invalid().into());
        }
        self.consume_response_body(receiver).map(|body| body.bytes)
    }
}

#[cfg(test)]
mod retained_body_tests {
    use std::sync::Arc;

    use super::{FetchResponse, HeaderMap, ObjectId, Realm, Value};
    use crate::browser::fetch::FetchBudget;

    fn response(bytes: &[u8]) -> (Realm, Arc<FetchBudget>) {
        let budget = Arc::new(FetchBudget::new(bytes.len()));
        let mut realm = Realm::default();
        realm.install_fetch_objects();
        let value = realm
            .fetch_response(
                FetchResponse {
                    url: "https://example.test/body".into(),
                    status: 200,
                    status_text: "OK",
                    redirected: false,
                    cors: false,
                    headers: HeaderMap::new(),
                    body: Some(bytes.to_vec()),
                    budget: budget.reserve(bytes.len()).unwrap(),
                },
                None,
            )
            .unwrap();
        realm
            .set_property(ObjectId::GLOBAL, "response".into(), value)
            .unwrap();
        (realm, budget)
    }

    fn reserved(budget: &Arc<FetchBudget>) {
        assert!(
            budget.reserve(1).is_none(),
            "retained response released its reservation"
        );
    }

    fn released(budget: &Arc<FetchBudget>, bytes: usize) {
        assert!(
            budget.reserve(bytes).is_some(),
            "unreachable response kept its reservation"
        );
    }

    #[test]
    fn cloning_a_network_response_requires_room_for_both_copies() {
        let (mut realm, budget) = response(b"12345678");
        assert_eq!(
            realm.evaluate("let rejected = false; try { response.clone() } catch (e) { rejected = e.name === 'TypeError' } rejected && !response.bodyUsed").unwrap(),
            Value::Boolean(true)
        );
        reserved(&budget);
        realm.evaluate("response = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn response_body_is_charged_until_collection() {
        let (mut realm, budget) = response(b"12345678");
        realm.collect_garbage();
        reserved(&budget);
        realm.evaluate("response = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn consumed_bytes_and_retained_views_keep_the_budget() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("var kept; response.bytes().then(bytes => { kept = bytes.subarray(2); }); response = null;").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        assert_eq!(
            realm
                .evaluate("kept.length === 6 && kept[0] === 51")
                .unwrap(),
            Value::Boolean(true)
        );
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn reader_chunks_keep_the_budget_after_response_collection() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("var kept; response.body.getReader().read().then(part => { kept = part.value.buffer; }); response = null;").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        assert_eq!(
            realm.evaluate("kept.byteLength").unwrap(),
            Value::Number(8.0)
        );
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn text_results_use_weak_allocation_tracking() {
        let (mut realm, budget) = response(b"12345678");
        realm
            .evaluate("var kept; response.text().then(text => { kept = text; }); response = null;")
            .unwrap();
        realm.collect_garbage();
        reserved(&budget);
        assert_eq!(
            realm.evaluate("kept").unwrap(),
            Value::String("12345678".into())
        );
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn json_descendants_retain_the_shared_body_lease() {
        let bytes = br#"{"child":{"payload":"retained"}}"#;
        let (mut realm, budget) = response(bytes);
        realm
            .evaluate(
                "var kept; response.json().then(data => { kept = data.child; }); response = null;",
            )
            .unwrap();
        realm.collect_garbage();
        reserved(&budget);
        realm.evaluate("kept = kept.payload").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, bytes.len());
    }

    #[test]
    fn parsing_a_retained_text_result_preserves_its_lease() {
        let bytes = br#"{"payload":"retained"}"#;
        let (mut realm, budget) = response(bytes);
        realm.evaluate("var kept; response.text().then(text => { kept = JSON.parse(text).payload; }); response = null;").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, bytes.len());
    }

    #[test]
    fn decoding_a_reader_chunk_preserves_its_lease() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("var kept; response.body.getReader().read().then(part => { kept = new TextDecoder().decode(part.value); }); response = null;").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn cancelling_a_body_does_not_root_its_discarded_chunk() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("response.body.cancel();").unwrap();
        realm.collect_garbage();
        released(&budget, 8);
    }

    #[test]
    fn structured_clone_transfer_moves_the_reservation_past_detached_views() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("var kept, detached; response.bytes().then(bytes => { detached = bytes; kept = structuredClone(bytes, {transfer: [bytes.buffer]}); }); response = null;").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        assert_eq!(
            realm
                .evaluate("kept[0] === 49 && detached.byteLength === 0")
                .unwrap(),
            Value::Boolean(true)
        );
        realm.evaluate("kept = null").unwrap();
        realm.collect_garbage();
        // A detached view is still live, but no longer holds any response data.
        released(&budget, 8);
    }

    #[test]
    fn structured_clone_text_and_json_keys_keep_the_reservation() {
        let bytes = br#"{"retained-key":1}"#;
        for script in [
            "var kept; response.text().then(text => { kept = structuredClone(text); }); response = null;",
            "var kept; response.json().then(data => { kept = Object.keys(structuredClone(data))[0]; }); response = null;",
        ] {
            let (mut realm, budget) = response(bytes);
            realm.evaluate(script).unwrap();
            realm.collect_garbage();
            reserved(&budget);
            realm.evaluate("kept = null").unwrap();
            realm.collect_garbage();
            released(&budget, bytes.len());
        }
    }

    #[test]
    fn serialized_worker_graph_owns_the_reservation_between_realms() {
        let (mut realm, budget) = response(b"12345678");
        realm.evaluate("var payload; response.bytes().then(bytes => { payload = bytes; }); response = null;").unwrap();
        let payload = realm.evaluate("payload").unwrap();
        let graph =
            super::super::structured_clone::Graph::capture(&mut realm, payload, 1024).unwrap();
        realm.evaluate("payload = null").unwrap();
        realm.collect_garbage();
        reserved(&budget);
        drop(realm);
        let receiver_budget = budget.clone();
        std::thread::spawn(move || {
            let mut realm = Realm::default();
            let value = graph.restore(&mut realm).unwrap();
            realm
                .set_property(ObjectId::GLOBAL, "kept".into(), value)
                .unwrap();
            drop(graph);
            realm.collect_garbage();
            reserved(&receiver_budget);
            assert_eq!(realm.evaluate("kept[0]").unwrap(), Value::Number(49.0));
            realm.evaluate("kept = null").unwrap();
            realm.collect_garbage();
            released(&receiver_budget, 8);
        })
        .join()
        .unwrap();
        released(&budget, 8);
    }
}
