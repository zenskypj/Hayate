use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

use crate::audio::{self, Clock, State, Voice};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    binary::{Element, View},
    properties::Attributes,
};

const MAX_SAMPLES: usize = 8_000_000;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Context,
    Resume,
    Suspend,
    Close,
    State,
    CurrentTime,
    SampleRate,
    Destination,
    Latency,
    CreateBuffer,
    CreateSource,
    Decode,
    Channels,
    Length,
    BufferRate,
    Duration,
    ChannelData,
    Connect,
    Disconnect,
    ReadBuffer,
    WriteBuffer,
    Loop,
    SetLoop,
    Start,
    Stop,
    Illegal,
}

#[derive(Debug)]
pub(super) struct Context {
    clock: Arc<Mutex<Clock>>,
    destination: ObjectId,
    sample_rate: u32,
    waiting: Vec<ObjectId>,
}

impl Drop for Context {
    fn drop(&mut self) {
        self.clock.lock().unwrap().change(State::Closed);
    }
}

#[derive(Debug)]
pub(super) struct Buffer {
    channels: Vec<ObjectId>,
    frames: usize,
    rate: u32,
}

#[derive(Debug)]
pub(super) struct Source {
    context: ObjectId,
    destination: Option<ObjectId>,
    buffer: Option<ObjectId>,
    looping: bool,
    voice: Option<Arc<Voice>>,
}

#[derive(Default)]
pub(super) struct Audio {
    context: Option<ObjectId>,
    destination: Option<ObjectId>,
    buffer: Option<ObjectId>,
    source: Option<ObjectId>,
    contexts: Vec<ObjectId>,
    playing: Vec<ObjectId>,
    samples: usize,
    activated: bool,
}

impl Audio {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for id in [self.context, self.destination, self.buffer, self.source]
            .into_iter()
            .flatten()
            .chain(self.contexts.iter().copied())
            .chain(self.playing.iter().copied())
        {
            mark.object(id);
        }
    }
}

impl Context {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.destination);
        for &id in &self.waiting {
            mark.object(id);
        }
    }
}

impl Buffer {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for &id in &self.channels {
            mark.object(id);
        }
    }
}

impl Source {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.context);
        for id in self.destination.into_iter().chain(self.buffer) {
            mark.object(id);
        }
    }
}

impl Realm {
    pub(super) fn install_audio(&mut self, event_target: ObjectId) {
        let context = self.audio_interface("AudioContext", Method::Context, event_target);
        let buffer = self.audio_interface("AudioBuffer", Method::Illegal, event_target);
        let source = self.audio_interface("AudioBufferSourceNode", Method::Illegal, event_target);
        let destination =
            self.audio_interface("AudioDestinationNode", Method::Illegal, event_target);
        self.audio.context = Some(context);
        self.audio.buffer = Some(buffer);
        self.audio.source = Some(source);
        self.audio.destination = Some(destination);
        for (owner, name, arity, method) in [
            (context, "resume", 0, Method::Resume),
            (context, "suspend", 0, Method::Suspend),
            (context, "close", 0, Method::Close),
            (context, "createBuffer", 3, Method::CreateBuffer),
            (context, "decodeAudioData", 1, Method::Decode),
            (context, "createBufferSource", 0, Method::CreateSource),
            (buffer, "getChannelData", 1, Method::ChannelData),
            (source, "connect", 1, Method::Connect),
            (source, "disconnect", 0, Method::Disconnect),
            (source, "start", 0, Method::Start),
            (source, "stop", 0, Method::Stop),
        ] {
            let method = self.function_builtin(name, arity, Native::Audio(method));
            self.install_builtin_method(owner, name, method);
        }
        for (owner, name, read, write) in [
            (context, "state", Method::State, None),
            (context, "currentTime", Method::CurrentTime, None),
            (context, "sampleRate", Method::SampleRate, None),
            (context, "destination", Method::Destination, None),
            (context, "outputLatency", Method::Latency, None),
            (buffer, "numberOfChannels", Method::Channels, None),
            (buffer, "length", Method::Length, None),
            (buffer, "sampleRate", Method::BufferRate, None),
            (buffer, "duration", Method::Duration, None),
            (
                source,
                "buffer",
                Method::ReadBuffer,
                Some(Method::WriteBuffer),
            ),
            (source, "loop", Method::Loop, Some(Method::SetLoop)),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::Audio(read));
            let setter = write.map_or(Value::Undefined, |method| {
                Value::Object(self.function_builtin(
                    &format!("set {name}"),
                    1,
                    Native::Audio(method),
                ))
            });
            self.objects[owner.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(getter), setter),
            );
        }
    }

    fn audio_interface(&mut self, name: &str, method: Method, target: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target);
        let constructor = self.function_builtin(name, 0, Native::Audio(method));
        self.link_constructor(constructor, prototype);
        self.define_global(name, constructor);
        prototype
    }

    pub(super) fn construct_audio(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        if self.audio.contexts.len() >= 8 {
            return Err(Error::new(ErrorKind::Range, "Too many audio contexts").into());
        }
        let mut rate = 44100;
        if let Some(Value::Object(options)) = arguments.first() {
            let sample_rate = self.read_property(&Value::Object(*options), &"sampleRate".into())?;
            if sample_rate != Value::Undefined {
                rate = number(self.as_number(sample_rate)?, 8000, 192000)? as u32;
            }
        }
        let destination = self.object(ObjectKind::AudioDestination)?;
        self.objects[destination.0].prototype = self.audio.destination;
        let mut clock = Clock::default();
        if self.audio.activated {
            clock.change(State::Running);
        }
        let context = self.object(ObjectKind::AudioContext(Box::new(Context {
            clock: Arc::new(Mutex::new(clock)),
            destination,
            sample_rate: rate,
            waiting: Vec::new(),
        })))?;
        self.objects[context.0].prototype = self.audio.context;
        self.audio.contexts.push(context);
        Ok(Value::Object(context))
    }

    pub(super) fn activate_audio(&mut self) {
        if self.audio.activated {
            return;
        }
        self.audio.activated = true;
        for id in self.audio.contexts.clone() {
            let waiting = {
                let ObjectKind::AudioContext(context) = &mut self.objects[id.0].kind else {
                    continue;
                };
                if context.waiting.is_empty() {
                    continue;
                }
                context.clock.lock().unwrap().change(State::Running);
                std::mem::take(&mut context.waiting)
            };
            for promise in waiting {
                let _ = self.settle_host_promise(promise, Ok(Value::Undefined));
            }
        }
    }

    pub(super) fn audio_delay(&self) -> Option<Duration> {
        (!self.audio.playing.is_empty()).then_some(Duration::from_millis(30))
    }

    pub(super) fn poll_audio(&mut self) -> bool {
        let mut ended = Vec::new();
        self.audio.playing.retain(|&id| {
            if let ObjectKind::AudioSource(source) = &self.objects[id.0].kind
                && source
                    .voice
                    .as_ref()
                    .is_some_and(|voice| voice.ended.load(Ordering::Acquire))
            {
                ended.push(id);
                return false;
            }
            true
        });
        for &id in &ended {
            self.reset_budget();
            self.dispatch_event_with(id, "ended", false, None, &[]);
        }
        !ended.is_empty()
    }

    pub(super) fn audio_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(bad_receiver());
        };
        let arg = |index| args.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Context | Method::Illegal => {
                Err(Error::new(ErrorKind::Type, "Illegal constructor call").into())
            }
            Method::State
            | Method::CurrentTime
            | Method::SampleRate
            | Method::Destination
            | Method::Latency => {
                let context = self.audio_context(id)?;
                let clock = context.clock.lock().unwrap();
                Ok(match method {
                    Method::CurrentTime => Value::Number(clock.now()),
                    Method::SampleRate => Value::Number(f64::from(context.sample_rate)),
                    Method::Destination => Value::Object(context.destination),
                    Method::Latency => Value::Number(0.0),
                    _ => Value::String(
                        match clock.state {
                            State::Suspended => "suspended",
                            State::Running => "running",
                            State::Closed => "closed",
                        }
                        .into(),
                    ),
                })
            }
            Method::Resume | Method::Suspend | Method::Close => self.audio_transition(id, method),
            Method::CreateBuffer => {
                self.audio_context(id)?;
                let channels = number(self.as_number(arg(0))?, 1, 8)?;
                let frames = number(self.as_number(arg(1))?, 1, MAX_SAMPLES)?;
                let rate = number(self.as_number(arg(2))?, 8000, 192000)? as u32;
                self.create_audio_buffer(channels, frames, rate, None)
            }
            Method::Decode => {
                self.audio_context(id)?;
                let promise = self.host_promise()?;
                let decoded = match arg(0) {
                    Value::Object(buffer)
                        if matches!(self.objects[buffer.0].kind, ObjectKind::ArrayBuffer(_)) =>
                    {
                        self.buffer_source(buffer).and_then(audio::wav)
                    }
                    _ => None,
                };
                let result = if let Some((channels, rate, samples)) = decoded {
                    let channels = usize::from(channels);
                    self.create_audio_buffer(
                        channels,
                        samples.len() / channels,
                        rate,
                        Some(samples),
                    )
                } else {
                    Err(Error::new(
                        ErrorKind::Type,
                        "Audio data must be a supported PCM or float WAV",
                    )
                    .into())
                };
                self.settle_host_promise(promise, result)?;
                if self.callable(&arg(1)) || self.callable(&arg(2)) {
                    self.register_audio_callbacks(promise, arg(1), arg(2))?;
                }
                Ok(Value::Object(promise))
            }
            Method::CreateSource => {
                self.audio_context(id)?;
                let source = self.object(ObjectKind::AudioSource(Box::new(Source {
                    context: id,
                    destination: None,
                    buffer: None,
                    looping: false,
                    voice: None,
                })))?;
                self.objects[source.0].prototype = self.audio.source;
                Ok(Value::Object(source))
            }
            Method::Channels
            | Method::Length
            | Method::BufferRate
            | Method::Duration
            | Method::ChannelData => {
                let ObjectKind::AudioBuffer(buffer) = &self.objects[id.0].kind else {
                    return Err(bad_receiver());
                };
                if matches!(method, Method::ChannelData) {
                    let channels = buffer.channels.clone();
                    let channel =
                        number(self.as_number(arg(0))?, 0, channels.len().saturating_sub(1))?;
                    return Ok(Value::Object(channels[channel]));
                }
                Ok(Value::Number(match method {
                    Method::Channels => buffer.channels.len() as f64,
                    Method::Length => buffer.frames as f64,
                    Method::BufferRate => f64::from(buffer.rate),
                    _ => buffer.frames as f64 / f64::from(buffer.rate),
                }))
            }
            Method::Start => self.start_audio(id, args),
            _ => self.audio_source_method(id, method, args),
        }
    }

    fn audio_context(&self, id: ObjectId) -> RuntimeResult<&Context> {
        if let ObjectKind::AudioContext(context) = &self.objects[id.0].kind {
            Ok(context)
        } else {
            Err(bad_receiver())
        }
    }

    fn audio_transition(&mut self, id: ObjectId, method: Method) -> RuntimeResult<Value> {
        self.audio_context(id)?;
        let promise = self.host_promise()?;
        let ObjectKind::AudioContext(context) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        let (result, waiting) = {
            let mut clock = context.clock.lock().unwrap();
            if clock.state == State::Closed {
                (
                    Err(Error::new(ErrorKind::Type, "AudioContext is closed").into()),
                    Vec::new(),
                )
            } else {
                let state = match method {
                    Method::Resume if !self.audio.activated => {
                        if context.waiting.len() >= 64 {
                            return Err(Error::new(
                                ErrorKind::Range,
                                "Too many pending audio requests",
                            )
                            .into());
                        }
                        context.waiting.push(promise);
                        return Ok(Value::Object(promise));
                    }
                    Method::Resume => State::Running,
                    Method::Suspend => State::Suspended,
                    _ => State::Closed,
                };
                clock.change(state);
                let waiting = if state == State::Suspended {
                    Vec::new()
                } else {
                    std::mem::take(&mut context.waiting)
                };
                (Ok(Value::Undefined), waiting)
            }
        };
        for pending in waiting {
            let result = if matches!(method, Method::Close) {
                Err(Error::new(ErrorKind::Type, "AudioContext is closed").into())
            } else {
                Ok(Value::Undefined)
            };
            self.settle_host_promise(pending, result)?;
        }
        self.settle_host_promise(promise, result)?;
        Ok(Value::Object(promise))
    }

    fn create_audio_buffer(
        &mut self,
        channels: usize,
        frames: usize,
        rate: u32,
        samples: Option<Vec<f32>>,
    ) -> RuntimeResult<Value> {
        let count = frames.saturating_mul(channels);
        if self.audio.samples.saturating_add(count) > MAX_SAMPLES {
            return Err(Error::new(
                ErrorKind::Range,
                "Audio buffer allocation exceeds the limit",
            )
            .into());
        }
        self.audio.samples += count;
        let mut planes = Vec::with_capacity(channels);
        for channel in 0..channels {
            let mut raw = vec![0; frames * 4];
            if let Some(samples) = &samples {
                for (offset, sample) in raw
                    .chunks_exact_mut(4)
                    .zip(samples[channel..].iter().step_by(channels))
                {
                    offset.copy_from_slice(&sample.to_ne_bytes());
                }
            }
            let buffer = self.array_buffer(raw)?;
            let view = self.byte_view(View {
                tracking: false,
                buffer,
                offset: 0,
                length: frames,
                element: Element::F32,
            })?;
            let Value::Object(view) = view else {
                unreachable!()
            };
            planes.push(view);
        }
        let buffer = self.object(ObjectKind::AudioBuffer(Box::new(Buffer {
            channels: planes,
            frames,
            rate,
        })))?;
        self.objects[buffer.0].prototype = self.audio.buffer;
        Ok(Value::Object(buffer))
    }

    fn register_audio_callbacks(
        &mut self,
        promise: ObjectId,
        fulfilled: Value,
        rejected: Value,
    ) -> RuntimeResult<()> {
        let then = self.read_property(&Value::Object(promise), &"then".into())?;
        self.call(then, Value::Object(promise), vec![fulfilled, rejected])?;
        Ok(())
    }

    fn audio_source_method(
        &mut self,
        id: ObjectId,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = arguments.first().cloned().unwrap_or(Value::Undefined);
        let ObjectKind::AudioSource(source) = &self.objects[id.0].kind else {
            return Err(bad_receiver());
        };
        match method {
            Method::ReadBuffer => return Ok(source.buffer.map_or(Value::Null, Value::Object)),
            Method::Loop => return Ok(Value::Boolean(source.looping)),
            Method::Stop => {
                let Some(voice) = source.voice.clone() else {
                    return Err(Error::new(ErrorKind::Type, "Audio source has not started").into());
                };
                let now = self
                    .audio_context(source.context)?
                    .clock
                    .lock()
                    .unwrap()
                    .now();
                let stop = if arg == Value::Undefined {
                    now
                } else {
                    time(self.as_number(arg)?)?
                };
                *voice.stop_at.lock().unwrap() = Some(stop);
                return Ok(Value::Undefined);
            }
            _ => {}
        }
        let target = if let Value::Object(object) = arg {
            Some(object)
        } else {
            None
        };
        if matches!(method, Method::Connect)
            && target != Some(self.audio_context(source.context)?.destination)
        {
            return Err(
                Error::new(ErrorKind::Type, "Expected this context's audio destination").into(),
            );
        }
        if matches!(method, Method::WriteBuffer)
            && !(arg == Value::Null
                || target.is_some_and(|object| {
                    matches!(self.objects[object.0].kind, ObjectKind::AudioBuffer(_))
                }))
        {
            return Err(Error::new(ErrorKind::Type, "Expected an AudioBuffer").into());
        }
        let ObjectKind::AudioSource(source) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        match method {
            Method::Connect => {
                source.destination = target;
                return Ok(arg);
            }
            Method::Disconnect => source.destination = None,
            Method::WriteBuffer => source.buffer = target,
            Method::SetLoop => source.looping = arg.truthy(),
            _ => return Err(bad_receiver()),
        }
        Ok(Value::Undefined)
    }

    fn start_audio(&mut self, id: ObjectId, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let mut times = Vec::new();
        for argument in arguments.into_iter().take(3) {
            times.push(time(self.as_number(argument)?)?);
        }
        let when = times.first().copied().unwrap_or(0.0);
        let offset = times.get(1).copied().unwrap_or(0.0);
        let duration = times.get(2).copied();
        let ObjectKind::AudioSource(source) = &self.objects[id.0].kind else {
            return Err(bad_receiver());
        };
        if source.voice.is_some() {
            return Err(Error::new(ErrorKind::Type, "Audio source has already started").into());
        }
        let clock = self.audio_context(source.context)?.clock.clone();
        if clock.lock().unwrap().state == State::Closed {
            return Err(Error::new(ErrorKind::Type, "AudioContext is closed").into());
        }
        let voice = Arc::new(Voice::default());
        if let (Some(buffer), Some(_)) = (source.buffer, source.destination)
            && let ObjectKind::AudioBuffer(buffer) = &self.objects[buffer.0].kind
        {
            let rate = buffer.rate;
            let start = ((offset * f64::from(rate)) as usize).min(buffer.frames);
            let frames = duration.map_or(buffer.frames - start, |length| {
                ((length * f64::from(rate)) as usize).min(buffer.frames - start)
            });
            let channels = buffer
                .channels
                .iter()
                .map(|&channel| self.buffer_source(channel).unwrap())
                .collect::<Vec<_>>();
            let mut samples = Vec::with_capacity(frames * channels.len());
            for frame in start..start + frames {
                for channel in &channels {
                    let sample =
                        f32::from_ne_bytes(channel[frame * 4..frame * 4 + 4].try_into().unwrap());
                    samples.push((sample.clamp(-1.0, 1.0) * 32767.0).round() as i16);
                }
            }
            let sound = audio::Sound {
                samples,
                rate,
                channels: channels.len() as u16,
            };
            if !audio::play(
                sound,
                clock,
                voice.clone(),
                when,
                source.looping && duration.is_none(),
            ) {
                return Err(Error::new(ErrorKind::Range, "Too many active audio sources").into());
            }
        } else {
            voice.ended.store(true, Ordering::Release);
        }
        let ObjectKind::AudioSource(source) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        source.voice = Some(voice);
        self.audio.playing.push(id);
        Ok(Value::Undefined)
    }
}

fn bad_receiver() -> super::Fault {
    Error::new(ErrorKind::Type, "Web Audio receiver required").into()
}

fn time(value: f64) -> RuntimeResult<f64> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(Error::new(ErrorKind::Range, "Invalid audio time").into())
    }
}

fn number(value: f64, min: usize, max: usize) -> RuntimeResult<usize> {
    if value.is_finite() && value >= min as f64 && value <= max as f64 {
        Ok(value as usize)
    } else {
        Err(Error::new(ErrorKind::Range, "Invalid audio buffer size or sample rate").into())
    }
}
