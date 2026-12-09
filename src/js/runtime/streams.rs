//! Promise-backed queues for JavaScript-created readable streams.
use std::collections::VecDeque;

use super::{Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    GetReader,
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
    signal: Option<ObjectId>,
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
        for value in [&self.source, &self.pull, &self.cancel] {
            mark.value(value);
        }
        for id in self.reader.into_iter().chain(self.signal) {
            mark.object(id);
        }
    }
}

impl Realm {
    pub(super) fn install_streams(&mut self) {
        let stream = self.builtin(ObjectKind::Ordinary);
        let reader = self.builtin(ObjectKind::Ordinary);
        let controller = self.builtin(ObjectKind::Ordinary);
        let constructor =
            self.function_builtin("ReadableStream", 0, Native::Stream(Method::Constructor));
        self.link_constructor(constructor, stream);
        self.define_global("ReadableStream", constructor);
        for (prototype, methods) in [
            (
                stream,
                &[
                    ("getReader", 0, Method::GetReader),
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
            (controller, "desiredSize", Method::DesiredSize),
        ] {
            let getter = self.function_builtin(name, 0, Native::Stream(method));
            self.literal_accessor(prototype, name.into(), true, Value::Object(getter))
                .expect("intrinsic stream accessor");
        }
        self.stream_prototypes = Some([stream, reader, controller]);
    }

    pub(super) fn construct_stream(
        &mut self,
        source: Value,
        strategy: Value,
    ) -> RuntimeResult<Value> {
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
        let [stream_prototype, _, controller_prototype] = self.stream_prototypes.unwrap();
        let controller = self.object(ObjectKind::Ordinary)?;
        self.objects[controller.0].prototype = Some(controller_prototype);
        let stream = self.object(ObjectKind::Stream(Box::new(Stream {
            status: Status::Open,
            queue: VecDeque::new(),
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
        let mut queue = VecDeque::new();
        if !bytes.is_empty() {
            let value = self.byte_array(bytes)?;
            if let Some(budget) = budget {
                self.retain_fetch_value(&value, budget);
            }
            queue.push_back(value);
        }
        let status = if queue.is_empty() {
            Status::Closed
        } else {
            Status::Closing
        };
        let stream = self.object(ObjectKind::Stream(Box::new(Stream {
            status,
            queue,
            reads: VecDeque::new(),
            reader: None,
            source: Value::Undefined,
            controller: ObjectId(0),
            pull: Value::Undefined,
            cancel: Value::Undefined,
            high_water_mark: 0.0,
            pulling: false,
            pull_again: false,
            disturbed: false,
            signal,
        })))?;
        self.objects[stream.0].prototype = Some(self.stream_prototypes.unwrap()[0]);
        Ok(stream)
    }

    pub(super) fn stream_disturbed(&self, stream: ObjectId) -> bool {
        matches!(&self.objects[stream.0].kind, ObjectKind::Stream(state) if state.disturbed)
    }

    pub(super) fn take_buffered_body(
        &mut self,
        stream: ObjectId,
    ) -> RuntimeResult<super::fetch::BodyBytes> {
        let state = self.stream(stream);
        if state.disturbed || state.reader.is_some() {
            return Err(Error::new(
                ErrorKind::Type,
                "Response body is locked or has been consumed",
            )
            .into());
        }
        state.disturbed = true;
        let signal = state.signal;
        if let Some(reason) = self.abort_reason(signal) {
            self.error_stream(stream, reason.clone())?;
            return Err(Fault::Throw(reason));
        }
        let state = self.stream(stream);
        let mut queue = std::mem::take(&mut state.queue);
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
            || (state.reads.is_empty() && state.queue.len() as f64 >= state.high_water_mark)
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

    fn error_stream(&mut self, stream: ObjectId, reason: Value) -> RuntimeResult<()> {
        let state = self.stream(stream);
        if matches!(state.status, Status::Open | Status::Closing) {
            state.status = Status::Errored(reason.clone());
            state.queue.clear();
            let reads = std::mem::take(&mut state.reads);
            for promise in reads {
                self.settle_host_promise(promise, Err(Fault::Throw(reason.clone())))?;
            }
        }
        Ok(())
    }

    fn close_stream(&mut self, stream: ObjectId) -> RuntimeResult<()> {
        let state = self.stream(stream);
        if state.queue.is_empty() {
            state.status = Status::Closed;
            let reads = std::mem::take(&mut state.reads);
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
                let callback = state.cancel.clone();
                let source = state.source.clone();
                self.close_stream(stream)?;
                if callback == Value::Undefined {
                    Ok(Value::Undefined)
                } else {
                    self.call(callback, source, vec![reason])
                }
            }
        };
        self.settle_host_promise(promise, result)?;
        Ok(Value::Object(promise))
    }

    pub(super) fn stream_native(
        &mut self,
        method: Method,
        receiver: Value,
        value: Value,
    ) -> RuntimeResult<Value> {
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
            return Err(stream_receiver());
        };
        match (&self.objects[id.0].kind, method) {
            (ObjectKind::Stream(_), Method::Locked) => {
                return Ok(Value::Boolean(self.stream(id).reader.is_some()));
            }
            (ObjectKind::Stream(_), Method::GetReader) => {
                if self.stream(id).reader.is_some()
                    || self.stream_option(&value, "mode")? != Value::Undefined
                {
                    return Err(Error::new(ErrorKind::Type, "cannot acquire stream reader").into());
                }
                let reader = self.object(ObjectKind::StreamReader(Some(id)))?;
                self.objects[reader.0].prototype = Some(self.stream_prototypes.unwrap()[1]);
                self.stream(id).reader = Some(reader);
                return Ok(Value::Object(reader));
            }
            (ObjectKind::Stream(state), Method::StreamCancel) if state.reader.is_none() => {
                return self.cancel_stream(id, value);
            }
            (ObjectKind::StreamReader(Some(stream)), Method::Read) => {
                return self.read_stream(*stream);
            }
            (ObjectKind::StreamReader(Some(stream)), Method::ReaderCancel) => {
                return self.cancel_stream(*stream, value);
            }
            (ObjectKind::StreamReader(stream), Method::ReleaseLock) => {
                if let Some(stream) = *stream {
                    let state = self.stream(stream);
                    state.reader = None;
                    let reads = std::mem::take(&mut state.reads);
                    self.objects[id.0].kind = ObjectKind::StreamReader(None);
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
                            _ => Value::Number(state.high_water_mark - state.queue.len() as f64),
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
                            state.queue.push_back(value);
                        }
                        self.pull_stream(stream)?;
                    }
                    _ => return Err(stream_receiver()),
                }
            }
            (_, Method::Read | Method::ReaderCancel | Method::StreamCancel) => {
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
