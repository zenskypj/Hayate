//! `Screen`, `ScreenOrientation` and the window metrics that expose the
//! display geometry. The desktop shell drives everything from the layout
//! viewport, so these values stay consistent with `innerWidth`/`innerHeight`.

use super::{
    Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, properties::Attributes,
    symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Width,
    Height,
    AvailWidth,
    AvailHeight,
    AvailLeft,
    AvailTop,
    ColorDepth,
    Orientation,
    OrientationType,
    OrientationAngle,
    DevicePixelRatio,
    OuterWidth,
    OuterHeight,
    ScreenX,
    ScreenY,
    IllegalConstructor,
}

impl Realm {
    pub(super) fn install_screen(&mut self) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.install_screen_getters(prototype);
        let constructor =
            self.function_builtin("Screen", 0, Native::Screen(Method::IllegalConstructor));
        self.link_constructor(constructor, prototype);
        self.define_global("Screen", constructor);
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Screen".into()),
            Attributes::data(false, false, true),
        );
        let screen = self.builtin(ObjectKind::Ordinary);
        self.objects[screen.0].prototype = Some(prototype);
        self.define_global("screen", screen);
        self.screen_orientation = Some(self.create_screen_orientation());
        for (name, method) in [
            ("devicePixelRatio", Method::DevicePixelRatio),
            ("outerWidth", Method::OuterWidth),
            ("outerHeight", Method::OuterHeight),
            ("screenX", Method::ScreenX),
            ("screenY", Method::ScreenY),
            ("screenLeft", Method::ScreenX),
            ("screenTop", Method::ScreenY),
        ] {
            self.install_window_getter(name, method);
        }
    }

    fn install_screen_getters(&mut self, prototype: ObjectId) {
        for (name, method) in [
            ("width", Method::Width),
            ("height", Method::Height),
            ("availWidth", Method::AvailWidth),
            ("availHeight", Method::AvailHeight),
            ("availLeft", Method::AvailLeft),
            ("availTop", Method::AvailTop),
            ("colorDepth", Method::ColorDepth),
            ("pixelDepth", Method::ColorDepth),
            ("orientation", Method::Orientation),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::Screen(method));
            let mut attributes = Attributes::accessor(Value::Object(getter), Value::Undefined);
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
    }

    fn install_window_getter(&mut self, name: &str, method: Method) {
        let getter = self.function_builtin(&format!("get {name}"), 0, Native::Screen(method));
        let mut attributes = Attributes::accessor(Value::Object(getter), Value::Undefined);
        attributes.enumerable = false;
        self.objects[0].descriptors.insert(name.into(), attributes);
    }

    fn create_screen_orientation(&mut self) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        if let Some(target) = self.scopes[0]
            .bindings
            .get("EventTarget")
            .and_then(|binding| binding.value.clone())
            && let Value::Object(target) = target
            && let Value::Object(target_prototype) = self
                .read_property(&Value::Object(target), &"prototype".into())
                .unwrap_or(Value::Undefined)
        {
            self.objects[prototype.0].prototype = Some(target_prototype);
        }
        for (name, method) in [
            ("type", Method::OrientationType),
            ("angle", Method::OrientationAngle),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::Screen(method));
            let mut attributes = Attributes::accessor(Value::Object(getter), Value::Undefined);
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        self.objects[prototype.0]
            .properties
            .insert("onchange".into(), Value::Null);
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("ScreenOrientation".into()),
            Attributes::data(false, false, true),
        );
        let constructor = self.function_builtin(
            "ScreenOrientation",
            0,
            Native::Screen(Method::IllegalConstructor),
        );
        self.link_constructor(constructor, prototype);
        self.define_global("ScreenOrientation", constructor);
        let orientation = self.builtin(ObjectKind::EventTarget);
        self.objects[orientation.0].prototype = Some(prototype);
        orientation
    }

    fn viewport_size(&self) -> (f64, f64) {
        let viewport = self
            .dom
            .as_ref()
            .map_or_else(Default::default, |dom| dom.viewport);
        (viewport.width.trunc(), viewport.height.trunc())
    }

    pub(super) fn screen_native(
        &mut self,
        method: Method,
        _receiver: Value,
        _arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let (width, height) = self.viewport_size();
        Ok(match method {
            Method::Width | Method::AvailWidth => Value::Number(width),
            Method::Height | Method::AvailHeight => Value::Number(height),
            Method::AvailLeft | Method::AvailTop | Method::ScreenX | Method::ScreenY => {
                Value::Number(0.0)
            }
            Method::ColorDepth => Value::Number(24.0),
            #[cfg(target_os = "android")]
            Method::DevicePixelRatio => Value::Number(crate::android::density()),
            #[cfg(not(target_os = "android"))]
            Method::DevicePixelRatio => Value::Number(1.0),
            Method::OuterWidth => Value::Number(width),
            Method::OuterHeight => Value::Number(height),
            Method::Orientation => Value::Object(
                self.screen_orientation
                    .expect("screen orientation is installed with the document"),
            ),
            Method::OrientationType => Value::String(
                if width >= height {
                    "landscape-primary"
                } else {
                    "portrait-primary"
                }
                .into(),
            ),
            Method::OrientationAngle => Value::Number(0.0),
            Method::IllegalConstructor => {
                return Err(
                    super::Error::new(super::ErrorKind::Type, "Illegal constructor").into(),
                );
            }
        })
    }
}
