use super::{
    Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    events::Method as EventMethod, properties::Attributes,
};
use crate::css::{MediaQueries, Viewport};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Match,
    Interface,
    Matches,
    Media,
    AddListener,
    RemoveListener,
    Width,
    Height,
    ScrollX,
    ScrollY,
    VisualViewport,
    VisualMetric(VisualMetric),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum VisualMetric {
    Width,
    Height,
    OffsetLeft,
    OffsetTop,
    PageLeft,
    PageTop,
    Scale,
}

/// The layout viewport continues to control media queries during a pinch.
/// Zoom is relative to the fitted page. Scale also includes the initial fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VisualViewport {
    pub zoom: f64,
    pub scale: f64,
    pub offset: [f64; 2],
}

impl Default for VisualViewport {
    fn default() -> Self {
        Self {
            zoom: 1.,
            scale: 1.,
            offset: [0., 0.],
        }
    }
}

#[derive(Debug)]
pub(super) struct MediaList {
    queries: MediaQueries,
    text: JsString,
    matches: bool,
    frame: Option<super::NodeId>,
}

impl Realm {
    pub(super) fn install_visual_viewport(&mut self, target_prototype: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target_prototype);
        let constructor =
            self.function_builtin("VisualViewport", 0, Native::Media(Method::Interface));
        self.link_constructor(constructor, prototype);
        self.define_global("VisualViewport", constructor);
        self.dom_interface_tag(prototype, "VisualViewport");
        for (name, metric) in [
            ("width", VisualMetric::Width),
            ("height", VisualMetric::Height),
            ("offsetLeft", VisualMetric::OffsetLeft),
            ("offsetTop", VisualMetric::OffsetTop),
            ("pageLeft", VisualMetric::PageLeft),
            ("pageTop", VisualMetric::PageTop),
            ("scale", VisualMetric::Scale),
        ] {
            let getter = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::Media(Method::VisualMetric(metric)),
            );
            self.define_accessor(prototype, name, Value::Object(getter), None, true);
        }
        for name in ["onresize", "onscroll", "onscrollend"] {
            self.objects[prototype.0]
                .properties
                .insert(name.into(), Value::Null);
        }
        let viewport = self.builtin(ObjectKind::EventTarget);
        self.objects[viewport.0].prototype = Some(prototype);
        let getter = self.function_builtin(
            "get visualViewport",
            0,
            Native::Media(Method::VisualViewport),
        );
        self.define_accessor(
            ObjectId::GLOBAL,
            "visualViewport",
            Value::Object(getter),
            None,
            true,
        );
        viewport
    }

    pub(super) fn install_media(&mut self, target_prototype: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target_prototype);
        self.dom_interface_tag(prototype, "MediaQueryList");
        for (name, arity, method) in [
            ("matchMedia", 1, Method::Match),
            ("MediaQueryList", 0, Method::Interface),
            ("get matches", 0, Method::Matches),
            ("get media", 0, Method::Media),
            ("addListener", 1, Method::AddListener),
            ("removeListener", 1, Method::RemoveListener),
            ("get innerWidth", 0, Method::Width),
            ("get innerHeight", 0, Method::Height),
            ("get scrollX", 0, Method::ScrollX),
            ("get pageXOffset", 0, Method::ScrollX),
            ("get scrollY", 0, Method::ScrollY),
            ("get pageYOffset", 0, Method::ScrollY),
        ] {
            let id = self.builtin(ObjectKind::Native(Native::Media(method)));
            let function = &mut self.objects[id.0];
            function
                .properties
                .insert("name".into(), Value::String(name.into()));
            function
                .properties
                .insert("length".into(), Value::Number(f64::from(arity)));
            for key in ["name", "length"] {
                function
                    .descriptors
                    .insert(key.into(), Attributes::data(false, false, true));
            }
            if matches!(method, Method::Match | Method::Interface) {
                self.define_global(name, id);
                if matches!(method, Method::Interface) {
                    self.link_constructor(id, prototype);
                }
            } else if let Some(property) = name.strip_prefix("get ") {
                let owner = if matches!(
                    method,
                    Method::Width | Method::Height | Method::ScrollX | Method::ScrollY
                ) {
                    ObjectId::GLOBAL
                } else {
                    prototype
                };
                let object = &mut self.objects[owner.0];
                object.properties.insert(property.into(), Value::Undefined);
                object
                    .descriptors
                    .insert(property.into(), Attributes::getter(Value::Object(id)));
            } else {
                let object = &mut self.objects[prototype.0];
                object.properties.insert(name.into(), Value::Object(id));
                object
                    .descriptors
                    .insert(name.into(), Attributes::data(true, true, true));
            }
        }
        let object = &mut self.objects[prototype.0];
        object.properties.insert("onchange".into(), Value::Null);
        self.objects[0]
            .properties
            .insert("onresize".into(), Value::Null);
        prototype
    }

    pub(super) fn media_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let value = arguments.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Interface => {
                return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
            }
            Method::ScrollX => return Ok(Value::Number(self.window_scroll[0])),
            Method::ScrollY => return Ok(Value::Number(self.window_scroll[1])),
            Method::VisualMetric(metric) => {
                let dom = self.dom.as_ref().unwrap();
                if receiver != Value::Object(dom.visual_target) {
                    if let Value::Object(id) = receiver
                        && let Some(frame) = self.blank_visual_node(id)
                    {
                        let viewport = self.blank_viewport(frame)?;
                        return Ok(Value::Number(match metric {
                            VisualMetric::Width => viewport.width,
                            VisualMetric::Height => viewport.height,
                            VisualMetric::Scale => 1.,
                            _ => 0.,
                        }));
                    }
                    return Err(
                        Error::new(ErrorKind::Type, "VisualViewport receiver required").into(),
                    );
                }
                let visual = dom.visual_viewport;
                return Ok(Value::Number(match metric {
                    VisualMetric::Width => dom.viewport.width / visual.zoom,
                    VisualMetric::Height => dom.viewport.height / visual.zoom,
                    VisualMetric::OffsetLeft => visual.offset[0],
                    VisualMetric::OffsetTop => visual.offset[1],
                    VisualMetric::PageLeft => self.window_scroll[0] + visual.offset[0],
                    VisualMetric::PageTop => self.window_scroll[1] + visual.offset[1],
                    VisualMetric::Scale => visual.scale,
                }));
            }
            Method::Match | Method::Width | Method::Height | Method::VisualViewport => {
                let frame = match receiver {
                    Value::Null | Value::Undefined | Value::Object(ObjectId::GLOBAL) => None,
                    Value::Object(id) => {
                        let node = self.blank_window_node(id).ok_or_else(|| {
                            Error::new(ErrorKind::Type, "Window receiver required")
                        })?;
                        self.observe_blank_view(node, id)?;
                        if matches!(method, Method::VisualViewport) {
                            return self.blank_visual_viewport(node, id);
                        }
                        Some(node)
                    }
                    _ => return Err(Error::new(ErrorKind::Type, "Window receiver required").into()),
                };
                if matches!(method, Method::VisualViewport) {
                    return Ok(Value::Object(self.dom.as_ref().unwrap().visual_target));
                }
                let viewport = self.media_viewport(frame)?;
                if matches!(method, Method::Width) {
                    return Ok(Value::Number(viewport.width.trunc()));
                }
                if matches!(method, Method::Height) {
                    return Ok(Value::Number(viewport.height.trunc()));
                }
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "matchMedia requires a query").into());
                }
                let input = self.as_string(value)?;
                self.charge(1 + input.units().len())?;
                let queries = MediaQueries::parse(&input.to_string_lossy());
                let text = queries.serialized();
                let matches = queries.matches(viewport);
                let id = self.object(ObjectKind::MediaList(Box::new(MediaList {
                    queries,
                    text: text.as_str().into(),
                    matches,
                    frame,
                })))?;
                let dom = self.dom.as_mut().unwrap();
                self.objects[id.0].prototype = Some(dom.media_prototype);
                dom.media_lists.push(id);
                return Ok(Value::Object(id));
            }
            _ => (),
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "MediaQueryList receiver required").into());
        };
        let ObjectKind::MediaList(list) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "MediaQueryList receiver required").into());
        };
        match method {
            Method::Matches => {
                let viewport = self.media_viewport(list.frame)?;
                let ObjectKind::MediaList(list) = &self.objects[id.0].kind else {
                    unreachable!()
                };
                Ok(Value::Boolean(list.queries.matches(viewport)))
            }
            Method::Media => Ok(Value::String(list.text.clone())),
            Method::AddListener | Method::RemoveListener => {
                let method = if matches!(method, Method::AddListener) {
                    EventMethod::Add
                } else {
                    EventMethod::Remove
                };
                self.event_native(
                    method,
                    receiver,
                    vec![Value::String("change".into()), value],
                )
            }
            _ => unreachable!(),
        }
    }

    fn media_viewport(&mut self, frame: Option<super::NodeId>) -> RuntimeResult<Viewport> {
        if let Some(node) = frame {
            self.blank_viewport(node)
        } else {
            Ok(self.dom.as_ref().unwrap().viewport)
        }
    }

    pub(super) fn resize_viewport(&mut self, viewport: Viewport, visual: VisualViewport) {
        let dom = self.dom.as_mut().unwrap();
        let old = dom.viewport;
        let previous = dom.visual_viewport;
        let resized = old != viewport;
        if !resized && previous == visual {
            return;
        }
        dom.viewport = viewport;
        dom.visual_viewport = visual;
        let target = dom.visual_target;
        // Snapshot before dispatch. A listener can register additional queries.
        let count = dom.media_lists.len();
        self.reset_budget();
        if resized {
            self.dispatch_event_with(ObjectId::GLOBAL, "resize", false, None, &[]);
        }
        if resized || previous.zoom != visual.zoom || previous.scale != visual.scale {
            self.dispatch_event_with(target, "resize", false, None, &[]);
        }
        // Ordinary page scrolling changes pageLeft/pageTop, not the viewport's
        // offset within the layout viewport, and must not double-fire scroll.
        if previous.offset != visual.offset {
            self.dispatch_event_with(target, "scroll", false, None, &[]);
        }
        if (old.width > old.height) != (viewport.width > viewport.height)
            && let Some(orientation) = self.screen_orientation
        {
            self.dispatch_event_with(orientation, "change", false, None, &[]);
        }
        if !resized {
            return;
        }
        self.dispatch_media_changes(None, viewport, count);
    }

    pub(super) fn dispatch_media_changes(
        &mut self,
        frame: Option<super::NodeId>,
        viewport: Viewport,
        count: usize,
    ) {
        for index in 0..count {
            let id = self.dom.as_ref().unwrap().media_lists[index];
            let ObjectKind::MediaList(list) = &mut self.objects[id.0].kind else {
                unreachable!()
            };
            if list.frame != frame {
                continue;
            }
            let matches = list.queries.matches(viewport);
            if list.matches != matches {
                list.matches = matches;
                let text = list.text.clone();
                self.dispatch_event_with(
                    id,
                    "change",
                    false,
                    None,
                    &[
                        ("matches", Value::Boolean(matches)),
                        ("media", Value::String(text)),
                    ],
                );
            }
        }
    }
}
