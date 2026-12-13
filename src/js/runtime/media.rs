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
}

#[derive(Debug)]
pub(super) struct MediaList {
    queries: MediaQueries,
    text: JsString,
    matches: bool,
}

impl Realm {
    pub(super) fn install_media(&mut self, target_prototype: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target_prototype);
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
            Method::Match | Method::Width | Method::Height => {
                if !receiver.nullish() && receiver != Value::Object(ObjectId::GLOBAL) {
                    return Err(Error::new(ErrorKind::Type, "Window receiver required").into());
                }
                let viewport = self.dom.as_ref().unwrap().viewport;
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
            Method::Matches => Ok(Value::Boolean(
                list.queries.matches(self.dom.as_ref().unwrap().viewport),
            )),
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

    pub(super) fn resize_viewport(&mut self, viewport: Viewport) {
        let dom = self.dom.as_mut().unwrap();
        if dom.viewport.width == viewport.width && dom.viewport.height == viewport.height {
            return;
        }
        dom.viewport = viewport;
        // Listeners can change the document or register additional queries while events fire.
        let count = dom.media_lists.len();
        self.reset_budget();
        self.dispatch_event_with(ObjectId::GLOBAL, "resize", false, None, &[]);
        for index in 0..count {
            let id = self.dom.as_ref().unwrap().media_lists[index];
            let ObjectKind::MediaList(list) = &mut self.objects[id.0].kind else {
                unreachable!()
            };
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
