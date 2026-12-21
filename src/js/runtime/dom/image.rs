use crate::{
    browser::document_base,
    html::{Document, Namespace, NodeKind},
    js::{Error, ErrorKind, Value},
};

use super::{NodeId, ObjectId, Realm, forms};
use crate::js::runtime::Fault;
use crate::js::runtime::{Native, ObjectKind, RuntimeResult, properties::Attributes, to_u32};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Interface,
    Decode,
    Read(Field),
    Write(Field),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Field {
    Src,
    Srcset,
    Sizes,
    CurrentSrc,
    Decoding,
    FetchPriority,
    CrossOrigin,
    ReferrerPolicy,
    Alt,
    Loading,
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
            Self::Srcset => "srcset",
            Self::Sizes => "sizes",
            Self::CurrentSrc => "currentSrc",
            Self::Decoding => "decoding",
            Self::FetchPriority => "fetchPriority",
            Self::CrossOrigin => "crossOrigin",
            Self::ReferrerPolicy => "referrerPolicy",
            Self::Alt => "alt",
            Self::Loading => "loading",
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

pub(super) fn policy_state(name: &str, value: Option<&str>) -> Option<&'static str> {
    if name == "crossorigin" {
        return value.map(|s| {
            if s.eq_ignore_ascii_case("use-credentials") {
                "use-credentials"
            } else {
                "anonymous"
            }
        });
    }
    let value = value?;
    [
        "no-referrer",
        "no-referrer-when-downgrade",
        "origin",
        "origin-when-cross-origin",
        "same-origin",
        "strict-origin",
        "strict-origin-when-cross-origin",
        "unsafe-url",
    ]
    .into_iter()
    .find(|s| value.eq_ignore_ascii_case(s))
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
        let decode = self.image_function("decode", 0, Method::Decode);
        self.install_builtin_method(prototype, "decode", decode);
        for field in [
            Field::Src,
            Field::Srcset,
            Field::Sizes,
            Field::CurrentSrc,
            Field::Decoding,
            Field::FetchPriority,
            Field::CrossOrigin,
            Field::ReferrerPolicy,
            Field::Alt,
            Field::Loading,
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
                Field::NaturalWidth | Field::NaturalHeight | Field::Complete | Field::CurrentSrc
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

    fn has_image_source(&self, node: NodeId) -> bool {
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        ["src", "srcset"]
            .iter()
            .any(|name| entry.attribute(name).is_some_and(|s| !s.trim().is_empty()))
            || crate::browser::picture_sources(&dom.document, node, dom.viewport)
                .next()
                .is_some()
    }

    // Both IDL writes and setAttribute() must invalidate the old response,
    // including mutations of a preceding source element in a picture.
    pub(super) fn image_source_changed(&mut self, node: NodeId) {
        self.finish_image_decodes(node, false);
        let pending = self.has_image_source(node);
        let dom = self.dom.as_mut().unwrap();
        dom.resource_events.retain(|(queued, _)| *queued != node);
        dom.css_resources.images.remove(&node);
        dom.css_resources.image_requests.remove(&node);
        dom.css_resources.failed_images.remove(&node);
        dom.geometry = None;
        dom.image_sources_changed = true;
        dom.document.note_image_update(node);
        let empty_src = dom
            .document
            .node(node)
            .attribute("src")
            .is_some_and(|value| value.trim().is_empty());
        if (pending || empty_src)
            && (dom.document.script_images.contains(&node)
                || dom.document.script_images.len() < 512)
        {
            dom.document.script_images.insert(node);
            dom.pending_image_events.insert(node);
        } else {
            dom.document.script_images.remove(&node);
            dom.pending_image_events.remove(&node);
        }
    }

    fn decode_image_element(&mut self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        if !forms::is_html(self.dom.as_ref().unwrap().document.node(node), "img") {
            return Err(Error::new(ErrorKind::Type, "HTMLImageElement receiver required").into());
        }
        let promise = self.host_promise()?;
        let dom = self.dom.as_ref().unwrap();
        let loaded = dom.css_resources.images.contains_key(&node);
        let failed =
            dom.css_resources.failed_images.contains_key(&node) || !self.has_image_source(node);
        if loaded || failed {
            self.settle_image_decode(promise, loaded)?;
        } else {
            let dom = self.dom.as_mut().unwrap();
            if dom.document.script_images.len() >= 512
                && !dom.document.script_images.contains(&node)
            {
                self.settle_image_decode(promise, false)?;
            } else {
                dom.document.script_images.insert(node);
                dom.pending_image_events.insert(node);
                dom.image_decodes.entry(node).or_default().push(promise);
                dom.image_sources_changed = true;
            }
        }
        Ok(Value::Object(promise))
    }

    fn settle_image_decode(&mut self, promise: ObjectId, loaded: bool) -> RuntimeResult<()> {
        let result = if loaded {
            Ok(Value::Undefined)
        } else {
            Err(Fault::Throw(self.dom_exception(
                "EncodingError".into(),
                "Image could not be decoded".into(),
            )?))
        };
        self.settle_host_promise(promise, result)
    }

    pub(super) fn finish_image_decodes(&mut self, node: NodeId, loaded: bool) {
        if let Some(promises) = self.dom.as_mut().unwrap().image_decodes.remove(&node) {
            for promise in promises {
                if let Err(fault) = self.settle_image_decode(promise, loaded) {
                    let error = self.public_error(fault);
                    self.dom.as_mut().unwrap().errors.push(error);
                }
            }
        }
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
            Method::Decode => return self.decode_image_element(receiver),
            Method::Read(field) | Method::Write(field) => field,
        };
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if !forms::is_html(entry, "img") {
            return Err(Error::new(ErrorKind::Type, "HTMLImageElement receiver required").into());
        }
        let name = match field {
            Field::FetchPriority => "fetchpriority",
            Field::CrossOrigin => "crossorigin",
            Field::ReferrerPolicy => "referrerpolicy",
            _ => field.name(),
        };
        if matches!(method, Method::Write(_)) {
            if matches!(field, Field::CrossOrigin) && value.nullish() {
                self.set_dom_attribute(node, name.into(), None);
                return Ok(Value::Undefined);
            }
            let text = if field.is_dimension() {
                to_u32(self.as_number(value)?).to_string()
            } else {
                self.as_string(value)?.to_string_lossy()
            };
            self.charge(1 + text.len() / 16)?;
            self.set_dom_attribute(node, name.into(), Some(text));
            return Ok(Value::Undefined);
        }
        match field {
            Field::CrossOrigin | Field::ReferrerPolicy => {
                let state = policy_state(name, entry.attribute(name));
                return Ok(match state {
                    Some(state) => Value::String(state.into()),
                    None if matches!(field, Field::CrossOrigin) => Value::Null,
                    None => Value::String("".into()),
                });
            }
            Field::Loading => {
                let lazy = entry
                    .attribute("loading")
                    .is_some_and(|value| value.eq_ignore_ascii_case("lazy"));
                return Ok(Value::String(if lazy { "lazy" } else { "eager" }.into()));
            }
            Field::CurrentSrc => {
                let settled = dom.css_resources.images.contains_key(&node)
                    || dom.css_resources.failed_images.contains_key(&node);
                let url = dom
                    .css_resources
                    .image_url(node)
                    .filter(|_| settled)
                    .map_or("", url::Url::as_str);
                return Ok(Value::String(url.into()));
            }
            Field::Decoding | Field::FetchPriority => {
                let keywords = if matches!(field, Field::Decoding) {
                    ["sync", "async"]
                } else {
                    ["low", "high"]
                };
                let value = entry
                    .attribute(name)
                    .and_then(|s| {
                        keywords
                            .into_iter()
                            .find(|word| s.eq_ignore_ascii_case(word))
                    })
                    .unwrap_or("auto");
                return Ok(Value::String(value.into()));
            }
            Field::NaturalWidth | Field::NaturalHeight => {
                let (w, h) = dom.css_resources.natural_size(node).unwrap_or_default();
                return Ok(Value::Number(
                    if matches!(field, Field::NaturalWidth) {
                        w
                    } else {
                        h
                    }
                    .trunc(),
                ));
            }
            Field::Complete => {
                return Ok(Value::Boolean(
                    !self.has_image_source(node)
                        || dom.css_resources.images.contains_key(&node)
                        || dom.css_resources.failed_images.contains_key(&node),
                ));
            }
            _ => {}
        }
        let attribute = entry.attribute(name);
        if field.is_dimension() {
            let declared = attribute.and_then(crate::html::numbers::non_negative_integer);
            let (w, h) = dom.css_resources.natural_size(node).unwrap_or_default();
            let width = matches!(field, Field::Width);
            let geometry = self.node_geometry(node)?;
            let used = if geometry.layout_box {
                if width {
                    geometry.content.width
                } else {
                    geometry.content.height
                }
            } else {
                declared.map(f64::from).unwrap_or(if width { w } else { h })
            };
            return Ok(Value::Number(used.round()));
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
}
