use crate::hash::IndexMap;

use super::geometry::BoxGeometry;

use super::{Error, ErrorKind, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::{
    js::runtime::{properties::Attributes, symbols::WellKnown},
    layout::Rect,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor(ObjectId),
    IllegalConstructor,
    Observe,
    Unobserve,
    Disconnect,
    Entry(usize),
    Size(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObservedBox {
    Content,
    Border,
    DevicePixelContent,
}

#[derive(Debug)]
struct Observation {
    options: ObservedBox,
    last_reported: Option<[f64; 2]>,
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Observer {
    callback: Value,
    observations: IndexMap<NodeId, Observation>,
}

impl Observer {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.value(&self.callback);
    }
}

impl Interfaces {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.object(self.entry);
        mark.object(self.size);
    }
}

pub(super) struct Interfaces {
    entry: ObjectId,
    size: ObjectId,
}

pub(super) enum Broadcast {
    Stable,
    Skipped,
    Delivered(usize),
}

#[derive(Clone, Copy)]
struct Boxes {
    rectangle: Rect,
    content: [f64; 2],
    border: [f64; 2],
    device: [f64; 2],
}

impl Boxes {
    fn size(self, observed: ObservedBox) -> [f64; 2] {
        match observed {
            ObservedBox::Content => self.content,
            ObservedBox::Border => self.border,
            ObservedBox::DevicePixelContent => self.device,
        }
    }
}

impl Realm {
    pub(super) fn install_resize_observers(&mut self) -> Interfaces {
        let observer = self.builtin(ObjectKind::Ordinary);
        let entry = self.builtin(ObjectKind::Ordinary);
        let size = self.builtin(ObjectKind::Ordinary);
        for (name, prototype, length, method) in [
            ("ResizeObserver", observer, 1, Method::Constructor(observer)),
            ("ResizeObserverEntry", entry, 0, Method::IllegalConstructor),
            ("ResizeObserverSize", size, 0, Method::IllegalConstructor),
        ] {
            let function = self.function_builtin(name, length, Native::ResizeObserver(method));
            self.link_constructor(function, prototype);
            self.define_global(name, function);
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
        }
        for (name, method, length) in [
            ("observe", Method::Observe, 1),
            ("unobserve", Method::Unobserve, 1),
            ("disconnect", Method::Disconnect, 0),
        ] {
            let function = self.function_builtin(name, length, Native::ResizeObserver(method));
            self.install_builtin_method(observer, name, function);
        }
        for (index, name) in [
            "target",
            "contentRect",
            "borderBoxSize",
            "contentBoxSize",
            "devicePixelContentBoxSize",
        ]
        .into_iter()
        .enumerate()
        {
            self.install_resize_getter(entry, name, Method::Entry(index));
        }
        for (index, name) in ["inlineSize", "blockSize"].into_iter().enumerate() {
            self.install_resize_getter(size, name, Method::Size(index));
        }
        Interfaces { entry, size }
    }

    fn install_resize_getter(&mut self, prototype: ObjectId, name: &str, method: Method) {
        let getter =
            self.function_builtin(&format!("get {name}"), 0, Native::ResizeObserver(method));
        self.objects[prototype.0].descriptors.insert(
            name.into(),
            Attributes::accessor(Value::Object(getter), Value::Undefined),
        );
    }

    pub(in crate::js::runtime) fn construct_resize_observer(
        &mut self,
        prototype: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let callback = arguments
            .into_iter()
            .next()
            .filter(|value| self.callable(value))
            .ok_or_else(|| {
                Error::new(ErrorKind::Type, "ResizeObserver callback must be callable")
            })?;
        let id = self.object(ObjectKind::ResizeObserver(Box::new(Observer {
            callback,
            observations: IndexMap::default(),
        })))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn resize_observer_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor(_) | Method::IllegalConstructor) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let Value::Object(id) = receiver else {
            return Err(resize_receiver());
        };
        match method {
            Method::Entry(index) => match &self.objects[id.0].kind {
                ObjectKind::ResizeObserverEntry(fields) => Ok(fields[index].clone()),
                _ => Err(resize_receiver()),
            },
            Method::Size(index) => match self.objects[id.0].kind {
                ObjectKind::ResizeObserverSize(fields) => Ok(Value::Number(fields[index])),
                _ => Err(resize_receiver()),
            },
            Method::Disconnect => {
                self.resize_observer(id)?.observations.clear();
                self.dom
                    .as_mut()
                    .unwrap()
                    .resize_observers
                    .shift_remove(&id);
                Ok(Value::Undefined)
            }
            Method::Observe | Method::Unobserve => {
                self.resize_observer(id)?;
                let receiver = arguments.first().ok_or_else(|| {
                    Error::new(ErrorKind::Type, "resize observation requires a target")
                })?;
                let target = self.node_id(receiver)?;
                if self
                    .dom
                    .as_ref()
                    .unwrap()
                    .document
                    .node(target)
                    .name()
                    .is_none()
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "resize observation target must be an Element",
                    )
                    .into());
                }
                if matches!(method, Method::Unobserve) {
                    let observer = self.resize_observer(id)?;
                    observer.observations.shift_remove(&target);
                    if observer.observations.is_empty() {
                        self.dom
                            .as_mut()
                            .unwrap()
                            .resize_observers
                            .shift_remove(&id);
                    }
                } else {
                    let options = self.resize_options(arguments.get(1))?;
                    let observer = self.resize_observer(id)?;
                    if observer
                        .observations
                        .get(&target)
                        .is_none_or(|observation| observation.options != options)
                    {
                        self.allocate()?;
                        self.resize_observer(id)?.observations.insert(
                            target,
                            Observation {
                                options,
                                last_reported: None,
                            },
                        );
                    }
                    self.dom.as_mut().unwrap().resize_observers.insert(id);
                }
                Ok(Value::Undefined)
            }
            _ => unreachable!(),
        }
    }

    fn resize_options(&mut self, options: Option<&Value>) -> RuntimeResult<ObservedBox> {
        let Some(options) = options.filter(|value| !value.nullish()) else {
            return Ok(ObservedBox::Content);
        };
        if !matches!(options, Value::Object(_)) {
            return Err(
                Error::new(ErrorKind::Type, "resize observer options must be an object").into(),
            );
        }
        let mode = self.read_property(options, &"box".into())?;
        if mode == Value::Undefined {
            return Ok(ObservedBox::Content);
        }
        Ok(match self.as_string(mode)?.to_string_lossy().as_str() {
            "content-box" => ObservedBox::Content,
            "border-box" => ObservedBox::Border,
            "device-pixel-content-box" => ObservedBox::DevicePixelContent,
            _ => return Err(Error::new(ErrorKind::Type, "invalid resize observer box").into()),
        })
    }

    fn resize_observer(&mut self, id: ObjectId) -> RuntimeResult<&mut Observer> {
        match &mut self.objects[id.0].kind {
            ObjectKind::ResizeObserver(observer) => Ok(observer),
            _ => Err(resize_receiver()),
        }
    }

    pub(super) fn broadcast_resizes(
        &mut self,
        depth: usize,
        scale: f64,
    ) -> RuntimeResult<Broadcast> {
        let root = self.gc_root_mark();
        for id in self.dom.as_ref().unwrap().resize_observers.clone() {
            self.gc_protect(Value::Object(id));
        }
        let result = self.broadcast_resizes_inner(depth, scale);
        self.gc_release(root);
        result
    }

    fn broadcast_resizes_inner(&mut self, depth: usize, scale: f64) -> RuntimeResult<Broadcast> {
        let dom = self.dom.as_ref().unwrap();
        let mut batches = Vec::new();
        let mut skipped = false;
        let mut shallowest = usize::MAX;
        for &id in &dom.resize_observers {
            let ObjectKind::ResizeObserver(observer) = &self.objects[id.0].kind else {
                unreachable!()
            };
            let mut active = Vec::new();
            for (&target, observation) in &observer.observations {
                let sizes = resize_boxes(self.cached_node_geometry(target), scale);
                let size = sizes.size(observation.options);
                if Some(size) == observation.last_reported {
                    continue;
                }
                let level = std::iter::successors(Some(target), |&node| {
                    dom.document
                        .dom_parent(node)
                        .or_else(|| dom.shadow_hosts.get(&node).copied())
                })
                .count();
                if level > depth {
                    shallowest = shallowest.min(level);
                    active.push((target, observation.options));
                } else {
                    if self.trace_enabled {
                        eprintln!(
                            "KAZE_RESIZE {:?} {:?} {:?} -> {:?}",
                            target,
                            dom.document.node(target).name(),
                            observation.last_reported,
                            size
                        );
                    }
                    skipped = true;
                }
            }
            if !active.is_empty() {
                batches.push((id, active));
            }
        }
        if batches.is_empty() {
            return Ok(if skipped {
                Broadcast::Skipped
            } else {
                Broadcast::Stable
            });
        }
        for (id, active) in batches {
            let callback = self.resize_observer(id)?.callback.clone();
            let mut entries = Vec::new();
            for (target, options) in active {
                // An earlier observer callback can synchronously change this target.
                let sizes = resize_boxes(self.node_geometry(target)?, scale);
                let observer = self.resize_observer(id)?;
                let Some(observation) = observer
                    .observations
                    .get_mut(&target)
                    .filter(|observation| observation.options == options)
                else {
                    continue;
                };
                observation.last_reported = Some(sizes.size(options));
                entries.push(self.resize_entry(target, sizes)?);
            }
            if entries.is_empty() {
                continue;
            }
            let entries = self.array_values(entries.into_iter())?;
            let receiver = Value::Object(id);
            let result = self.call(callback, receiver.clone(), vec![entries, receiver]);
            let result = result.map_err(|fault| self.public_error(fault));
            if let Err(error) = self.complete_evaluation(result) {
                if error.kind == ErrorKind::Limit {
                    return Err(error.into());
                }
                self.dom.as_mut().unwrap().errors.push(error);
            }
        }
        Ok(Broadcast::Delivered(shallowest))
    }

    fn resize_entry(&mut self, target: NodeId, sizes: Boxes) -> RuntimeResult<Value> {
        let target = self.dom_value(Some(target))?;
        let rect = self.layout_rect_value(sizes.rectangle, true)?;
        let border = self.resize_size_list(sizes.border)?;
        let content = self.resize_size_list(sizes.content)?;
        let device = self.resize_size_list(sizes.device)?;
        let object = self.object(ObjectKind::ResizeObserverEntry(Box::new([
            target, rect, border, content, device,
        ])))?;
        self.objects[object.0].prototype = Some(self.dom.as_ref().unwrap().resize_interfaces.entry);
        Ok(Value::Object(object))
    }

    fn resize_size_list(&mut self, dimensions: [f64; 2]) -> RuntimeResult<Value> {
        let size = self.object(ObjectKind::ResizeObserverSize(dimensions))?;
        self.objects[size.0].prototype = Some(self.dom.as_ref().unwrap().resize_interfaces.size);
        let result = self.array_values(std::iter::once(Value::Object(size)))?;
        let Value::Object(array) = result else {
            unreachable!()
        };
        self.objects[array.0].extensible = false;
        self.objects[array.0]
            .descriptors
            .insert("0".into(), Attributes::data(false, true, false));
        self.objects[array.0]
            .descriptors
            .insert("length".into(), Attributes::data(false, false, false));
        Ok(result)
    }

    pub(super) fn report_resize_loop(&mut self) {
        const MESSAGE: &str = "ResizeObserver loop completed with undelivered notifications.";
        self.dispatch_event_with(
            ObjectId::GLOBAL,
            "error",
            false,
            None,
            &[("message", Value::String(MESSAGE.into()))],
        );
        self.dom
            .as_mut()
            .unwrap()
            .errors
            .push(Error::new(ErrorKind::Type, MESSAGE));
    }
}

fn resize_boxes(geometry: BoxGeometry, scale: f64) -> Boxes {
    let logical = |width, height| {
        if geometry.vertical {
            [height, width]
        } else {
            [width, height]
        }
    };
    Boxes {
        rectangle: geometry.content,
        content: logical(geometry.content.width, geometry.content.height),
        border: if geometry.layout_box {
            logical(geometry.border.width, geometry.border.height)
        } else {
            [0.0; 2]
        },
        device: logical(
            (geometry.content.width * scale).round(),
            (geometry.content.height * scale).round(),
        ),
    }
}

fn resize_receiver() -> crate::js::runtime::Fault {
    Error::new(ErrorKind::Type, "Invalid ResizeObserver interface receiver").into()
}
