use crate::{
    browser::document_base,
    html::{Document, Namespace, NodeKind},
    js::{Error, ErrorKind, Value},
};

use super::{ObjectId, Realm, forms};
use crate::js::runtime::{Native, ObjectKind, RuntimeResult, properties::Attributes, to_u32};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Interface,
    Read(Field),
    Write(Field),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Field {
    Src,
    Alt,
    Width,
    Height,
    NaturalWidth,
    NaturalHeight,
    Complete,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Self::Src => "src",
            Self::Alt => "alt",
            Self::Width => "width",
            Self::Height => "height",
            Self::NaturalWidth => "naturalWidth",
            Self::NaturalHeight => "naturalHeight",
            Self::Complete => "complete",
        }
    }

    fn is_dimension(self) -> bool {
        matches!(self, Self::Width | Self::Height)
    }
}

impl Realm {
    pub(super) fn install_image(&mut self, element: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(element);
        for (name, length, method) in [
            ("Image", 0, Method::Constructor),
            ("HTMLImageElement", 0, Method::Interface),
        ] {
            let constructor = self.image_function(name, length, method);
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
        }
        for field in [
            Field::Src,
            Field::Alt,
            Field::Width,
            Field::Height,
            Field::NaturalWidth,
            Field::NaturalHeight,
            Field::Complete,
        ] {
            let name = field.name();
            let get = self.image_function(&format!("get {name}"), 0, Method::Read(field));
            let set = if matches!(
                field,
                Field::NaturalWidth | Field::NaturalHeight | Field::Complete
            ) {
                Value::Undefined
            } else {
                Value::Object(self.image_function(&format!("set {name}"), 1, Method::Write(field)))
            };
            let object = &mut self.objects[prototype.0];
            object.properties.insert(name.into(), Value::Undefined);
            object
                .descriptors
                .insert(name.into(), Attributes::accessor(Value::Object(get), set));
        }
        prototype
    }

    fn image_function(&mut self, name: &str, length: u8, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Image(method)));
        let object = &mut self.objects[id.0];
        object
            .properties
            .insert("name".into(), Value::String(name.into()));
        object
            .properties
            .insert("length".into(), Value::Number(f64::from(length)));
        for name in ["name", "length"] {
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, false, true));
        }
        id
    }

    pub(in crate::js::runtime) fn construct_image(
        &mut self,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut dimensions = [None, None];
        for (dimension, argument) in dimensions.iter_mut().zip(arguments) {
            if argument != Value::Undefined {
                *dimension = Some(to_u32(self.as_number(argument)?).to_string());
            }
        }
        let node = self.create_dom_node(
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "img".into(),
                attributes: Vec::new(),
            },
            Document::ROOT,
        )?;
        for (field, value) in [Field::Width, Field::Height].into_iter().zip(dimensions) {
            if let Some(value) = value {
                self.dom.as_mut().unwrap().document.set_attribute(
                    node,
                    field.name().into(),
                    Some(value),
                );
            }
        }
        self.dom_value(Some(node))
    }

    pub(in crate::js::runtime) fn image_native(
        &mut self,
        method: Method,
        receiver: Value,
        value: Value,
    ) -> RuntimeResult<Value> {
        let field = match method {
            Method::Constructor | Method::Interface => {
                return Err(Error::new(
                    ErrorKind::Type,
                    "Image must be constructed with new Image()",
                )
                .into());
            }
            Method::Read(field) | Method::Write(field) => field,
        };
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if !forms::is_html(entry, "img") {
            return Err(Error::new(ErrorKind::Type, "HTMLImageElement receiver required").into());
        }
        let name = field.name();
        if matches!(method, Method::Write(_)) {
            let text = if field.is_dimension() {
                to_u32(self.as_number(value)?).to_string()
            } else {
                self.as_string(value)?.to_string_lossy()
            };
            self.charge(1 + text.len() / 16)?;
            let dom = self.dom.as_mut().unwrap();
            if matches!(field, Field::Src)
                && (dom.document.script_images.contains(&node)
                    || dom.document.script_images.len() < 512)
            {
                dom.image_events.retain(|(queued, _)| *queued != node);
                dom.css_resources.images.remove(&node);
                dom.css_resources.failed_images.remove(&node);
                dom.image_sources_changed = true;
                if text.trim().is_empty() {
                    dom.document.script_images.remove(&node);
                    dom.pending_image_events.remove(&node);
                } else {
                    dom.document.script_images.insert(node);
                    dom.pending_image_events.insert(node);
                }
            }
            dom.document.set_attribute(node, name.into(), Some(text));
            return Ok(Value::Undefined);
        }
        match field {
            Field::NaturalWidth | Field::NaturalHeight => {
                let dimension = dom.css_resources.images.get(&node).map_or(0, |image| {
                    if matches!(field, Field::NaturalWidth) {
                        image.width
                    } else {
                        image.height
                    }
                });
                return Ok(Value::Number(f64::from(dimension)));
            }
            Field::Complete => {
                let no_source = entry.attribute("src").is_none_or(str::is_empty);
                return Ok(Value::Boolean(
                    no_source
                        || dom.css_resources.images.contains_key(&node)
                        || dom.css_resources.failed_images.contains_key(&node),
                ));
            }
            _ => {}
        }
        let attribute = entry.attribute(name);
        if field.is_dimension() {
            return Ok(Value::Number(f64::from(
                attribute
                    .and_then(|text| text.trim().parse::<u32>().ok())
                    .unwrap_or(0),
            )));
        }
        let Some(attribute) = attribute else {
            return Ok(Value::String("".into()));
        };
        if matches!(field, Field::Src) {
            self.charge(1 + self.dom.as_ref().unwrap().document.node_count() / 32)?;
            let dom = self.dom.as_ref().unwrap();
            let attribute = dom.document.node(node).attribute(name).unwrap();
            if let Ok(url) = document_base(&dom.document, &dom.location).join(attribute) {
                return Ok(Value::String(url.as_str().into()));
            }
            return Ok(Value::String(attribute.into()));
        }
        Ok(Value::String(attribute.into()))
    }
    pub(super) fn poll_image_event(&mut self) -> bool {
        let Some((node, loaded)) = self.dom.as_mut().unwrap().image_events.pop_front() else {
            return false;
        };
        self.reset_budget();
        if let Ok(target) = self.dom_wrapper(node) {
            self.dispatch_event_with(
                target,
                if loaded { "load" } else { "error" },
                false,
                None,
                &[],
            );
        }
        true
    }
}
