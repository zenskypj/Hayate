use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

use super::{
    properties::Attributes,
    symbols::WellKnown,
    Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
};

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_WORKERS: usize = 8;
const QUEUE: usize = 32;
static NEXT_URL: AtomicU64 = AtomicU64::new(1);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Blob,
    File,
    Worker,
    CreateUrl,
    RevokeUrl,
    Post,
    Terminate,
    WorkerPost,
    WorkerClose,
    WorkerListen(bool),
}

#[derive(Debug)]
pub(super) struct Blob {
    pub(super) bytes: Arc<[u8]>,
    pub(super) mime: String,
}

enum Source {
    Blob(Arc<[u8]>),
    Request(crate::browser::fetch::FetchTask),
}
pub(super) enum Packet {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Vec<u16>),
    Buffer(Vec<u8>),
    Point([f64; 4], bool),
    Array(Vec<Packet>),
    Object(Vec<(Vec<u16>, Packet)>),
}

enum Event {
    Message(Packet),
    Error(String),
}

struct Endpoint {
    input: SyncSender<Packet>,
    output: Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Workers {
    urls: HashMap<String, (Arc<[u8]>, String)>,
    blob_bytes: usize,
    attached: HashMap<ObjectId, Endpoint>,
    parent: Option<SyncSender<Event>>,
    closed: bool,
    message_listeners: Vec<Value>,
}

impl Workers {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for &id in self.attached.keys() {
            mark.object(id);
        }
        for listener in &self.message_listeners {
            mark.value(listener);
        }
    }

    pub(super) fn report_errors(&self, errors: Vec<Error>) {
        if let Some(parent) = &self.parent {
            for error in errors {
                let _ = parent.try_send(Event::Error(error.to_string()));
            }
        }
    }
}

fn now_millis() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

impl Realm {
    pub(super) fn install_worker_api(&mut self, target: ObjectId) {
        for (name, method) in [("Blob", Method::Blob), ("Worker", Method::Worker)] {
            let constructor = self.function_builtin(name, 1, Native::Worker(method));
            let prototype = self.builtin(ObjectKind::Ordinary);
            self.link_constructor(constructor, prototype);
            if matches!(method, Method::Blob) {
                self.symbol_property(
                    prototype,
                    self.symbol_key(WellKnown::ToStringTag),
                    Value::String("Blob".into()),
                    Attributes::data(false, false, true),
                );
            }
            if matches!(method, Method::Worker) {
                self.objects[prototype.0].prototype = Some(target);
                self.install_worker_method(prototype, "postMessage", 1, Method::Post);
                self.install_worker_method(prototype, "terminate", 0, Method::Terminate);
            }
            self.define_global(name, constructor);
        }
        if let Value::Object(blob) = self.property(&Value::Object(ObjectId(0)), &"Blob".into()) {
            let blob_prototype = self.property(&Value::Object(blob), &"prototype".into());
            let prototype = self.builtin(ObjectKind::Ordinary);
            if let Value::Object(blob_prototype) = blob_prototype {
                self.objects[prototype.0].prototype = Some(blob_prototype);
            }
            let constructor = self.function_builtin("File", 2, Native::Worker(Method::File));
            self.link_constructor(constructor, prototype);
            self.define_global("File", constructor);
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String("File".into()),
                Attributes::data(false, false, true),
            );
        }
        if let Value::Object(url) = self.property(&Value::Object(ObjectId(0)), &"URL".into()) {
            self.install_worker_method(url, "createObjectURL", 1, Method::CreateUrl);
            self.install_worker_method(url, "revokeObjectURL", 1, Method::RevokeUrl);
        }
    }

    fn install_worker_method(&mut self, target: ObjectId, name: &str, arity: u8, method: Method) {
        let function = self.function_builtin(name, arity, Native::Worker(method));
        self.install_builtin_method(target, name, function);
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
            let blob = self.property(&Value::Object(ObjectId(0)), &"Blob".into());
            let Value::Object(blob) = blob else {
                return Err(Error::new(ErrorKind::Type, "Blob constructor is missing").into());
            };
            let parts = vec![arg(0), arg(2)];
            let created = self.construct_worker_api(blob, Method::Blob, parts)?;
            let Value::Object(id) = created else {
                return Err(Error::new(ErrorKind::Type, "Blob construction failed").into());
            };
            let name = self.as_string(arg(1))?.to_string_lossy();
            self.set_property(id, "name".into(), Value::String(name.as_str().into()))?;
            let last_modified = match arg(2) {
                Value::Object(_) => {
                    let value = self.read_property(&arg(2), &"lastModified".into())?;
                    if value == Value::Undefined {
                        now_millis()
                    } else {
                        self.as_number(value)?
                    }
                }
                _ => now_millis(),
            };
            self.set_property(id, "lastModified".into(), Value::Number(last_modified))?;
            id
        } else if matches!(method, Method::Blob) {
            let parts = arg(0);
            let mut bytes = Vec::new();
            if let Value::Object(_) = parts {
                let length = self.read_property(&parts, &"length".into())?;
                let length = self.as_number(length)?;
                if !length.is_finite() || !(0.0..=4096.0).contains(&length) {
                    return Err(Error::new(ErrorKind::Range, "Too many Blob parts").into());
                }
                for index in 0..length as usize {
                    let part = self.read_property(&parts, &index.to_string().as_str().into())?;
                    let buffer;
                    let value: &[u8] = if let Value::Object(id) = part
                        && let ObjectKind::Blob(blob) = &self.objects[id.0].kind
                    {
                        &blob.bytes
                    } else if let Value::Object(id) = part
                        && let Some(binary) = self.buffer_source(id)
                    {
                        binary
                    } else {
                        buffer = self.as_string(part)?.to_string_lossy().into_bytes();
                        &buffer
                    };
                    if bytes.len().saturating_add(value.len()) > MAX_BYTES {
                        return Err(
                            Error::new(ErrorKind::Range, "Blob exceeds the size limit").into()
                        );
                    }
                    bytes.extend_from_slice(value);
                }
            } else if parts != Value::Undefined {
                return Err(
                    Error::new(ErrorKind::Type, "Blob requires a sequence of parts").into(),
                );
            }
            if self.workers.blob_bytes.saturating_add(bytes.len()) > MAX_BYTES * 4 {
                return Err(Error::new(ErrorKind::Range, "Blob storage is full").into());
            }
            self.workers.blob_bytes += bytes.len();
            let mime = if matches!(arg(1), Value::Object(_)) {
                let mime = self.read_property(&arg(1), &"type".into())?;
                if mime == Value::Undefined {
                    String::new()
                } else {
                    let mime = self.as_string(mime)?.to_string_lossy();
                    if mime.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
                        mime.to_ascii_lowercase()
                    } else {
                        String::new()
                    }
                }
            } else {
                String::new()
            };
            let id = self.object(ObjectKind::Blob(Blob {
                bytes: bytes.into(),
                mime: mime.clone(),
            }))?;
            self.set_property(id, "type".into(), Value::String(mime.as_str().into()))?;
            self.set_property(
                id,
                "size".into(),
                Value::Number(match &self.objects[id.0].kind {
                    ObjectKind::Blob(blob) => blob.bytes.len() as f64,
                    _ => unreachable!(),
                }),
            )?;
            id
        } else {
            let url = self.as_string(arg(0))?.to_string_lossy();
            if let Value::Object(_) = arg(1) {
                let kind = self.read_property(&arg(1), &"type".into())?;
                if kind != Value::Undefined && self.as_string(kind)?.to_string_lossy() != "classic"
                {
                    return Err(
                        Error::new(ErrorKind::Type, "Only classic workers are supported").into(),
                    );
                }
            }
            if self.workers.attached.len() >= MAX_WORKERS {
                return Err(Error::new(ErrorKind::Range, "Too many active workers").into());
            }
            let source = if let Some((bytes, mime)) = self.workers.urls.get(&url) {
                if !mime.is_empty() && !javascript_mime(mime) {
                    return Err(
                        Error::new(ErrorKind::Type, "Invalid worker script media type").into(),
                    );
                }
                Source::Blob(bytes.clone())
            } else {
                Source::Request(
                    self.fetch_worker_script(&url)
                        .map_err(|error| Error::new(ErrorKind::Type, error))?,
                )
            };
            let id = self.object(ObjectKind::Worker)?;
            let (input, commands) = mpsc::sync_channel(QUEUE);
            let (messages, output) = mpsc::sync_channel(QUEUE);
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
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
            let preferences = self.web_preferences.clone();
            let user_agent = self.web_user_agent.clone();
            thread::Builder::new()
                .name("kaze-web-worker".into())
                .spawn(move || {
                    let _permit = permit;
                    run_worker(
                        source,
                        commands,
                        messages,
                        &worker_stop,
                        preferences,
                        &user_agent,
                    );
                })
                .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
            self.workers.attached.insert(
                id,
                Endpoint {
                    input,
                    output,
                    stop,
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
            Method::Blob | Method::File | Method::Worker => {
                return Err(Error::new(ErrorKind::Type, "Constructor requires new").into());
            }
            Method::CreateUrl => {
                let Value::Object(id) = arg(0) else {
                    return Err(Error::new(ErrorKind::Type, "Blob required").into());
                };
                let ObjectKind::Blob(blob) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "Blob required").into());
                };
                if self.workers.urls.len() >= 256 {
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
                    .insert(url.clone(), (blob.bytes.clone(), blob.mime.clone()));
                return Ok(Value::String(url.as_str().into()));
            }
            Method::RevokeUrl => {
                let url = self.as_string(arg(0))?.to_string_lossy();
                self.workers.urls.remove(&url);
            }
            Method::WorkerClose => self.workers.closed = true,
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
            Method::WorkerPost => {
                let packet = self.packet(arg(0), &mut HashSet::new(), &mut 32768, 0)?;
                if let Some(parent) = &self.workers.parent {
                    let _ = parent.try_send(Event::Message(packet));
                }
            }
            Method::Post | Method::Terminate => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "Worker receiver required").into());
                };
                if !matches!(self.objects[id.0].kind, ObjectKind::Worker) {
                    return Err(Error::new(ErrorKind::Type, "Worker receiver required").into());
                }
                if matches!(method, Method::Terminate) {
                    self.workers.attached.remove(&id);
                } else if self.workers.attached.contains_key(&id) {
                    let packet = self.packet(arg(0), &mut HashSet::new(), &mut 32768, 0)?;
                    let _ = self.workers.attached[&id].input.try_send(packet);
                }
            }
        }
        Ok(Value::Undefined)
    }

    pub(super) fn packet(
        &mut self,
        value: Value,
        visiting: &mut HashSet<ObjectId>,
        budget: &mut usize,
        depth: usize,
    ) -> RuntimeResult<Packet> {
        let cost = match &value {
            Value::String(text) => 1 + text.units().len(),
            _ => 1,
        };
        *budget = budget
            .checked_sub(cost)
            .filter(|_| depth <= 32)
            .ok_or_else(|| Error::new(ErrorKind::Range, "Worker message exceeds the size limit"))?;
        Ok(match value {
            Value::Undefined => Packet::Undefined,
            Value::Null => Packet::Null,
            Value::Boolean(value) => Packet::Bool(value),
            Value::Number(value) => Packet::Number(value),
            Value::String(value) => Packet::String(value.units().to_vec()),
            Value::Object(id) if visiting.insert(id) => {
                let packet = match &self.objects[id.0].kind {
                    ObjectKind::Array(length) if *length as usize <= *budget => {
                        let mut array = Vec::new();
                        for index in 0..*length {
                            let value = self.read_property(
                                &Value::Object(id),
                                &index.to_string().as_str().into(),
                            )?;
                            array.push(self.packet(value, visiting, budget, depth + 1)?);
                        }
                        Packet::Array(array)
                    }
                    ObjectKind::Ordinary => {
                        let mut properties = Vec::new();
                        for key in self.own_keys(id, true)? {
                            let Some(name) = key.as_string() else {
                                continue;
                            };
                            *budget = budget.checked_sub(name.units().len()).ok_or_else(|| {
                                Error::new(
                                    ErrorKind::Range,
                                    "Worker message exceeds the size limit",
                                )
                            })?;
                            let value = self.read_property(&Value::Object(id), &key)?;
                            properties.push((
                                name.units().to_vec(),
                                self.packet(value, visiting, budget, depth + 1)?,
                            ));
                        }
                        Packet::Object(properties)
                    }
                    ObjectKind::ArrayBuffer(bytes) if bytes.len() <= *budget => {
                        *budget -= bytes.len();
                        Packet::Buffer(bytes.clone())
                    }
                    ObjectKind::DomPoint(coordinates, mutable) => Packet::Point(*coordinates, *mutable),
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "Unsupported worker message value",
                        )
                        .into());
                    }
                };
                visiting.remove(&id);
                packet
            }
            _ => return Err(Error::new(ErrorKind::Type, "Worker message cannot be cloned").into()),
        })
    }

    pub(super) fn unpack(&mut self, value: Packet) -> RuntimeResult<Value> {
        Ok(match value {
            Packet::Undefined => Value::Undefined,
            Packet::Null => Value::Null,
            Packet::Bool(value) => Value::Boolean(value),
            Packet::Number(value) => Value::Number(value),
            Packet::String(value) => Value::String(JsString::from_units(value)),
            Packet::Buffer(bytes) => Value::Object(self.array_buffer(bytes)?),
            Packet::Point(coordinates, mutable) => self.new_point(coordinates, mutable)?,
            Packet::Array(values) => {
                let values = values
                    .into_iter()
                    .map(|value| self.unpack(value))
                    .collect::<RuntimeResult<Vec<_>>>()?;
                self.array_values(values.into_iter())?
            }
            Packet::Object(values) => {
                let object = self.object(ObjectKind::Ordinary)?;
                for (key, value) in values {
                    let value = self.unpack(value)?;
                    self.create_data_property(object, JsString::from_units(key).into(), value)?;
                }
                Value::Object(object)
            }
        })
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
                Event::Message(packet) => {
                    if let Ok(data) = self.unpack(packet) {
                        self.dispatch_event_with(id, "message", false, None, &[("data", data)]);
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

fn javascript_mime(value: &str) -> bool {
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
    source: Source,
    commands: Receiver<Packet>,
    messages: SyncSender<Event>,
    stop: &AtomicBool,
    preferences: Arc<crate::browser::settings::Settings>,
    user_agent: &str,
) {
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
                    break Arc::from(response.body.unwrap());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => {
                    let _ = messages.try_send(Event::Error("Cannot load worker script".into()));
                    return;
                }
            }
        },
    };
    let mut realm = Realm::new(super::Limits::default());
    realm.install_navigator(user_agent, preferences);
    realm.workers.parent = Some(messages);
    realm.install_timers();
    realm
        .set_property(ObjectId(0), "self".into(), Value::Object(ObjectId(0)))
        .unwrap();
    for (name, arity, method) in [
        ("postMessage", 1, Method::WorkerPost),
        ("close", 0, Method::WorkerClose),
        ("addEventListener", 2, Method::WorkerListen(true)),
        ("removeEventListener", 2, Method::WorkerListen(false)),
    ] {
        let function = realm.function_builtin(name, arity, Native::Worker(method));
        realm.define_global(name, function);
    }
    if let Err(error) = realm.evaluate(&String::from_utf8_lossy(&source)) {
        realm.workers.report_errors(vec![error]);
        return;
    }
    while !realm.workers.closed && !stop.load(Ordering::Acquire) {
        let delay = realm
            .next_timer_delay()
            .unwrap_or(Duration::from_millis(25))
            .min(Duration::from_millis(25));
        match commands.recv_timeout(delay) {
            Ok(packet) => {
                realm.reset_budget();
                let result = (|| {
                    let event = realm.object(ObjectKind::Ordinary)?;
                    let data = realm.unpack(packet)?;
                    realm.set_property(event, "data".into(), data)?;
                    let global = Value::Object(ObjectId(0));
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
        }
    }
}
