use super::{
    Error, ErrorKind, Fault, Native, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    forms,
};
use crate::{
    css::{canvas_font_needs_source, canvas_letter_spacing, canvas_text_font, css_px},
    html::{
        Document,
        canvas::{CanvasDraw, CanvasTextStyle, PathPart, RectOp, dimension},
    },
    js::runtime::{properties::Attributes, symbols::WellKnown, to_u32},
    js::value::PropertyKey,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Interface,
    GetContext,
    ReadDimension(bool),
    WriteDimension(bool),
    Read(Field),
    Write(Field),
    GetCanvas,
    MeasureText,
    ReadMetric(usize),
    Paint(Paint),
    AddColorStop,
    ToDataURL,
    ToBlob,
    ImageDataConstructor,
    OffscreenConstructor,
    ImageBitmapInterface,
    BitmapRead(bool),
    CloseBitmap,
    TransferToImageBitmap,
    ConvertToBlob,
    CreateImageBitmap,
}

/// Pixels backing an `ImageBitmap`. The canvas raster is shared through the
/// `Arc` so `createImageBitmap` does not copy until the bitmap is drawn.
#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct Bitmap {
    pub image: std::sync::Arc<crate::resources::RasterImage>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Paint {
    GetTransform,
    IsContextLost,
    Begin,
    Close,
    Move,
    Line,
    Quadratic,
    Bezier,
    ArcTo,
    Arc,
    Rect,
    Fill,
    Stroke,
    DrawRect(RectOp),
    Text(bool),
    Get(PaintField),
    Set(PaintField),
    Save,
    Restore,
    Transform(u8),
    Clip,
    SetLineDash,
    GetLineDash,
    Noop,
    Gradient(u8),
    Pattern,
    Ellipse,
    RoundRect,
    Reset,
    GetImageData,
    PutImageData,
    CreateImageData,
    DrawImage,
    HitTest(bool),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum PaintField {
    Fill,
    Stroke,
    LineWidth,
    LineCap,
    LineJoin,
    Alpha,
    DashOffset,
    Composite,
    Smoothing,
    Shadow,
    MiterLimit,
    Filter,
    FontKerning,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Field {
    Font,
    Align,
    Baseline,
    Direction,
    Language,
    LetterSpacing,
    WordSpacing,
}

const TEXT_FIELDS: [(&str, Field); 7] = [
    ("font", Field::Font),
    ("textAlign", Field::Align),
    ("textBaseline", Field::Baseline),
    ("direction", Field::Direction),
    ("lang", Field::Language),
    ("letterSpacing", Field::LetterSpacing),
    ("wordSpacing", Field::WordSpacing),
];

const METRIC_FIELDS: [&str; 12] = [
    "width",
    "actualBoundingBoxLeft",
    "actualBoundingBoxRight",
    "fontBoundingBoxAscent",
    "fontBoundingBoxDescent",
    "actualBoundingBoxAscent",
    "actualBoundingBoxDescent",
    "emHeightAscent",
    "emHeightDescent",
    "hangingBaseline",
    "alphabeticBaseline",
    "ideographicBaseline",
];

pub(super) struct Interfaces {
    pub element: ObjectId,
    context: ObjectId,
    offscreen_context: ObjectId,
    metrics: ObjectId,
}

impl Interfaces {
    pub(super) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.object(self.element);
        mark.object(self.context);
        mark.object(self.offscreen_context);
        mark.object(self.metrics);
    }
}

pub(in crate::js::runtime) struct WorkerCanvas {
    document: Document,
    interfaces: Interfaces,
    free_surfaces: Vec<NodeId>,
}

impl WorkerCanvas {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        self.interfaces.trace(mark);
    }

    pub(in crate::js::runtime) fn release(&mut self, node: NodeId) {
        self.document.canvas_images.remove(&node);
        self.document.canvas_styles.remove(&node);
        self.free_surfaces.push(node);
    }
}

impl Realm {
    pub(super) fn install_canvas(&mut self, element: Option<ObjectId>) -> Interfaces {
        let canvas = self.builtin(ObjectKind::Ordinary);
        if let Some(element) = element {
            self.objects[canvas.0].prototype = Some(element);
        }
        let context = self.builtin(ObjectKind::Ordinary);
        let metrics = self.builtin(ObjectKind::Ordinary);
        for (name, prototype) in [
            ("HTMLCanvasElement", canvas),
            ("CanvasRenderingContext2D", context),
            ("TextMetrics", metrics),
        ] {
            if element.is_none() && prototype != metrics {
                continue;
            }
            let constructor = self.canvas_function(name, 0, Method::Interface);
            self.link_constructor(constructor, prototype);
            let tag = self.symbol_key(WellKnown::ToStringTag);
            self.objects[prototype.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[prototype.0]
                .descriptors
                .insert(tag, Attributes::data(false, false, true));
            self.define_global(name, constructor);
        }
        let get_context = self.canvas_function("getContext", 1, Method::GetContext);
        self.install_builtin_method(canvas, "getContext", get_context);
        let gradient = self.builtin(ObjectKind::Ordinary);
        let constructor = self.canvas_function("CanvasGradient", 0, Method::Interface);
        self.link_constructor(constructor, gradient);
        self.define_global("CanvasGradient", constructor);
        let stop = self.canvas_function("addColorStop", 2, Method::AddColorStop);
        self.install_builtin_method(gradient, "addColorStop", stop);
        self.canvas_gradient = Some(gradient);
        if element.is_some() {
            let webgl = self.install_webgl();
            self.webgl = Some(webgl);
        }
        let measure = self.canvas_function("measureText", 1, Method::MeasureText);
        self.install_builtin_method(context, "measureText", measure);
        for (name, arity, method) in [
            ("beginPath", 0, Paint::Begin),
            ("closePath", 0, Paint::Close),
            ("moveTo", 2, Paint::Move),
            ("lineTo", 2, Paint::Line),
            ("arc", 5, Paint::Arc),
            ("rect", 4, Paint::Rect),
            ("fill", 0, Paint::Fill),
            ("stroke", 0, Paint::Stroke),
            ("clearRect", 4, Paint::DrawRect(RectOp::Clear)),
            ("fillRect", 4, Paint::DrawRect(RectOp::Fill)),
            ("strokeRect", 4, Paint::DrawRect(RectOp::Stroke)),
            ("fillText", 3, Paint::Text(false)),
            ("strokeText", 3, Paint::Text(true)),
            ("save", 0, Paint::Save),
            ("restore", 0, Paint::Restore),
            ("translate", 2, Paint::Transform(0)),
            ("rotate", 1, Paint::Transform(1)),
            ("scale", 2, Paint::Transform(2)),
            ("transform", 6, Paint::Transform(3)),
            ("setTransform", 6, Paint::Transform(4)),
            ("resetTransform", 0, Paint::Transform(5)),
            ("getTransform", 0, Paint::GetTransform),
            ("isContextLost", 0, Paint::IsContextLost),
            ("clip", 0, Paint::Clip),
            ("setLineDash", 1, Paint::SetLineDash),
            ("getLineDash", 0, Paint::GetLineDash),
            ("isPointInPath", 2, Paint::HitTest(false)),
            ("isPointInStroke", 2, Paint::HitTest(true)),
            ("quadraticCurveTo", 4, Paint::Quadratic),
            ("bezierCurveTo", 6, Paint::Bezier),
            ("arcTo", 5, Paint::ArcTo),
            ("createLinearGradient", 4, Paint::Gradient(0)),
            ("createRadialGradient", 6, Paint::Gradient(1)),
            ("createConicGradient", 3, Paint::Gradient(2)),
            ("createPattern", 2, Paint::Pattern),
            ("drawImage", 3, Paint::DrawImage),
            ("getImageData", 4, Paint::GetImageData),
            ("putImageData", 3, Paint::PutImageData),
            ("createImageData", 2, Paint::CreateImageData),
            ("ellipse", 7, Paint::Ellipse),
            ("roundRect", 1, Paint::RoundRect),
            ("reset", 0, Paint::Reset),
        ] {
            let function = self.canvas_function(name, arity, Method::Paint(method));
            self.install_builtin_method(context, name, function);
        }
        let to_data_url = self.canvas_function("toDataURL", 0, Method::ToDataURL);
        self.install_builtin_method(canvas, "toDataURL", to_data_url);
        let to_blob = self.canvas_function("toBlob", 1, Method::ToBlob);
        self.install_builtin_method(canvas, "toBlob", to_blob);
        let image_data = self.builtin(ObjectKind::Ordinary);
        let constructor = self.canvas_function("ImageData", 2, Method::ImageDataConstructor);
        self.link_constructor(constructor, image_data);
        self.define_global("ImageData", constructor);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[image_data.0]
            .properties
            .insert(tag.clone(), Value::String("ImageData".into()));
        self.objects[image_data.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        self.image_data_prototype = Some(image_data);
        // ImageBitmap and OffscreenCanvas complete the canvas pipeline that
        // image-heavy sites (sprite atlases, captcha composition, chart
        // libraries) rely on.
        let bitmap = self.builtin(ObjectKind::Ordinary);
        let constructor = self.canvas_function("ImageBitmap", 0, Method::ImageBitmapInterface);
        self.link_constructor(constructor, bitmap);
        self.define_global("ImageBitmap", constructor);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[bitmap.0]
            .properties
            .insert(tag.clone(), Value::String("ImageBitmap".into()));
        self.objects[bitmap.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        for width in [true, false] {
            self.canvas_accessor(
                bitmap,
                if width { "width" } else { "height" },
                Method::BitmapRead(width),
                None,
            );
        }
        let close = self.canvas_function("close", 0, Method::CloseBitmap);
        self.install_builtin_method(bitmap, "close", close);
        self.image_bitmap_prototype = Some(bitmap);

        let offscreen = self.builtin(ObjectKind::Ordinary);
        let constructor = self.canvas_function("OffscreenCanvas", 2, Method::OffscreenConstructor);
        self.link_constructor(constructor, offscreen);
        self.define_global("OffscreenCanvas", constructor);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[offscreen.0]
            .properties
            .insert(tag.clone(), Value::String("OffscreenCanvas".into()));
        self.objects[offscreen.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        for (name, width) in [("width", true), ("height", false)] {
            self.canvas_accessor(
                offscreen,
                name,
                Method::ReadDimension(width),
                Some(Method::WriteDimension(width)),
            );
        }
        let get_context = self.canvas_function("getContext", 1, Method::GetContext);
        self.install_builtin_method(offscreen, "getContext", get_context);
        let transfer =
            self.canvas_function("transferToImageBitmap", 0, Method::TransferToImageBitmap);
        self.install_builtin_method(offscreen, "transferToImageBitmap", transfer);
        let convert = self.canvas_function("convertToBlob", 0, Method::ConvertToBlob);
        self.install_builtin_method(offscreen, "convertToBlob", convert);
        let create = self.canvas_function("createImageBitmap", 1, Method::CreateImageBitmap);
        self.define_global("createImageBitmap", create);
        for (name, field) in [
            ("fillStyle", PaintField::Fill),
            ("strokeStyle", PaintField::Stroke),
            ("lineWidth", PaintField::LineWidth),
            ("lineCap", PaintField::LineCap),
            ("lineJoin", PaintField::LineJoin),
            ("globalAlpha", PaintField::Alpha),
            ("lineDashOffset", PaintField::DashOffset),
            ("globalCompositeOperation", PaintField::Composite),
            ("imageSmoothingEnabled", PaintField::Smoothing),
            ("shadowBlur", PaintField::Shadow),
            ("miterLimit", PaintField::MiterLimit),
            ("filter", PaintField::Filter),
            ("fontKerning", PaintField::FontKerning),
        ] {
            self.canvas_accessor(
                context,
                name,
                Method::Paint(Paint::Get(field)),
                Some(Method::Paint(Paint::Set(field))),
            );
        }
        for (name, width) in [("width", true), ("height", false)] {
            self.canvas_accessor(
                canvas,
                name,
                Method::ReadDimension(width),
                Some(Method::WriteDimension(width)),
            );
        }
        for (name, field) in TEXT_FIELDS {
            self.canvas_accessor(
                context,
                name,
                Method::Read(field),
                Some(Method::Write(field)),
            );
        }
        self.canvas_accessor(context, "canvas", Method::GetCanvas, None);
        for (index, name) in METRIC_FIELDS.into_iter().enumerate() {
            self.canvas_accessor(metrics, name, Method::ReadMetric(index), None);
        }
        let offscreen_context = self.builtin(ObjectKind::Ordinary);
        self.objects[offscreen_context.0].properties = self.objects[context.0].properties.clone();
        self.objects[offscreen_context.0].descriptors = self.objects[context.0].descriptors.clone();
        let name = "OffscreenCanvasRenderingContext2D";
        let constructor = self.canvas_function(name, 0, Method::Interface);
        self.link_constructor(constructor, offscreen_context);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.symbol_property(
            offscreen_context,
            tag,
            Value::String(name.into()),
            Attributes::data(false, false, true),
        );
        self.define_global(name, constructor);
        Interfaces {
            element: canvas,
            context,
            offscreen_context,
            metrics,
        }
    }

    pub(in crate::js::runtime) fn install_worker_canvas(&mut self) {
        let interfaces = self.install_canvas(None);
        self.worker_canvas = Some(Box::new(WorkerCanvas {
            document: Document::default(),
            interfaces,
            free_surfaces: Vec::new(),
        }));
        self.install_path2d(self.intrinsics.object_prototype.unwrap());
    }

    fn canvas_document(&self) -> &Document {
        if let Some(dom) = &self.dom {
            &dom.document
        } else {
            &self.worker_canvas.as_ref().unwrap().document
        }
    }

    fn canvas_document_mut(&mut self) -> &mut Document {
        if let Some(dom) = &mut self.dom {
            &mut dom.document
        } else {
            &mut self.worker_canvas.as_mut().unwrap().document
        }
    }

    fn canvas_interfaces(&self) -> &Interfaces {
        self.dom.as_ref().map_or_else(
            || &self.worker_canvas.as_ref().unwrap().interfaces,
            |dom| &dom.canvas,
        )
    }

    fn canvas_function(&mut self, name: &str, arity: u8, method: Method) -> ObjectId {
        self.function_builtin(name, arity, Native::Canvas(method))
    }

    fn canvas_accessor(
        &mut self,
        owner: ObjectId,
        name: &str,
        read: Method,
        write: Option<Method>,
    ) {
        let get = self.canvas_function(&format!("get {name}"), 0, read);
        let set = write.map_or(Value::Undefined, |method| {
            Value::Object(self.canvas_function(&format!("set {name}"), 1, method))
        });
        self.objects[owner.0]
            .descriptors
            .insert(name.into(), Attributes::accessor(Value::Object(get), set));
    }

    pub(in crate::js::runtime) fn canvas_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = || arguments.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Interface => Err(Error::new(ErrorKind::Type, "Illegal constructor").into()),
            Method::ImageDataConstructor => self.construct_image_data(arguments),
            Method::OffscreenConstructor => {
                if arguments.len() < 2 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "OffscreenCanvas requires a width and height",
                    )
                    .into());
                }
                let mut size = [0u32; 2];
                for (slot, value) in size.iter_mut().zip(arguments) {
                    let number = self.as_number(value)?.trunc();
                    *slot = if number.is_finite() && number >= 0.0 && number <= f64::from(u32::MAX)
                    {
                        number as u32
                    } else {
                        0
                    };
                }
                self.allocate()?;
                let reused = self
                    .worker_canvas
                    .as_mut()
                    .and_then(|canvas| canvas.free_surfaces.pop());
                let document = self.canvas_document_mut();
                let node = reused.unwrap_or_else(|| {
                    document.create_dom_node(
                        crate::html::NodeKind::Element {
                            namespace: crate::html::Namespace::Html,
                            name: "canvas".into(),
                            attributes: Vec::new(),
                        },
                        Document::ROOT,
                    )
                });
                for (name, value) in [("width", size[0]), ("height", size[1])] {
                    document.set_attribute(node, name.into(), Some(value.to_string()));
                }
                document.canvas_styles.entry(node).or_default();
                let object = self.object(ObjectKind::OffscreenCanvas(node, None))?;
                if let Value::Object(id) = &receiver
                    && let Value::Object(prototype) =
                        self.read_property(&Value::Object(*id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(prototype);
                }
                return Ok(Value::Object(object));
            }
            Method::ImageBitmapInterface => {
                Err(Error::new(ErrorKind::Type, "Illegal constructor").into())
            }
            Method::BitmapRead(width) => {
                if let Value::Object(id) = &receiver
                    && let ObjectKind::ImageBitmap(bitmap) = &self.objects[id.0].kind
                {
                    let value = if bitmap.closed {
                        0
                    } else if width {
                        bitmap.image.width
                    } else {
                        bitmap.image.height
                    };
                    return Ok(Value::Number(f64::from(value)));
                }
                Err(Error::new(ErrorKind::Type, "ImageBitmap receiver required").into())
            }
            Method::CloseBitmap => {
                if let Value::Object(id) = &receiver
                    && let ObjectKind::ImageBitmap(bitmap) = &mut self.objects[id.0].kind
                {
                    bitmap.closed = true;
                }
                Ok(Value::Undefined)
            }
            Method::TransferToImageBitmap => {
                let node = self.offscreen_node(&receiver)?;
                let image = self.canvas_document_mut().canvas_images.remove(&node);
                let image = match image {
                    Some(image) => image,
                    None => {
                        let document = self.canvas_document();
                        let element = document.node(node);
                        let width = dimension(element, true);
                        let height = dimension(element, false);
                        std::sync::Arc::new(
                            crate::resources::RasterImage::transparent(width, height).ok_or_else(
                                || Error::new(ErrorKind::Range, "canvas is too large"),
                            )?,
                        )
                    }
                };
                self.new_bitmap(image)
            }
            Method::ConvertToBlob => {
                let node = self.offscreen_node(&receiver)?;
                let promise = self.host_promise()?;
                let png = self.canvas_png(node)?;
                let blob = self.create_blob(png.unwrap_or_default(), "image/png".into())?;
                self.settle(promise, Value::Object(blob), false);
                Ok(Value::Object(promise))
            }
            Method::CreateImageBitmap => {
                let source = argument();
                let promise = self.host_promise()?;
                let image = self.image_source(&source)?;
                match image {
                    Some((image, _)) => {
                        let bitmap = self.new_bitmap(image)?;
                        self.settle(promise, bitmap, false);
                    }
                    None => {
                        let error = self.dom_exception(
                            "InvalidStateError".into(),
                            "the image could not be decoded".into(),
                        )?;
                        self.settle(promise, error, true);
                    }
                }
                Ok(Value::Object(promise))
            }
            Method::ToDataURL => {
                let node = self.canvas_node(&receiver)?;
                let mime = arguments
                    .first()
                    .filter(|value| !value.nullish())
                    .map(|value| self.as_string(value.clone()))
                    .transpose()?
                    .map(|text| text.to_string_lossy())
                    .unwrap_or_else(|| "image/png".into());
                if !mime.is_empty() && !mime.eq_ignore_ascii_case("image/png") {
                    return Ok(Value::String("data:,".into()));
                }
                let Some(png) = self.canvas_png(node)? else {
                    return Ok(Value::String("data:,".into()));
                };
                use base64::Engine as _;
                let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
                Ok(Value::String(
                    format!("data:image/png;base64,{encoded}").as_str().into(),
                ))
            }
            Method::ToBlob => {
                let callback = argument();
                if !self.callable(&callback) {
                    return Err(Error::new(ErrorKind::Type, "toBlob requires a callback").into());
                }
                let node = self.canvas_node(&receiver)?;
                let mime = arguments
                    .get(1)
                    .filter(|value| !value.nullish())
                    .map(|value| self.as_string(value.clone()))
                    .transpose()?
                    .map(|text| text.to_string_lossy())
                    .unwrap_or_else(|| "image/png".into());
                let mime = if mime.is_empty() || mime.eq_ignore_ascii_case("image/png") {
                    "image/png".to_owned()
                } else {
                    mime
                };
                let blob = if mime == "image/png" {
                    match self.canvas_png(node)? {
                        Some(bytes) => Some(self.create_blob(bytes, mime)?),
                        None => None,
                    }
                } else {
                    None
                };
                let value = blob.map(Value::Object).unwrap_or(Value::Null);
                self.host_promise_then(value, callback)?;
                Ok(Value::Undefined)
            }
            Method::GetContext => {
                let node = self.canvas_node(&receiver)?;
                if arguments.is_empty() {
                    return Err(
                        Error::new(ErrorKind::Type, "getContext requires a context type").into(),
                    );
                }
                let kind = self.as_string(argument())?.to_string_lossy();
                let offscreen = if let Value::Object(owner) = receiver
                    && let ObjectKind::OffscreenCanvas(_, context) = self.objects[owner.0].kind
                {
                    if let Some(context) = context {
                        return Ok(if kind == "2d" {
                            Value::Object(context)
                        } else {
                            Value::Null
                        });
                    }
                    Some(owner)
                } else {
                    None
                };
                if self.dom.is_none() {
                    return match (kind.as_str(), offscreen) {
                        ("2d", Some(owner)) => self.new_offscreen_context(node, owner),
                        _ => Ok(Value::Null),
                    };
                }
                #[cfg(any(target_os = "linux", windows))]
                if kind == "webgpu" {
                    if !self.webgpu_secure()
                        || self
                            .dom
                            .as_ref()
                            .unwrap()
                            .webgl_contexts
                            .contains_key(&node)
                    {
                        return Ok(Value::Null);
                    }
                    if let Some(&id) = self.dom.as_ref().unwrap().canvas_contexts.get(&node) {
                        return Ok(if self.is_gpu_canvas(id) {
                            Value::Object(id)
                        } else {
                            Value::Null
                        });
                    }
                    let id = self.new_gpu_canvas(node, receiver)?;
                    self.dom.as_mut().unwrap().canvas_contexts.insert(node, id);
                    return Ok(Value::Object(id));
                }
                // A canvas keeps a single context mode: asking for a second
                // kind (2d after webgl, or the reverse) yields null.
                if kind == "webgl" || kind == "experimental-webgl" || kind == "webgl2" {
                    if self
                        .dom
                        .as_ref()
                        .unwrap()
                        .canvas_contexts
                        .contains_key(&node)
                    {
                        return Ok(Value::Null);
                    }
                    if let Some(&id) = self.dom.as_ref().unwrap().webgl_contexts.get(&node) {
                        return Ok(if self.webgl_context_matches(id, kind == "webgl2") {
                            Value::Object(id)
                        } else {
                            Value::Null
                        });
                    }
                    if let Some(options @ Value::Object(_)) = arguments.get(1)
                        && self
                            .read_property(options, &"failIfMajorPerformanceCaveat".into())?
                            .truthy()
                    {
                        return Ok(Value::Null);
                    }
                    let value = self.new_webgl_context(node, kind == "webgl2")?;
                    if let Value::Object(id) = value {
                        self.dom.as_mut().unwrap().webgl_contexts.insert(node, id);
                        return Ok(Value::Object(id));
                    }
                    return Ok(Value::Null);
                }
                if kind != "2d" {
                    return Ok(Value::Null);
                }
                if self
                    .dom
                    .as_ref()
                    .unwrap()
                    .webgl_contexts
                    .contains_key(&node)
                {
                    return Ok(Value::Null);
                }
                if let Some(&id) = self.dom.as_ref().unwrap().canvas_contexts.get(&node) {
                    return Ok(
                        if matches!(self.objects[id.0].kind, ObjectKind::Canvas2d(..)) {
                            Value::Object(id)
                        } else {
                            Value::Null
                        },
                    );
                }
                if let Some(owner) = offscreen {
                    return self.new_offscreen_context(node, owner);
                }
                let id = self.object(ObjectKind::Canvas2d(node, None))?;
                let dom = self.dom.as_mut().unwrap();
                dom.document.canvas_styles.entry(node).or_default();
                self.objects[id.0].prototype = Some(dom.canvas.context);
                dom.canvas_contexts.insert(node, id);
                Ok(Value::Object(id))
            }
            Method::ReadDimension(width) => {
                let node = self.canvas_node(&receiver)?;
                let element = self.canvas_document().node(node);
                Ok(Value::Number(f64::from(dimension(element, width))))
            }
            Method::WriteDimension(width) => {
                let node = self.canvas_node(&receiver)?;
                let value = to_u32(self.as_number(argument())?);
                let (name, default) = if width {
                    ("width", 300)
                } else {
                    ("height", 150)
                };
                let value = if value <= i32::MAX as u32 {
                    value
                } else {
                    default
                };
                self.allocate()?;
                self.canvas_document_mut().set_attribute(
                    node,
                    name.into(),
                    Some(value.to_string()),
                );
                Ok(Value::Undefined)
            }
            Method::ReadMetric(index) => {
                if let Value::Object(id) = receiver
                    && let ObjectKind::CanvasTextMetrics(values) = &self.objects[id.0].kind
                {
                    return Ok(Value::Number(values[index]));
                }
                Err(Error::new(ErrorKind::Type, "TextMetrics receiver required").into())
            }
            Method::AddColorStop => {
                let Value::Object(gradient) = receiver else {
                    return Err(
                        Error::new(ErrorKind::Type, "CanvasGradient receiver required").into(),
                    );
                };
                let color = self
                    .as_string(arguments.get(1).cloned().unwrap_or(Value::Undefined))?
                    .to_string_lossy();
                self.charge(1)?;
                let stops = match self.objects[gradient.0]
                    .properties
                    .get(&PropertyKey::from("\u{0}stops"))
                {
                    Some(Value::Object(stops)) => *stops,
                    _ => {
                        let stops = self.object(ObjectKind::Array(0))?;
                        self.objects[gradient.0]
                            .properties
                            .insert("\u{0}stops".into(), Value::Object(stops));
                        stops
                    }
                };
                let length = self.array_like_length(stops)?;
                self.set_property(
                    stops,
                    length.to_string().as_str().into(),
                    Value::String(color.as_str().into()),
                )?;
                return Ok(Value::Undefined);
            }
            method => {
                let (node, offscreen) = self.canvas_context_node(receiver)?;
                match method {
                    Method::GetCanvas => match offscreen {
                        Some(owner) => Ok(Value::Object(owner)),
                        None => self.dom_value(Some(node)),
                    },
                    Method::Read(field) => Ok(self.read_canvas_style(node, field)),
                    Method::Write(field) => self.write_canvas_style(node, field, argument()),
                    Method::MeasureText => {
                        if arguments.is_empty() {
                            return Err(
                                Error::new(ErrorKind::Type, "measureText requires text").into()
                            );
                        }
                        let text = self.as_string(argument())?.to_string_lossy();
                        self.measure_canvas_text(node, &text)
                    }
                    Method::Paint(method) => self.canvas_paint(node, method, arguments),
                    _ => unreachable!(),
                }
            }
        }
    }

    fn new_offscreen_context(&mut self, node: NodeId, owner: ObjectId) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::Canvas2d(node, Some(owner)))?;
        self.objects[id.0].prototype = Some(self.canvas_interfaces().offscreen_context);
        self.objects[owner.0].kind = ObjectKind::OffscreenCanvas(node, Some(id));
        Ok(Value::Object(id))
    }

    fn canvas_paint(
        &mut self,
        node: NodeId,
        method: Paint,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| args.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Paint::Get(field) => {
                let style = &self.canvas_document().canvas_styles[&node];
                match field {
                    PaintField::LineWidth => return Ok(Value::Number(style.line_width)),
                    PaintField::LineCap => return Ok(Value::String(style.line_cap.into())),
                    PaintField::LineJoin => return Ok(Value::String(style.line_join.into())),
                    PaintField::Alpha => return Ok(Value::Number(style.global_alpha)),
                    PaintField::DashOffset => return Ok(Value::Number(style.dash_offset)),
                    PaintField::Composite => return Ok(Value::String("source-over".into())),
                    PaintField::Smoothing => return Ok(Value::Boolean(true)),
                    PaintField::Shadow => {
                        return Ok(Value::Number(0.0));
                    }
                    PaintField::MiterLimit => return Ok(Value::Number(style.miter_limit)),
                    PaintField::Filter => return Ok(Value::String("none".into())),
                    PaintField::FontKerning => return Ok(Value::String("auto".into())),
                    _ => {}
                }
                let crate::css::Color(r, g, b, a) = if matches!(field, PaintField::Fill) {
                    style.fill
                } else {
                    style.stroke
                };
                let text = if a == 255 {
                    format!("#{r:02x}{g:02x}{b:02x}")
                } else {
                    format!("rgba({r}, {g}, {b}, {})", f64::from(a) / 255.0)
                };
                return Ok(Value::String(text.as_str().into()));
            }
            Paint::Set(field) => match field {
                PaintField::LineWidth => {
                    let value = self.as_number(arg(0))?;
                    if value.is_finite() && value > 0.0 {
                        self.canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap()
                            .line_width = value;
                    }
                }
                PaintField::LineCap => {
                    let value = self.as_string(arg(0))?.to_string_lossy();
                    if let Some(value) = keyword(&value, &["butt", "round", "square"]) {
                        self.canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap()
                            .line_cap = value;
                    }
                }
                PaintField::LineJoin => {
                    let value = self.as_string(arg(0))?.to_string_lossy();
                    if let Some(value) = keyword(&value, &["miter", "round", "bevel"]) {
                        self.canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap()
                            .line_join = value;
                    }
                }
                PaintField::Alpha => {
                    let value = self.as_number(arg(0))?;
                    let style = self
                        .canvas_document_mut()
                        .canvas_styles
                        .get_mut(&node)
                        .unwrap();
                    style.global_alpha = if value.is_finite() {
                        value.clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                }
                PaintField::DashOffset => {
                    let value = self.as_number(arg(0))?;
                    if value.is_finite() {
                        self.canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap()
                            .dash_offset = value;
                    }
                }
                PaintField::MiterLimit => {
                    let value = self.as_number(arg(0))?;
                    if value.is_finite() && value > 0.0 {
                        self.canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap()
                            .miter_limit = value;
                    }
                }
                PaintField::Composite
                | PaintField::Smoothing
                | PaintField::Shadow
                | PaintField::Filter
                | PaintField::FontKerning => {}
                PaintField::Fill | PaintField::Stroke => {
                    // Gradients and patterns are accepted; their first stop is
                    // used as the flat colour because the rasterizer has no
                    // gradient support.
                    if let Value::Object(id) = arg(0) {
                        let stops = self.read_property(&Value::Object(id), &"\u{0}stops".into())?;
                        let color = if let Value::Object(list) = stops {
                            let length = self.array_like_length(list)?;
                            let mut color = None;
                            for index in 0..length {
                                let item = self.read_property(
                                    &Value::Object(list),
                                    &index.to_string().as_str().into(),
                                )?;
                                if let Value::String(text) = item
                                    && let Some(parsed) =
                                        crate::css::canvas_color(&text.to_string_lossy())
                                {
                                    color = Some(parsed);
                                }
                            }
                            color
                        } else {
                            None
                        };
                        if let Some(color) = color {
                            let style = self
                                .canvas_document_mut()
                                .canvas_styles
                                .get_mut(&node)
                                .unwrap();
                            if matches!(field, PaintField::Fill) {
                                style.fill = color;
                            } else {
                                style.stroke = color;
                            }
                        }
                        return Ok(Value::Undefined);
                    }
                    let value = self.as_string(arg(0))?.to_string_lossy();
                    if let Some(color) = crate::css::canvas_color(&value) {
                        let style = self
                            .canvas_document_mut()
                            .canvas_styles
                            .get_mut(&node)
                            .unwrap();
                        if matches!(field, PaintField::Fill) {
                            style.fill = color;
                        } else {
                            style.stroke = color;
                        }
                    }
                }
            },
            Paint::Save => {
                let style = self
                    .canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap();
                let mut snapshot = style.clone();
                snapshot.path = Vec::new();
                snapshot.stack = Vec::new();
                if style.stack.len() < 64 {
                    style.stack.push(snapshot);
                }
                return Ok(Value::Undefined);
            }
            Paint::Restore => {
                let style = self
                    .canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap();
                if let Some(mut snapshot) = style.stack.pop() {
                    snapshot.path = std::mem::take(&mut style.path);
                    snapshot.stack = std::mem::take(&mut style.stack);
                    *style = snapshot;
                }
                return Ok(Value::Undefined);
            }
            Paint::IsContextLost => {
                return Ok(Value::Boolean(
                    !self.canvas_document().canvas_styles.contains_key(&node),
                ));
            }
            Paint::GetTransform => {
                let values =
                    self.array_values(self.canvas_transform(node).into_iter().map(Value::Number))?;
                let ctor = self.property(&Value::Object(ObjectId::GLOBAL), &"DOMMatrix".into());
                return self.construct(ctor, vec![values]);
            }
            Paint::Transform(kind) => {
                let mut values = [0.0; 6];
                let count = match kind {
                    0 => 2,
                    1 => 1,
                    2 => 2,
                    3 | 4 => 6,
                    _ => 0,
                };
                if count > 0 && !self.canvas_numbers(&args, 0, &mut values[..count])? {
                    return Ok(Value::Undefined);
                }
                let style = self
                    .canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap();
                let current = style.transform;
                let next = match kind {
                    0 => [
                        current[0],
                        current[1],
                        current[2],
                        current[3],
                        current[4] + values[0],
                        current[5] + values[1],
                    ],
                    1 => {
                        let (sin, cos) = values[0].sin_cos();
                        multiply(current, [cos, sin, -sin, cos, 0.0, 0.0])
                    }
                    2 => multiply(current, [values[0], 0.0, 0.0, values[1], 0.0, 0.0]),
                    3 => multiply(current, values),
                    4 => {
                        if count == 6 && values.iter().any(|value| !value.is_finite()) {
                            current
                        } else {
                            values
                        }
                    }
                    _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                };
                style.transform = next;
                return Ok(Value::Undefined);
            }
            Paint::Clip => {
                let path = self
                    .path2d_argument(node, &arg(0))
                    .or_else(|| Some(self.canvas_document().canvas_styles[&node].path.clone()));
                let style = self
                    .canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap();
                if let Some(path) = path
                    && !path.is_empty()
                    && style.clip.len() < 32
                {
                    // Paths are stored in device space, so the rasterizer
                    // replays them verbatim; successive clips intersect.
                    style.clip.push(path);
                }
                return Ok(Value::Undefined);
            }
            Paint::SetLineDash => {
                let mut values = Vec::new();
                if let Value::Object(list) = arg(0) {
                    let length = self.array_like_length(list)?;
                    for index in 0..length.min(32) {
                        let item = self.read_property(
                            &Value::Object(list),
                            &index.to_string().as_str().into(),
                        )?;
                        let value = self.as_number(item)?;
                        if value.is_finite() && value >= 0.0 {
                            values.push(value);
                        }
                    }
                }
                self.canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap()
                    .dash = values;
                return Ok(Value::Undefined);
            }
            Paint::GetLineDash => {
                let dash = self
                    .canvas_document()
                    .canvas_styles
                    .get(&node)
                    .map(|style| style.dash.clone())
                    .unwrap_or_default();
                return self.array_values(dash.into_iter().map(Value::Number));
            }
            Paint::Noop => return Ok(Value::Undefined),
            Paint::DrawImage => {
                let source_value = arg(0);
                if !matches!(source_value, Value::Object(_)) {
                    return Err(
                        Error::new(ErrorKind::Type, "drawImage requires an image source").into(),
                    );
                }
                let Some((image, [intrinsic_width, intrinsic_height])) =
                    self.image_source(&source_value)?
                else {
                    // A closed or undecodable image is a silent no-op.
                    return Ok(Value::Undefined);
                };
                let count = args.len();
                let expected = match count {
                    3 => 2,
                    5 => 4,
                    9 => 8,
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "drawImage requires 3, 5, or 9 arguments",
                        )
                        .into());
                    }
                };
                let mut numbers = [0.0; 8];
                for (offset, number) in numbers.iter_mut().enumerate().take(expected) {
                    let value = self.as_number(arg(1 + offset))?;
                    if !value.is_finite() {
                        return Ok(Value::Undefined);
                    }
                    *number = value;
                }
                let (mut source, dest) = match expected {
                    2 => (
                        [0.0, 0.0, intrinsic_width, intrinsic_height],
                        [numbers[0], numbers[1], intrinsic_width, intrinsic_height],
                    ),
                    4 => (
                        [0.0, 0.0, intrinsic_width, intrinsic_height],
                        [numbers[0], numbers[1], numbers[2], numbers[3]],
                    ),
                    _ => (
                        [numbers[0], numbers[1], numbers[2], numbers[3]],
                        [numbers[4], numbers[5], numbers[6], numbers[7]],
                    ),
                };
                if source[2] < 0.0 {
                    source[0] += source[2];
                    source[2] = -source[2];
                }
                if source[3] < 0.0 {
                    source[1] += source[3];
                    source[3] = -source[3];
                }
                if source[2] == 0.0
                    || source[3] == 0.0
                    || dest[2] <= 0.0
                    || dest[3] <= 0.0
                    || intrinsic_width <= 0.0
                    || intrinsic_height <= 0.0
                {
                    return Ok(Value::Undefined);
                }
                // Canvas bitmaps may carry more pixels than CSS pixels (for a
                // device-pixel-ratio), so source rectangles are given in CSS
                // pixels and scaled into the bitmap here.
                let scale_x = f64::from(image.pixel_width) / intrinsic_width;
                let scale_y = f64::from(image.pixel_height) / intrinsic_height;
                let source_pixels = [
                    source[0] * scale_x,
                    source[1] * scale_y,
                    source[2] * scale_x,
                    source[3] * scale_y,
                ];
                let transform = self.canvas_transform(node);
                self.render_canvas(
                    node,
                    CanvasDraw::Image {
                        pixels: &image.pixels,
                        stride: image.pixel_width as usize * 4,
                        width: image.pixel_width,
                        height: image.pixel_height,
                        source: source_pixels,
                        dest,
                        transform,
                    },
                )?;
                return Ok(Value::Undefined);
            }
            Paint::HitTest(stroke) => {
                let (path, start) = if let Some(path) = self.path2d_argument(node, &arg(0)) {
                    (path, 1)
                } else {
                    (self.canvas_document().canvas_styles[&node].path.clone(), 0)
                };
                let mut point = [0.0; 2];
                if !self.canvas_numbers(&args, start, &mut point)? {
                    return Ok(Value::Boolean(false));
                }
                // Paths are in device space, so the query point goes through
                // the current transform as well.
                let point = self.canvas_point(node, point[0], point[1]);
                let even_odd = matches!(arg(start + 2), Value::String(value)
                    if value.to_string_lossy() == "evenodd");
                let width = self.canvas_document().canvas_styles[&node].line_width;
                let inside = if stroke {
                    path_stroke_hit(&path, point, width)
                } else {
                    path_hit(&path, point, even_odd)
                };
                return Ok(Value::Boolean(inside));
            }
            Paint::Reset => {
                let document = self.canvas_document_mut();
                document
                    .canvas_styles
                    .insert(node, CanvasTextStyle::default());
                document.canvas_images.remove(&node);
                document.revision = document.revision.wrapping_add(1);
                return Ok(Value::Undefined);
            }
            Paint::GetImageData => {
                let mut area = [0.0; 4];
                if !self.canvas_numbers(&args, 0, &mut area)? {
                    return Err(Error::new(ErrorKind::Type, "invalid ImageData rectangle").into());
                }
                let [mut x, mut y, width, height] = area.map(f64::trunc);
                if width == 0.0 || height == 0.0 {
                    return self.index_size("getImageData requires a nonzero rectangle");
                }
                x += width.min(0.0);
                y += height.min(0.0);
                let (width, height) = (width.abs(), height.abs());
                let pixels = (width * height) as u64;
                if pixels > 64 * 1024 * 1024 {
                    return self.index_size("getImageData rectangle is too large");
                }
                self.charge(1 + pixels as usize)?;
                let mut bytes = vec![0u8; pixels as usize * 4];
                let document = self.canvas_document();
                if let Some(image) = document.canvas_images.get(&node) {
                    let canvas_width = f64::from(image.pixel_width).max(1.0);
                    let canvas_height = f64::from(image.pixel_height).max(1.0);
                    let scale_x =
                        canvas_width / f64::from(dimension(document.node(node), true)).max(1.0);
                    let scale_y =
                        canvas_height / f64::from(dimension(document.node(node), false)).max(1.0);
                    for row in 0..height as usize {
                        let source_y = ((y + row as f64) * scale_y).floor();
                        if source_y < 0.0 || source_y >= canvas_height {
                            continue;
                        }
                        for column in 0..width as usize {
                            let source_x = ((x + column as f64) * scale_x).floor();
                            if source_x < 0.0 || source_x >= canvas_width {
                                continue;
                            }
                            let index = (source_y as usize * image.pixel_width as usize
                                + source_x as usize)
                                * 4;
                            if index + 4 > image.pixels.len() {
                                continue;
                            }
                            let word = u32::from_ne_bytes(
                                image.pixels[index..index + 4].try_into().unwrap(),
                            );
                            let alpha = (word >> 24) as u8;
                            let straight = |channel: u32| {
                                if alpha == 0 {
                                    0
                                } else {
                                    ((channel.min(255) * 255 + u32::from(alpha) / 2)
                                        / u32::from(alpha))
                                    .min(255) as u8
                                }
                            };
                            let target = (row * width as usize + column) * 4;
                            bytes[target] = straight((word >> 16) & 0xff);
                            bytes[target + 1] = straight((word >> 8) & 0xff);
                            bytes[target + 2] = straight(word & 0xff);
                            bytes[target + 3] = alpha;
                        }
                    }
                }
                return self.new_image_data(width as usize, height as usize, bytes);
            }
            Paint::PutImageData => {
                let Value::Object(image) = arg(0) else {
                    return Err(
                        Error::new(ErrorKind::Type, "putImageData requires an ImageData").into(),
                    );
                };
                let Some((width, height)) = self.image_data_size(image) else {
                    return Err(
                        Error::new(ErrorKind::Type, "putImageData requires an ImageData").into(),
                    );
                };
                let data = self.read_property(&Value::Object(image), &"data".into())?;
                let bytes = match data {
                    Value::Object(view) => self.buffer_source(view).unwrap_or_default().to_vec(),
                    _ => {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "putImageData requires an ImageData",
                        )
                        .into());
                    }
                };
                let mut offset = [0.0; 2];
                for (index, slot) in offset.iter_mut().enumerate() {
                    let value = self.as_number(arg(1 + index))?;
                    *slot = if value.is_finite() {
                        value.trunc()
                    } else {
                        0.0
                    };
                }
                let (offset_x, offset_y) = (offset[0], offset[1]);
                let document_width = dimension(self.canvas_document().node(node), true);
                let document_height = dimension(self.canvas_document().node(node), false);
                {
                    let document = self.canvas_document_mut();
                    let Some(bitmap) =
                        document.canvas_surface(node, document_width, document_height, false)
                    else {
                        return Ok(Value::Undefined);
                    };
                    for row in 0..height {
                        let target_y = offset_y as i64 + row as i64;
                        if target_y < 0 || target_y >= i64::from(bitmap.height) {
                            continue;
                        }
                        for column in 0..width {
                            let target_x = offset_x as i64 + column as i64;
                            if target_x < 0 || target_x >= i64::from(bitmap.width) {
                                continue;
                            }
                            let source = (row * width + column) * 4;
                            if source + 4 > bytes.len() {
                                continue;
                            }
                            let (red, green, blue, alpha) = (
                                bytes[source],
                                bytes[source + 1],
                                bytes[source + 2],
                                bytes[source + 3],
                            );
                            let premultiply =
                                |channel: u8| (u32::from(channel) * u32::from(alpha) + 127) / 255;
                            let word = u32::from(alpha) << 24
                                | premultiply(red) << 16
                                | premultiply(green) << 8
                                | premultiply(blue);
                            let stride = bitmap.pixel_width as usize * 4;
                            let index = target_y as usize * stride + target_x as usize * 4;
                            if index + 4 <= bitmap.pixels.len() {
                                bitmap.pixels[index..index + 4]
                                    .copy_from_slice(&word.to_ne_bytes());
                            }
                        }
                    }
                    document.revision = document.revision.wrapping_add(1);
                }
                return Ok(Value::Undefined);
            }
            Paint::CreateImageData => {
                let first = arg(0);
                if let Value::Object(id) = first
                    && let Some((width, height)) = self.image_data_size(id)
                {
                    self.charge(1 + width * height)?;
                    return self.new_image_data(width, height, vec![0u8; width * height * 4]);
                }
                let mut size = [0.0; 2];
                if !self.canvas_numbers(&args, 0, &mut size)? {
                    return Err(
                        Error::new(ErrorKind::Type, "createImageData requires a size").into(),
                    );
                }
                let (width, height) = (size[0].trunc(), size[1].trunc());
                if !(width > 0.0) || !(height > 0.0) {
                    return self.index_size("createImageData requires a positive size");
                }
                if width * height > 64.0 * 1024.0 * 1024.0 {
                    return self.index_size("createImageData size is too large");
                }
                let bytes = vec![0u8; (width * height) as usize * 4];
                return self.new_image_data(width as usize, height as usize, bytes);
            }
            Paint::Ellipse => {
                let mut values = [0.0; 7];
                if self.canvas_numbers(&args, 0, &mut values)? {
                    let [x, y, radius_x, radius_y, rotation, start, end] = values;
                    if radius_x < 0.0 || radius_y < 0.0 {
                        return self.index_size("Canvas ellipse radii must be nonnegative");
                    }
                    let counter = arg(7).truthy();
                    let mut delta = end - start;
                    let tau = std::f64::consts::TAU;
                    if counter && delta > 0.0 {
                        delta -= tau * (delta / tau).ceil();
                    } else if !counter && delta < 0.0 {
                        delta += tau * (-delta / tau).ceil();
                    }
                    let (sin_rotation, cos_rotation) = rotation.sin_cos();
                    let steps = 48;
                    for step in 0..=steps {
                        let angle = start + delta * f64::from(step) / f64::from(steps);
                        let (sin, cos) = angle.sin_cos();
                        let point_x =
                            x + radius_x * cos * cos_rotation - radius_y * sin * sin_rotation;
                        let point_y =
                            y + radius_x * cos * sin_rotation + radius_y * sin * cos_rotation;
                        let [point_x, point_y] = self.canvas_point(node, point_x, point_y);
                        self.push_canvas_path(
                            node,
                            if step == 0 {
                                PathPart::Move(point_x, point_y)
                            } else {
                                PathPart::Line(point_x, point_y)
                            },
                        );
                    }
                }
            }
            Paint::RoundRect => {
                let mut rect = [0.0; 4];
                if !self.canvas_numbers(&args, 0, &mut rect)? || rect[2] < 0.0 || rect[3] < 0.0 {
                    return Ok(Value::Undefined);
                }
                let [x, y, width, height] = rect;
                let mut radii = [0.0f64; 4];
                match arg(4) {
                    Value::Object(list) => {
                        let length = self.array_like_length(list)?;
                        let count = length.min(4) as usize;
                        for index in 0..count {
                            let item = self.read_property(
                                &Value::Object(list),
                                &index.to_string().as_str().into(),
                            )?;
                            radii[index] = self.as_number(item)?.max(0.0);
                        }
                        for index in count..4 {
                            radii[index] = radii[0];
                        }
                    }
                    Value::Undefined if args.len() <= 4 => return Ok(Value::Undefined),
                    value => {
                        let radius = self.as_number(value)?.max(0.0);
                        radii = [radius; 4];
                    }
                }
                let limit = (width / 2.0).min(height / 2.0);
                for radius in &mut radii {
                    *radius = radius.min(limit);
                }
                let [top_left, top_right, bottom_right, bottom_left] = radii;
                let mut path = Vec::with_capacity(40);
                {
                    let point = |path: &mut Vec<PathPart>, x: f64, y: f64| {
                        let [x, y] = self.canvas_point(node, x, y);
                        path.push(PathPart::Line(x, y));
                    };
                    let [start_x, start_y] = self.canvas_point(node, x + top_left, y);
                    path.push(PathPart::Move(start_x, start_y));
                    point(&mut path, x + width - top_right, y);
                    for step in 1..=8 {
                        let angle = -std::f64::consts::FRAC_PI_2
                            + std::f64::consts::FRAC_PI_2 * f64::from(step) / 8.0;
                        let (sin, cos) = angle.sin_cos();
                        point(
                            &mut path,
                            x + width - top_right + top_right * cos,
                            y + top_right + top_right * sin,
                        );
                    }
                    point(&mut path, x + width, y + height - bottom_right);
                    for step in 1..=8 {
                        let angle = std::f64::consts::FRAC_PI_2 * f64::from(step) / 8.0;
                        let (sin, cos) = angle.sin_cos();
                        point(
                            &mut path,
                            x + width - bottom_right + bottom_right * cos,
                            y + height - bottom_right + bottom_right * sin,
                        );
                    }
                    point(&mut path, x + bottom_left, y + height);
                    for step in 1..=8 {
                        let angle = std::f64::consts::FRAC_PI_2
                            + std::f64::consts::FRAC_PI_2 * f64::from(step) / 8.0;
                        let (sin, cos) = angle.sin_cos();
                        point(
                            &mut path,
                            x + bottom_left + bottom_left * cos,
                            y + height - bottom_left + bottom_left * sin,
                        );
                    }
                    point(&mut path, x, y + top_left);
                    for step in 1..=8 {
                        let angle = std::f64::consts::PI
                            + std::f64::consts::FRAC_PI_2 * f64::from(step) / 8.0;
                        let (sin, cos) = angle.sin_cos();
                        point(
                            &mut path,
                            x + top_left + top_left * cos,
                            y + top_left + top_left * sin,
                        );
                    }
                }
                path.push(PathPart::Close);
                for part in path {
                    self.push_canvas_path(node, part);
                }
            }
            Paint::Gradient(kind) => {
                let _ = kind;
                let gradient = self.object(ObjectKind::Ordinary)?;
                if let Some(prototype) = self.canvas_gradient {
                    self.objects[gradient.0].prototype = Some(prototype);
                }
                let stops = self.object(ObjectKind::Array(0))?;
                self.objects[gradient.0]
                    .properties
                    .insert("\u{0}stops".into(), Value::Object(stops));
                return Ok(Value::Object(gradient));
            }
            Paint::Pattern => {
                let pattern = self.object(ObjectKind::Ordinary)?;
                return Ok(Value::Object(pattern));
            }
            Paint::Begin => self
                .canvas_document_mut()
                .canvas_styles
                .get_mut(&node)
                .unwrap()
                .path
                .clear(),
            Paint::Close => self.push_canvas_path(node, PathPart::Close),
            Paint::Move | Paint::Line => {
                let mut xy = [0.0; 2];
                if self.canvas_numbers(&args, 0, &mut xy)? {
                    let [x, y] = self.canvas_point(node, xy[0], xy[1]);
                    let part = if matches!(method, Paint::Move) {
                        PathPart::Move(x, y)
                    } else {
                        PathPart::Line(x, y)
                    };
                    self.push_canvas_path(node, part);
                }
            }
            Paint::Quadratic => {
                let mut values = [0.0; 4];
                if self.canvas_numbers(&args, 0, &mut values)? {
                    let start =
                        super::path2d::path_end(&self.canvas_document().canvas_styles[&node].path);
                    let control = self.canvas_point(node, values[0], values[1]);
                    let end = self.canvas_point(node, values[2], values[3]);
                    let mut parts = Vec::new();
                    super::path2d::flatten_quadratic(start, control, end, &mut parts);
                    for part in parts {
                        self.push_canvas_path(node, part);
                    }
                }
            }
            Paint::Bezier => {
                let mut values = [0.0; 6];
                if self.canvas_numbers(&args, 0, &mut values)? {
                    let start =
                        super::path2d::path_end(&self.canvas_document().canvas_styles[&node].path);
                    let control1 = self.canvas_point(node, values[0], values[1]);
                    let control2 = self.canvas_point(node, values[2], values[3]);
                    let end = self.canvas_point(node, values[4], values[5]);
                    let mut parts = Vec::new();
                    super::path2d::flatten_cubic(start, control1, control2, end, &mut parts);
                    for part in parts {
                        self.push_canvas_path(node, part);
                    }
                }
            }
            Paint::ArcTo => {
                let mut values = [0.0; 5];
                if self.canvas_numbers(&args, 0, &mut values)? {
                    let start =
                        super::path2d::path_end(&self.canvas_document().canvas_styles[&node].path);
                    let corner = self.canvas_point(node, values[0], values[1]);
                    let end = self.canvas_point(node, values[2], values[3]);
                    let radius = values[4].max(0.0) * self.canvas_scale(node);
                    let mut parts = Vec::new();
                    super::path2d::arc_to(start, corner, end, radius, &mut parts);
                    for part in parts {
                        self.push_canvas_path(node, part);
                    }
                }
            }
            Paint::Arc => {
                let mut arc = [0.0; 5];
                if self.canvas_numbers(&args, 0, &mut arc)? {
                    if arc[2] < 0.0 {
                        return Err(Error::new(
                            ErrorKind::Range,
                            "Canvas arc radius must be nonnegative",
                        )
                        .into());
                    }
                    let [x, y] = self.canvas_point(node, arc[0], arc[1]);
                    let scale = self.canvas_scale(node);
                    arc[0] = x;
                    arc[1] = y;
                    arc[2] *= scale;
                    self.push_canvas_path(node, PathPart::Arc(arc, arg(5).truthy()));
                }
            }
            Paint::Rect => {
                let mut rect = [0.0; 4];
                if self.canvas_numbers(&args, 0, &mut rect)? {
                    let rect = self.canvas_rect(node, rect);
                    self.push_canvas_path(node, PathPart::Rect(rect));
                }
            }
            Paint::Fill | Paint::Stroke => {
                let stroke = matches!(method, Paint::Stroke);
                let (path, rule_at) = if let Some(path) = self.path2d_argument(node, &arg(0)) {
                    (path, 1)
                } else {
                    (self.canvas_document().canvas_styles[&node].path.clone(), 0)
                };
                let even_odd = !stroke
                    && matches!(arg(rule_at), Value::String(value)
                        if value.to_string_lossy() == "evenodd");
                self.render_canvas(
                    node,
                    CanvasDraw::Path {
                        path: &path,
                        stroke,
                        even_odd,
                    },
                )?;
            }
            Paint::DrawRect(operation) => {
                let mut rect = [0.0; 4];
                if self.canvas_numbers(&args, 0, &mut rect)? {
                    let rect = self.canvas_rect(node, rect);
                    self.render_canvas(node, CanvasDraw::Rect(rect, operation))?;
                }
            }
            Paint::Text(stroke) => {
                let mut values = [0.0; 3];
                let count = if args.len() > 3 { 3 } else { 2 };
                if self.canvas_numbers(&args, 1, &mut values[..count])?
                    && (count == 2 || values[2] > 0.0)
                {
                    let [x, y] = self.canvas_point(node, values[0], values[1]);
                    values[0] = x;
                    values[1] = y;
                    let text = self.as_string(arg(0))?.to_string_lossy();
                    self.charge(1 + text.len())?;
                    self.render_canvas(
                        node,
                        CanvasDraw::Text {
                            text: &text,
                            x: values[0],
                            y: values[1],
                            max_width: (count == 3).then_some(values[2]),
                            stroke,
                        },
                    )?;
                }
            }
        }
        Ok(Value::Undefined)
    }

    fn index_size(&mut self, message: &str) -> RuntimeResult<Value> {
        Err(Fault::Throw(
            self.dom_exception("IndexSizeError".into(), message.into())?,
        ))
    }

    /// Builds an `ImageData` whose pixels live in a Uint8ClampedArray, as the
    /// specification requires (data is non-premultiplied RGBA).
    fn new_image_data(
        &mut self,
        width: usize,
        height: usize,
        bytes: Vec<u8>,
    ) -> RuntimeResult<Value> {
        let object = self.object(ObjectKind::Ordinary)?;
        if let Some(prototype) = self.image_data_prototype {
            self.objects[object.0].prototype = Some(prototype);
        }
        let length = width.saturating_mul(height).saturating_mul(4);
        let buffer = self.array_buffer(bytes)?;
        let data = self.byte_view(crate::js::runtime::binary::View {
            tracking: false,
            buffer,
            offset: 0,
            length,
            element: crate::js::runtime::binary::Element::U8Clamped,
        })?;
        for (name, value) in [
            ("width", Value::Number(width as f64)),
            ("height", Value::Number(height as f64)),
            ("data", data),
        ] {
            self.objects[object.0].properties.insert(name.into(), value);
            self.objects[object.0]
                .descriptors
                .insert(name.into(), Attributes::data(false, true, true));
        }
        Ok(Value::Object(object))
    }

    fn image_data_size(&self, id: ObjectId) -> Option<(usize, usize)> {
        let ObjectKind::Ordinary = self.objects[id.0].kind else {
            return None;
        };
        let width = match self.objects[id.0]
            .properties
            .get(&PropertyKey::from("width"))
        {
            Some(Value::Number(value)) if *value > 0.0 => *value as usize,
            _ => return None,
        };
        let height = match self.objects[id.0]
            .properties
            .get(&PropertyKey::from("height"))
        {
            Some(Value::Number(value)) if *value > 0.0 => *value as usize,
            _ => return None,
        };
        Some((width, height))
    }

    fn construct_image_data(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let first = arguments.first().cloned().unwrap_or(Value::Undefined);
        if let Value::Object(id) = first
            && matches!(
                self.objects[id.0].kind,
                ObjectKind::TypedArray(_) | ObjectKind::ArrayBuffer(_) | ObjectKind::DataView(_)
            )
        {
            let bytes = self.buffer_source(id).unwrap_or_default().to_vec();
            let width = self
                .as_number(arguments.get(1).cloned().unwrap_or(Value::Undefined))?
                .trunc();
            let height = match arguments.get(2) {
                Some(value) if !value.nullish() => self.as_number(value.clone())?.trunc(),
                _ => {
                    if width <= 0.0 {
                        0.0
                    } else {
                        (bytes.len() as f64 / (4.0 * width)).floor()
                    }
                }
            };
            if !(width > 0.0) || !(height > 0.0) {
                return self.index_size("ImageData requires a positive size");
            }
            let length = (width * height) as usize * 4;
            if bytes.len() < length {
                return self.index_size("ImageData buffer is too short");
            }
            let mut pixels = bytes[..length].to_vec();
            pixels.resize(length, 0);
            return self.new_image_data(width as usize, height as usize, pixels);
        }
        let width = self.as_number(first)?.trunc();
        let height = self
            .as_number(arguments.get(1).cloned().unwrap_or(Value::Undefined))?
            .trunc();
        if !(width > 0.0) || !(height > 0.0) {
            return self.index_size("ImageData requires a positive size");
        }
        if width * height > 64.0 * 1024.0 * 1024.0 {
            return self.index_size("ImageData size is too large");
        }
        self.charge(1 + (width * height) as usize)?;
        let bytes = vec![0u8; (width * height) as usize * 4];
        self.new_image_data(width as usize, height as usize, bytes)
    }

    /// Encodes a canvas as PNG. The raster stores premultiplied ARGB in
    /// native byte order; PNG wants straight RGBA.
    fn canvas_png(&mut self, node: NodeId) -> RuntimeResult<Option<Vec<u8>>> {
        let (width, height, pixels) = {
            let document = self.canvas_document();
            let width = dimension(document.node(node), true);
            let height = dimension(document.node(node), false);
            let pixels = document
                .canvas_images
                .get(&node)
                .map(|image| image.pixels.to_vec());
            (width, height, pixels)
        };
        if width == 0 || height == 0 {
            return Ok(None);
        }
        self.charge(1 + (width as usize * height as usize))?;
        self.encode_png(width, height, pixels.as_deref())
    }

    fn encode_png(
        &mut self,
        width: u32,
        height: u32,
        pixels: Option<&[u8]>,
    ) -> RuntimeResult<Option<Vec<u8>>> {
        let count = width as usize * height as usize;
        let mut rgba = vec![0u8; count * 4];
        if let Some(pixels) = pixels
            && pixels.len() >= count * 4
        {
            for (target, source) in rgba.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
                let word = u32::from_ne_bytes([source[0], source[1], source[2], source[3]]);
                let alpha = (word >> 24) as u8;
                let straight = |channel: u32| {
                    if alpha == 0 {
                        0
                    } else {
                        ((channel.min(255) * 255 + u32::from(alpha) / 2) / u32::from(alpha))
                            .min(255) as u8
                    }
                };
                target[0] = straight((word >> 16) & 0xff);
                target[1] = straight((word >> 8) & 0xff);
                target[2] = straight(word & 0xff);
                target[3] = alpha;
            }
        }
        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
            writer
                .write_image_data(&rgba)
                .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
        }
        Ok(Some(output))
    }

    pub(in crate::js::runtime) fn create_blob(
        &mut self,
        bytes: Vec<u8>,
        mime: String,
    ) -> RuntimeResult<ObjectId> {
        self.charge(1 + bytes.len() / 8)?;
        let id = self.object(ObjectKind::Blob(crate::js::runtime::worker::Blob {
            bytes: bytes.into(),
            mime: mime.clone(),
        }))?;
        if let Value::Object(constructor) =
            self.property(&Value::Object(ObjectId::GLOBAL), &"Blob".into())
            && let Value::Object(prototype) =
                self.property(&Value::Object(constructor), &"prototype".into())
        {
            self.objects[id.0].prototype = Some(prototype);
        }
        self.set_property(id, "type".into(), Value::String(mime.as_str().into()))?;
        self.set_property(
            id,
            "size".into(),
            Value::Number(match &self.objects[id.0].kind {
                ObjectKind::Blob(blob) => blob.bytes.len() as f64,
                _ => 0.0,
            }),
        )?;
        Ok(id)
    }

    fn canvas_numbers(
        &mut self,
        args: &[Value],
        start: usize,
        output: &mut [f64],
    ) -> RuntimeResult<bool> {
        for (offset, number) in output.iter_mut().enumerate() {
            let value = args
                .get(start + offset)
                .cloned()
                .unwrap_or(Value::Undefined);
            *number = self.as_number(value)?;
            if !number.is_finite() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Maps a `Path2D`'s user-space path into device space with the current
    /// transform, mirroring what the context's own path gets at build time.
    fn path2d_argument(&self, node: NodeId, value: &Value) -> Option<Vec<PathPart>> {
        let Value::Object(id) = value else {
            return None;
        };
        let ObjectKind::Path2D(parts) = &self.objects[id.0].kind else {
            return None;
        };
        let [a, b, c, d, ..] = self.canvas_transform(node);
        let scale = ((a * a + b * b).sqrt() + (c * c + d * d).sqrt()) / 2.0;
        Some(
            parts
                .iter()
                .map(|part| match *part {
                    PathPart::Move(x, y) => {
                        let [x, y] = self.canvas_point(node, x, y);
                        PathPart::Move(x, y)
                    }
                    PathPart::Line(x, y) => {
                        let [x, y] = self.canvas_point(node, x, y);
                        PathPart::Line(x, y)
                    }
                    PathPart::Rect(rect) => PathPart::Rect(self.canvas_rect(node, rect)),
                    PathPart::Arc([x, y, radius, start, end], reverse) => {
                        let [x, y] = self.canvas_point(node, x, y);
                        PathPart::Arc([x, y, radius * scale, start, end], reverse)
                    }
                    PathPart::Close => PathPart::Close,
                })
                .collect(),
        )
    }

    fn canvas_transform(&self, node: NodeId) -> [f64; 6] {
        self.canvas_document()
            .canvas_styles
            .get(&node)
            .map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |style| style.transform)
    }

    fn canvas_point(&self, node: NodeId, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.canvas_transform(node);
        [a * x + c * y + e, b * x + d * y + f]
    }

    /// Average scale factor of the current transform, used for radii.
    fn canvas_scale(&self, node: NodeId) -> f64 {
        let [a, b, c, d, ..] = self.canvas_transform(node);
        ((a * a + b * b).sqrt() + (c * c + d * d).sqrt()) / 2.0
    }

    fn canvas_rect(&self, node: NodeId, rect: [f64; 4]) -> [f64; 4] {
        let [x, y, width, height] = rect;
        let corners = [
            self.canvas_point(node, x, y),
            self.canvas_point(node, x + width, y),
            self.canvas_point(node, x, y + height),
            self.canvas_point(node, x + width, y + height),
        ];
        let mut left = f64::INFINITY;
        let mut top = f64::INFINITY;
        let mut right = f64::NEG_INFINITY;
        let mut bottom = f64::NEG_INFINITY;
        for [px, py] in corners {
            left = left.min(px);
            top = top.min(py);
            right = right.max(px);
            bottom = bottom.max(py);
        }
        [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
    }

    fn push_canvas_path(&mut self, node: NodeId, part: PathPart) {
        let path = &mut self
            .canvas_document_mut()
            .canvas_styles
            .get_mut(&node)
            .unwrap()
            .path;
        if path.len() < 8192 {
            path.push(part);
        }
    }

    fn render_canvas(&mut self, node: NodeId, command: CanvasDraw<'_>) -> RuntimeResult<()> {
        let document = self.canvas_document_mut();
        let width = dimension(document.node(node), true);
        let height = dimension(document.node(node), false);
        if document
            .canvas_surface(node, width, height, false)
            .is_none()
        {
            return Ok(());
        }
        let bitmap = std::sync::Arc::make_mut(document.canvas_images.get_mut(&node).unwrap());
        crate::raster::draw_canvas(bitmap, &document.canvas_styles[&node], command)
            .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
        document.revision = document.revision.wrapping_add(1);
        Ok(())
    }

    fn canvas_node(&self, receiver: &Value) -> RuntimeResult<NodeId> {
        if let Value::Object(id) = receiver {
            match self.objects[id.0].kind {
                ObjectKind::OffscreenCanvas(node, _) | ObjectKind::Canvas2d(node, _) => {
                    return Ok(node);
                }
                _ => {}
            }
        }
        if self.dom.is_none() {
            return Err(Error::new(ErrorKind::Type, "OffscreenCanvas receiver required").into());
        }
        let node = self.node_id(receiver)?;
        if forms::is_html(self.canvas_document().node(node), "canvas") {
            Ok(node)
        } else {
            Err(Error::new(ErrorKind::Type, "HTMLCanvasElement receiver required").into())
        }
    }

    fn offscreen_node(&self, receiver: &Value) -> RuntimeResult<NodeId> {
        if let Value::Object(id) = receiver
            && let ObjectKind::OffscreenCanvas(node, _) = self.objects[id.0].kind
        {
            return Ok(node);
        }
        Err(Error::new(ErrorKind::Type, "OffscreenCanvas receiver required").into())
    }

    fn new_bitmap(
        &mut self,
        image: std::sync::Arc<crate::resources::RasterImage>,
    ) -> RuntimeResult<Value> {
        self.charge(1 + image.pixel_count() as usize / 8)?;
        let object = self.object(ObjectKind::ImageBitmap(Box::new(Bitmap {
            image,
            closed: false,
        })))?;
        if let Some(prototype) = self.image_bitmap_prototype {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    /// Resolves anything `drawImage` or `createImageBitmap` accepts into a
    /// decoded bitmap plus its intrinsic CSS-pixel size.
    fn image_source(
        &mut self,
        value: &Value,
    ) -> RuntimeResult<Option<(std::sync::Arc<crate::resources::RasterImage>, [f64; 2])>> {
        let Value::Object(id) = value else {
            return Ok(None);
        };
        match &self.objects[id.0].kind {
            ObjectKind::ImageBitmap(bitmap) => {
                if bitmap.closed {
                    return Ok(None);
                }
                let size = [
                    f64::from(bitmap.image.width),
                    f64::from(bitmap.image.height),
                ];
                return Ok(Some((bitmap.image.clone(), size)));
            }
            ObjectKind::OffscreenCanvas(node, _) => {
                let node = *node;
                let document = self.canvas_document();
                let size = [
                    f64::from(dimension(document.node(node), true)),
                    f64::from(dimension(document.node(node), false)),
                ];
                let image = document.canvas_images.get(&node).cloned().or_else(|| {
                    crate::resources::RasterImage::transparent(size[0] as u32, size[1] as u32)
                        .map(std::sync::Arc::new)
                });
                return Ok(image.map(|image| (image, size)));
            }
            ObjectKind::Blob(blob) => {
                let bytes = blob.bytes.to_vec();
                return Ok(crate::resources::RasterImage::decode(&bytes).map(|image| {
                    let size = [f64::from(image.width), f64::from(image.height)];
                    (std::sync::Arc::new(image), size)
                }));
            }
            _ => {}
        }
        let (Some(dom), Ok(node)) = (self.dom.as_ref(), self.node_id(value)) else {
            return Ok(None);
        };
        let document = &dom.document;
        if forms::is_html(document.node(node), "video") {
            return Ok(document.canvas_images.get(&node).map(|image| {
                (
                    image.clone(),
                    [f64::from(image.width), f64::from(image.height)],
                )
            }));
        }
        if forms::is_html(document.node(node), "canvas") {
            let size = [
                f64::from(dimension(document.node(node), true)),
                f64::from(dimension(document.node(node), false)),
            ];
            let image = document.canvas_images.get(&node).cloned().or_else(|| {
                crate::resources::RasterImage::transparent(size[0] as u32, size[1] as u32)
                    .map(std::sync::Arc::new)
            });
            return Ok(image.map(|image| (image, size)));
        }
        if document.node(node).name() == Some("img") {
            let image = dom.css_resources.images.get(&node).cloned();
            return Ok(image.map(|image| {
                let size = [f64::from(image.width), f64::from(image.height)];
                (image, size)
            }));
        }
        Ok(None)
    }

    fn canvas_context_node(&self, receiver: Value) -> RuntimeResult<(NodeId, Option<ObjectId>)> {
        if let Value::Object(id) = receiver
            && let ObjectKind::Canvas2d(node, owner) = self.objects[id.0].kind
        {
            return Ok((node, owner));
        }
        Err(Error::new(
            ErrorKind::Type,
            "CanvasRenderingContext2D receiver required",
        )
        .into())
    }

    fn read_canvas_style(&self, node: NodeId, field: Field) -> Value {
        let style = &self.canvas_document().canvas_styles[&node];
        let value = match field {
            Field::Font => style.font_css.clone(),
            Field::Align => style.align.into(),
            Field::Baseline => style.baseline.into(),
            Field::Direction => style.direction.into(),
            Field::Language => style.language.clone(),
            Field::LetterSpacing => css_px(style.letter_spacing),
            Field::WordSpacing => css_px(style.word_spacing),
        };
        Value::String(value.as_str().into())
    }

    fn write_canvas_style(
        &mut self,
        node: NodeId,
        field: Field,
        value: Value,
    ) -> RuntimeResult<Value> {
        let value = self.as_string(value)?.to_string_lossy();
        self.charge(1 + value.len() / 8)?;
        let viewport = self
            .dom
            .as_ref()
            .map_or_else(Default::default, |dom| dom.viewport);
        if matches!(field, Field::Font) {
            let default = CanvasTextStyle::default().font;
            let (parent, root_size) = if self.dom.is_some() && canvas_font_needs_source(&value) {
                let document = self.canvas_document();
                let root = document
                    .node(Document::ROOT)
                    .children
                    .iter()
                    .copied()
                    .find(|&id| forms::is_html(document.node(id), "html"));
                let root_size = self
                    .computed_css(root.map(|node| (node, None)))?
                    .map_or(16.0, |style| style.font.size);
                let parent = self
                    .computed_css(Some((node, None)))?
                    .map_or(default, |style| style.font);
                (parent, root_size)
            } else {
                (default, 16.0)
            };
            if let Some(font) = canvas_text_font(&value, &parent, root_size, viewport) {
                let style = self
                    .canvas_document_mut()
                    .canvas_styles
                    .get_mut(&node)
                    .unwrap();
                let slant = if font.italic { "italic " } else { "" };
                let weight = match font.weight {
                    400 => String::new(),
                    700 => "bold ".into(),
                    weight => format!("{weight} "),
                };
                let families =
                    font.family
                        .split(',')
                        .map(|family| {
                            let family = family.trim();
                            if family.bytes().any(|byte| {
                                byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\\')
                            }) {
                                format!("\"{}\"", family.replace('\\', "\\\\").replace('"', "\\\""))
                            } else {
                                family.to_owned()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                style.font_css = format!("{slant}{weight}{} {families}", css_px(font.size));
                style.font = font;
            }
            return Ok(Value::Undefined);
        }
        let style = self
            .canvas_document_mut()
            .canvas_styles
            .get_mut(&node)
            .unwrap();
        match field {
            Field::Align => {
                if let Some(value) = keyword(&value, &["start", "end", "left", "right", "center"]) {
                    style.align = value;
                }
            }
            Field::Baseline => {
                if let Some(value) = keyword(
                    &value,
                    &[
                        "top",
                        "hanging",
                        "middle",
                        "alphabetic",
                        "ideographic",
                        "bottom",
                    ],
                ) {
                    style.baseline = value;
                }
            }
            Field::Direction => {
                if let Some(value) = keyword(&value, &["ltr", "rtl", "inherit"]) {
                    style.direction = value;
                }
            }
            Field::Language => style.language = value,
            Field::LetterSpacing | Field::WordSpacing => {
                if let Some(spacing) = canvas_letter_spacing(&value, style.font.size, viewport) {
                    if matches!(field, Field::LetterSpacing) {
                        style.letter_spacing = spacing;
                    } else {
                        style.word_spacing = spacing;
                    }
                }
            }
            Field::Font => unreachable!(),
        }
        Ok(Value::Undefined)
    }

    fn measure_canvas_text(&mut self, node: NodeId, text: &str) -> RuntimeResult<Value> {
        self.charge(1 + text.len())?;
        let document = self.canvas_document();
        let style = &document.canvas_styles[&node];
        let mut font = style.font.clone();
        let ancestors = || std::iter::successors(Some(node), |&id| document.dom_parent(id));
        let language = if style.language == "inherit" {
            ancestors().find_map(|id| {
                let element = document.node(id);
                element
                    .attribute("lang")
                    .or_else(|| element.attribute("xml:lang"))
            })
        } else {
            Some(style.language.as_str())
        };
        font.language = language
            .filter(|language| !language.is_empty())
            .map(Into::into);
        let inherited_direction = || {
            ancestors()
                .filter_map(|id| document.node(id).attribute("dir"))
                .find(|direction| {
                    direction.eq_ignore_ascii_case("ltr") || direction.eq_ignore_ascii_case("rtl")
                })
        };
        let rtl = match style.direction {
            "inherit" => {
                inherited_direction().is_some_and(|direction| direction.eq_ignore_ascii_case("rtl"))
            }
            "rtl" => true,
            _ => false,
        };
        let measured = crate::raster::canvas_text_metrics(
            &font,
            text,
            rtl,
            style.letter_spacing,
            style.word_spacing,
        )
        .map_err(|error| {
            Error::new(
                ErrorKind::Type,
                format!("canvas text measurement failed: {error}"),
            )
        })?;
        let anchor = match style.align {
            "center" => measured.width / 2.0,
            "right" => measured.width,
            "end" if !rtl => measured.width,
            "start" if rtl => measured.width,
            _ => 0.0,
        };
        let font_ascent = measured.font_ascent;
        let font_descent = measured.font_descent;
        let em_ascent = if font_ascent + font_descent > 0.0 {
            font.size * font_ascent / (font_ascent + font_descent)
        } else {
            0.0
        };
        let em_descent = font.size - em_ascent;
        let hanging = 0.8 * font_ascent;
        let baseline = match style.baseline {
            "top" => em_ascent,
            "hanging" => hanging,
            "middle" => (em_ascent - em_descent) / 2.0,
            "ideographic" | "bottom" => -em_descent,
            _ => 0.0,
        };
        let values = [
            measured.width,
            anchor - measured.ink.x,
            measured.ink.right() - anchor,
            font_ascent - baseline,
            font_descent + baseline,
            -measured.ink.y - baseline,
            measured.ink.bottom() + baseline,
            em_ascent - baseline,
            em_descent + baseline,
            hanging - baseline,
            -baseline,
            -em_descent - baseline,
        ];
        let prototype = self.canvas_interfaces().metrics;
        let id = self.object(ObjectKind::CanvasTextMetrics(Box::new(values)))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }
}

fn keyword(input: &str, valid: &[&'static str]) -> Option<&'static str> {
    valid.iter().copied().find(|value| input == *value)
}

fn multiply(current: [f64; 6], next: [f64; 6]) -> [f64; 6] {
    let [a1, b1, c1, d1, e1, f1] = current;
    let [a2, b2, c2, d2, e2, f2] = next;
    [
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    ]
}

fn path_bounds(path: &[PathPart]) -> Option<[f64; 4]> {
    let mut left = f64::INFINITY;
    let mut top = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    let mut seen = false;
    let mut include = |x: f64, y: f64| {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    };
    for part in path {
        match part {
            PathPart::Move(x, y) | PathPart::Line(x, y) => {
                include(*x, *y);
                seen = true;
            }
            PathPart::Rect(rect) => {
                include(rect[0], rect[1]);
                include(rect[0] + rect[2], rect[1] + rect[3]);
                seen = true;
            }
            PathPart::Arc(arc, _) => {
                include(arc[0] - arc[2], arc[1] - arc[2]);
                include(arc[0] + arc[2], arc[1] + arc[2]);
                seen = true;
            }
            PathPart::Close => {}
        }
    }
    seen.then_some([left, top, right - left, bottom - top])
}

/// Flattens a device-space canvas path into closed polygons.
pub(in crate::js::runtime) fn flatten_path(path: &[PathPart]) -> Vec<Vec<[f64; 2]>> {
    let mut subpaths = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    fn finish(current: &mut Vec<[f64; 2]>, subpaths: &mut Vec<Vec<[f64; 2]>>) {
        if current.len() >= 2 {
            subpaths.push(std::mem::take(current));
        } else {
            current.clear();
        }
    }
    for part in path {
        match *part {
            PathPart::Move(x, y) => {
                finish(&mut current, &mut subpaths);
                current.push([x, y]);
            }
            PathPart::Line(x, y) => {
                if current.is_empty() {
                    current.push([x, y]);
                }
                current.push([x, y]);
            }
            PathPart::Rect([x, y, width, height]) => {
                finish(&mut current, &mut subpaths);
                subpaths.push(vec![
                    [x, y],
                    [x + width, y],
                    [x + width, y + height],
                    [x, y + height],
                ]);
            }
            PathPart::Arc([x, y, radius, start, end], reverse) => {
                use std::f64::consts::TAU;
                let delta = end - start;
                let length = if reverse {
                    if -delta >= TAU {
                        TAU
                    } else {
                        (-delta).rem_euclid(TAU)
                    }
                } else if delta >= TAU {
                    TAU
                } else {
                    delta.rem_euclid(TAU)
                };
                let steps = 48;
                for step in 0..=steps {
                    let angle = start + length * f64::from(step) / f64::from(steps);
                    let (sin, cos) = angle.sin_cos();
                    current.push([x + radius * cos, y + radius * sin]);
                }
            }
            PathPart::Close => finish(&mut current, &mut subpaths),
        }
    }
    finish(&mut current, &mut subpaths);
    subpaths
}

fn segment_cross([ax, ay]: [f64; 2], [bx, by]: [f64; 2], [px, py]: [f64; 2]) -> f64 {
    (bx - ax) * (py - ay) - (px - ax) * (by - ay)
}

fn path_hit(path: &[PathPart], point: [f64; 2], even_odd: bool) -> bool {
    let Some(bounds) = path_bounds(path) else {
        return false;
    };
    if point[0] < bounds[0]
        || point[1] < bounds[1]
        || point[0] > bounds[0] + bounds[2]
        || point[1] > bounds[1] + bounds[3]
    {
        return false;
    }
    let mut winding = 0i32;
    let mut crossings = 0i32;
    for polygon in flatten_path(path) {
        for index in 0..polygon.len() {
            let a = polygon[index];
            let b = polygon[(index + 1) % polygon.len()];
            let above_a = a[1] <= point[1];
            let above_b = b[1] <= point[1];
            if above_a != above_b {
                let crossing_x = a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if point[0] < crossing_x {
                    crossings += 1;
                }
            }
            let cross = segment_cross(a, b, point);
            if above_a && !above_b && cross > 0.0 {
                winding += 1;
            } else if !above_a && above_b && cross < 0.0 {
                winding -= 1;
            }
        }
    }
    if even_odd {
        crossings % 2 != 0
    } else {
        winding != 0
    }
}

fn path_stroke_hit(path: &[PathPart], point: [f64; 2], width: f64) -> bool {
    let reach = (width.max(0.0) / 2.0).max(0.5);
    for polygon in flatten_path(path) {
        for index in 0..polygon.len() {
            let a = polygon[index];
            let b = polygon[(index + 1) % polygon.len()];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let length_squared = dx * dx + dy * dy;
            let t = if length_squared == 0.0 {
                0.0
            } else {
                (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_squared).clamp(0.0, 1.0)
            };
            let nearest_x = a[0] + t * dx;
            let nearest_y = a[1] + t * dy;
            if (point[0] - nearest_x).hypot(point[1] - nearest_y) <= reach {
                return true;
            }
        }
    }
    false
}
