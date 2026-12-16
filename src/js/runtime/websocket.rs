//! RFC 6455 WebSocket client.
//!
//! The handshake and frame I/O run on a worker thread so page scripts never
//! block; the realm drains the worker's events from `poll_fetch`, the same
//! pump that finishes `fetch` requests.

use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{Arc, OnceLock, mpsc},
    time::Duration,
};

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown,
};

const CONNECTING: u8 = 0;
const OPEN: u8 = 1;
const CLOSING: u8 = 2;
const CLOSED: u8 = 3;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Send,
    Close,
    ReadyState,
    Url,
    Protocol,
    Extensions,
    BufferedAmount,
    BinaryType(bool),
}

pub(in crate::js::runtime) enum Command {
    Send(u8, Vec<u8>),
    Close(u16, String),
}

pub(in crate::js::runtime) enum Event {
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    Closed(u16, String, bool),
    Failed(String),
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Socket {
    pub ready_state: u8,
    pub url: String,
    pub protocol: String,
    pub extensions: String,
    pub binary_type: String,
    pub outbox: Option<mpsc::Sender<Command>>,
    pub events: Option<mpsc::Receiver<Event>>,
    pub buffered: usize,
}

impl Realm {
    pub(super) fn install_websocket(&mut self, target: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target);
        let constructor = self.websocket_function("WebSocket", 1, Method::Constructor);
        self.link_constructor(constructor, prototype);
        self.define_global("WebSocket", constructor);
        for (name, method) in [("send", Method::Send), ("close", Method::Close)] {
            let function = self.websocket_function(name, 1, method);
            self.install_builtin_method(prototype, name, function);
        }
        for (name, method) in [
            ("readyState", Method::ReadyState),
            ("url", Method::Url),
            ("protocol", Method::Protocol),
            ("extensions", Method::Extensions),
            ("bufferedAmount", Method::BufferedAmount),
        ] {
            let getter = self.websocket_function(&format!("get {name}"), 0, method);
            let mut attributes = Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        for (name, setter) in [("binaryType", true)] {
            let getter =
                self.websocket_function(&format!("get {name}"), 0, Method::BinaryType(false));
            let setter = setter.then(|| {
                Value::Object(self.websocket_function(
                    &format!("set {name}"),
                    1,
                    Method::BinaryType(true),
                ))
            });
            self.define_accessor(prototype, name, Value::Object(getter), setter, false);
        }
        for state in ["CONNECTING", "OPEN", "CLOSING", "CLOSED"] {
            let value = match state {
                "CONNECTING" => 0.0,
                "OPEN" => 1.0,
                "CLOSING" => 2.0,
                _ => 3.0,
            };
            for owner in [constructor, prototype] {
                self.objects[owner.0]
                    .properties
                    .insert(state.into(), Value::Number(value));
                self.objects[owner.0]
                    .descriptors
                    .insert(state.into(), Attributes::data(false, true, true));
            }
        }
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("WebSocket".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        self.websocket_prototype = Some(prototype);
    }

    fn websocket_function(&mut self, name: &str, arity: u8, method: Method) -> ObjectId {
        self.function_builtin(name, arity, Native::WebSocket(method))
    }

    pub(in crate::js::runtime) fn construct_websocket(
        &mut self,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let url = self
            .as_string(arguments.first().cloned().unwrap_or(Value::Undefined))?
            .to_string_lossy();
        let mut protocols = Vec::new();
        if let Some(value) = arguments.get(1) {
            let value = value.clone();
            match value {
                Value::String(text) => protocols.push(text.to_string_lossy()),
                Value::Object(_) => {
                    let length = self.array_like_length(match &value {
                        Value::Object(id) => *id,
                        _ => unreachable!(),
                    })?;
                    for index in 0..length {
                        let item =
                            self.read_property(&value, &index.to_string().as_str().into())?;
                        protocols.push(self.as_string(item)?.to_string_lossy());
                    }
                }
                _ => {}
            }
        }
        let Some(target) = parse_websocket_url(&url) else {
            let exception =
                self.dom_exception("SyntaxError".into(), "invalid WebSocket URL".into())?;
            return Err(Fault::Throw(exception));
        };
        if !valid_protocols(&protocols) {
            let exception = self.dom_exception(
                "SyntaxError".into(),
                "invalid or duplicate WebSocket subprotocol".into(),
            )?;
            return Err(Fault::Throw(exception));
        }
        let (outbox, commands) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::sync_channel(4);
        let thread_target = target.clone();
        let thread_protocols = protocols.clone();
        let origin = self
            .dom
            .as_ref()
            .map(|dom| dom.location.origin().ascii_serialization());
        std::thread::Builder::new()
            .name("hayate-websocket".into())
            .spawn(move || {
                run_socket(
                    thread_target,
                    thread_protocols,
                    origin,
                    commands,
                    event_sender,
                );
            })
            .map_err(|error| {
                Error::new(ErrorKind::Type, format!("cannot start socket: {error}"))
            })?;
        let socket = self.object(ObjectKind::WebSocket(Box::new(Socket {
            ready_state: CONNECTING,
            url: url.to_string(),
            protocol: String::new(),
            extensions: String::new(),
            binary_type: "blob".into(),
            outbox: Some(outbox),
            events: Some(event_receiver),
            buffered: 0,
        })))?;
        if let Value::Object(id) = receiver
            && let Value::Object(prototype) =
                self.read_property(&Value::Object(id), &"prototype".into())?
        {
            self.objects[socket.0].prototype = Some(prototype);
        }
        for name in ["onopen", "onmessage", "onerror", "onclose"] {
            self.objects[socket.0]
                .properties
                .insert(name.into(), Value::Null);
        }
        self.websocket_tasks.push(socket);
        Ok(Value::Object(socket))
    }

    pub(in crate::js::runtime) fn websocket_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = &receiver else {
            return Err(Error::new(ErrorKind::Type, "WebSocket receiver required").into());
        };
        match method {
            Method::Constructor => {
                Err(Error::new(ErrorKind::Type, "WebSocket must be constructed with new").into())
            }
            Method::ReadyState => {
                let ObjectKind::WebSocket(socket) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "WebSocket receiver required").into());
                };
                Ok(Value::Number(f64::from(socket.ready_state)))
            }
            Method::Url | Method::Protocol | Method::Extensions | Method::BufferedAmount => {
                let ObjectKind::WebSocket(socket) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "WebSocket receiver required").into());
                };
                Ok(match method {
                    Method::Url => Value::String(socket.url.as_str().into()),
                    Method::Protocol => Value::String(socket.protocol.as_str().into()),
                    Method::Extensions => Value::String(socket.extensions.as_str().into()),
                    _ => Value::Number(socket.buffered as f64),
                })
            }
            Method::BinaryType(set) => {
                if set {
                    let value = self
                        .as_string(arguments.first().cloned().unwrap_or(Value::Undefined))?
                        .to_string_lossy();
                    if matches!(value.as_str(), "blob" | "arraybuffer") {
                        if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                            socket.binary_type = value;
                        }
                    }
                    Ok(Value::Undefined)
                } else {
                    let ObjectKind::WebSocket(socket) = &self.objects[id.0].kind else {
                        return Err(
                            Error::new(ErrorKind::Type, "WebSocket receiver required").into()
                        );
                    };
                    Ok(Value::String(socket.binary_type.as_str().into()))
                }
            }
            Method::Send => {
                let ready = match &self.objects[id.0].kind {
                    ObjectKind::WebSocket(socket) => socket.ready_state,
                    _ => {
                        return Err(
                            Error::new(ErrorKind::Type, "WebSocket receiver required").into()
                        );
                    }
                };
                if ready != OPEN {
                    let exception = self.dom_exception(
                        "InvalidStateError".into(),
                        "WebSocket is not open".into(),
                    )?;
                    return Err(Fault::Throw(exception));
                }
                let data = arguments.first().cloned().unwrap_or(Value::Undefined);
                let (opcode, payload) = self.websocket_payload(data)?;
                if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                    socket.buffered += payload.len();
                    if let Some(outbox) = &socket.outbox {
                        let _ = outbox.send(Command::Send(opcode, payload));
                    }
                }
                Ok(Value::Undefined)
            }
            Method::Close => {
                let code = arguments.first().cloned().unwrap_or(Value::Undefined);
                let code = if code.nullish() {
                    1000
                } else {
                    let value = self.as_number(code)?;
                    if !(1000.0..=4999.0).contains(&value) {
                        let exception =
                            self.dom_exception("SyntaxError".into(), "invalid close code".into())?;
                        return Err(Fault::Throw(exception));
                    }
                    value as u16
                };
                let reason = match arguments.get(1) {
                    Some(value) if !value.nullish() => {
                        self.as_string(value.clone())?.to_string_lossy()
                    }
                    _ => String::new(),
                };
                if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                    if socket.ready_state == OPEN {
                        socket.ready_state = CLOSING;
                        if let Some(outbox) = &socket.outbox {
                            let _ = outbox.send(Command::Close(code, reason));
                        }
                    }
                }
                Ok(Value::Undefined)
            }
        }
    }

    /// (opcode, payload) for `send`.
    fn websocket_payload(&mut self, data: Value) -> RuntimeResult<(u8, Vec<u8>)> {
        match &data {
            Value::String(text) => Ok((0x1, String::from_utf16_lossy(text.units()).into_bytes())),
            Value::Object(id) => {
                let id = *id;
                if let ObjectKind::Blob(blob) = &self.objects[id.0].kind {
                    let bytes = blob.bytes.to_vec();
                    return Ok((0x2, bytes));
                }
                match self.buffer_source(id) {
                    Some(bytes) => Ok((0x2, bytes.to_vec())),
                    None => {
                        Err(Error::new(ErrorKind::Type, "unsupported WebSocket payload").into())
                    }
                }
            }
            _ => Err(Error::new(ErrorKind::Type, "unsupported WebSocket payload").into()),
        }
    }

    pub(super) fn has_pending_websockets(&self) -> bool {
        self.websocket_tasks.iter().any(|id| {
            matches!(&self.objects[id.0].kind, ObjectKind::WebSocket(socket)
                if socket.events.is_some() && socket.ready_state != CLOSED)
        })
    }

    /// Drains worker events; called from the fetch pump.
    pub(super) fn poll_websockets(&mut self) -> (bool, Vec<Error>) {
        // A callback can open a new socket. Poll those on the next turn.
        let sockets = self.websocket_tasks.clone();
        let mut changed = false;
        let mut errors = Vec::new();
        for id in sockets {
            let root = self.gc_root_mark();
            self.gc_protect(Value::Object(id));
            loop {
                let event = {
                    let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind else {
                        break;
                    };
                    match socket.events.as_ref().map(|events| events.try_recv()) {
                        Some(Ok(event)) => event,
                        Some(Err(mpsc::TryRecvError::Empty)) | None => break,
                        Some(Err(mpsc::TryRecvError::Disconnected)) => {
                            socket.events = None;
                            if socket.ready_state == CLOSED {
                                break;
                            }
                            Event::Failed("WebSocket connection ended".into())
                        }
                    }
                };
                self.reset_budget();
                if let Err(fault) = self.deliver_websocket(id, event) {
                    errors.push(self.public_error(fault));
                }
                errors.extend(self.microtask_checkpoint());
                changed = true;
            }
            self.gc_release(root);
        }
        self.websocket_tasks.retain(|id| {
            matches!(&self.objects[id.0].kind, ObjectKind::WebSocket(socket)
                if socket.events.is_some() && socket.ready_state != CLOSED)
        });
        (changed, errors)
    }

    fn deliver_websocket(&mut self, id: ObjectId, event: Event) -> RuntimeResult<()> {
        match event {
            Event::Open(protocol) => {
                if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                    socket.ready_state = OPEN;
                    socket.protocol = protocol;
                }
                self.fire_event(id, "open", false, None, &[], true);
            }
            Event::Text(text) => {
                self.fire_event(
                    id,
                    "message",
                    false,
                    None,
                    &[
                        ("data", Value::String(text.as_str().into())),
                        ("origin", Value::String("".into())),
                    ],
                    true,
                );
            }
            Event::Binary(bytes) => {
                let binary_type = match &self.objects[id.0].kind {
                    ObjectKind::WebSocket(socket) => socket.binary_type.clone(),
                    _ => "blob".into(),
                };
                let data = if binary_type == "arraybuffer" {
                    let buffer = self.array_buffer(bytes)?;
                    Value::Object(buffer)
                } else {
                    Value::Object(self.create_blob(bytes, String::new())?)
                };
                self.fire_event(
                    id,
                    "message",
                    false,
                    None,
                    &[("data", data), ("origin", Value::String("".into()))],
                    true,
                );
            }
            Event::Closed(code, reason, clean) => {
                if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                    socket.ready_state = CLOSED;
                }
                self.fire_event(
                    id,
                    "close",
                    false,
                    None,
                    &[
                        ("code", Value::Number(f64::from(code))),
                        ("reason", Value::String(reason.as_str().into())),
                        ("wasClean", Value::Boolean(clean)),
                    ],
                    true,
                );
            }
            Event::Failed(message) => {
                if let ObjectKind::WebSocket(socket) = &mut self.objects[id.0].kind {
                    socket.ready_state = CLOSED;
                }
                self.fire_event(
                    id,
                    "error",
                    false,
                    None,
                    &[("message", Value::String(message.as_str().into()))],
                    true,
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Target {
    tls: bool,
    host: String,
    port: u16,
    path: String,
    origin: String,
}

const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

fn valid_protocols(protocols: &[String]) -> bool {
    let mut seen = std::collections::HashSet::new();
    protocols.iter().all(|protocol| {
        !protocol.is_empty()
            && protocol
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^`_|~".contains(&byte))
            && seen.insert(protocol)
    })
}

fn parse_websocket_url(url: &str) -> Option<Target> {
    let parsed = url::Url::parse(url).ok()?;
    let tls = match parsed.scheme() {
        "ws" => false,
        "wss" => true,
        _ => return None,
    };
    let host = parsed.host_str()?.to_string();
    let port = parsed.port_or_known_default()?;
    let mut path = parsed.path().to_string();
    if let Some(query) = parsed.query() {
        path.push('?');
        path.push_str(query);
    }
    Some(Target {
        tls,
        host,
        port,
        path,
        origin: parsed.origin().ascii_serialization(),
    })
}

fn run_socket(
    target: Target,
    protocols: Vec<String>,
    origin: Option<String>,
    commands: mpsc::Receiver<Command>,
    events: mpsc::SyncSender<Event>,
) {
    let result = (|| -> Result<(), String> {
        let stream = TcpStream::connect((target.host.as_str(), target.port))
            .map_err(|error| error.to_string())?;
        stream
            .set_nodelay(true)
            .map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_millis(20)))
            .map_err(|error| error.to_string())?;
        let mut connection: Box<dyn ReadWrite> = if target.tls {
            Box::new(tls_connect(stream, &target.host)?)
        } else {
            Box::new(stream)
        };
        let protocol = handshake(&mut connection, &target, &protocols, origin.as_deref())?;
        events
            .try_send(Event::Open(protocol))
            .map_err(|_| "socket closed".to_string())?;
        let mut buffer = Vec::new();
        let mut pending: Option<(u8, Vec<u8>)> = None;
        let mut close_started = None::<std::time::Instant>;
        loop {
            if close_started.is_some_and(|t| t.elapsed() >= Duration::from_secs(5)) {
                let _ = events.try_send(Event::Closed(1006, String::new(), false));
                return Ok(());
            }
            // Flush queued writes before waiting for input.
            loop {
                let command = match commands.try_recv() {
                    Ok(command) => command,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                };
                if close_started.is_some() {
                    continue;
                }
                match command {
                    Command::Send(opcode, payload) => {
                        write_frame(&mut connection, opcode, &payload)?;
                    }
                    Command::Close(code, reason) => {
                        let mut payload = code.to_be_bytes().to_vec();
                        payload.extend_from_slice(reason.as_bytes());
                        write_frame(&mut connection, 0x8, &payload)?;
                        close_started = Some(std::time::Instant::now());
                    }
                }
            }
            let mut chunk = [0u8; 8192];
            match connection.read(&mut chunk) {
                Ok(0) => {
                    events
                        .try_send(Event::Closed(1006, String::new(), false))
                        .ok();
                    return Ok(());
                }
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            }
            while let Some(frame) = take_frame(&mut buffer)? {
                match frame.opcode {
                    0x1 | 0x2 => {
                        if frame.fin {
                            if frame.opcode == 0x1 {
                                let text = String::from_utf8_lossy(&frame.payload).to_string();
                                events
                                    .try_send(Event::Text(text))
                                    .map_err(|error| error.to_string())?;
                            } else {
                                events
                                    .try_send(Event::Binary(frame.payload))
                                    .map_err(|error| error.to_string())?;
                            }
                        } else {
                            pending = Some((frame.opcode, frame.payload));
                        }
                    }
                    0x0 => {
                        if let Some((opcode, mut payload)) = pending.take() {
                            if frame.payload.len() > MAX_MESSAGE_BYTES - payload.len() {
                                return Err("WebSocket message too large".into());
                            }
                            payload.extend_from_slice(&frame.payload);
                            if frame.fin {
                                if opcode == 0x1 {
                                    let text = String::from_utf8_lossy(&payload).to_string();
                                    events
                                        .try_send(Event::Text(text))
                                        .map_err(|error| error.to_string())?;
                                } else {
                                    events
                                        .try_send(Event::Binary(payload))
                                        .map_err(|error| error.to_string())?;
                                }
                            } else {
                                pending = Some((opcode, payload));
                            }
                        }
                    }
                    0x8 => {
                        if frame.payload.len() == 1 || frame.payload.len() > 125 || !frame.fin {
                            return Err("invalid WebSocket close frame".into());
                        }
                        if close_started.is_none() {
                            write_frame(&mut connection, 0x8, &frame.payload)?;
                        }
                        let code = if frame.payload.len() >= 2 {
                            u16::from_be_bytes([frame.payload[0], frame.payload[1]])
                        } else {
                            1005
                        };
                        let reason = if frame.payload.len() > 2 {
                            String::from_utf8_lossy(&frame.payload[2..]).to_string()
                        } else {
                            String::new()
                        };
                        events.try_send(Event::Closed(code, reason, true)).ok();
                        return Ok(());
                    }
                    0x9 => {
                        write_frame(&mut connection, 0xA, &frame.payload)?;
                    }
                    0xA => {}
                    _ => {}
                }
            }
        }
    })();
    if let Err(message) = result {
        events.try_send(Event::Failed(message)).ok();
    }
}

trait ReadWrite: Read + Write + Send {}
impl<T: Read + Write + Send> ReadWrite for T {}

fn tls_connect(
    stream: TcpStream,
    host: &str,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    });
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| format!("invalid TLS server name {host}"))?;
    let connection =
        rustls::ClientConnection::new(config.clone(), name).map_err(|error| error.to_string())?;
    Ok(rustls::StreamOwned::new(connection, stream))
}

fn handshake(
    stream: &mut Box<dyn ReadWrite>,
    target: &Target,
    protocols: &[String],
    origin: Option<&str>,
) -> Result<String, String> {
    let key = base64(&random_bytes::<16>()?);
    let host = if (target.tls && target.port == 443) || (!target.tls && target.port == 80) {
        target.host.clone()
    } else {
        format!("{}:{}", target.host, target.port)
    };
    let mut request = format!(
        "GET {} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n",
        target.path
    );
    if let Some(origin) = origin {
        request.push_str(&format!("Origin: {origin}\r\n"));
    }
    if !protocols.is_empty() {
        request.push_str(&format!(
            "Sec-WebSocket-Protocol: {}\r\n",
            protocols.join(", ")
        ));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| error.to_string())?;
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !header.ends_with(b"\r\n\r\n") {
        if std::time::Instant::now() >= deadline {
            return Err("WebSocket handshake timed out".into());
        }
        match stream.read(&mut byte) {
            Ok(0) => return Err("connection closed during handshake".into()),
            Ok(_) => header.push(byte[0]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.to_string()),
        }
        if header.len() > 16 * 1024 {
            return Err("handshake response too large".into());
        }
    }
    let text = String::from_utf8_lossy(&header).to_string();
    let mut lines = text.split("\r\n");
    let status = lines.next().unwrap_or_default();
    if !status.contains(" 101") {
        return Err(format!("unexpected handshake status: {status}"));
    }
    let mut accept = None;
    let mut protocol = String::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        match name.as_str() {
            "sec-websocket-accept" => accept = Some(value.to_string()),
            "sec-websocket-protocol" => protocol = value.to_string(),
            _ => {}
        }
    }
    let expected = base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    if accept.as_deref() != Some(expected.as_str()) {
        return Err("invalid Sec-WebSocket-Accept".into());
    }
    Ok(protocol)
}

struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

fn take_frame(buffer: &mut Vec<u8>) -> Result<Option<Frame>, String> {
    if buffer.len() < 2 {
        return Ok(None);
    }
    let fin = buffer[0] & 0x80 != 0;
    let opcode = buffer[0] & 0x0F;
    let masked = buffer[1] & 0x80 != 0;
    let mut length = u64::from(buffer[1] & 0x7F);
    let mut offset = 2;
    if length == 126 {
        if buffer.len() < 4 {
            return Ok(None);
        }
        length = u64::from(u16::from_be_bytes([buffer[2], buffer[3]]));
        offset = 4;
    } else if length == 127 {
        if buffer.len() < 10 {
            return Ok(None);
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&buffer[2..10]);
        length = u64::from_be_bytes(bytes);
        offset = 10;
    }
    if length > MAX_MESSAGE_BYTES as u64 {
        return Err("frame too large".into());
    }
    let mask = if masked {
        if buffer.len() < offset + 4 {
            return Ok(None);
        }
        let mask = [
            buffer[offset],
            buffer[offset + 1],
            buffer[offset + 2],
            buffer[offset + 3],
        ];
        offset += 4;
        Some(mask)
    } else {
        None
    };
    let length = length as usize;
    if buffer.len() < offset + length {
        return Ok(None);
    }
    let mut payload = buffer[offset..offset + length].to_vec();
    if let Some(mask) = mask {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    buffer.drain(..offset + length);
    Ok(Some(Frame {
        fin,
        opcode,
        payload,
    }))
}

fn write_frame(stream: &mut Box<dyn ReadWrite>, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mask = random_bytes::<4>()?;
    let mut header = vec![0x80 | opcode];
    let length = payload.len();
    if length < 126 {
        header.push(0x80 | length as u8);
    } else if length <= u16::MAX as usize {
        header.push(0x80 | 126);
        header.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(length as u64).to_be_bytes());
    }
    header.extend_from_slice(&mask);
    stream
        .write_all(&header)
        .map_err(|error| error.to_string())?;
    let masked = payload
        .iter()
        .enumerate()
        .map(|(index, byte)| byte ^ mask[index % 4])
        .collect::<Vec<_>>();
    stream
        .write_all(&masked)
        .map_err(|error| error.to_string())?;
    stream.flush().map_err(|error| error.to_string())
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; N];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "no randomness".to_string())?;
    Ok(bytes)
}

fn sha1(bytes: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, bytes)
        .as_ref()
        .to_vec()
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_close_is_acknowledged_on_loopback() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut key = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(k) = line.strip_prefix("Sec-WebSocket-Key: ") {
                    key = k.trim().to_owned();
                }
            }
            drop(reader);
            let accept = base64(&sha1(
                format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
            ));
            write!(stream, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").unwrap();
            stream
                .write_all(&[0x88, 5, 3, 232, b'b', b'y', b'e'])
                .unwrap();
            let mut reply = [0; 11];
            stream.read_exact(&mut reply).unwrap();
            assert_eq!(reply[..2], [0x88, 0x85]);
            let payload: Vec<_> = (0..5).map(|i| reply[6 + i] ^ reply[2 + i % 4]).collect();
            assert_eq!(payload, [3, 232, b'b', b'y', b'e']);
        });
        let (_tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::sync_channel(4);
        run_socket(
            parse_websocket_url(&format!("ws://{addr}/")).unwrap(),
            vec![],
            None,
            commands,
            events,
        );
        server.join().unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Open(_))));
        assert!(matches!(rx.try_recv(), Ok(Event::Closed(1000, reason, true)) if reason == "bye"));
    }

    #[test]
    fn subprotocols_require_distinct_http_tokens() {
        assert!(valid_protocols(&["chat.v1".into(), "Chat".into()]));
        assert!(!valid_protocols(&["chat".into(), "chat".into()]));
        for invalid in ["", "chat rooms", "chat,other", "チャット", "\r", "\n"] {
            assert!(!valid_protocols(&[invalid.into()]));
        }
    }
}
