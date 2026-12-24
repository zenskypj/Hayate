use crate::hash::{IndexMap, IndexSet};

use crate::{
    html::{Document, NodeId, NodeKind},
    js::runtime::{properties::Attributes, symbols::WellKnown},
    layout::{LayoutPage, Rect},
};

use super::{Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor(ObjectId),
    IllegalEntryConstructor,
    Observe,
    Unobserve,
    Disconnect,
    TakeRecords,
    Option(usize),
    Entry(usize),
}

#[derive(Clone, Copy, Debug, Default)]
struct Margin {
    value: f64,
    percent: bool,
}

#[derive(Debug)]
struct Observation {
    previous: Option<(usize, bool, bool)>,
    last_sample: f64,
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Observer {
    callback: Value,
    root: Option<NodeId>,
    root_margin: [Margin; 4],
    scroll_margin: [Margin; 4],
    thresholds: Vec<f64>,
    threshold_array: Value,
    delay: f64,
    track_visibility: bool,
    targets: IndexMap<NodeId, Observation>,
    records: Vec<Entry>,
}

impl Observer {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.value(&self.callback);
        mark.value(&self.threshold_array);
    }
}

#[derive(Debug)]
struct Entry {
    target: NodeId,
    time: f64,
    bounds: Rect,
    target_rect: Rect,
    intersection: Option<Rect>,
    intersecting: bool,
    ratio: f64,
    visible: bool,
}

pub(super) struct Interfaces {
    entry: ObjectId,
    pub(super) active: IndexSet<ObjectId>,
    pending: IndexSet<ObjectId>,
    pub(super) next_sample: Option<std::time::Instant>,
}

impl Interfaces {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.object(self.entry);
        for &id in self.active.iter().chain(self.pending.iter()) {
            mark.object(id);
        }
    }
}

impl Realm {
    pub(super) fn install_intersection_observers(&mut self) -> Interfaces {
        let observer = self.builtin(ObjectKind::Ordinary);
        let entry = self.builtin(ObjectKind::Ordinary);
        for (name, prototype, length, method) in [
            (
                "IntersectionObserver",
                observer,
                1,
                Method::Constructor(observer),
            ),
            (
                "IntersectionObserverEntry",
                entry,
                1,
                Method::IllegalEntryConstructor,
            ),
        ] {
            let constructor =
                self.function_builtin(name, length, Native::IntersectionObserver(method));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
        }
        for (name, length, method) in [
            ("observe", 1, Method::Observe),
            ("unobserve", 1, Method::Unobserve),
            ("disconnect", 0, Method::Disconnect),
            ("takeRecords", 0, Method::TakeRecords),
        ] {
            let function =
                self.function_builtin(name, length, Native::IntersectionObserver(method));
            self.install_builtin_method(observer, name, function);
        }
        for (prototype, fields, get) in [
            (
                observer,
                &[
                    "root",
                    "rootMargin",
                    "scrollMargin",
                    "thresholds",
                    "delay",
                    "trackVisibility",
                ][..],
                Method::Option as fn(usize) -> Method,
            ),
            (
                entry,
                &[
                    "target",
                    "time",
                    "rootBounds",
                    "boundingClientRect",
                    "intersectionRect",
                    "isIntersecting",
                    "intersectionRatio",
                    "isVisible",
                ][..],
                Method::Entry,
            ),
        ] {
            for (index, name) in fields.iter().enumerate() {
                let getter = self.function_builtin(
                    &format!("get {name}"),
                    0,
                    Native::IntersectionObserver(get(index)),
                );
                self.objects[prototype.0].descriptors.insert(
                    (*name).into(),
                    Attributes::accessor(Value::Object(getter), Value::Undefined),
                );
            }
        }
        Interfaces {
            entry,
            active: IndexSet::default(),
            pending: IndexSet::default(),
            next_sample: None,
        }
    }

    pub(in crate::js::runtime) fn construct_intersection_observer(
        &mut self,
        prototype: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let callback = arguments.first().cloned().unwrap_or(Value::Undefined);
        if !self.callable(&callback) {
            return Err(Error::new(
                ErrorKind::Type,
                "IntersectionObserver callback must be callable",
            )
            .into());
        }
        let options = arguments.get(1).cloned().unwrap_or(Value::Undefined);
        if !options.nullish() && !matches!(options, Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                "IntersectionObserver options must be an object",
            )
            .into());
        }
        let member = |realm: &mut Self, name: &str| {
            if options.nullish() {
                Ok(Value::Undefined)
            } else {
                realm.read_property(&options, &name.into())
            }
        };
        let delay = member(self, "delay")?;
        let delay = if delay == Value::Undefined {
            0.0
        } else {
            f64::from(super::super::to_u32(self.as_number(delay)?) as i32)
        };
        let root = member(self, "root")?;
        let root = if root.nullish() {
            None
        } else {
            let id = self.node_id(&root)?;
            let kind = &self.dom.as_ref().unwrap().document.node(id).kind;
            if !matches!(kind, NodeKind::Element { .. } | NodeKind::Document) {
                return Err(Error::new(
                    ErrorKind::Type,
                    "IntersectionObserver root must be an Element or Document",
                )
                .into());
            }
            Some(id)
        };
        let root_margin = member(self, "rootMargin")?;
        let root_margin = self.intersection_margin(root_margin)?;
        let scroll_margin = member(self, "scrollMargin")?;
        let scroll_margin = self.intersection_margin(scroll_margin)?;
        let threshold = member(self, "threshold")?;
        let mut thresholds = Vec::new();
        if matches!(threshold, Value::Object(_)) {
            let mut items = self.iterate(threshold)?;
            while let Some(value) = items.next(self)? {
                self.allocate()?;
                thresholds.push(self.as_number(value)?);
            }
        } else if threshold != Value::Undefined {
            thresholds.push(self.as_number(threshold)?);
        }
        if thresholds.iter().any(|value| !value.is_finite()) {
            return Err(Error::new(
                ErrorKind::Type,
                "IntersectionObserver thresholds must be finite",
            )
            .into());
        }
        if thresholds.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return Err(Error::new(
                ErrorKind::Range,
                "IntersectionObserver thresholds must be within [0, 1]",
            )
            .into());
        }
        if thresholds.is_empty() {
            thresholds.push(0.0);
        }
        thresholds.sort_by(f64::total_cmp);
        let track_visibility = member(self, "trackVisibility")?.truthy();
        let delay = delay.max(if track_visibility { 100.0 } else { 0.0 });
        let array = self.array_values(thresholds.iter().copied().map(Value::Number))?;
        let threshold_array =
            self.set_integrity(array, super::super::properties::Method::Freeze)?;
        let id = self.object(ObjectKind::IntersectionObserver(Box::new(Observer {
            callback,
            root,
            root_margin,
            scroll_margin,
            thresholds,
            threshold_array,
            delay,
            track_visibility,
            targets: IndexMap::default(),
            records: Vec::new(),
        })))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    fn intersection_margin(&mut self, value: Value) -> RuntimeResult<[Margin; 4]> {
        if value == Value::Undefined {
            return Ok([Margin::default(); 4]);
        }
        let text = self
            .as_string(value)?
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut margins = Vec::new();
        for part in text.split_ascii_whitespace().take(5) {
            let margin = part
                .strip_suffix('%')
                .map(|value| (value, true))
                .or_else(|| part.strip_suffix("px").map(|value| (value, false)));
            let parsed = margin.and_then(|(value, percent)| {
                let value: f64 = value.parse().ok()?;
                value.is_finite().then_some(Margin {
                    value: value.clamp(-1.0e9, 1.0e9),
                    percent,
                })
            });
            let Some(value) = parsed else {
                return Err(Fault::Throw(self.dom_exception(
                    "SyntaxError".into(),
                    "Invalid intersection margin".into(),
                )?));
            };
            margins.push(value);
        }
        Ok(match margins.as_slice() {
            [] => [Margin::default(); 4],
            [a] => [*a; 4],
            [a, b] => [*a, *b, *a, *b],
            [a, b, c] => [*a, *b, *c, *b],
            [a, b, c, d] => [*a, *b, *c, *d],
            _ => {
                return Err(Fault::Throw(self.dom_exception(
                    "SyntaxError".into(),
                    "Invalid intersection margin".into(),
                )?));
            }
        })
    }

    pub(in crate::js::runtime) fn intersection_observer_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(
            method,
            Method::Constructor(_) | Method::IllegalEntryConstructor
        ) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let Value::Object(id) = receiver else {
            return Err(receiver_error().into());
        };
        if let Method::Entry(field) = method {
            let ObjectKind::IntersectionEntry(fields) = &self.objects[id.0].kind else {
                return Err(receiver_error().into());
            };
            return Ok(fields[field].clone());
        }
        let ObjectKind::IntersectionObserver(observer) = &mut self.objects[id.0].kind else {
            return Err(receiver_error().into());
        };
        match method {
            Method::Option(0) => {
                let root = observer.root;
                return self.dom_value(root);
            }
            Method::Option(field) => {
                return Ok(match field {
                    1 => margin_string(observer.root_margin),
                    2 => margin_string(observer.scroll_margin),
                    3 => observer.threshold_array.clone(),
                    4 => Value::Number(observer.delay),
                    _ => Value::Boolean(observer.track_visibility),
                });
            }
            Method::Disconnect => {
                observer.targets.clear();
                let state = &mut self.dom.as_mut().unwrap().intersection_observers;
                state.active.shift_remove(&id);
                if state.active.is_empty() {
                    state.next_sample = None;
                }
            }
            Method::TakeRecords => return self.take_intersection_records(id),
            Method::Observe | Method::Unobserve => {
                let target = self.node_id(arguments.first().unwrap_or(&Value::Undefined))?;
                if !matches!(
                    self.dom.as_ref().unwrap().document.node(target).kind,
                    NodeKind::Element { .. }
                ) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "IntersectionObserver target must be an Element",
                    )
                    .into());
                }
                let ObjectKind::IntersectionObserver(observer) = &mut self.objects[id.0].kind
                else {
                    unreachable!()
                };
                let state = &mut self.dom.as_mut().unwrap().intersection_observers;
                if matches!(method, Method::Observe) {
                    if !observer.targets.contains_key(&target) {
                        if observer.targets.len() >= 65_536 {
                            return Err(Error::new(
                                ErrorKind::Limit,
                                "IntersectionObserver target limit exceeded",
                            )
                            .into());
                        }
                        observer.targets.insert(
                            target,
                            Observation {
                                previous: None,
                                last_sample: f64::NEG_INFINITY,
                            },
                        );
                        state.next_sample = Some(std::time::Instant::now());
                    }
                    state.active.insert(id);
                } else {
                    observer.targets.shift_remove(&target);
                    if observer.targets.is_empty() {
                        state.active.shift_remove(&id);
                        if state.active.is_empty() {
                            state.next_sample = None;
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
        Ok(Value::Undefined)
    }

    fn take_intersection_records(&mut self, id: ObjectId) -> RuntimeResult<Value> {
        self.dom
            .as_mut()
            .unwrap()
            .intersection_observers
            .pending
            .shift_remove(&id);
        let ObjectKind::IntersectionObserver(observer) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        let records = std::mem::take(&mut observer.records);
        let mut entries = Vec::with_capacity(records.len());
        for record in records {
            let target = self.dom_value(Some(record.target))?;
            let fields = [
                target,
                Value::Number(record.time),
                self.layout_rect_value(record.bounds, true)?,
                self.layout_rect_value(record.target_rect, true)?,
                self.layout_rect_value(record.intersection.unwrap_or_default(), true)?,
                Value::Boolean(record.intersecting),
                Value::Number(record.ratio),
                Value::Boolean(record.visible),
            ];
            let entry = self.object(ObjectKind::IntersectionEntry(Box::new(fields)))?;
            self.objects[entry.0].prototype =
                Some(self.dom.as_ref().unwrap().intersection_observers.entry);
            entries.push(Value::Object(entry));
        }
        self.array_values(entries.into_iter())
    }

    pub(super) fn pending_intersection_notifications(&self) -> bool {
        !self
            .dom
            .as_ref()
            .unwrap()
            .intersection_observers
            .pending
            .is_empty()
    }

    pub(super) fn notify_intersection_observers(&mut self) -> bool {
        if !self.pending_intersection_notifications() {
            return false;
        }
        self.reset_budget();
        let dom = self.dom.as_mut().unwrap();
        let before = (dom.document.revision, dom.forms.revision);
        let pending = std::mem::take(&mut dom.intersection_observers.pending);
        let root = self.gc_root_mark();
        for &id in &pending {
            self.gc_protect(Value::Object(id));
        }
        for id in pending {
            let ObjectKind::IntersectionObserver(observer) = &self.objects[id.0].kind else {
                unreachable!()
            };
            if observer.records.is_empty() {
                continue;
            }
            let callback = observer.callback.clone();
            let result = self.take_intersection_records(id).and_then(|entries| {
                self.call(
                    callback,
                    Value::Object(id),
                    vec![entries, Value::Object(id)],
                )
            });
            if let Err(fault) = result {
                let error = self.public_error(fault);
                self.dom.as_mut().unwrap().errors.push(error);
            }
            let errors = self.microtask_checkpoint();
            self.dom.as_mut().unwrap().errors.extend(errors);
        }
        let dom = self.dom.as_ref().unwrap();
        let changed = before != (dom.document.revision, dom.forms.revision);
        self.gc_release(root);
        changed
    }

    pub(super) fn sample_intersections(&mut self, layout: &LayoutPage, viewport: Rect) {
        let now = std::time::Instant::now();
        let time = match self
            .performance_now(self.property(&Value::Object(ObjectId::GLOBAL), &"performance".into()))
        {
            Ok(Value::Number(value)) => value,
            _ => 0.0,
        };
        let dom = self.dom.as_mut().unwrap();
        dom.intersection_observers.next_sample = None;
        if dom.intersection_observers.active.is_empty() {
            return;
        }
        let boxes = layout.intersection_boxes(&dom.document);
        let viewport_offset = |rect: Rect| rect.offset(-viewport.x, -viewport.y);
        let mut next_delay = f64::INFINITY;
        for &id in &dom.intersection_observers.active {
            let ObjectKind::IntersectionObserver(observer) = &mut self.objects[id.0].kind else {
                unreachable!()
            };
            let root = observer.root.filter(|&id| id != Document::ROOT);
            let root_box = root.and_then(|id| boxes.get(&id));
            let root_rect = match root {
                None => Some(adjust_margins(
                    viewport,
                    observer.root_margin,
                    observer.scroll_margin,
                )),
                Some(_) => root_box.map(|geometry| {
                    let rect = geometry.clip.unwrap_or(geometry.rect);
                    let scroll = if geometry.scrollable {
                        observer.scroll_margin
                    } else {
                        [Margin::default(); 4]
                    };
                    adjust_margins(rect, observer.root_margin, scroll)
                }),
            };
            for (&target, observation) in &mut observer.targets {
                let wait = observer.delay - (time - observation.last_sample);
                if wait > 0.0 {
                    next_delay = next_delay.min(wait);
                    continue;
                }
                observation.last_sample = time;
                let mut ancestors = std::iter::successors(dom.tree_parent(target, true), |&id| {
                    dom.tree_parent(id, true)
                });
                let mut clip = root_rect;
                let mut reaches_root = false;
                for ancestor in &mut ancestors {
                    if ancestor == root.unwrap_or(Document::ROOT) {
                        reaches_root = true;
                        break;
                    }
                    if let Some(geometry) = boxes.get(&ancestor)
                        && let Some(port) = geometry.clip
                    {
                        let port = if geometry.scrollable {
                            adjust_margins(port, [Margin::default(); 4], observer.scroll_margin)
                        } else {
                            port
                        };
                        clip = clip.and_then(|rect| rect.intersection(port));
                    }
                }
                let bounds = boxes.get(&target).filter(|_| reaches_root);
                let target_rect = bounds.map_or(Rect::default(), |geometry| geometry.rect);
                let intersection = bounds
                    .and_then(|geometry| clip.and_then(|clip| geometry.rect.intersection(clip)));
                let intersecting = bounds.is_some()
                    && root_rect.is_some_and(|root| root.intersection(target_rect).is_some());
                let area = target_rect.width * target_rect.height;
                let ratio = if area > 0.0 {
                    intersection.map_or(0.0, |area| area.width * area.height) / area
                } else {
                    f64::from(intersecting)
                };
                let visible = observer.track_visibility
                    && ratio > 0.0
                    && bounds.is_some_and(|box_| box_.opaque);
                let threshold = observer
                    .thresholds
                    .partition_point(|&threshold| threshold <= ratio);
                let state = (threshold, intersecting, visible);
                if observation.previous.replace(state) != Some(state) {
                    observer.records.push(Entry {
                        target,
                        time,
                        bounds: root_rect.map_or(Rect::default(), viewport_offset),
                        target_rect: bounds
                            .map_or(Rect::default(), |geometry| viewport_offset(geometry.rect)),
                        intersection: intersection.map(viewport_offset),
                        intersecting,
                        ratio,
                        visible,
                    });
                    dom.intersection_observers.pending.insert(id);
                }
            }
        }
        if next_delay.is_finite() {
            dom.intersection_observers.next_sample =
                Some(now + std::time::Duration::from_secs_f64(next_delay / 1_000.0));
        }
    }
}

fn adjust_margins(rect: Rect, root: [Margin; 4], scroll: [Margin; 4]) -> Rect {
    let resolve = |margin: Margin| {
        if margin.percent {
            rect.width * (margin.value / 100.0)
        } else {
            margin.value
        }
    };
    let [top, right, bottom, left] =
        [0, 1, 2, 3].map(|side| resolve(root[side]) + resolve(scroll[side]));
    Rect {
        x: rect.x - left,
        y: rect.y - top,
        width: (rect.width + left + right).max(0.0),
        height: (rect.height + top + bottom).max(0.0),
    }
}

fn margin_string(values: [Margin; 4]) -> Value {
    let text = values
        .map(|margin| {
            format!(
                "{}{}",
                margin.value,
                if margin.percent { "%" } else { "px" }
            )
        })
        .join(" ");
    Value::String(text.as_str().into())
}

fn receiver_error() -> Error {
    Error::new(
        ErrorKind::Type,
        "Invalid IntersectionObserver interface receiver",
    )
}
