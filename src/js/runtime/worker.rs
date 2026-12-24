#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
#[path = "media_source.rs"]
mod mse;
use crate::hash::{HashMap, HashSet};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

use ureq::http::{HeaderMap, HeaderValue, Method as HttpMethod};
use url::Url;

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown, windows,
};
use crate::browser::{
    fetch::{Credentials, FetchContext, FetchRequest, Redirect},
    script_policy::{ScriptAttributes, ScriptDigests, ScriptPolicy},
};

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
impl super::dom::ScriptPage {
    pub(crate) fn media_blob(&self, url: &Url) -> Option<Arc<[u8]>> {
        self.realm
            .workers
            .urls
            .lock()
            .unwrap()
            .get(url.as_str())
            .map(|(bytes, _)| Arc::clone(bytes))
    }
}

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_WORKERS: usize = 8;
const QUEUE: usize = 32;
static NEXT_URL: AtomicU64 = AtomicU64::new(1);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Blob,
    BlobArrayBuffer,
    BlobBytes,
    BlobSlice,
    BlobText,
    BlobTextStream,
    BlobStream,
    File,
    Worker,
    IllegalConstructor,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    MediaSource,
    CreateUrl,
    RevokeUrl,
    Post,
    Terminate,
    WorkerPost,
    WorkerClose,
    WorkerListen(bool),
    PortListen(bool),
    ImportScripts,
    LocationString,
}

#[derive(Debug)]
pub(super) struct Blob {
    pub(super) bytes: Arc<[u8]>,
    pub(super) mime: String,
}

enum BlobPart {
    Object(ObjectId),
    Text(super::JsString),
}

enum Source {
    Blob(Arc<[u8]>),
    Request(crate::browser::fetch::FetchTask),
}
/// Object URLs, shared by a page and its workers so that a worker can load a
/// script the page created.
type ObjectUrls = Arc<std::sync::Mutex<HashMap<String, (Arc<[u8]>, String)>>>;

/// What a worker inherits from the realm that starts it.
struct Boot {
    module: bool,
    credentials: Credentials,
    name: String,
    policy: ScriptPolicy,
    urls: ObjectUrls,
}

/// Blocking module loader for a worker thread.
struct WorkerModules<'a> {
    context: FetchContext,
    credentials: Credentials,
    stop: &'a AtomicBool,
}

impl WorkerModules<'_> {
    fn get(&self, url: &Url) -> Result<(Url, Vec<u8>, String), String> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err("unsupported module URL".into());
        }
        let task = self.context.start(
            url.clone(),
            FetchRequest {
                method: HttpMethod::GET,
                headers: HeaderMap::new(),
                body: None,
                credentials: self.credentials,
                same_origin_only: false,
                redirect: Redirect::Follow,
            },
        )?;
        let response = loop {
            if self.stop.load(Ordering::Acquire) {
                return Err("worker terminated".into());
            }
            match task.receiver.recv_timeout(Duration::from_millis(25)) {
                Ok(result) => break result?,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("module request stopped".into());
                }
            }
        };
        if !(200..300).contains(&response.status) {
            return Err(format!("HTTP {}", response.status));
        }
        let mime = response
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let url = Url::parse(&response.url).map_err(|error| error.to_string())?;
        Ok((url, response.body.unwrap_or_default(), mime))
    }
}

impl super::dom::ParserResources for WorkerModules<'_> {
    fn styles(&mut self, _: &crate::html::Document) -> crate::resources::Resources {
        crate::resources::Resources::default()
    }

    fn module_allowed(
        &self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> bool {
        policy.allows_external(self.context.document_url(), url, attributes)
    }

    fn module_data(
        &mut self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
        kind: &str,
    ) -> Result<(Url, Vec<u8>, ScriptDigests), String> {
        let (url, bytes, mime) = self.get(url)?;
        let json =
            matches!(mime.as_str(), "application/json" | "text/json") || mime.ends_with("+json");
        if (kind == "json" && !json) || !self.module_allowed(&url, policy, attributes) {
            return Err(format!("expected a {kind} module, received {mime}"));
        }
        let digests = ScriptDigests::new(&bytes);
        Ok((url, bytes, digests))
    }

    fn module(
        &mut self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Result<(Url, String, ScriptDigests), String> {
        let (url, bytes, mime) = self.get(url)?;
        if !javascript_mime(&mime) || !self.module_allowed(&url, policy, attributes) {
            return Err(format!("expected a JavaScript module, received {mime}"));
        }
        let source = String::from_utf8_lossy(&bytes);
        let source = source.trim_start_matches('\u{feff}').to_owned();
        Ok((url, source, ScriptDigests::new(&bytes)))
    }
}

pub(super) type Packet = super::structured_clone::Graph;

/// One worker message with the endpoints transferred alongside it.
pub(super) struct WorkerMessage {
    pub packet: Packet,
    pub ports: Vec<windows::TransferredPort>,
}

enum Event {
    Message(WorkerMessage),
    Error(String),
}

struct Endpoint {
    input: SyncSender<WorkerMessage>,
    output: Receiver<Event>,
    stop: Arc<AtomicBool>,
    /// Mailbox of the worker realm, so ports transferred to it can route
    /// replies back to this realm.
    mailbox: std::sync::Weak<std::sync::Mutex<windows::Mailbox>>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Workers {
    pub(super) abort: Option<super::abort::Interfaces>,
    pub(super) events: Option<super::events::Events>,
    urls: ObjectUrls,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    media: HashMap<String, mse::Registration>,
    blob_bytes: usize,
    blob_prototype: Option<ObjectId>,
    attached: HashMap<ObjectId, Endpoint>,
    parent: Option<SyncSender<Event>>,
    closed: bool,
    message_listeners: Vec<Value>,
    /// Mailbox of the realm that spawned this worker, used to route port
    /// messages back to it from the worker thread.
    parent_mailbox: Option<std::sync::Weak<std::sync::Mutex<windows::Mailbox>>>,
    /// `addEventListener("message")` callbacks registered on ports here.
    port_listeners: HashMap<ObjectId, Vec<Value>>,
}

impl Workers {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(abort) = &self.abort {
            abort.trace(mark);
        }
        if let Some(events) = &self.events {
            events.trace_roots(mark);
        }
        if let Some(prototype) = self.blob_prototype {
            mark.object(prototype);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        for source in self.media.values() {
            mark.value(&source.callback);
        }
        for &id in self.attached.keys() {
            mark.object(id);
        }
        for listener in &self.message_listeners {
            mark.value(listener);
        }
        for listeners in self.port_listeners.values() {
            for listener in listeners {
                mark.value(listener);
            }
        }
    }

    /// Whether this realm belongs to a worker thread.
    pub(super) fn inside_worker(&self) -> bool {
        self.parent.is_some()
    }

    pub(super) fn report_errors(&self, errors: Vec<Error>) {
        if !errors.is_empty() && std::env::var_os("KAZE_TRACE").is_some() {
            eprintln!("KAZE_WORKER errors {errors:?}");
        }
        if let Some(parent) = &self.parent {
            for error in errors {
                let _ = parent.try_send(Event::Error(error.to_string()));
            }
        }
    }
}

pub(super) fn now_millis() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

fn blob_type(value: &str) -> String {
    if value.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        value.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn blob_utf8(bytes: &[u8]) -> super::JsString {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).as_ref().into()
}

fn blob_slice_offset(number: f64, length: usize) -> usize {
    // The cast clamps to the range of a Web IDL long long and maps NaN to zero.
    let number = number.round_ties_even() as i64;
    if number < 0 {
        (length as i64 + number).max(0) as usize
    } else {
        number.min(length as i64) as usize
    }
}

impl Realm {
    pub(super) fn install_worker_api(&mut self, target: ObjectId) {
        self.install_blob_api();

        let constructor = self.function_builtin("Worker", 1, Native::Worker(Method::Worker));
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.objects[prototype.0].prototype = Some(target);
        self.install_worker_method(prototype, "postMessage", 1, Method::Post);
        self.install_worker_method(prototype, "terminate", 0, Method::Terminate);
        self.define_global("Worker", constructor);
        if let Value::Object(url) = self.property(&Value::Object(ObjectId::GLOBAL), &"URL".into()) {
            self.install_worker_method(url, "createObjectURL", 1, Method::CreateUrl);
            self.install_worker_method(url, "revokeObjectURL", 1, Method::RevokeUrl);
        }
    }

    fn install_blob_api(&mut self) {
        let blob = self.function_builtin("Blob", 0, Native::Worker(Method::Blob));
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(blob, prototype);
        self.workers.blob_prototype = Some(prototype);
        for (name, method) in [
            ("arrayBuffer", Method::BlobArrayBuffer),
            ("bytes", Method::BlobBytes),
            ("slice", Method::BlobSlice),
            ("text", Method::BlobText),
            ("textStream", Method::BlobTextStream),
            ("stream", Method::BlobStream),
        ] {
            self.install_worker_method(prototype, name, 0, method);
        }
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Blob".into()),
            Attributes::data(false, false, true),
        );
        self.define_global("Blob", blob);

        let file = self.function_builtin("File", 2, Native::Worker(Method::File));
        let file_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[file_prototype.0].prototype = Some(prototype);
        self.link_constructor(file, file_prototype);
        self.intrinsics
            .clone_prototypes
            .insert("File", file_prototype);
        self.symbol_property(
            file_prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("File".into()),
            Attributes::data(false, false, true),
        );
        self.define_global("File", file);
    }

    fn install_worker_global_scope(&mut self) {
        let mut parent = None;
        for name in ["WorkerGlobalScope", "DedicatedWorkerGlobalScope"] {
            let constructor =
                self.function_builtin(name, 0, Native::Worker(Method::IllegalConstructor));
            let prototype = self.builtin(ObjectKind::Ordinary);
            self.link_constructor(constructor, prototype);
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            if let Some((parent_constructor, parent_prototype)) = parent {
                self.objects[constructor.0].prototype = Some(parent_constructor);
                self.objects[prototype.0].prototype = Some(parent_prototype);
            } else {
                self.objects[prototype.0].prototype = self.objects[0].prototype;
            }
            self.define_global(name, constructor);
            self.objects[ObjectId::GLOBAL.0].prototype = Some(prototype);
            parent = Some((constructor, prototype));
        }
    }

    fn install_worker_method(&mut self, target: ObjectId, name: &str, arity: u8, method: Method) {
        let function = self.function_builtin(name, arity, Native::Worker(method));
        self.install_builtin_method(target, name, function);
    }

    fn blob_parts(&mut self, parts: Value) -> RuntimeResult<Vec<BlobPart>> {
        if !matches!(parts, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "Blob requires a sequence of parts").into());
        }
        let mut iterator = self.iterate(parts)?;
        let mut converted = Vec::new();
        while let Some(part) = iterator.next(self)? {
            if converted.len() == 4096 {
                let _ = iterator.close(self);
                return Err(Error::new(ErrorKind::Range, "Too many Blob parts").into());
            }
            let part = match part {
                Value::Object(id)
                    if matches!(
                        self.objects[id.0].kind,
                        ObjectKind::Blob(_)
                            | ObjectKind::ArrayBuffer(_)
                            | ObjectKind::DetachedArrayBuffer
                            | ObjectKind::TypedArray(_)
                            | ObjectKind::DataView(_)
                    ) =>
                {
                    BlobPart::Object(id)
                }
                value => match self.as_string(value) {
                    Ok(text) => BlobPart::Text(text),
                    Err(fault) => {
                        let _ = iterator.close(self);
                        return Err(fault);
                    }
                },
            };
            converted.push(part);
        }
        Ok(converted)
    }

    fn blob_options(&mut self, options: &Value) -> RuntimeResult<(bool, String)> {
        if options.nullish() {
            return Ok((false, String::new()));
        }
        if !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "Invalid Blob property bag").into());
        }
        let endings = self.read_property(options, &"endings".into())?;
        let native_endings = if endings == Value::Undefined {
            false
        } else {
            let endings = self.as_string(endings)?;
            if super::is_ascii(endings.units(), "native") {
                true
            } else if super::is_ascii(endings.units(), "transparent") {
                false
            } else {
                return Err(Error::new(ErrorKind::Type, "Invalid Blob endings").into());
            }
        };
        let mime = self.read_property(options, &"type".into())?;
        let mime = if mime == Value::Undefined {
            String::new()
        } else {
            blob_type(&self.as_string(mime)?.to_string_lossy())
        };
        Ok((native_endings, mime))
    }

    fn construct_blob(
        &mut self,
        parts: Vec<BlobPart>,
        native_endings: bool,
        mime: String,
    ) -> RuntimeResult<ObjectId> {
        let mut bytes = Vec::new();
        for part in parts {
            let text;
            let value = match part {
                BlobPart::Object(id) => match &self.objects[id.0].kind {
                    ObjectKind::Blob(blob) => &blob.bytes,
                    // Copying from a detached buffer contributes no bytes.
                    _ => self.buffer_source(id).unwrap_or_default(),
                },
                BlobPart::Text(value) => {
                    let value = value.to_string_lossy();
                    text = if native_endings {
                        let value = super::dom::normalize_newlines(&value);
                        if cfg!(windows) {
                            value.replace('\n', "\r\n")
                        } else {
                            value
                        }
                    } else {
                        value
                    };
                    text.as_bytes()
                }
            };
            if bytes.len().saturating_add(value.len()) > MAX_BYTES {
                return Err(Error::new(ErrorKind::Range, "Blob exceeds the size limit").into());
            }
            bytes.extend_from_slice(value);
        }
        self.new_blob(bytes.into(), mime)
    }

    pub(super) fn new_blob(&mut self, bytes: Arc<[u8]>, mime: String) -> RuntimeResult<ObjectId> {
        let size = bytes.len();
        if self.workers.blob_bytes.saturating_add(size) > MAX_BYTES * 4 {
            return Err(Error::new(ErrorKind::Range, "Blob storage is full").into());
        }
        let kind = ObjectKind::Blob(Blob {
            bytes,
            mime: mime.clone(),
        });
        let id = self.object(kind)?;
        self.objects[id.0].prototype = self.workers.blob_prototype;
        self.set_property(id, "type".into(), Value::String(mime.as_str().into()))?;
        self.set_property(id, "size".into(), Value::Number(size as f64))?;
        self.workers.blob_bytes += size;
        Ok(id)
    }

    pub(super) fn object_url(&self, url: &str) -> Option<(Arc<[u8]>, String)> {
        self.workers.urls.lock().unwrap().get(url).cloned()
    }

    fn blob_data(&self, receiver: Value) -> RuntimeResult<Arc<[u8]>> {
        if let Value::Object(id) = receiver
            && let ObjectKind::Blob(blob) = &self.objects[id.0].kind
        {
            return Ok(Arc::clone(&blob.bytes));
        }
        Err(Error::new(ErrorKind::Type, "Invalid Blob receiver").into())
    }

    pub(super) fn construct_worker_api(
        &mut self,
        constructor: ObjectId,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let prototype = self.property(&Value::Object(constructor), &"prototype".into());
        let instance = if matches!(method, Method::File) {
            if arguments.len() < 2 {
                return Err(Error::new(ErrorKind::Type, "File requires parts and a name").into());
            }
            let parts = self.blob_parts(arg(0))?;
            let name = self.as_string(arg(1))?.to_string_lossy();
            let options = arg(2);
            let (native_endings, mime) = self.blob_options(&options)?;
            let last_modified = if options.nullish() {
                now_millis()
            } else {
                let value = self.read_property(&options, &"lastModified".into())?;
                if value == Value::Undefined {
                    now_millis()
                } else {
                    self.as_number(value)?
                }
            };
            let id = self.construct_blob(parts, native_endings, mime)?;
            self.set_property(id, "name".into(), Value::String(name.as_str().into()))?;
            self.set_property(id, "lastModified".into(), Value::Number(last_modified))?;
            id
        } else if matches!(method, Method::Blob) {
            let parts = match arg(0) {
                Value::Undefined => Vec::new(),
                value => self.blob_parts(value)?,
            };
            let (native_endings, mime) = self.blob_options(&arg(1))?;
            self.construct_blob(parts, native_endings, mime)?
        } else {
            let url = self.as_string(arg(0))?.to_string_lossy();
            let mut module = false;
            let mut credentials = Credentials::SameOrigin;
            let mut name = String::new();
            if let Value::Object(_) = arg(1) {
                let kind = self.read_property(&arg(1), &"type".into())?;
                if kind != Value::Undefined {
                    module = match self.as_string(kind)?.to_string_lossy().as_str() {
                        "classic" => false,
                        "module" => true,
                        _ => return Err(Error::new(ErrorKind::Type, "Invalid worker type").into()),
                    };
                }
                let mode = self.read_property(&arg(1), &"credentials".into())?;
                if mode != Value::Undefined {
                    credentials = match self.as_string(mode)?.to_string_lossy().as_str() {
                        "omit" => Credentials::Omit,
                        "same-origin" => Credentials::SameOrigin,
                        "include" => Credentials::Include,
                        _ => {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "Invalid worker credentials mode",
                            )
                            .into());
                        }
                    };
                }
                let value = self.read_property(&arg(1), &"name".into())?;
                if value != Value::Undefined {
                    name = self.as_string(value)?.to_string_lossy();
                }
            }
            if self.workers.attached.len() >= MAX_WORKERS {
                return Err(Error::new(ErrorKind::Range, "Too many active workers").into());
            }
            let (source, transport) = if let Some((bytes, mime)) = self.object_url(&url) {
                if (module || !mime.is_empty()) && !javascript_mime(&mime) {
                    return Err(
                        Error::new(ErrorKind::Type, "Invalid worker script media type").into(),
                    );
                }
                let transport = self
                    .worker_base_url()
                    .and_then(|base| self.worker_context(&base));
                (Source::Blob(bytes), transport)
            } else {
                let (resolved, task) = self
                    .fetch_worker_script(&url)
                    .map_err(|error| Error::new(ErrorKind::Type, error))?;
                let transport = self.worker_context(&resolved);
                (Source::Request(task), transport)
            };
            let id = self.object(ObjectKind::Worker)?;
            let (input, commands) = mpsc::sync_channel(QUEUE);
            let (messages, output) = mpsc::sync_channel(QUEUE);
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let agent = self.agent.worker(stop.clone());
            ACTIVE
                .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |count| {
                    (count < 48).then_some(count + 1)
                })
                .map_err(|_| Error::new(ErrorKind::Range, "Too many active workers"))?;
            struct Permit;
            impl Drop for Permit {
                fn drop(&mut self) {
                    ACTIVE.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let permit = Permit;
            let boot = Boot {
                module,
                credentials,
                name,
                policy: self.script_policy.clone(),
                urls: Arc::clone(&self.workers.urls),
            };
            let preferences = self.web_preferences.clone();
            let user_agent = self.web_user_agent.clone();
            let mailbox = Arc::new(std::sync::Mutex::new(windows::Mailbox::default()));
            if let Ok(mut guard) = mailbox.lock() {
                guard.active = true;
            }
            let worker_mailbox = mailbox.clone();
            let parent_mailbox = Arc::downgrade(&self.windows.own);
            thread::Builder::new()
                .name("hayate-web-worker".into())
                .spawn(move || {
                    let _permit = permit;
                    run_worker(
                        agent,
                        source,
                        boot,
                        commands,
                        messages,
                        &worker_stop,
                        preferences,
                        &user_agent,
                        transport,
                        mailbox,
                        parent_mailbox,
                    );
                })
                .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
            self.workers.attached.insert(
                id,
                Endpoint {
                    input,
                    output,
                    stop,
                    mailbox: Arc::downgrade(&worker_mailbox),
                },
            );
            self.set_property(id, "onmessage".into(), Value::Null)?;
            self.set_property(id, "onerror".into(), Value::Null)?;
            id
        };
        if let Value::Object(prototype) = prototype {
            self.objects[instance.0].prototype = Some(prototype);
        }
        Ok(Value::Object(instance))
    }

    pub(super) fn worker_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::IllegalConstructor => {
                return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
            }
            Method::Blob | Method::File | Method::Worker => {
                return Err(Error::new(ErrorKind::Type, "Constructor requires new").into());
            }
            Method::BlobArrayBuffer | Method::BlobBytes | Method::BlobText => {
                let promise = self.host_promise()?;
                let result = match self.blob_data(receiver) {
                    Ok(bytes) => {
                        self.charge(1 + bytes.len() / 8)?;
                        match method {
                            Method::BlobArrayBuffer => {
                                self.array_buffer(bytes.to_vec()).map(Value::Object)
                            }
                            Method::BlobBytes => self.byte_array(bytes.to_vec()),
                            Method::BlobText => Ok(Value::String(blob_utf8(&bytes))),
                            _ => unreachable!(),
                        }
                    }
                    Err(error) => Err(error),
                };
                self.settle_host_promise(promise, result)?;
                return Ok(Value::Object(promise));
            }
            Method::BlobStream => {
                let bytes = self.blob_data(receiver)?;
                self.charge(1 + bytes.len() / 8)?;
                return self
                    .buffered_stream(bytes.to_vec(), None)
                    .map(Value::Object);
            }
            Method::BlobTextStream => {
                let bytes = self.blob_data(receiver)?;
                self.charge(1 + bytes.len() / 8)?;
                let text = blob_utf8(&bytes);
                let chunk = (!text.units().is_empty()).then_some(Value::String(text));
                return self.stream_from_chunk(chunk, None).map(Value::Object);
            }
            Method::BlobSlice => {
                let bytes = self.blob_data(receiver)?;
                let length = bytes.len();
                let start = blob_slice_offset(self.as_number(arg(0))?, length);
                let end = if arg(1) == Value::Undefined {
                    length
                } else {
                    blob_slice_offset(self.as_number(arg(1))?, length)
                };
                let mime = if arg(2) == Value::Undefined {
                    String::new()
                } else {
                    blob_type(&self.as_string(arg(2))?.to_string_lossy())
                };
                let part = &bytes[start..end.max(start)];
                self.charge(1 + part.len() / 8)?;
                return self.new_blob(part.into(), mime).map(Value::Object);
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            Method::MediaSource => return self.mse_native(arguments),
            Method::CreateUrl => {
                let Value::Object(id) = arg(0) else {
                    return Err(Error::new(ErrorKind::Type, "Blob required").into());
                };
                let ObjectKind::Blob(blob) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "Blob required").into());
                };
                if self.workers.urls.lock().unwrap().len() >= 256 {
                    return Err(Error::new(ErrorKind::Range, "Too many object URLs").into());
                }
                let origin = self.dom.as_ref().map_or_else(
                    || "null".into(),
                    |dom| dom.location.origin().ascii_serialization(),
                );
                let serial = NEXT_URL.fetch_add(1, Ordering::Relaxed);
                let url = format!("blob:{origin}/{serial}");
                self.workers
                    .urls
                    .lock()
                    .unwrap()
                    .insert(url.clone(), (blob.bytes.clone(), blob.mime.clone()));
                return Ok(Value::String(url.as_str().into()));
            }
            Method::RevokeUrl => {
                let url = self.as_string(arg(0))?.to_string_lossy();
                self.workers.urls.lock().unwrap().remove(&url);
                #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                self.revoke_mse(&url);
            }
            Method::WorkerClose => self.workers.closed = true,
            Method::ImportScripts => {
                let mut addresses = Vec::new();
                for argument in arguments {
                    addresses.push(self.as_string(argument)?.to_string_lossy().to_owned());
                }
                if addresses.is_empty() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "importScripts requires at least one URL",
                    )
                    .into());
                }
                for address in addresses {
                    self.import_worker_script(&address)?;
                }
            }
            Method::WorkerListen(add) => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let callback = arg(1);
                if name == "message" && self.callable(&callback) {
                    if add
                        && self.workers.message_listeners.len() < 128
                        && !self.workers.message_listeners.contains(&callback)
                    {
                        self.workers.message_listeners.push(callback);
                    } else if !add {
                        self.workers
                            .message_listeners
                            .retain(|value| value != &callback);
                    }
                }
            }
            Method::PortListen(add) => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "MessagePort receiver required").into());
                };
                let callback = arg(1);
                if self.callable(&callback) {
                    let listeners = self.workers.port_listeners.entry(id).or_default();
                    if add && listeners.len() < 128 && !listeners.contains(&callback) {
                        listeners.push(callback);
                    } else if !add {
                        listeners.retain(|value| value != &callback);
                    }
                }
            }
            Method::WorkerPost => {
                let transfers = self.transfer_sequence(arg(1))?;
                let prepared = self.prepare_transfers(&transfers)?;
                let packet = super::structured_clone::Graph::capture_with_ports(
                    self,
                    arg(0),
                    MAX_BYTES.min(32768),
                    &prepared.ports,
                )?;
                let target = self
                    .workers
                    .parent_mailbox
                    .as_ref()
                    .and_then(|weak| weak.upgrade());
                let ports = self.commit_transfers(prepared, target.as_ref())?;
                if let Some(parent) = &self.workers.parent {
                    // This runs on the worker thread. Let the receiver drain
                    // its bounded queue rather than dropping a valid message.
                    let _ = parent.send(Event::Message(WorkerMessage { packet, ports }));
                }
            }
            Method::LocationString => return self.read_property(&receiver, &"href".into()),
            Method::Post | Method::Terminate => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "Worker receiver required").into());
                };
                if !matches!(self.objects[id.0].kind, ObjectKind::Worker) {
                    return Err(Error::new(ErrorKind::Type, "Worker receiver required").into());
                }
                if matches!(method, Method::Terminate) {
                    self.workers.attached.remove(&id);
                } else if let Some(endpoint) = self.workers.attached.get(&id) {
                    let target = endpoint.mailbox.upgrade();
                    let transfers = self.transfer_sequence(arg(1))?;
                    let prepared = self.prepare_transfers(&transfers)?;
                    let packet = super::structured_clone::Graph::capture_with_ports(
                        self,
                        arg(0),
                        MAX_BYTES.min(32768),
                        &prepared.ports,
                    )?;
                    let ports = self.commit_transfers(prepared, target.as_ref())?;
                    if self.trace_enabled {
                        eprintln!("KAZE_WORKER_IN page->worker ports={}", ports.len());
                    }
                    let _ = self.workers.attached[&id]
                        .input
                        .try_send(WorkerMessage { packet, ports });
                }
            }
        }
        Ok(Value::Undefined)
    }

    /// `importScripts` is synchronous: block this worker thread until the
    /// script arrives and run it in the worker's global scope, as the spec
    /// requires (reCAPTCHA's worker bootstrap is a one-line importScripts).
    fn import_worker_script(&mut self, address: &str) -> RuntimeResult<()> {
        let base = self
            .worker_base_url()
            .ok_or_else(|| Error::new(ErrorKind::Reference, "importScripts needs a worker URL"))?;
        let url = base
            .join(address)
            .map_err(|_| Error::new(ErrorKind::Type, "Invalid importScripts URL"))?;
        if std::env::var_os("KAZE_TRACE").is_some() {
            eprintln!("KAZE_WORKER importScripts {url}");
        }
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Error::new(ErrorKind::Type, "importScripts needs an http(s) URL").into());
        }
        let context = self
            .worker_context(&url)
            .ok_or_else(|| Error::new(ErrorKind::Reference, "importScripts needs a network"))?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "accept",
            HeaderValue::from_static("text/javascript, application/javascript, */*;q=0.1"),
        );
        let task = context
            .start(
                url.clone(),
                FetchRequest {
                    method: HttpMethod::GET,
                    headers,
                    body: None,
                    credentials: Credentials::SameOrigin,
                    same_origin_only: false,
                    redirect: Redirect::Follow,
                },
            )
            .map_err(|error| Error::new(ErrorKind::Type, error))?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let response = loop {
            match task.receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(response)) => break response,
                Ok(Err(message)) => {
                    return Err(
                        Error::new(ErrorKind::Type, format!("importScripts: {message}")).into(),
                    );
                }
                Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {
                    continue;
                }
                Err(error) => {
                    if std::env::var_os("KAZE_TRACE").is_some() {
                        eprintln!("KAZE_WORKER importScripts failed: {error}");
                    }
                    return Err(Error::new(ErrorKind::Type, "importScripts timed out").into());
                }
            }
        };
        if !(200..300).contains(&response.status) {
            return Err(Error::new(
                ErrorKind::Type,
                format!("importScripts: HTTP {}", response.status),
            )
            .into());
        }
        let Some(body) = response.body else {
            return Ok(());
        };
        if body.len() > MAX_BYTES {
            return Err(Error::new(ErrorKind::Range, "importScripts script is too large").into());
        }
        self.evaluate(&String::from_utf8_lossy(&body))
            .map(|_| ())
            .map_err(Fault::from)
    }

    pub(super) fn install_worker_location(&mut self, url: &Url) -> RuntimeResult<()> {
        let location = self.object(ObjectKind::Ordinary)?;
        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            _ => String::new(),
        };
        let entries = [
            ("href", url.as_str().to_owned()),
            ("origin", url.origin().ascii_serialization()),
            ("protocol", format!("{}:", url.scheme())),
            ("host", host),
            ("hostname", url.host_str().unwrap_or("").to_owned()),
            (
                "port",
                url.port().map(|port| port.to_string()).unwrap_or_default(),
            ),
            ("pathname", url.path().to_owned()),
            (
                "search",
                url.query()
                    .map(|query| format!("?{query}"))
                    .unwrap_or_default(),
            ),
            (
                "hash",
                url.fragment()
                    .map(|hash| format!("#{hash}"))
                    .unwrap_or_default(),
            ),
        ];
        for (name, value) in entries {
            self.set_property(location, name.into(), Value::String(value.as_str().into()))?;
        }
        let to_string =
            self.function_builtin("toString", 0, Native::Worker(Method::LocationString));
        self.set_property(location, "toString".into(), Value::Object(to_string))?;
        self.define_global("location", location);
        self.set_property(ObjectId::GLOBAL, "location".into(), Value::Object(location))?;
        Ok(())
    }

    pub(super) fn packet(
        &mut self,
        value: Value,
        _visiting: &mut HashSet<ObjectId>,
        budget: &mut usize,
        _depth: usize,
    ) -> RuntimeResult<Packet> {
        super::structured_clone::Graph::capture(self, value, *budget)
    }

    pub(super) fn unpack(&mut self, value: Packet) -> RuntimeResult<Value> {
        value.restore(self)
    }

    pub(super) fn worker_delay(&self) -> Option<Duration> {
        (!self.workers.attached.is_empty()).then_some(Duration::from_millis(8))
    }

    pub(super) fn poll_workers(&mut self) -> bool {
        let mut events = Vec::new();
        let mut finished = Vec::new();
        for (&id, endpoint) in &self.workers.attached {
            for _ in 0..8 {
                match endpoint.output.try_recv() {
                    Ok(event) => events.push((id, event)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished.push(id);
                        break;
                    }
                }
            }
        }
        let changed = !events.is_empty();
        for (id, event) in events {
            if !self.workers.attached.contains_key(&id) {
                continue;
            }
            self.reset_budget();
            match event {
                Event::Message(message) => {
                    let source = self
                        .workers
                        .attached
                        .get(&id)
                        .map(|endpoint| endpoint.mailbox.clone())
                        .unwrap_or_default();
                    let result = (|| {
                        if self.trace_enabled {
                            eprintln!("KAZE_WORKER_OUT ports={}", message.ports.len());
                        }
                        let ports = self.attach_transferred_ports(&message.ports, &source)?;
                        let data = self.unpack(message.packet)?;
                        self.dispatch_event_with(
                            id,
                            "message",
                            false,
                            None,
                            &[("data", data), ("ports", ports)],
                        );
                        Ok(())
                    })();
                    if let Err(fault) = result {
                        let message = self.public_error(fault).message;
                        self.dispatch_event_with(
                            id,
                            "error",
                            false,
                            None,
                            &[("message", Value::String(message.as_str().into()))],
                        );
                    }
                }
                Event::Error(message) => {
                    self.dispatch_event_with(
                        id,
                        "error",
                        false,
                        None,
                        &[("message", Value::String(message.as_str().into()))],
                    );
                }
            }
        }
        for id in finished {
            self.workers.attached.remove(&id);
        }
        changed
    }
}

pub(super) fn javascript_mime(value: &str) -> bool {
    matches!(
        value.split(';').next().unwrap_or("").trim(),
        "text/javascript"
            | "application/javascript"
            | "application/ecmascript"
            | "text/ecmascript"
            | "application/x-javascript"
    )
}

fn run_worker(
    agent: super::binary::atomics::Agent,
    source: Source,
    boot: Boot,
    commands: Receiver<WorkerMessage>,
    messages: SyncSender<Event>,
    stop: &AtomicBool,
    preferences: Arc<crate::browser::settings::Settings>,
    user_agent: &str,
    transport: Option<FetchContext>,
    mailbox: Arc<std::sync::Mutex<windows::Mailbox>>,
    parent_mailbox: std::sync::Weak<std::sync::Mutex<windows::Mailbox>>,
) {
    if std::env::var_os("KAZE_TRACE").is_some() {
        eprintln!("KAZE_WORKER start network={}", transport.is_some());
    }
    let mut policy = boot.policy;
    let source = match source {
        Source::Blob(bytes) => bytes,
        Source::Request(task) => loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match task.receiver.recv_timeout(Duration::from_millis(25)) {
                Ok(Ok(response))
                    if (200..300).contains(&response.status)
                        && response
                            .headers
                            .get("content-type")
                            .and_then(|value| value.to_str().ok())
                            .is_some_and(javascript_mime)
                        && response
                            .body
                            .as_ref()
                            .is_some_and(|body| body.len() <= MAX_BYTES) =>
                {
                    // A worker from the network has its own policy. Only
                    // local schemes inherit the one of their creator.
                    policy = ScriptPolicy::from_headers(&response.headers);
                    break Arc::from(response.body.unwrap());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => {
                    if std::env::var_os("KAZE_TRACE").is_some() {
                        eprintln!("KAZE_WORKER cannot load script");
                    }
                    let _ = messages.try_send(Event::Error("Cannot load worker script".into()));
                    return;
                }
            }
        },
    };
    let limits = super::Limits {
        // Workers run the same applications as pages, so time interrupts them
        // and one job may create as many objects. They do not block input, and
        // terminating the worker interrupts a job long before this deadline.
        steps: usize::MAX,
        allocations: super::Limits::for_browsing().allocations,
        buffer_limit: Some(1_000_000),
        wall_clock: Some(Duration::from_secs(60)),
        ..super::Limits::default()
    };
    let mut realm = Realm::new_with_agent(limits, agent);
    realm.script_policy = policy;
    realm.workers.urls = boot.urls;
    realm.windows.own = mailbox;
    if let Ok(mut own) = realm.windows.own.lock() {
        own.active = true;
    }
    realm.workers.parent_mailbox = Some(parent_mailbox);
    realm.install_navigator(user_agent, preferences);
    realm.workers.parent = Some(messages);
    realm.install_timers();
    let events = realm.install_events(false);
    realm.workers.abort = Some(realm.install_abort(events.target_prototype));
    realm.install_form_data();
    realm.install_file_reader(events.target_prototype);
    realm.install_file_reader_sync();
    realm.workers.events = Some(events);
    realm.install_worker_global_scope();
    realm.install_geometry();
    realm.install_typed_om();
    realm.install_stream_extras();
    realm.install_worker_canvas();
    realm.install_blob_api();
    realm
        .set_property(
            ObjectId::GLOBAL,
            "self".into(),
            Value::Object(ObjectId::GLOBAL),
        )
        .unwrap();
    for (name, arity, method) in [
        ("postMessage", 1, Method::WorkerPost),
        ("close", 0, Method::WorkerClose),
        ("importScripts", 1, Method::ImportScripts),
        ("addEventListener", 2, Method::WorkerListen(true)),
        ("removeEventListener", 2, Method::WorkerListen(false)),
    ] {
        let function = realm.function_builtin(name, arity, Native::Worker(method));
        realm.define_global(name, function);
        // Workers reach their API through `self`, so the global object needs
        // the same names as properties, not only scope bindings.
        let _ = realm.set_property(ObjectId::GLOBAL, name.into(), Value::Object(function));
    }
    if let Some(prototype) = realm.intrinsics.message_port_prototype {
        for (name, listen) in [("addEventListener", true), ("removeEventListener", false)] {
            let function =
                realm.function_builtin(name, 2, Native::Worker(Method::PortListen(listen)));
            let _ = realm.set_property(prototype, name.into(), Value::Object(function));
        }
    }
    let _ = realm.set_property(
        ObjectId::GLOBAL,
        "name".into(),
        Value::String(boot.name.as_str().into()),
    );
    realm.install_indexed_db(transport.as_ref().map(FetchContext::indexed_storage));
    let mut loader = None;
    if let Some(context) = transport {
        let base = context.document_url().clone();
        loader = Some(WorkerModules {
            context: context.fork(),
            credentials: boot.credentials,
            stop,
        });
        realm.set_module_referrer(base.clone());
        realm.install_fetch(context);
        if let Err(error) = realm.evaluate_builtin(&crate::js::runtime::scripts::WORKER_XHR) {
            // A worker without a working XHR cannot fetch challenge payloads;
            // report it rather than leaving the page waiting forever.
            if std::env::var_os("KAZE_TRACE").is_some() {
                eprintln!("KAZE_WORKER xhr skipped: {}", error.message);
            }
        }
        if let Err(error) = realm.install_worker_location(&base) {
            let error = realm.public_error(error);
            realm.workers.report_errors(vec![error]);
            return;
        }
    }
    let source = String::from_utf8_lossy(&source);
    let result = match &mut loader {
        Some(loader) if boot.module => {
            let base = loader.context.document_url().clone();
            let source = source.trim_start_matches('\u{feff}');
            realm.run_module_script(base, None, Some(source), None, loader)
        }
        None if boot.module => Err(Error::new(
            ErrorKind::Type,
            "module workers need a document loader",
        )),
        _ => realm.evaluate(&source),
    };
    if let Err(error) = result {
        if std::env::var_os("KAZE_TRACE").is_some() {
            eprintln!("KAZE_WORKER script error: {}", error.message);
        }
        realm.workers.report_errors(vec![error]);
        return;
    }
    if std::env::var_os("KAZE_TRACE").is_some() {
        eprintln!("KAZE_WORKER script evaluated");
    }
    let mut trim_at = None;
    while !realm.workers.closed && !stop.load(Ordering::Acquire) {
        let mut worked = false;
        let delay = realm
            .next_timer_delay()
            .unwrap_or(Duration::from_millis(25))
            .min(Duration::from_millis(25));
        match commands.recv_timeout(delay) {
            Ok(message) => {
                worked = true;
                realm.reset_budget();
                let result = (|| {
                    let source = realm.workers.parent_mailbox.clone().unwrap_or_default();
                    let ports = realm.attach_transferred_ports(&message.ports, &source)?;
                    let event = realm.object(ObjectKind::Ordinary)?;
                    let data = realm.unpack(message.packet)?;
                    if realm.trace_enabled {
                        let text = realm.describe(&data);
                        let text: String = text.chars().take(100).collect();
                        eprintln!("KAZE_WORKER_IN ports={} {text}", message.ports.len());
                    }
                    realm.set_property(event, "data".into(), data)?;
                    realm.set_property(event, "ports".into(), ports)?;
                    realm.set_property(event, "type".into(), Value::String("message".into()))?;
                    let global = Value::Object(ObjectId::GLOBAL);
                    let handler = realm.read_property(&global, &"onmessage".into())?;
                    for callback in
                        std::iter::once(handler).chain(realm.workers.message_listeners.clone())
                    {
                        if realm.callable(&callback) {
                            realm.call(callback, global.clone(), vec![Value::Object(event)])?;
                        }
                    }
                    Ok(())
                })();
                if let Err(fault) = result {
                    realm.workers.report_errors(vec![realm.public_error(fault)]);
                }
                let errors = realm.microtask_checkpoint();
                realm.workers.report_errors(errors);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        for _ in 0..8 {
            if !realm.poll_timer() {
                break;
            }
            worked = true;
        }
        while realm.poll_worker_port() {
            worked = true;
        }
        if realm.poll_atomic_waits() {
            let errors = realm.microtask_checkpoint();
            realm.workers.report_errors(errors);
        }
        let (fetched, errors) = realm.poll_fetch();
        realm.workers.report_errors(errors);
        if let Some(loader) = &mut loader {
            while !stop.load(Ordering::Acquire) && realm.run_pending_module_import(loader) {
                worked = true;
            }
        }
        if worked || fetched {
            // A finished computation can leave a much larger arena than the
            // worker needs while it waits for its next message.
            trim_at = realm
                .has_sparse_heap()
                .then(|| std::time::Instant::now() + Duration::from_secs(1));
        } else if trim_at.is_some_and(|at| at <= std::time::Instant::now()) {
            trim_at = None;
            realm.trim_idle_heap();
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            // SAFETY: glibc's thread-safe trim only releases unused allocator pages.
            unsafe {
                libc::malloc_trim(0);
            }
        }
    }
}

impl Realm {
    /// Delivers one message posted to a port in this worker. Worker realms
    /// have no DOM event system, so `onmessage` and the listener list
    /// registered through `addEventListener` are invoked directly.
    fn poll_worker_port(&mut self) -> bool {
        let message = {
            let Ok(mut own) = self.windows.own.lock() else {
                return false;
            };
            own.port_queue.pop_front()
        };
        let Some(message) = message else {
            return false;
        };
        // A queued port message is a new task, independent of the sender
        // and of the preceding script in this realm.
        self.reset_budget();
        self.cap_task_budget();
        let result = (|| {
            let Some(port) = self.message_endpoints.get(&message.endpoint).copied() else {
                return Ok(());
            };
            let source = self.workers.parent_mailbox.clone().unwrap_or_default();
            let ports = self.attach_transferred_ports(&message.ports, &source)?;
            let data = self.unpack(message.data)?;
            if self.trace_enabled {
                let text = self.describe(&data);
                let text: String = text.chars().take(120).collect();
                eprintln!("KAZE_PORT data endpoint={} {text}", message.endpoint);
            }
            let event = self.object(ObjectKind::Ordinary)?;
            self.set_property(event, "data".into(), data)?;
            self.set_property(event, "ports".into(), ports)?;
            self.set_property(event, "type".into(), Value::String("message".into()))?;
            let target = Value::Object(port);
            let handler = self.read_property(&target, &"onmessage".into())?;
            let listeners = self
                .workers
                .port_listeners
                .get(&port)
                .cloned()
                .unwrap_or_default();
            for callback in std::iter::once(handler).chain(listeners) {
                if self.callable(&callback) {
                    self.call(callback, target.clone(), vec![Value::Object(event)])?;
                }
            }
            Ok(())
        })();
        if let Err(fault) = result {
            let error = self.public_error(fault);
            self.workers.report_errors(vec![error]);
        }
        let errors = self.microtask_checkpoint();
        self.workers.report_errors(errors);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminating_a_worker_interrupts_its_running_job() {
        for source in [
            "for (;;) {}",
            "let n = 0; for (;;) { n = (n + 3) % 1000; }",
            "for (;;) { try { for (;;) ({}); } catch {} finally { continue; } }",
        ] {
            let stop = Arc::new(AtomicBool::new(false));
            let limits = crate::js::Limits {
                steps: usize::MAX,
                wall_clock: Some(Duration::from_secs(60)),
                ..Default::default()
            };
            let agent = super::super::binary::atomics::Agent::standalone().worker(stop.clone());
            let mut realm = Realm::new_with_agent(limits, agent);
            let started = std::time::Instant::now();
            let timer = thread::spawn(move || {
                thread::sleep(Duration::from_millis(50));
                stop.store(true, Ordering::Release);
            });
            let error = realm.evaluate(source).unwrap_err();
            timer.join().unwrap();
            assert_eq!(error.message, "worker terminated", "{source}");
            assert!(started.elapsed() < Duration::from_secs(10), "{source}");
        }
    }

    #[test]
    fn worker_jobs_are_not_limited_to_the_page_callback_time() {
        let limits = crate::js::Limits {
            wall_clock: Some(Duration::from_secs(60)),
            ..Default::default()
        };
        let mut realm = Realm::new(limits);
        let long = std::time::Instant::now() + Duration::from_secs(30);
        realm.reset_budget();
        realm.cap_task_budget();
        assert!(realm.deadline.unwrap() < long);
        realm.workers.parent = Some(mpsc::sync_channel(1).0);
        realm.reset_budget();
        realm.cap_task_budget();
        assert!(realm.deadline.unwrap() > long);
    }
}
