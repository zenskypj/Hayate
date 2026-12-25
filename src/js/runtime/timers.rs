use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use super::{
    Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    form::FileRead, properties::Attributes, to_u32,
};

const MAX_TIMERS: usize = 256;
// Playback deadlines are internal to the rendering engine, not script timers.
const MAX_PLAYBACK_TASKS: usize = 8192;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Timeout,
    Interval,
    ClearTimeout,
    ClearInterval,
    AnimationFrame,
    CancelAnimationFrame,
    IdleCallback,
    CancelIdleCallback,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum PerformanceMethod {
    IllegalConstructor,
    Mark,
    Measure,
    Entries,
    EntriesByName,
    EntriesByType,
    ClearMarks,
    ClearMeasures,
    ToJson,
}

#[derive(Clone, Copy)]
pub(crate) struct NavigationTiming {
    pub origin: Instant,
    pub fetch_start: Instant,
    pub response_start: Instant,
    pub response_end: Instant,
}

struct PerformanceEntry {
    name: super::JsString,
    entry_type: &'static str,
    start: f64,
    object: ObjectId,
}

#[derive(Clone)]
enum Handler {
    Function(Value, Vec<Value>),
    Source(super::JsString),
    Frame(Value),
}

#[derive(Clone)]
struct Timer {
    due: Instant,
    order: u64,
    nesting: u32,
    delay: i32,
    repeat: bool,
    handler: Handler,
    /// Script that scheduled the callback, for `KAZE_TRACE` diagnostics.
    script: Option<NodeId>,
}

enum HostTask {
    AbortTimeout(ObjectId),
    FileRead(FileRead),
    PerformanceObservers,
}

#[derive(Default)]
pub(super) struct Observation {
    pub(super) types: Vec<String>,
    pub(super) records: Vec<(f64, ObjectId)>,
    pub(super) single_type: bool,
}

#[derive(Default)]
pub(super) struct Timers {
    active: BTreeMap<i32, Timer>,
    host: BTreeMap<(Instant, u64), HostTask>,
    playback: BTreeMap<(Instant, u64), (ObjectId, Option<&'static str>)>,
    next_id: i32,
    order: u64,
    nesting: u32,
    origin: Option<Instant>,
    marks: Vec<PerformanceEntry>,
    pub(super) observers: BTreeMap<ObjectId, Observation>,
    observer_task: bool,
    performance: Option<ObjectId>,
    legacy_timing: Option<ObjectId>,
    live_navigation: bool,
    time_origin: f64,
}

impl Timers {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for timer in self.active.values() {
            match &timer.handler {
                Handler::Function(callback, arguments) => {
                    mark.value(callback);
                    for argument in arguments {
                        mark.value(argument);
                    }
                }
                Handler::Frame(callback) => mark.value(callback),
                Handler::Source(_) => {}
            }
        }
        for &(id, _) in self.playback.values() {
            mark.object(id);
        }
        for task in self.host.values() {
            match task {
                HostTask::AbortTimeout(signal) => mark.object(*signal),
                HostTask::PerformanceObservers => {}
                HostTask::FileRead(read) => {
                    mark.object(read.reader);
                    mark.value(&read.result);
                }
            }
        }
        for id in [self.performance, self.legacy_timing].into_iter().flatten() {
            mark.object(id);
        }
        for (id, observation) in &self.observers {
            mark.object(*id);
            for (_, record) in &observation.records {
                mark.object(*record);
            }
        }
        for entry in &self.marks {
            mark.object(entry.object);
        }
    }

    fn next(&self) -> Option<(i32, &Timer)> {
        self.active
            .iter()
            .min_by_key(|(_, timer)| (timer.due, timer.order))
            .map(|(&id, timer)| (id, timer))
    }

    fn schedule(
        &mut self,
        id: i32,
        handler: Handler,
        delay: i32,
        repeat: bool,
        script: Option<NodeId>,
    ) {
        let minimum = if self.nesting > 5 { 4 } else { 0 };
        let now = Instant::now();
        let due = if matches!(handler, Handler::Frame(_)) {
            let start = self.origin.unwrap_or(now);
            let elapsed = start.elapsed().as_millis() as u64;
            start + Duration::from_millis((elapsed / 16 + 1) * 16)
        } else {
            now + Duration::from_millis(delay.max(minimum) as u64)
        };
        self.order = self.order.wrapping_add(1);
        self.active.insert(
            id,
            Timer {
                due,
                order: self.order,
                nesting: self.nesting.saturating_add(1),
                delay,
                repeat,
                handler,
                script,
            },
        );
    }
}

impl Realm {
    pub(super) fn install_timers(&mut self) {
        self.install_performance();
        for (name, method, arity) in [
            ("setTimeout", Method::Timeout, 1),
            ("setInterval", Method::Interval, 1),
            ("clearTimeout", Method::ClearTimeout, 0),
            ("clearInterval", Method::ClearInterval, 0),
            ("requestAnimationFrame", Method::AnimationFrame, 1),
            ("cancelAnimationFrame", Method::CancelAnimationFrame, 1),
            ("requestIdleCallback", Method::IdleCallback, 1),
            ("cancelIdleCallback", Method::CancelIdleCallback, 1),
        ] {
            let id = self.builtin(ObjectKind::Native(Native::Timer(method)));
            let function = &mut self.objects[id.0];
            function
                .properties
                .insert("name".into(), Value::String(name.into()));
            function
                .properties
                .insert("length".into(), Value::Number(f64::from(arity)));
            for property in ["name", "length"] {
                function
                    .descriptors
                    .insert(property.into(), Attributes::data(false, false, true));
            }
            self.define_global(name, id);
        }
    }

    fn install_performance(&mut self) {
        let start = Instant::now();
        self.timers.origin = Some(start);
        let since_epoch = super::date::epoch_millis().floor();
        self.timers.time_origin = since_epoch;
        let performance = self.builtin(ObjectKind::Performance(start));
        self.brand_platform_object(performance, "Performance");
        self.timers.performance = Some(performance);
        let mut parent = None;
        for name in [
            "PerformanceEntry",
            "PerformanceResourceTiming",
            "PerformanceNavigationTiming",
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let constructor = self.function_builtin(
                name,
                0,
                Native::Performance(PerformanceMethod::IllegalConstructor),
            );
            self.link_constructor(constructor, prototype);
            if let Some((base, base_constructor)) = parent {
                self.objects[prototype.0].prototype = Some(base);
                self.objects[constructor.0].prototype = Some(base_constructor);
            }
            self.symbol_property(
                prototype,
                self.symbol_key(super::symbols::WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            self.define_global(name, constructor);
            parent = Some((prototype, constructor));
        }
        // Navigation timing is always resolvable by name; pages measure against
        // `navigationStart` before creating any marks of their own.
        if let Ok(object) = self.object(ObjectKind::Ordinary) {
            self.objects[object.0].prototype = parent.map(|(prototype, _)| prototype);
            for (key, value) in [
                ("initiatorType", Value::String("navigation".into())),
                ("redirectCount", Value::Number(0.0)),
                ("name", Value::String("navigationStart".into())),
                ("entryType", Value::String("navigation".into())),
                ("type", Value::String("navigate".into())),
                ("activationStart", Value::Number(0.0)),
                ("domInteractive", Value::Number(0.0)),
                ("startTime", Value::Number(0.0)),
                ("duration", Value::Number(0.0)),
            ] {
                self.objects[object.0].properties.insert(key.into(), value);
            }
            self.timers.marks.push(PerformanceEntry {
                name: "navigationStart".into(),
                entry_type: "navigation",
                start: 0.0,
                object,
            });
        }
        let now = self.builtin(ObjectKind::Native(Native::PerformanceNow));
        self.objects[now.0]
            .properties
            .insert("name".into(), Value::String("now".into()));
        self.objects[now.0]
            .properties
            .insert("length".into(), Value::Number(0.0));
        self.install_builtin_method(performance, "now", now);
        for (name, method, arity) in [
            ("mark", PerformanceMethod::Mark, 1),
            ("measure", PerformanceMethod::Measure, 1),
            ("getEntries", PerformanceMethod::Entries, 0),
            ("getEntriesByName", PerformanceMethod::EntriesByName, 1),
            ("getEntriesByType", PerformanceMethod::EntriesByType, 1),
            ("clearMarks", PerformanceMethod::ClearMarks, 0),
            ("clearMeasures", PerformanceMethod::ClearMeasures, 0),
        ] {
            let function = self.function_builtin(name, arity, Native::Performance(method));
            self.install_builtin_method(performance, name, function);
        }
        self.objects[performance.0]
            .properties
            .insert("timeOrigin".into(), Value::Number(since_epoch.floor()));
        self.objects[performance.0]
            .descriptors
            .insert("timeOrigin".into(), Attributes::data(false, true, true));
        let timing = self.builtin(ObjectKind::Ordinary);
        self.timers.legacy_timing = Some(timing);
        self.objects[timing.0]
            .properties
            .insert("navigationStart".into(), Value::Number(since_epoch.floor()));
        self.objects[timing.0].descriptors.insert(
            "navigationStart".into(),
            Attributes::data(false, true, true),
        );
        self.objects[performance.0]
            .properties
            .insert("timing".into(), Value::Object(timing));
        // Navigation Timing Level 1: still read by analytics and telemetry
        // that predates the Level 2 entry types.
        let navigation = self.builtin(ObjectKind::Ordinary);
        for (name, value) in [
            ("type", Value::Number(0.0)),
            ("redirectCount", Value::Number(0.0)),
            ("TYPE_NAVIGATE", Value::Number(0.0)),
            ("TYPE_RELOAD", Value::Number(1.0)),
            ("TYPE_BACK_FORWARD", Value::Number(2.0)),
            ("TYPE_RESERVED", Value::Number(255.0)),
        ] {
            self.objects[navigation.0]
                .properties
                .insert(name.into(), value);
            self.objects[navigation.0]
                .descriptors
                .insert(name.into(), Attributes::data(false, true, true));
        }
        self.objects[performance.0]
            .properties
            .insert("navigation".into(), Value::Object(navigation));
        self.objects[performance.0]
            .descriptors
            .insert("navigation".into(), Attributes::data(false, true, true));
        let memory = self.builtin(ObjectKind::Ordinary);
        for (name, value) in [
            ("jsHeapSizeLimit", Value::Number(2_174_000_000.0)),
            ("totalJSHeapSize", Value::Number(24_000_000.0)),
            ("usedJSHeapSize", Value::Number(12_000_000.0)),
        ] {
            self.objects[memory.0].properties.insert(name.into(), value);
        }
        self.objects[performance.0]
            .properties
            .insert("memory".into(), Value::Object(memory));
        let to_json =
            self.function_builtin("toJSON", 0, Native::Performance(PerformanceMethod::ToJson));
        self.install_builtin_method(performance, "toJSON", to_json);
        self.define_global("performance", performance);
    }

    pub(super) fn start_navigation_timing(&mut self, url: &url::Url, timing: NavigationTiming) {
        self.timers.origin = Some(timing.origin);
        self.timers.live_navigation = true;
        let wall_origin =
            (super::date::epoch_millis() - timing.origin.elapsed().as_secs_f64() * 1000.0).floor();
        self.timers.time_origin = wall_origin;
        if let Some(performance) = self.timers.performance {
            self.objects[performance.0].kind = ObjectKind::Performance(timing.origin);
            self.objects[performance.0]
                .properties
                .insert("timeOrigin".into(), Value::Number(wall_origin));
        }
        if let Some(legacy) = self.timers.legacy_timing {
            self.objects[legacy.0]
                .properties
                .insert("navigationStart".into(), Value::Number(wall_origin));
        }
        if let Some(entry) = self
            .timers
            .marks
            .iter_mut()
            .find(|entry| entry.entry_type == "navigation")
        {
            entry.name = url.as_str().into();
            let object = &mut self.objects[entry.object.0];
            object
                .properties
                .insert("name".into(), Value::String(entry.name.clone()));
            for key in [
                "domInteractive",
                "domContentLoadedEventStart",
                "domContentLoadedEventEnd",
                "domComplete",
                "loadEventStart",
                "loadEventEnd",
            ] {
                object.properties.insert(key.into(), Value::Number(0.0));
            }
        }
        self.navigation_milestone("fetchStart", timing.fetch_start);
        self.navigation_milestone("responseStart", timing.response_start);
        self.navigation_milestone("responseEnd", timing.response_end);
    }

    pub(super) fn navigation_milestone(&mut self, name: &'static str, time: Instant) {
        if !self.timers.live_navigation {
            return;
        }
        let origin = self.timers.origin.unwrap();
        let ms = (time.saturating_duration_since(origin).as_secs_f64() * 1000.0).floor();
        if let Some(entry) = self
            .timers
            .marks
            .iter()
            .find(|entry| entry.entry_type == "navigation")
        {
            let object = &mut self.objects[entry.object.0];
            object.properties.insert(name.into(), Value::Number(ms));
            if name == "loadEventEnd" {
                object
                    .properties
                    .insert("duration".into(), Value::Number(ms));
            }
        }
        if let Some(legacy) = self.timers.legacy_timing {
            self.objects[legacy.0]
                .properties
                .insert(name.into(), Value::Number(self.timers.time_origin + ms));
        }
    }

    pub(super) fn performance_now(&self, receiver: Value) -> RuntimeResult<Value> {
        if let Value::Object(id) = receiver
            && let ObjectKind::Performance(start) = self.objects[id.0].kind
        {
            return Ok(Value::Number(start.elapsed().as_secs_f64() * 1000.0));
        }
        Err(Error::new(ErrorKind::Type, "Invalid Performance receiver").into())
    }

    fn last_mark_time(&self, name: &super::JsString) -> Option<f64> {
        self.timers
            .marks
            .iter()
            .rev()
            .find(|entry| {
                entry.entry_type == "mark" && &entry.name == name
                    || entry.entry_type == "navigation" && name == &"navigationStart".into()
            })
            .map(|entry| entry.start)
    }

    pub(super) fn performance_native(
        &mut self,
        method: PerformanceMethod,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let now = self.performance_now(receiver)?;
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            PerformanceMethod::IllegalConstructor => {
                return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
            }
            PerformanceMethod::Mark => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "mark requires a name").into());
                }
                let name = self.as_string(argument(0))?;
                let options = argument(1);
                let (start, detail) = if options.nullish() {
                    (now, Value::Null)
                } else {
                    if !matches!(options, Value::Object(_)) {
                        return Err(
                            Error::new(ErrorKind::Type, "mark options must be an object").into(),
                        );
                    }
                    let detail = self.read_property(&options, &"detail".into())?;
                    let detail = if detail == Value::Undefined {
                        Value::Null
                    } else {
                        detail
                    };
                    let start = self.read_property(&options, &"startTime".into())?;
                    let start = if start == Value::Undefined {
                        now
                    } else {
                        Value::Number(self.as_number(start)?)
                    };
                    if !matches!(start, Value::Number(number) if number.is_finite() && number >= 0.0)
                    {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "mark start time must be non-negative and finite",
                        )
                        .into());
                    }
                    (start, detail)
                };
                let Value::Number(time) = start else {
                    unreachable!()
                };
                let object = self.object(ObjectKind::Ordinary)?;
                for (key, value) in [
                    ("name", Value::String(name.clone())),
                    ("entryType", Value::String("mark".into())),
                    ("startTime", start),
                    ("duration", Value::Number(0.0)),
                    ("detail", detail),
                ] {
                    self.objects[object.0].properties.insert(key.into(), value);
                    self.objects[object.0]
                        .descriptors
                        .insert(key.into(), Attributes::data(false, true, true));
                }
                self.timers.marks.push(PerformanceEntry {
                    name,
                    entry_type: "mark",
                    start: time,
                    object,
                });
                self.queue_performance_entry("mark", time, object);
                Ok(Value::Object(object))
            }
            PerformanceMethod::Measure => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "measure requires a name").into());
                }
                let name = self.as_string(argument(0))?;
                let Value::Number(now) = now else {
                    unreachable!()
                };
                let options = argument(1);
                let undefined = |value: &Value| matches!(value, Value::Undefined);
                let mut detail = Value::Null;
                let mut start = None;
                let mut end = None;
                let mut duration = None;
                let legacy_start = argument(1);
                let legacy_end = argument(2);
                if matches!(legacy_start, Value::String(_))
                    && matches!(legacy_end, Value::String(_))
                {
                    for (value, slot) in [(legacy_start, &mut start), (legacy_end, &mut end)] {
                        let Value::String(mark) = value else {
                            unreachable!()
                        };
                        *slot = Some(self.last_mark_time(&mark).ok_or_else(|| {
                            Error::new(
                                ErrorKind::Syntax,
                                "measure refers to a mark that does not exist",
                            )
                        })?);
                    }
                } else if let Value::String(mark) = &legacy_start {
                    start = Some(self.last_mark_time(mark).ok_or_else(|| {
                        Error::new(
                            ErrorKind::Syntax,
                            "measure refers to a mark that does not exist",
                        )
                    })?);
                } else if !options.nullish() {
                    if !matches!(options, Value::Object(_)) {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "measure options must be an object",
                        )
                        .into());
                    }
                    let read = self.read_property(&options, &"detail".into())?;
                    if !undefined(&read) {
                        detail = read;
                    }
                    for (key, slot) in [("start", &mut start), ("end", &mut end)] {
                        let value = self.read_property(&options, &key.into())?;
                        if undefined(&value) {
                            continue;
                        }
                        let time = match value {
                            Value::String(mark) => self.last_mark_time(&mark).ok_or_else(|| {
                                Error::new(
                                    ErrorKind::Syntax,
                                    "measure refers to a mark that does not exist",
                                )
                            })?,
                            value => self.as_number(value)?,
                        };
                        if !time.is_finite() || time < 0.0 {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "measure times must be non-negative and finite",
                            )
                            .into());
                        }
                        *slot = Some(time);
                    }
                    let value = self.read_property(&options, &"duration".into())?;
                    if !undefined(&value) {
                        let time = self.as_number(value)?;
                        if !time.is_finite() || time < 0.0 {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "measure duration must be non-negative and finite",
                            )
                            .into());
                        }
                        duration = Some(time);
                    }
                }
                if duration.is_some() && end.is_some() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "measure accepts either an end time or a duration",
                    )
                    .into());
                }
                let start = start.or_else(|| self.last_mark_time(&name)).unwrap_or(0.0);
                let end = end.unwrap_or(now);
                let duration = duration.unwrap_or_else(|| (end - start).max(0.0));
                let object = self.object(ObjectKind::Ordinary)?;
                for (key, value) in [
                    ("name", Value::String(name.clone())),
                    ("entryType", Value::String("measure".into())),
                    ("startTime", Value::Number(start)),
                    ("duration", Value::Number(duration)),
                    ("detail", detail),
                ] {
                    self.objects[object.0].properties.insert(key.into(), value);
                    self.objects[object.0]
                        .descriptors
                        .insert(key.into(), Attributes::data(false, true, true));
                }
                self.timers.marks.push(PerformanceEntry {
                    name,
                    entry_type: "measure",
                    start,
                    object,
                });
                self.queue_performance_entry("measure", start, object);
                Ok(Value::Object(object))
            }
            PerformanceMethod::ToJson => {
                let object = self.object(ObjectKind::Ordinary)?;
                self.objects[object.0]
                    .properties
                    .insert("timeOrigin".into(), Value::Number(self.timers.time_origin));
                Ok(Value::Object(object))
            }
            PerformanceMethod::ClearMarks | PerformanceMethod::ClearMeasures => {
                let kind = if matches!(method, PerformanceMethod::ClearMarks) {
                    "mark"
                } else {
                    "measure"
                };
                let name = (argument(0) != Value::Undefined)
                    .then(|| self.as_string(argument(0)))
                    .transpose()?;
                self.timers.marks.retain(|entry| {
                    entry.entry_type != kind
                        || name.as_ref().is_some_and(|name| name != &entry.name)
                });
                Ok(Value::Undefined)
            }
            method => {
                let name = matches!(method, PerformanceMethod::EntriesByName)
                    .then(|| self.as_string(argument(0)))
                    .transpose()?;
                let entry_type = if matches!(method, PerformanceMethod::EntriesByType) {
                    Some(self.as_string(argument(0))?)
                } else {
                    (argument(1) != Value::Undefined
                        && matches!(method, PerformanceMethod::EntriesByName))
                    .then(|| self.as_string(argument(1)))
                    .transpose()?
                };
                let mut entries = self
                    .timers
                    .marks
                    .iter()
                    .filter(|entry| name.as_ref().is_none_or(|name| name == &entry.name))
                    .filter(|entry| {
                        entry_type
                            .as_ref()
                            .is_none_or(|tag| tag.to_string_lossy() == entry.entry_type)
                    })
                    .map(|entry| (entry.start, entry.object))
                    .collect::<Vec<_>>();
                entries.sort_by(|left, right| left.0.total_cmp(&right.0));
                self.array_values(entries.into_iter().map(|(_, object)| Value::Object(object)))
            }
        }
    }

    pub(super) fn buffered_performance_entries(&self, kind: &str) -> Vec<(f64, ObjectId)> {
        self.timers
            .marks
            .iter()
            .filter(|entry| entry.entry_type == kind)
            .map(|entry| (entry.start, entry.object))
            .collect()
    }

    fn queue_performance_entry(&mut self, kind: &str, start: f64, object: ObjectId) {
        for observer in self.timers.observers.values_mut() {
            if observer.types.iter().any(|entry| entry == kind) && observer.records.len() < 1024 {
                observer.records.push((start, object));
            }
        }
        self.schedule_performance_observers();
    }

    pub(super) fn schedule_performance_observers(&mut self) {
        if !self.timers.observer_task
            && self
                .timers
                .observers
                .values()
                .any(|observer| !observer.records.is_empty())
        {
            self.timers.observer_task = true;
            self.timers.order = self.timers.order.wrapping_add(1);
            self.timers.host.insert(
                (Instant::now(), self.timers.order),
                HostTask::PerformanceObservers,
            );
        }
    }

    fn deliver_performance_observers(&mut self) {
        self.timers.observer_task = false;
        let observers: Vec<_> = self.timers.observers.keys().copied().collect();
        for observer in observers {
            let Some(observation) = self.timers.observers.get_mut(&observer) else {
                continue;
            };
            if observation.records.is_empty() {
                continue;
            }
            let records = std::mem::take(&mut observation.records);
            self.gc_protect(Value::Object(observer));
            for (_, record) in &records {
                self.gc_protect(Value::Object(*record));
            }
            let outcome = self.deliver_performance_observer(observer, records);
            if let Err(fault) = outcome {
                let error = self.public_error(fault);
                if let Some(dom) = &mut self.dom {
                    dom.errors.push(error);
                } else {
                    self.workers.report_errors(vec![error]);
                }
            }
        }
    }

    pub(super) fn timer_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if !receiver.nullish() && receiver != Value::Object(ObjectId::GLOBAL) {
            return Err(Error::new(ErrorKind::Type, "Invalid timer receiver").into());
        }
        let mut arguments = arguments.into_iter();
        if matches!(
            method,
            Method::ClearTimeout
                | Method::ClearInterval
                | Method::CancelAnimationFrame
                | Method::CancelIdleCallback
        ) {
            let id = to_u32(self.as_number(arguments.next().unwrap_or(Value::Undefined))?) as i32;
            if self.timers.active.get(&id).is_some_and(|timer| {
                matches!(timer.handler, Handler::Frame(_))
                    == matches!(method, Method::CancelAnimationFrame)
            }) {
                self.timers.active.remove(&id);
            }
            return Ok(Value::Undefined);
        }
        let callback = arguments
            .next()
            .ok_or_else(|| Error::new(ErrorKind::Type, "Timer requires a handler"))?;
        let frame = matches!(method, Method::AnimationFrame);
        let idle = matches!(method, Method::IdleCallback);
        let source = if self.callable(&callback) {
            None
        } else if frame {
            return Err(
                Error::new(ErrorKind::Type, "animation frame callback must be callable").into(),
            );
        } else {
            self.check_string_compilation()?;
            let source = self.as_string(callback.clone())?;
            self.charge(1 + source.units().len() / 16)?;
            Some(source)
        };
        let delay = if frame {
            0
        } else if idle {
            1
        } else {
            to_u32(self.as_number(arguments.next().unwrap_or(Value::Undefined))?) as i32
        };
        if self.timers.active.len() + self.timers.host.len() >= MAX_TIMERS {
            return Err(Error::new(ErrorKind::Range, "Too many pending timers").into());
        }
        let handler = match source {
            Some(source) => Handler::Source(source),
            None if frame => Handler::Frame(callback),
            None if idle => {
                let deadline = self.object(ObjectKind::Ordinary)?;
                self.set_property(deadline, "didTimeout".into(), Value::Boolean(false))?;
                let remaining =
                    self.function_builtin("timeRemaining", 0, Native::IdleTimeRemaining);
                self.set_property(deadline, "timeRemaining".into(), Value::Object(remaining))?;
                Handler::Function(callback, vec![Value::Object(deadline)])
            }
            None => {
                self.charge(1 + arguments.len())?;
                Handler::Function(callback, arguments.collect())
            }
        };
        let id = loop {
            self.timers.next_id = self.timers.next_id.checked_add(1).unwrap_or(1);
            if !self.timers.active.contains_key(&self.timers.next_id) {
                break self.timers.next_id;
            }
        };
        let script = self.dom.as_ref().and_then(|dom| dom.current_script);
        self.timers.schedule(
            id,
            handler,
            delay,
            matches!(method, Method::Interval),
            script,
        );
        Ok(Value::Number(f64::from(id)))
    }

    pub(super) fn schedule_abort_timeout(
        &mut self,
        signal: ObjectId,
        duration: Duration,
    ) -> RuntimeResult<()> {
        if self.timers.active.len() + self.timers.host.len() >= MAX_TIMERS {
            return Err(Error::new(ErrorKind::Range, "Too many pending timers").into());
        }
        let due = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| Error::new(ErrorKind::Range, "Timeout cannot be represented"))?;
        self.schedule_host_task(due, HostTask::AbortTimeout(signal));
        Ok(())
    }

    pub(super) fn schedule_file_read(&mut self, read: FileRead) -> RuntimeResult<()> {
        if self.timers.active.len() + self.timers.host.len() >= MAX_TIMERS {
            return Err(Error::new(ErrorKind::Range, "Too many pending tasks").into());
        }
        self.reschedule_file_read(read);
        Ok(())
    }

    pub(super) fn reschedule_file_read(&mut self, read: FileRead) {
        self.schedule_host_task(Instant::now(), HostTask::FileRead(read));
    }

    pub(super) fn cancel_file_read(&mut self, reader: ObjectId) {
        self.timers
            .host
            .retain(|_, task| !matches!(task, HostTask::FileRead(read) if read.reader == reader));
    }

    fn schedule_host_task(&mut self, due: Instant, task: HostTask) {
        self.timers.order = self.timers.order.wrapping_add(1);
        self.timers.host.insert((due, self.timers.order), task);
    }

    pub(super) fn schedule_playback(
        &mut self,
        id: ObjectId,
        milliseconds: f64,
        event: Option<&'static str>,
    ) -> RuntimeResult<()> {
        if self.timers.playback.len() >= MAX_PLAYBACK_TASKS {
            return Err(Error::new(ErrorKind::Range, "Too many pending animation tasks").into());
        }
        let due = Duration::try_from_secs_f64(milliseconds / 1000.0)
            .ok()
            .and_then(|delay| Instant::now().checked_add(delay))
            .ok_or_else(|| {
                Error::new(ErrorKind::Range, "Animation deadline cannot be represented")
            })?;
        self.timers.order = self.timers.order.wrapping_add(1);
        self.timers
            .playback
            .insert((due, self.timers.order), (id, event));
        Ok(())
    }

    pub(super) fn next_timer_delay(&self) -> Option<Duration> {
        let js = self.timers.next().map(|(_, timer)| timer.due);
        let host = self.timers.host.first_key_value().map(|((due, _), _)| *due);
        js.into_iter()
            .chain(host)
            .chain(self.timers.playback.first_key_value().map(|(key, _)| key.0))
            .min()
            .map(|due| due.saturating_duration_since(Instant::now()))
    }

    pub(super) fn poll_timer(&mut self) -> bool {
        // Drain due effects in frame-sized batches. Respect the common task
        // order and run promise reactions before the corresponding event.
        let start = Instant::now();
        let mut played = false;
        while let Some((&key, _)) = self.timers.playback.first_key_value() {
            if key.0 > Instant::now()
                || self
                    .timers
                    .next()
                    .is_some_and(|(_, t)| (t.due, t.order) < key)
                || self
                    .timers
                    .host
                    .first_key_value()
                    .is_some_and(|(other, _)| *other < key)
            {
                break;
            }
            let (id, event) = self.timers.playback.remove(&key).unwrap();
            let root = self.gc_root_mark();
            self.gc_protect(Value::Object(id));
            self.reset_budget();
            self.cap_task_budget();
            let mut errors = Vec::new();
            if let Err(fault) = self.run_playback(id, event) {
                errors.push(self.public_error(fault));
            }
            errors.extend(self.microtask_checkpoint());
            self.dom.as_mut().unwrap().errors.extend(errors);
            self.gc_release(root);
            played = true;
            if start.elapsed() >= Duration::from_millis(12) || crate::js::input::pending() {
                break;
            }
        }
        if played {
            return true;
        }
        if let Some((&key, _)) = self.timers.host.first_key_value()
            && key.0 <= Instant::now()
            && self
                .timers
                .next()
                .is_none_or(|(_, timer)| key < (timer.due, timer.order))
        {
            let task = self.timers.host.remove(&key).unwrap();
            let root = self.gc_root_mark();
            self.reset_budget();
            let outcome = match task {
                HostTask::PerformanceObservers => {
                    self.deliver_performance_observers();
                    Ok(())
                }
                HostTask::AbortTimeout(signal) => {
                    self.gc_protect(Value::Object(signal));
                    self.abort_timeout(signal)
                }
                HostTask::FileRead(read) => {
                    self.gc_protect(Value::Object(read.reader));
                    self.gc_protect(read.result.clone());
                    self.run_file_read(read)
                }
            };
            let mut errors = Vec::new();
            if let Err(fault) = outcome {
                errors.push(self.public_error(fault));
            }
            errors.extend(self.microtask_checkpoint());
            if let Some(dom) = &mut self.dom {
                dom.errors.extend(errors);
            } else {
                self.workers.report_errors(errors);
            }
            self.gc_release(root);
            return true;
        }
        let Some((id, timer)) = self.timers.next() else {
            return false;
        };
        if timer.due > Instant::now() {
            return false;
        }
        if matches!(timer.handler, Handler::Frame(_)) {
            // Snapshot handles, not callbacks. A callback can cancel a later
            // one, or request another frame during its microtask checkpoint.
            let now = Instant::now();
            let mut frames: Vec<_> = self
                .timers
                .active
                .iter()
                .filter(|(_, t)| matches!(t.handler, Handler::Frame(_)) && t.due <= now)
                .map(|(&id, t)| (t.order, id))
                .collect();
            frames.sort_unstable();
            for (order, id) in frames {
                if self
                    .timers
                    .active
                    .get(&id)
                    .is_some_and(|t| t.order == order)
                {
                    self.run_timer_callback(id, now);
                }
                // Yield to the host even if many slow callbacks are queued.
                if now.elapsed() >= Duration::from_millis(16) {
                    break;
                }
            }
        } else {
            self.run_timer_callback(id, Instant::now());
        }
        true
    }

    fn run_timer_callback(&mut self, id: i32, now: Instant) {
        let timer = &self.timers.active[&id];
        let (handler, nesting, interval) = (timer.handler.clone(), timer.nesting, timer.repeat);
        let timer_script = timer.script;
        let delay = timer.delay;
        let handler = match handler {
            Handler::Frame(callback) => {
                let time = now.saturating_duration_since(self.timers.origin.unwrap_or(now));
                Handler::Function(callback, vec![Value::Number(time.as_secs_f64() * 1000.0)])
            }
            handler => handler,
        };
        if !interval {
            self.timers.active.remove(&id);
        }
        let root = self.gc_root_mark();
        match &handler {
            Handler::Function(callback, arguments) => {
                self.gc_protect(callback.clone());
                for argument in arguments {
                    self.gc_protect(argument.clone());
                }
            }
            Handler::Frame(callback) => self.gc_protect(callback.clone()),
            Handler::Source(_) => {}
        }
        self.timers.nesting = nesting;
        self.reset_budget();
        self.cap_task_budget();
        let mut errors = Vec::new();
        match &handler {
            Handler::Frame(_) => unreachable!(),
            Handler::Function(callback, arguments) => {
                let result = self.call(
                    callback.clone(),
                    Value::Object(ObjectId::GLOBAL),
                    arguments.clone(),
                );
                let result = if self.dom.is_some() {
                    self.report_page_result(result, None)
                } else {
                    result.map_err(|fault| self.public_error(fault))
                };
                if let Err(error) = result {
                    if error.kind == ErrorKind::Limit {
                        self.discard_microtasks();
                    }
                    errors.push(error);
                }
                errors.extend(self.microtask_checkpoint());
            }
            Handler::Source(source) => {
                let source = source.to_string_lossy();
                let result = self.check_string_compilation().and_then(|()| {
                    self.execute_parsed(&source, || super::parser::parse_once(&source))
                });
                let result = if self.dom.is_some() {
                    self.report_page_result(result, None)
                } else {
                    result.map_err(|fault| self.public_error(fault))
                };
                if let Err(error) = self.complete_evaluation(result) {
                    errors.push(error);
                }
            }
        }
        if errors.iter().any(|error| error.kind == ErrorKind::Limit) {
            if self.trace_enabled {
                let handler = match &handler {
                    Handler::Function(Value::Object(id), _) => {
                        let name = self
                            .read_property(&Value::Object(*id), &"name".into())
                            .ok()
                            .and_then(|value| match value {
                                Value::String(name) => Some(name.to_string_lossy()),
                                _ => None,
                            })
                            .unwrap_or_default();
                        match self.objects[id.0].kind {
                            ObjectKind::Function(ref closure) => {
                                format!("function name={name:?} offset={}", closure.function.offset)
                            }
                            _ => format!("function name={name:?}"),
                        }
                    }
                    Handler::Function(_, _) => "function".into(),
                    Handler::Frame(_) => "frame".into(),
                    Handler::Source(_) => "source".into(),
                };
                let script = timer_script
                    .and_then(|node| self.dom.as_ref().map(|dom| (node, &dom.document)))
                    .map(|(node, document)| {
                        let element = document.node(node);
                        element
                            .attribute("src")
                            .map(|src| src.to_owned())
                            .unwrap_or_else(|| "inline script".into())
                    })
                    .unwrap_or_default();
                eprintln!(
                    "KAZE_LIMIT timer delay={:?} interval={interval} nesting={nesting} script={script} {handler}",
                    delay
                );
            }
            self.timers.active.remove(&id);
        }
        if let Some(dom) = &mut self.dom {
            dom.errors.extend(errors);
        } else {
            self.workers.report_errors(errors);
        }
        if interval && self.timers.active.contains_key(&id) {
            let script = self.dom.as_ref().and_then(|dom| dom.current_script);
            self.timers.schedule(id, handler, delay, true, script);
        }
        self.timers.nesting = 0;
        self.gc_release(root);
    }
}
