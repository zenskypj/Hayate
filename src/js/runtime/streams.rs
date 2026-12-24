//! Promise-backed queues for JavaScript-created readable streams.
mod codec;
pub(super) use codec::Codec;
use std::collections::VecDeque;

use super::{Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    Codec,
    ByobController,
    ReaderConstructor,
    ControllerConstructor,
    GetReader,
    Tee,
    ReaderClosed,
    Locked,
    StreamCancel,
    Read,
    ReaderCancel,
    ReleaseLock,
    DesiredSize,
    Enqueue,
    Close,
    Error,
    SourceReady(ObjectId, bool),
    CancelReady(ObjectId, bool),
}

#[derive(Debug)]
enum Status {
    Open,
    Closing,
    Closed,
    Errored(Value),
}

#[derive(Debug)]
pub(super) struct Stream {
    status: Status,
    queue: VecDeque<Value>,
    queue_sizes: VecDeque<f64>,
    queue_total: f64,
    size: Value,
    reads: VecDeque<ObjectId>,
    reader: Option<ObjectId>,
    source: Value,
    controller: ObjectId,
    pull: Value,
    cancel: Value,
    high_water_mark: f64,
    pulling: bool,
    pull_again: bool,
    disturbed: bool,
    // Only engine-created one-chunk byte streams can transfer their storage
    // directly. Script chunks can be aliased, offset views or non-byte values.
    byte_source: bool,
    buffered_bytes: bool,
    signal: Option<ObjectId>,
}

#[derive(Debug)]
pub(super) struct Reader {
    pub(super) stream: Option<ObjectId>,
    pub(super) closed: ObjectId,
}

impl Stream {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Status::Errored(value) = &self.status {
            mark.value(value);
        }
        for value in &self.queue {
            mark.value(value);
        }
        for &id in &self.reads {
            mark.object(id);
        }
        mark.object(self.controller);
        for value in [&self.source, &self.pull, &self.cancel, &self.size] {
            mark.value(value);
        }
        for id in self.reader.into_iter().chain(self.signal) {
            mark.object(id);
        }
    }
}

impl Realm {
    pub(super) fn install_stream_extras(&mut self) {
        // These Web APIs use AbortController/EventTarget, which are installed
        // together with the document environment. Intrinsic code must
        // not consume a page's configured evaluation or allocation budget.
        let limits = self.limits;
        self.limits = super::Limits::default();
        self.evaluate_builtin(&crate::js::runtime::scripts::STREAMS)
            .expect("the streams standard library installs cleanly");
        let install = self
            .evaluate_builtin(&super::scripts::STREAM_STANDARD)
            .expect("byte streams");
        let codec = self.function_builtin("codec", 1, Native::Stream(Method::Codec));
        let controller =
            self.function_builtin("controllerOf", 1, Native::Stream(Method::ByobController));
        self.call(
            install,
            Value::Undefined,
            vec![Value::Object(codec), Value::Object(controller)],
        )
        .expect("install byte streams");
        self.limits = limits;
        self.reset_budget();
    }

    pub(super) fn install_streams(&mut self) {
        let stream = self.builtin(ObjectKind::Ordinary);
        let reader = self.builtin(ObjectKind::Ordinary);
        let controller = self.builtin(ObjectKind::Ordinary);
        let constructor =
            self.function_builtin("ReadableStream", 0, Native::Stream(Method::Constructor));
        self.link_constructor(constructor, stream);
        self.define_global("ReadableStream", constructor);
        let reader_constructor = self.function_builtin(
            "ReadableStreamDefaultReader",
            1,
            Native::Stream(Method::ReaderConstructor),
        );
        self.link_constructor(reader_constructor, reader);
        self.define_global("ReadableStreamDefaultReader", reader_constructor);
        let controller_constructor = self.function_builtin(
            "ReadableStreamDefaultController",
            0,
            Native::Stream(Method::ControllerConstructor),
        );
        self.link_constructor(controller_constructor, controller);
        self.define_global("ReadableStreamDefaultController", controller_constructor);
        for (prototype, methods) in [
            (
                stream,
                &[
                    ("getReader", 0, Method::GetReader),
                    ("tee", 0, Method::Tee),
                    ("cancel", 0, Method::StreamCancel),
                ][..],
            ),
            (
                reader,
                &[
                    ("read", 0, Method::Read),
                    ("cancel", 0, Method::ReaderCancel),
                    ("releaseLock", 0, Method::ReleaseLock),
                ],
            ),
            (
                controller,
                &[
                    ("enqueue", 1, Method::Enqueue),
                    ("close", 0, Method::Close),
                    ("error", 1, Method::Error),
                ],
            ),
        ] {
            for &(name, length, method) in methods {
                let builtin = self.function_builtin(name, length, Native::Stream(method));
                self.install_builtin_method(prototype, name, builtin);
            }
        }
        for (prototype, name, method) in [
            (stream, "locked", Method::Locked),
            (reader, "closed", Method::ReaderClosed),
            (controller, "desiredSize", Method::DesiredSize),
        ] {
            let getter = self.function_builtin(name, 0, Native::Stream(method));
            self.literal_accessor(prototype, name.into(), true, Value::Object(getter))
                .expect("intrinsic stream accessor");
        }
        self.intrinsics.stream_prototypes = Some([stream, reader, controller]);
    }

    pub(super) fn construct_stream(
        &mut self,
        source: Value,
        strategy: Value,
    ) -> RuntimeResult<Value> {
        if !matches!(source, Value::Undefined | Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "invalid underlying source").into());
        }
        if !matches!(strategy, Value::Undefined | Value::Null | Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "invalid queuing strategy").into());
        }
        let callback = |realm: &mut Self, name: &str| -> RuntimeResult<Value> {
            let value = realm.stream_option(&source, name)?;
            if value == Value::Undefined || realm.callable(&value) {
                Ok(value)
            } else {
                Err(Error::new(ErrorKind::Type, "stream callback must be callable").into())
            }
        };
        let start = callback(self, "start")?;
        let pull = callback(self, "pull")?;
        let cancel = callback(self, "cancel")?;
        let source_type = self.stream_option(&source, "type")?;
        let bytes = source_type == Value::String("bytes".into());
        if source_type != Value::Undefined && !bytes {
            return Err(Error::new(ErrorKind::Range, "unrecognized readable stream type").into());
        }
        let high_water_mark = match self.stream_option(&strategy, "highWaterMark")? {
            Value::Undefined if bytes => 0.0,
            Value::Undefined => 1.0,
            value => self.as_number(value)?,
        };
        if high_water_mark.is_nan() || high_water_mark < 0.0 {
            return Err(Error::new(ErrorKind::Range, "invalid stream highWaterMark").into());
        }
        let size = self.stream_option(&strategy, "size")?;
        if size != Value::Undefined && (bytes || !self.callable(&size)) {
            return Err(Error::new(ErrorKind::Type, "invalid stream size algorithm").into());
        }
        let [stream_prototype, _, controller_prototype] =
            self.intrinsics.stream_prototypes.unwrap();
        let controller = self.object(ObjectKind::Ordinary)?;
        self.objects[controller.0].prototype = Some(controller_prototype);
        let stream = self.object(ObjectKind::Stream(Box::new(Stream {
            status: Status::Open,
            queue: VecDeque::new(),
            queue_sizes: VecDeque::new(),
            queue_total: 0.0,
            size,
            reads: VecDeque::new(),
            reader: None,
            source: source.clone(),
            controller,
            pull,
            cancel,
            high_water_mark,
            pulling: true,
            pull_again: true,
            disturbed: false,
            byte_source: bytes,
            buffered_bytes: false,
            signal: None,
        })))?;
        self.objects[stream.0].prototype = Some(stream_prototype);
        self.objects[controller.0].kind = ObjectKind::StreamController(stream);
        let value = if start == Value::Undefined {
            Value::Undefined
        } else {
            self.call(start, source, vec![Value::Object(controller)])?
        };
        self.wait_for_stream_source(stream, value)?;
        Ok(Value::Object(stream))
    }

    pub(super) fn buffered_stream(
        &mut self,
        bytes: Vec<u8>,
        signal: Option<ObjectId>,
    ) -> RuntimeResult<ObjectId> {
        self.buffered_stream_with_budget(bytes, signal, None)
    }

    pub(super) fn buffered_stream_with_budget(
        &mut self,
        bytes: Vec<u8>,
        signal: Option<ObjectId>,
        budget: Option<super::fetch::BodyLease>,
    ) -> RuntimeResult<ObjectId> {
        let chunk = if bytes.is_empty() {
            None
        } else {
            let value = self.byte_array(bytes)?;
            if let Some(budget) = budget {
                self.retain_fetch_value(&value, budget);
            }
            Some(value)
        };
        let id = self.stream_from_chunk(chunk, signal)?;
        self.stream(id).buffered_bytes = true;
        Ok(id)
    }

    pub(super) fn stream_from_chunk(
        &mut self,
        chunk: Option<Value>,
        signal: Option<ObjectId>,
    ) -> RuntimeResult<ObjectId> {
        let queue: VecDeque<_> = chunk.into_iter().collect();
        let status = if queue.is_empty() {
            Status::Closed
        } else {
            Status::Closing
        };
        let queue_total = queue.len() as f64;
        let queue_sizes = std::iter::repeat_n(1.0, queue.len()).collect();
        let stream = self.object(ObjectKind::Stream(Box::new(Stream {
            status,
            queue,
            queue_sizes,
            queue_total,
            size: Value::Undefined,
            reads: VecDeque::new(),
            reader: None,
            source: Value::Undefined,
            controller: ObjectId::GLOBAL,
            pull: Value::Undefined,
            cancel: Value::Undefined,
            high_water_mark: 0.0,
            pulling: false,
            pull_again: false,
            disturbed: false,
            byte_source: true,
            buffered_bytes: false,
            signal,
        })))?;
        self.objects[stream.0].prototype = Some(self.intrinsics.stream_prototypes.unwrap()[0]);
        Ok(stream)
    }

    pub(super) fn network_stream(&mut self, signal: Option<ObjectId>) -> RuntimeResult<ObjectId> {
        let id = self.stream_from_chunk(None, signal)?;
        self.stream(id).status = Status::Open;
        Ok(id)
    }

    pub(super) fn network_chunk(
        &mut self,
        stream: ObjectId,
        bytes: Vec<u8>,
        lease: super::fetch::BodyLease,
    ) -> RuntimeResult<()> {
        let value = self.byte_array(bytes)?;
        self.retain_fetch_value(&value, lease);
        let state = self.stream(stream);
        if let Some(promise) = state.reads.pop_front() {
            self.settle_stream_read(promise, value, false)
        } else {
            state.queue.push_back(value);
            state.queue_sizes.push_back(1.0);
            state.queue_total += 1.0;
            Ok(())
        }
    }

    pub(super) fn stream_disturbed(&self, stream: ObjectId) -> bool {
        matches!(&self.objects[stream.0].kind, ObjectKind::Stream(state) if state.disturbed)
    }

    pub(super) fn buffered_bytes(&self, id: ObjectId) -> bool {
        matches!(&self.objects[id.0].kind, ObjectKind::Stream(state) if state.buffered_bytes)
    }

    pub(super) fn require_unused_stream(&self, id: ObjectId) -> RuntimeResult<()> {
        match &self.objects[id.0].kind {
            ObjectKind::Stream(state) if !state.disturbed && state.reader.is_none() => Ok(()),
            _ => Err(Error::new(ErrorKind::Type, "Body is locked or has been consumed").into()),
        }
    }

    pub(super) fn tee_stream(&mut self, stream: ObjectId, copy: bool) -> RuntimeResult<Value> {
        let reader =
            self.stream_native(Method::GetReader, Value::Object(stream), Value::Undefined)?;
        let tree = super::scripts::STREAM_TEE.parse()?;
        let [super::Stmt::Function(function)] = tree.as_ref() else {
            unreachable!("expected a stream tee helper");
        };
        let helper = self.function_object(super::Closure {
            function: function.clone(),
            scope: self.intrinsics.scope,
        })?;
        let constructor = self.object(ObjectKind::Native(Native::Stream(Method::Constructor)))?;
        let clone = if copy {
            Value::Object(self.object(ObjectKind::Native(Native::Modern(
                super::modern::Method::StructuredClone,
            )))?)
        } else {
            Value::Undefined
        };
        self.call(
            helper,
            Value::Undefined,
            vec![
                reader,
                Value::Object(constructor),
                Value::Object(self.intrinsics.promise_constructor.unwrap()),
                clone,
            ],
        )
    }

    // Buffered fetch bodies own one private chunk. Give the clone
    // independent storage so cancelling either reader cannot affect the other.
    pub(super) fn clone_buffered_body(&mut self, stream: ObjectId) -> RuntimeResult<ObjectId> {
        self.require_unused_stream(stream)?;
        if !self.buffered_bytes(stream) {
            return Err(stream_receiver());
        }
        let state = self.stream(stream);
        let signal = state.signal;
        let Some(chunk) = state.queue.front().cloned() else {
            return self.buffered_stream(Vec::new(), signal);
        };
        let budget = self
            .fetch_value_budget(&chunk)
            .map(|lease| {
                lease
                    .duplicate()
                    .map(std::sync::Arc::new)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "Fetch memory limit exceeded"))
            })
            .transpose()?;
        let Value::Object(id) = chunk else {
            unreachable!()
        };
        let bytes = self
            .buffer_source(id)
            .ok_or_else(|| Error::new(ErrorKind::Type, "Invalid body chunk"))?
            .to_vec();
        self.charge(1 + bytes.len() / 16_384)?;
        self.buffered_stream_with_budget(bytes, signal, budget)
    }

    pub(super) fn take_buffered_body(
        &mut self,
        stream: ObjectId,
    ) -> RuntimeResult<super::fetch::BodyBytes> {
        self.require_unused_stream(stream)?;
        if !self.buffered_bytes(stream) {
            return Err(Error::new(ErrorKind::Type, "This operation needs a buffered body").into());
        }
        self.stream_native(Method::GetReader, Value::Object(stream), Value::Undefined)?;
        let state = self.stream(stream);
        state.disturbed = true;
        let signal = state.signal;
        if let Some(reason) = self.abort_reason(signal) {
            self.error_stream(stream, reason.clone())?;
            return Err(Fault::Throw(reason));
        }
        let state = self.stream(stream);
        let mut queue = std::mem::take(&mut state.queue);
        state.queue_sizes.clear();
        state.queue_total = 0.0;
        let body = match queue.pop_front() {
            Some(Value::Object(id)) => {
                // Buffered responses own this view until a reader is acquired.
                // Move the body instead of allocating another full-size copy.
                let ObjectKind::TypedArray(view) = self.objects[id.0].kind else {
                    unreachable!()
                };
                let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[view.buffer.0].kind else {
                    unreachable!()
                };
                let bytes = std::mem::take(bytes);
                let budget = self.fetch_bodies.objects.remove(&view.buffer);
                self.fetch_bodies.objects.remove(&id);
                super::fetch::BodyBytes { bytes, budget }
            }
            _ => super::fetch::BodyBytes::default(),
        };
        self.close_stream(stream)?;
        Ok(body)
    }

    fn stream_option(&mut self, value: &Value, name: &str) -> RuntimeResult<Value> {
        if value.nullish() {
            Ok(Value::Undefined)
        } else {
            self.read_property(value, &name.into())
        }
    }

    fn stream(&mut self, id: ObjectId) -> &mut Stream {
        let ObjectKind::Stream(stream) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        stream
    }

    fn wait_for_stream_source(&mut self, stream: ObjectId, value: Value) -> RuntimeResult<()> {
        let fulfilled = self.object(ObjectKind::Native(Native::Stream(Method::SourceReady(
            stream, false,
        ))))?;
        let rejected = self.object(ObjectKind::Native(Native::Stream(Method::SourceReady(
            stream, true,
        ))))?;
        self.react_to_host_value(value, Value::Object(fulfilled), Value::Object(rejected))
    }

    fn pull_stream(&mut self, stream: ObjectId) -> RuntimeResult<()> {
        let state = self.stream(stream);
        if !matches!(state.status, Status::Open)
            || state.pull == Value::Undefined
            || (state.reads.is_empty() && state.queue_total >= state.high_water_mark)
        {
            return Ok(());
        }
        if state.pulling {
            state.pull_again = true;
            return Ok(());
        }
        state.pulling = true;
        let callback = state.pull.clone();
        let source = state.source.clone();
        let controller = state.controller;
        match self.call(callback, source, vec![Value::Object(controller)]) {
            Ok(value) => self.wait_for_stream_source(stream, value),
            Err(fault) => {
                let reason = self.rejection_reason(fault)?;
                self.error_stream(stream, reason)
            }
        }
    }

    pub(super) fn error_stream(&mut self, stream: ObjectId, reason: Value) -> RuntimeResult<()> {
        let state = self.stream(stream);
        if matches!(state.status, Status::Open | Status::Closing) {
            state.status = Status::Errored(reason.clone());
            state.queue.clear();
            state.queue_sizes.clear();
            state.queue_total = 0.0;
            let reads = std::mem::take(&mut state.reads);
            let reader = state.reader;
            if let Some(reader) = reader {
                let ObjectKind::StreamReader(reader) = &self.objects[reader.0].kind else {
                    unreachable!()
                };
                self.settle_host_promise(reader.closed, Err(Fault::Throw(reason.clone())))?;
            }
            for promise in reads {
                self.settle_host_promise(promise, Err(Fault::Throw(reason.clone())))?;
            }
        }
        Ok(())
    }

    pub(super) fn close_stream(&mut self, stream: ObjectId) -> RuntimeResult<()> {
        let state = self.stream(stream);
        if state.queue.is_empty() {
            state.status = Status::Closed;
            let reads = std::mem::take(&mut state.reads);
            let reader = state.reader;
            if let Some(reader) = reader {
                let ObjectKind::StreamReader(reader) = &self.objects[reader.0].kind else {
                    unreachable!()
                };
                self.settle_host_promise(reader.closed, Ok(Value::Undefined))?;
            }
            for promise in reads {
                self.settle_stream_read(promise, Value::Undefined, true)?;
            }
        } else {
            state.status = Status::Closing;
        }
        Ok(())
    }

    fn settle_stream_read(
        &mut self,
        promise: ObjectId,
        value: Value,
        done: bool,
    ) -> RuntimeResult<()> {
        let result = self.iterator_result(value, done);
        self.settle_host_promise(promise, result)
    }

    fn read_stream(&mut self, stream: ObjectId) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let state = self.stream(stream);
        state.disturbed = true;
        let signal = state.signal;
        if let Some(reason) = self.abort_reason(signal) {
            self.error_stream(stream, reason.clone())?;
            self.settle_host_promise(promise, Err(Fault::Throw(reason)))?;
            return Ok(Value::Object(promise));
        }
        let state = self.stream(stream);
        if let Some(value) = state.queue.pop_front() {
            state.queue_total =
                (state.queue_total - state.queue_sizes.pop_front().unwrap_or(0.0)).max(0.0);
            let close = matches!(state.status, Status::Closing) && state.queue.is_empty();
            self.settle_stream_read(promise, value, false)?;
            if close {
                self.close_stream(stream)?;
            } else {
                self.pull_stream(stream)?;
            }
        } else {
            match &state.status {
                Status::Errored(reason) => {
                    let reason = reason.clone();
                    self.settle_host_promise(promise, Err(Fault::Throw(reason)))?;
                }
                Status::Closed => self.settle_stream_read(promise, Value::Undefined, true)?,
                _ => {
                    state.reads.push_back(promise);
                    self.pull_stream(stream)?;
                }
            }
        }
        Ok(Value::Object(promise))
    }

    fn cancel_stream(&mut self, stream: ObjectId, reason: Value) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let state = self.stream(stream);
        state.disturbed = true;
        let result = match &state.status {
            Status::Closed => Ok(Value::Undefined),
            Status::Errored(reason) => Err(Fault::Throw(reason.clone())),
            _ => {
                state.queue.clear();
                state.queue_sizes.clear();
                state.queue_total = 0.0;
                let callback = state.cancel.clone();
                let source = state.source.clone();
                self.close_stream(stream)?;
                self.cancel_network_stream(stream);
                if callback == Value::Undefined {
                    Ok(Value::Undefined)
                } else {
                    self.call(callback, source, vec![reason])
                }
            }
        };
        match result {
            Ok(value) => {
                let fulfilled = self.object(ObjectKind::Native(Native::Stream(
                    Method::CancelReady(promise, false),
                )))?;
                let rejected = self.object(ObjectKind::Native(Native::Stream(
                    Method::CancelReady(promise, true),
                )))?;
                self.react_to_host_value(value, Value::Object(fulfilled), Value::Object(rejected))?;
            }
            Err(fault) => self.settle_host_promise(promise, Err(fault))?,
        }
        Ok(Value::Object(promise))
    }

    pub(super) fn stream_native(
        &mut self,
        method: Method,
        receiver: Value,
        value: Value,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::ByobController) {
            if let Value::Object(id) = value
                && let ObjectKind::Stream(state) = &self.objects[id.0].kind
                && state.byte_source
                && state.controller != ObjectId::GLOBAL
            {
                return Ok(Value::Object(state.controller));
            }
            return Ok(Value::Null);
        }
        if matches!(method, Method::Codec) {
            return self.codec(receiver, value);
        }
        if let Method::CancelReady(promise, rejected) = method {
            self.settle_host_promise(
                promise,
                if rejected {
                    Err(Fault::Throw(value))
                } else {
                    Ok(Value::Undefined)
                },
            )?;
            return Ok(Value::Undefined);
        }
        if let Method::SourceReady(stream, reject) = method {
            let state = self.stream(stream);
            state.pulling = false;
            let again = std::mem::take(&mut state.pull_again);
            if reject {
                self.error_stream(stream, value)?;
            } else if again {
                self.pull_stream(stream)?;
            }
            return Ok(Value::Undefined);
        }
        let Value::Object(id) = receiver else {
            if matches!(
                method,
                Method::Read | Method::ReaderCancel | Method::StreamCancel | Method::ReaderClosed
            ) {
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Err(stream_receiver()))?;
                return Ok(Value::Object(promise));
            }
            return Err(stream_receiver());
        };
        match (&self.objects[id.0].kind, method) {
            (ObjectKind::Stream(_), Method::Tee) => return self.tee_stream(id, false),
            (ObjectKind::Stream(_), Method::Locked) => {
                return Ok(Value::Boolean(self.stream(id).reader.is_some()));
            }
            (ObjectKind::Stream(_), Method::GetReader) => {
                let mode = self.stream_option(&value, "mode")?;
                if self.stream(id).reader.is_some()
                    || (mode != Value::Undefined
                        && !(mode == Value::String("byob".into()) && self.stream(id).byte_source))
                {
                    return Err(Error::new(ErrorKind::Type, "cannot acquire stream reader").into());
                }
                let closed = self.host_promise()?;
                match &self.stream(id).status {
                    Status::Closed => self.settle_host_promise(closed, Ok(Value::Undefined))?,
                    Status::Errored(reason) => {
                        let reason = reason.clone();
                        self.settle_host_promise(closed, Err(Fault::Throw(reason)))?;
                    }
                    _ => {}
                }
                let reader = self.object(ObjectKind::StreamReader(Reader {
                    stream: Some(id),
                    closed,
                }))?;
                self.objects[reader.0].prototype =
                    Some(self.intrinsics.stream_prototypes.unwrap()[1]);
                self.stream(id).reader = Some(reader);
                return Ok(Value::Object(reader));
            }
            (ObjectKind::Stream(state), Method::StreamCancel) if state.reader.is_none() => {
                return self.cancel_stream(id, value);
            }
            (ObjectKind::StreamReader(reader), Method::ReaderClosed) => {
                return Ok(Value::Object(reader.closed));
            }
            (
                ObjectKind::StreamReader(Reader {
                    stream: Some(stream),
                    ..
                }),
                Method::Read,
            ) => {
                return self.read_stream(*stream);
            }
            (
                ObjectKind::StreamReader(Reader {
                    stream: Some(stream),
                    ..
                }),
                Method::ReaderCancel,
            ) => {
                return self.cancel_stream(*stream, value);
            }
            (ObjectKind::StreamReader(reader), Method::ReleaseLock) => {
                if let Some(stream) = reader.stream {
                    let old_closed = reader.closed;
                    let state = self.stream(stream);
                    let pending_closed = matches!(state.status, Status::Open | Status::Closing);
                    state.reader = None;
                    let reads = std::mem::take(&mut state.reads);
                    let closed = if pending_closed {
                        old_closed
                    } else {
                        self.host_promise()?
                    };
                    self.settle_host_promise(closed, Err(stream_receiver()))?;
                    self.objects[id.0].kind = ObjectKind::StreamReader(Reader {
                        stream: None,
                        closed,
                    });
                    for promise in reads {
                        self.settle_host_promise(promise, Err(stream_receiver()))?;
                    }
                }
            }
            (ObjectKind::StreamController(stream), method) => {
                let stream = *stream;
                let state = self.stream(stream);
                match method {
                    Method::DesiredSize => {
                        return Ok(match state.status {
                            Status::Errored(_) => Value::Null,
                            Status::Closed => Value::Number(0.0),
                            _ => Value::Number(state.high_water_mark - state.queue_total),
                        });
                    }
                    Method::Error => self.error_stream(stream, value)?,
                    Method::Close if matches!(state.status, Status::Open) => {
                        self.close_stream(stream)?
                    }
                    Method::Enqueue if matches!(state.status, Status::Open) => {
                        if let Some(promise) = state.reads.pop_front() {
                            self.settle_stream_read(promise, value, false)?;
                        } else {
                            let size_algorithm = state.size.clone();
                            let size = if size_algorithm == Value::Undefined {
                                Ok(1.0)
                            } else {
                                self.call(size_algorithm, Value::Undefined, vec![value.clone()])
                                    .and_then(|size| self.as_number(size))
                            };
                            let size = size.and_then(|size| {
                                if size.is_finite() && size >= 0.0 {
                                    Ok(size)
                                } else {
                                    Err(Error::new(ErrorKind::Range, "invalid chunk size").into())
                                }
                            });
                            let size = match size {
                                Ok(size) => size,
                                Err(fault) => {
                                    let reason = self.rejection_reason(fault)?;
                                    self.error_stream(stream, reason.clone())?;
                                    return Err(Fault::Throw(reason));
                                }
                            };
                            let state = self.stream(stream);
                            // A size callback may synchronously close/error the stream.
                            if !matches!(state.status, Status::Open) {
                                return Err(stream_receiver());
                            }
                            state.queue.push_back(value);
                            state.queue_sizes.push_back(size);
                            state.queue_total += size;
                        }
                        self.pull_stream(stream)?;
                    }
                    _ => return Err(stream_receiver()),
                }
            }
            (
                _,
                Method::Read | Method::ReaderCancel | Method::StreamCancel | Method::ReaderClosed,
            ) => {
                let promise = self.host_promise()?;
                self.settle_host_promise(promise, Err(stream_receiver()))?;
                return Ok(Value::Object(promise));
            }
            _ => return Err(stream_receiver()),
        }
        Ok(Value::Undefined)
    }
}

fn stream_receiver() -> Fault {
    Error::new(ErrorKind::Type, "invalid readable stream receiver or state").into()
}
