mod body;
mod form_data;
mod response;

pub(super) use body::BodyRead;

use std::{collections::VecDeque, sync::mpsc::TryRecvError};

use crate::hash::IndexMap;
use ureq::http::{HeaderMap, HeaderName, HeaderValue, Method as HttpMethod};
use url::Url;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::browser::fetch::{
    Credentials, FetchBudgetGuard, FetchContext, FetchEvent, FetchRequest, FetchResponse,
    FetchTask, Redirect,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Fetch,
    Text,
    Json,
    ArrayBuffer,
    Bytes,
    Blob,
    FormData,
    ReadBody(ObjectId, bool),
    StaticJson,
    Redirect,
    Error,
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

#[derive(Clone, Copy, Debug)]
pub(super) enum Guard {
    None,
    Request,
    NoCors,
    Response,
    Immutable,
}

impl Guard {
    fn forbidden(self, name: &HeaderName, value: &HeaderValue) -> bool {
        match self {
            Self::NoCors => !safe_no_cors(name.as_str(), value.as_bytes()),
            Self::Request => forbidden_header(name.as_str(), value),
            Self::Response => matches!(name.as_str(), "set-cookie" | "set-cookie2"),
            Self::None | Self::Immutable => false,
        }
    }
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
    stream_budget: Option<std::sync::Arc<crate::browser::fetch::FetchBudget>>,
    pub objects: crate::hash::HashMap<ObjectId, BodyLease>,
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
    opaque: bool,
    signal: Option<ObjectId>,
    bytes: usize,
}

struct Pending {
    _task: FetchTask,
    events: std::sync::mpsc::Receiver<FetchEvent>,
    stream: Option<ObjectId>,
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
            if let Some(stream) = pending.stream {
                mark.object(stream);
            }
            if let Some(signal) = pending.signal {
                mark.object(signal);
            }
        }
    }
}

fn type_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Type, message)
}

fn safe_no_cors(name: &str, bytes: &[u8]) -> bool {
    if bytes.len() > 128 {
        return false;
    }
    let unsafe_byte = |&b: &u8| matches!(b,0..=8|10..=31|127|b'"'|b'('|b')'|b':'|b'<'|b'>'|b'?'|b'@'|b'['|b'\\'|b']'|b'{'|b'}');
    match name {
        "accept" => !bytes.iter().any(unsafe_byte),
        "accept-language" | "content-language" => bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(b)),
        "content-type" if !bytes.iter().any(unsafe_byte) => {
            let essence = bytes
                .split(|b| *b == b';')
                .next()
                .unwrap_or_default()
                .trim_ascii();
            [
                b"text/plain".as_slice(),
                b"multipart/form-data",
                b"application/x-www-form-urlencoded",
            ]
            .iter()
            .any(|v| essence.eq_ignore_ascii_case(v))
        }
        _ => false,
    }
}

fn allowed_no_cors(map: &HeaderMap, name: &HeaderName, value: &HeaderValue, append: bool) -> bool {
    if !append || !map.contains_key(name) {
        return safe_no_cors(name.as_str(), value.as_bytes());
    }
    let mut combined = Vec::new();
    for part in map.get_all(name) {
        if combined.len() + part.as_bytes().len() + 2 > 128 {
            return false;
        }
        combined.extend_from_slice(part.as_bytes());
        combined.extend_from_slice(b", ");
    }
    combined.extend_from_slice(value.as_bytes());
    safe_no_cors(name.as_str(), &combined)
}

fn byte_string(bytes: &[u8]) -> Value {
    Value::String(JsString::from_units(
        bytes.iter().copied().map(u16::from).collect(),
    ))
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
                | "available-dictionary"
                | "dictionary-id"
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
            (Some(request), "blob", Method::Blob, 0),
            (Some(request), "formData", Method::FormData, 0),
            (Some(responses), "text", Method::Text, 0),
            (Some(responses), "json", Method::Json, 0),
            (Some(responses), "arrayBuffer", Method::ArrayBuffer, 0),
            (Some(responses), "bytes", Method::Bytes, 0),
            (Some(responses), "blob", Method::Blob, 0),
            (Some(responses), "formData", Method::FormData, 0),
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
            self.objects[headers.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, true, true));
            if matches!(method, Method::HeadersEntries) {
                self.install_iterator_alias(headers, id);
            }
        }
        self.symbol_property(
            headers,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("Headers".into()),
            Attributes::data(false, false, true),
        );
        let constructor =
            self.function_builtin("Headers", 0, Native::Fetch(Method::HeadersConstructor));
        self.link_constructor(constructor, headers);
        self.define_global("Headers", constructor);
        let constructor =
            self.function_builtin("Response", 0, Native::Fetch(Method::ResponseConstructor));
        self.link_constructor(constructor, responses);
        for (name, length, method) in [
            ("json", 1, Method::StaticJson),
            ("redirect", 1, Method::Redirect),
            ("error", 0, Method::Error),
        ] {
            let function = self.function_builtin(name, length, Native::Fetch(method));
            self.install_builtin_method(constructor, name, function);
        }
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
            pending: IndexMap::default(),
            queued: VecDeque::new(),
            queued_bytes: 0,
            requests_left: 256,
        });
    }

    pub(super) fn receiving_response_body(&self) -> bool {
        self.fetch.as_ref().is_some_and(|host| {
            host.pending
                .values()
                .any(|request| request.stream.is_some())
        })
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
        let started = std::time::Instant::now();
        let promises = host.pending.keys().copied().collect::<Vec<_>>();
        for promise in promises {
            // Drain at most one channel capacity per request and turn.
            // Recheck after every checkpoint since JS can abort or cancel.
            for _ in 0..8 {
                let host = self.fetch.as_mut().unwrap();
                let Some(pending) = host.pending.get(&promise) else {
                    break;
                };
                let signal = pending.signal;
                let stream = pending.stream;
                let event = match pending.events.try_recv() {
                    Ok(event) => event,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        FetchEvent::Complete(Err("Fetch worker stopped"))
                    }
                };
                self.reset_budget();
                let result = match event {
                    FetchEvent::Headers(response) => {
                        let result = self.network_stream(signal).and_then(|id| {
                            self.fetch.as_mut().unwrap().pending[&promise].stream = Some(id);
                            self.network_response(response, signal, Some(id))
                        });
                        if result.is_err() {
                            self.fetch.as_mut().unwrap().pending.shift_remove(&promise);
                        }
                        self.settle_host_promise(promise, result)
                    }
                    FetchEvent::Chunk(bytes, lease) => {
                        self.network_chunk(stream.unwrap(), bytes, std::sync::Arc::new(lease))
                    }
                    FetchEvent::Complete(result) => {
                        self.fetch.as_mut().unwrap().pending.shift_remove(&promise);
                        let result = result.map_err(|message| Fault::from(type_error(message)));
                        if let Some(id) = stream {
                            match result {
                                Ok(_) => self.close_stream(id),
                                Err(fault) => self
                                    .rejection_reason(fault)
                                    .and_then(|r| self.error_stream(id, r)),
                            }
                        } else {
                            let result =
                                result.and_then(|response| self.fetch_response(response, signal));
                            self.settle_host_promise(promise, result)
                        }
                    }
                };
                if let Err(fault) = result {
                    self.fetch.as_mut().unwrap().pending.shift_remove(&promise);
                    if let Some(id) = stream
                        && let Ok(reason) = self.rejection_reason(fault.clone())
                    {
                        let _ = self.error_stream(id, reason);
                    }
                    errors.push(self.public_error(fault));
                }
                errors.extend(self.microtask_checkpoint());
                changed = true;
                // A single chunk can run an expensive DOM update. Yield between
                // checkpoints, but let each other request make progress too.
                if started.elapsed() >= std::time::Duration::from_millis(12)
                    || crate::js::input::pending()
                {
                    break;
                }
            }
        }
        while let Some(host) = self.fetch.as_mut()
            && host.pending.len() < ACTIVE_REQUESTS
            && let Some(entry) = host.queued.pop_front()
        {
            host.queued_bytes -= entry.bytes;
            match host
                .transport
                .stream(entry.url, entry.request, entry.opaque)
            {
                Ok((task, events)) => {
                    host.pending.insert(
                        entry.promise,
                        Pending {
                            _task: task,
                            events,
                            stream: None,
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

    pub(super) fn cancel_network_stream(&mut self, stream: ObjectId) {
        if let Some(host) = &mut self.fetch {
            host.pending
                .retain(|_, pending| pending.stream != Some(stream));
        }
    }

    pub(super) fn abort_fetches(&mut self, signal: ObjectId, reason: &Value) {
        let Some(host) = &mut self.fetch else { return };
        let mut aborted = Vec::new();
        host.pending.retain(|promise, pending| {
            if pending.signal == Some(signal) {
                aborted.push((*promise, pending.stream));
                false
            } else {
                true
            }
        });
        host.queued.retain(|entry| {
            if entry.signal == Some(signal) {
                host.queued_bytes -= entry.bytes;
                aborted.push((entry.promise, None));
                false
            } else {
                true
            }
        });
        for (promise, stream) in aborted {
            if let Some(stream) = stream {
                let _ = self.error_stream(stream, reason.clone());
            } else {
                self.settle(promise, reason.clone(), true);
            }
        }
    }

    pub(super) fn fetch_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let required = match method {
            Method::HeadersSet | Method::HeadersAppend => 2,
            Method::HeadersDelete | Method::HeaderHas | Method::HeaderGet => 1,
            _ => 0,
        };
        if arguments.len() < required {
            return Err(type_error("Missing Headers argument").into());
        }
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
            Method::Text
            | Method::Json
            | Method::ArrayBuffer
            | Method::Bytes
            | Method::Blob
            | Method::FormData => {
                let promise = self.host_promise()?;
                if let Err(reason) = self.consume_response(receiver, method, promise) {
                    self.settle_host_promise(promise, Err(reason))?;
                }
                Ok(Value::Object(promise))
            }
            Method::ReadBody(id, rejected) => self.advance_body_read(id, first, rejected),
            Method::StaticJson | Method::Redirect | Method::Error => {
                self.static_response(method, first, arguments.next().unwrap_or(Value::Undefined))
            }
            Method::HeaderForEach => {
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let ObjectKind::FetchHeaders(_, _) = &self.objects[id.0].kind else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                if !self.callable(&first) {
                    return Err(type_error("Headers.forEach requires a callback").into());
                }
                let this = arguments.next().unwrap_or(Value::Undefined);
                let mut index = 0;
                while let Some((key, value)) = self.web_entry_at(id, index)? {
                    self.call(
                        first.clone(),
                        this.clone(),
                        vec![value, key, receiver.clone()],
                    )?;
                    index += 1;
                }
                Ok(Value::Undefined)
            }
            Method::HeadersConstructor
            | Method::ResponseConstructor
            | Method::RequestConstructor => Err(type_error("Constructor requires new").into()),
            Method::HeadersAppend | Method::HeadersSet | Method::HeadersDelete => {
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let name = self.fetch_header_name(first)?;
                let value = if matches!(method, Method::HeadersDelete) {
                    HeaderValue::from_static("")
                } else {
                    let bytes = self.header_bytes(arguments.next().unwrap_or(Value::Undefined))?;
                    if matches!(
                        self.objects[id.0].kind,
                        ObjectKind::FetchHeaders(_, Guard::NoCors)
                    ) && !safe_no_cors(name.as_str(), &bytes)
                    {
                        return Ok(Value::Undefined);
                    }
                    HeaderValue::from_bytes(&bytes)
                        .map_err(|_| type_error("Invalid HTTP header value"))?
                };
                let ObjectKind::FetchHeaders(map, guard) = &mut self.objects[id.0].kind else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                if matches!(guard, Guard::Immutable) {
                    return Err(type_error("Headers are immutable").into());
                }
                let rejected = if matches!(guard, Guard::NoCors) {
                    if matches!(method, Method::HeadersDelete) {
                        false
                    } else {
                        !allowed_no_cors(
                            map,
                            &name,
                            &value,
                            matches!(method, Method::HeadersAppend),
                        )
                    }
                } else {
                    guard.forbidden(&name, &value)
                };
                if rejected {
                    return Ok(Value::Undefined);
                }
                let too_many = |_| type_error("Too many headers");
                match method {
                    Method::HeadersSet => {
                        map.try_insert(name, value).map_err(too_many)?;
                    }
                    Method::HeadersDelete => {
                        map.remove(name);
                    }
                    _ => {
                        map.try_append(name, value).map_err(too_many)?;
                    }
                }
                Ok(Value::Undefined)
            }
            Method::HeadersGetSetCookie => {
                let Value::Object(id) = &receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                let cookies: Vec<Value> = match &self.objects[id.0].kind {
                    ObjectKind::FetchHeaders(map, _) => map
                        .get_all("set-cookie")
                        .iter()
                        .map(|value| byte_string(value.as_bytes()))
                        .collect(),
                    _ => return Err(type_error("Invalid Headers receiver").into()),
                };
                self.array_values(cookies.into_iter())
            }
            Method::HeadersKeys | Method::HeadersValues | Method::HeadersEntries => {
                use super::iterators::{Cursor, Method as Mode};
                let Value::Object(id) = receiver else {
                    return Err(type_error("Invalid Headers receiver").into());
                };
                if !matches!(self.objects[id.0].kind, ObjectKind::FetchHeaders(..)) {
                    return Err(type_error("Invalid Headers receiver").into());
                }
                let mode = match method {
                    Method::HeadersKeys => Mode::ArrayKeys,
                    Method::HeadersValues => Mode::ArrayValues,
                    _ => Mode::ArrayEntries,
                };
                self.new_cursor(Cursor::WebEntries {
                    object: Some(id),
                    index: 0,
                    mode,
                })
            }
            Method::HeaderGet | Method::HeaderHas => {
                if let Value::Object(id) = receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::FetchHeaders(_, _))
                {
                    let name = self.fetch_header_name(first)?;
                    let ObjectKind::FetchHeaders(headers, _) = &self.objects[id.0].kind else {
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
        let (same_origin_only, opaque) = if matches!(mode, Value::Undefined) {
            (false, false)
        } else {
            match self.as_string(mode)?.to_string_lossy().as_str() {
                "same-origin" => (true, false),
                "cors" => (false, false),
                "no-cors" => (false, true),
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
            let (bytes, kind) = self.extract_request_body(body, inherited.as_ref())?;
            self.charge(1 + bytes.len() / 16_384)?;
            if !headers.contains_key("content-type")
                && let Some(kind) = kind
            {
                headers.insert("content-type", kind);
            }
            Some(bytes)
        };
        if opaque {
            if !matches!(
                method,
                HttpMethod::GET | HttpMethod::HEAD | HttpMethod::POST
            ) || !matches!(redirect, Redirect::Follow)
            {
                return Err(type_error("Invalid no-cors request").into());
            }
            let mut safe = HeaderMap::new();
            for (name, value) in &headers {
                if allowed_no_cors(&safe, name, value, true) {
                    safe.append(name, value.clone());
                }
            }
            headers = safe;
        }
        if address
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
        {
            if let Some(reason) = self.abort_reason(signal) {
                return Err(Fault::Throw(reason));
            }
            let host = self.fetch.as_mut().unwrap();
            if host.requests_left == 0 {
                return Err(type_error("Fetch request limit exceeded").into());
            }
            host.requests_left -= 1;
            let mut url = Url::parse(&address).map_err(|_| type_error("Invalid data URL"))?;
            url.set_fragment(None);
            let data = data_url::DataUrl::process(url.as_str())
                .map_err(|_| type_error("Invalid data URL"))?;
            let mut headers = HeaderMap::new();
            headers.insert(
                "content-type",
                HeaderValue::from_str(&data.mime_type().to_string())
                    .map_err(|_| type_error("Invalid media type"))?,
            );
            let (bytes, _) = data
                .decode_to_vec()
                .map_err(|_| type_error("Invalid data URL payload"))?;
            if bytes.len() > crate::browser::fetch::FETCH_BODY_LIMIT {
                return Err(type_error("Fetch body limit exceeded").into());
            }
            if opaque {
                let response = self.fetch_response(FetchResponse::opaque(), signal);
                return self.settle_host_promise(promise, response);
            }
            let budget = host
                .transport
                .body_budget()
                .reserve(bytes.len())
                .ok_or_else(|| type_error("Fetch memory limit exceeded"))?;
            let result = self.fetch_response(
                FetchResponse {
                    url: url.into(),
                    status: 200,
                    status_text: "OK",
                    redirected: false,
                    cors: false,
                    headers,
                    body: Some(bytes),
                    budget,
                },
                signal,
            );
            self.settle_host_promise(promise, result)?;
            return Ok(());
        }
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
            if opaque {
                return Err(type_error("Unsupported no-cors scheme").into());
            }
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
            let (task, events) = host
                .transport
                .stream(url, request, opaque)
                .map_err(type_error)?;
            host.pending.insert(
                promise,
                Pending {
                    _task: task,
                    events,
                    stream: None,
                    signal,
                },
            );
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
                opaque,
                signal,
                bytes,
            });
        }
        Ok(())
    }

    fn fetch_request_headers(&mut self, id: ObjectId, output: &mut HeaderMap) -> RuntimeResult<()> {
        if let ObjectKind::FetchHeaders(headers, _) = &self.objects[id.0].kind {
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
        let address = if let Some(base) = self.worker_base_url() {
            let url = if let Some(dom) = &self.dom {
                dom.resolve_document_url(&address)
            } else {
                base.join(&address)
            }
            .map_err(|_| type_error("Invalid Request URL"))?;
            if !url.username().is_empty() || url.password().is_some() {
                return Err(type_error("Request URL contains credentials").into());
            }
            url.to_string()
        } else {
            address
        };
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
        let mode = option(self, "mode")?;
        let mode = if mode == Value::Undefined {
            "cors".to_owned()
        } else {
            self.as_string(mode)?.to_string_lossy()
        };
        let guard = match mode.as_str() {
            "no-cors" if matches!(method.as_str(), "GET" | "HEAD" | "POST") => Guard::NoCors,
            "cors" | "same-origin" => Guard::Request,
            _ => return Err(type_error("Invalid Request mode or method").into()),
        };
        let headers = Value::Object(self.guarded_headers(headers, guard)?);
        let signal = option(self, "signal")?;
        let source = self.signal_id(signal)?;
        let signal = Value::Object(self.dependent_signal(source.as_slice())?);
        let mut fields = vec![
            ("signal", signal),
            ("url", Value::String(address.as_str().into())),
            ("method", Value::String(method.as_str().into())),
            ("headers", headers.clone()),
            ("mode", Value::String(mode.as_str().into())),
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
            let (bytes, kind) = self.extract_request_body(body, inherited)?;
            if let Some(kind) = kind
                && let ObjectKind::FetchHeaders(headers, _) = &mut self.objects[header_id.0].kind
                && !guard.forbidden(&HeaderName::from_static("content-type"), &kind)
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
        let body = match original.body {
            Some(stream) if self.buffered_bytes(stream) => Some(self.clone_buffered_body(stream)?),
            Some(stream) => {
                self.require_unused_stream(stream)?;
                let pair = self.tee_stream(stream, true)?;
                let (Value::Object(left), Value::Object(right)) = (
                    self.read_property(&pair, &"0".into())?,
                    self.read_property(&pair, &"1".into())?,
                ) else {
                    return Err(type_error("Invalid stream branches").into());
                };
                self.require_unused_stream(left)?;
                self.require_unused_stream(right)?;
                self.objects[id.0].kind = ObjectKind::FetchResponse(Response { body: Some(left) });
                self.objects[id.0]
                    .properties
                    .insert("body".into(), Value::Object(left));
                Some(right)
            }
            None => None,
        };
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
                "headers" => {
                    let guard = match &value {
                        Value::Object(id) => match self.objects[id.0].kind {
                            ObjectKind::FetchHeaders(_, guard) => guard,
                            _ => Guard::None,
                        },
                        _ => Guard::None,
                    };
                    Value::Object(self.guarded_headers(value, guard)?)
                }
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
    ) -> RuntimeResult<(Vec<u8>, Option<HeaderValue>)> {
        if let Some(Value::Object(id)) = inherited
            && let ObjectKind::FetchResponse(response) = &self.objects[id.0].kind
            && let Some(stream) = response.body
            && body == Value::Object(stream)
        {
            return Ok((self.take_buffered_body(stream)?.bytes, None));
        }
        self.body_init(body)
    }

    /// Convert a non-stream BodyInit, including its implied Content-Type.
    fn body_init(&mut self, body: Value) -> RuntimeResult<(Vec<u8>, Option<HeaderValue>)> {
        if let Value::Object(id) = &body {
            match &self.objects[id.0].kind {
                ObjectKind::ArrayBuffer(_)
                | ObjectKind::TypedArray(_)
                | ObjectKind::DataView(_) => {
                    let bytes = self
                        .buffer_source(*id)
                        .ok_or_else(|| type_error("Invalid body buffer"))?;
                    return Ok((bytes.to_vec(), None));
                }
                ObjectKind::DetachedArrayBuffer => return Ok((Vec::new(), None)),
                ObjectKind::Stream(_) => {
                    return Err(type_error("Streaming uploads are not supported").into());
                }
                ObjectKind::FormData(_) => {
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
                        text.into_bytes(),
                        Some(HeaderValue::from_static(
                            "application/x-www-form-urlencoded;charset=UTF-8",
                        )),
                    ));
                }
                _ => {}
            }
        }
        let text = self.as_string(body)?;
        self.charge(1 + text.units().len())?;
        Ok((
            text.to_string_lossy().into_bytes(),
            Some(HeaderValue::from_static("text/plain;charset=UTF-8")),
        ))
    }

    pub(super) fn construct_headers(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let init = arguments.into_iter().next().unwrap_or(Value::Undefined);
        let mut map = HeaderMap::new();
        if init != Value::Undefined {
            let Value::Object(id) = init else {
                return Err(type_error("Invalid Headers initializer").into());
            };
            let iterator =
                self.read_property(&init, &self.symbol_key(super::symbols::WellKnown::Iterator))?;
            if let Value::Object(method) = iterator
                && matches!(
                    self.objects[method.0].kind,
                    ObjectKind::Native(Native::Fetch(Method::HeadersEntries))
                )
                && let ObjectKind::FetchHeaders(existing, _) = &self.objects[id.0].kind
            {
                map = existing.clone();
            } else if !iterator.nullish() {
                let mut source = self.iterate_with_method(init, iterator)?;
                while let Some(pair) = source.next(self)? {
                    let mut fields = self.iterate(pair)?;
                    let Some(name) = fields.next(self)? else {
                        return Err(type_error("Invalid header pair").into());
                    };
                    let Some(value) = fields.next(self)? else {
                        return Err(type_error("Invalid header pair").into());
                    };
                    if fields.next(self)?.is_some() {
                        return Err(type_error("Invalid header pair").into());
                    }
                    let name = self.fetch_header_name(name)?;
                    self.headers_append_named(&mut map, name, value)?;
                }
            } else {
                // Web IDL converts a record one property at a time. Reading a
                // value can affect the descriptor of a later property.
                for key in self.own_keys(id, false)? {
                    if self.own_property_enumerability(id, &key)? != Some(true) {
                        continue;
                    }
                    let crate::js::value::PropertyKey::String(name) = &key else {
                        return Err(type_error("A Symbol is not a header name").into());
                    };
                    let header = self.fetch_header_name(Value::String(name.clone()))?;
                    let value = self.read_property(&init, &key)?;
                    self.headers_append_named(&mut map, header, value)?;
                }
            }
        }
        let prototype = self.intrinsics.fetch_headers_prototype;
        let object = self.object(ObjectKind::FetchHeaders(map, Guard::None))?;
        self.objects[object.0].prototype = prototype;
        Ok(Value::Object(object))
    }

    fn guarded_headers(&mut self, init: Value, guard: Guard) -> RuntimeResult<ObjectId> {
        let Value::Object(id) = self.construct_headers(vec![init])? else {
            return Err(type_error("Cannot construct Headers").into());
        };
        if let ObjectKind::FetchHeaders(headers, slot) = &mut self.objects[id.0].kind {
            *slot = guard;
            if matches!(guard, Guard::NoCors) {
                let source = std::mem::take(headers);
                for (name, value) in source.iter() {
                    if allowed_no_cors(headers, name, value, true) {
                        headers.append(name.clone(), value.clone());
                    }
                }
            } else if matches!(guard, Guard::Request | Guard::Response) {
                let rejected = headers
                    .iter()
                    .filter(|(name, value)| guard.forbidden(name, value))
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>();
                for key in rejected {
                    headers.remove(key);
                }
            }
        }
        Ok(id)
    }

    fn fetch_header_value(&mut self, value: Value) -> RuntimeResult<HeaderValue> {
        HeaderValue::from_bytes(&self.header_bytes(value)?)
            .map_err(|_| type_error("Invalid HTTP header value").into())
    }

    fn header_bytes(&mut self, value: Value) -> RuntimeResult<Vec<u8>> {
        let bytes = self.fetch_bytes(value)?;
        if bytes.len() > 8192 {
            return Err(type_error("Fetch header is too large").into());
        }
        let whitespace = |byte: &u8| matches!(*byte, b' ' | b'\t' | b'\r' | b'\n');
        let start = bytes
            .iter()
            .position(|byte| !whitespace(byte))
            .unwrap_or(bytes.len());
        let end = bytes
            .iter()
            .rposition(|byte| !whitespace(byte))
            .map_or(start, |end| end + 1);
        let bytes = &bytes[start..end];
        if bytes.iter().any(|b| matches!(*b, 0 | 10 | 13)) {
            return Err(type_error("Invalid HTTP header value").into());
        }
        Ok(bytes.to_vec())
    }

    fn headers_append_named(
        &mut self,
        map: &mut HeaderMap,
        name: HeaderName,
        value: Value,
    ) -> RuntimeResult<()> {
        let value = self.fetch_header_value(value)?;
        map.try_append(name, value)
            .map_err(|_| type_error("Too many headers"))?;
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

    /// Attach a shared reservation to every independent piece of a parsed
    /// body. Keeping only a JSON child/string must not release its source body
    /// budget when the original Response or root object becomes unreachable.
    pub(super) fn retain_fetch_value(&mut self, value: &Value, budget: BodyLease) {
        let mut pending = vec![value.clone()];
        let mut seen = crate::hash::HashSet::default();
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
                        pending.extend_from_slice(object.properties.dense_values());
                        for (key, value) in object.properties.stored_entries() {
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

    pub(super) fn wasm_response_buffer(&mut self, receiver: Value) -> RuntimeResult<Value> {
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
        let ObjectKind::FetchHeaders(headers, _) = &self.objects[headers.0].kind else {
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
        self.fetch_native(Method::ArrayBuffer, receiver, vec![])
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

impl Realm {
    // Both Web IDL iterables are live. Only advance the index, since calls
    // into script may have replaced or removed any of the remaining rows.
    pub(super) fn web_entry_at(
        &mut self,
        id: ObjectId,
        mut index: usize,
    ) -> RuntimeResult<Option<(Value, Value)>> {
        let count = match &self.objects[id.0].kind {
            ObjectKind::FormData(rows) => {
                return Ok(rows
                    .get(index)
                    .map(|(key, entry)| (Value::String(key.as_str().into()), entry.value())));
            }
            ObjectKind::FetchHeaders(map, _) => map.len(),
            _ => return Err(type_error("Expected Headers or FormData").into()),
        };
        self.charge(1 + count)?;
        let ObjectKind::FetchHeaders(map, _) = &self.objects[id.0].kind else {
            unreachable!()
        };
        let mut names = map.keys().collect::<Vec<_>>();
        names.sort_unstable_by_key(|k| k.as_str());
        for key in names {
            let values = map.get_all(key);
            if key.as_str() == "set-cookie" {
                for v in values {
                    if index == 0 {
                        return Ok(Some((
                            Value::String(key.as_str().into()),
                            byte_string(v.as_bytes()),
                        )));
                    }
                    index -= 1;
                }
            } else if index == 0 {
                let bytes = values
                    .iter()
                    .map(|v| v.as_bytes())
                    .collect::<Vec<_>>()
                    .join(b", ".as_slice());
                return Ok(Some((
                    Value::String(key.as_str().into()),
                    byte_string(&bytes),
                )));
            } else {
                index -= 1
            }
        }
        Ok(None)
    }
}
