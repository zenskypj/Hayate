use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    array_index, properties::Attributes, to_u32,
};
use crate::{
    css::{
        BoxSizing, Cascade, ComputedStyle, Declaration, Display, PseudoElement, STYLE_NAMES,
        css_px, cssom, font_descriptors,
    },
    html::{Document, NodeId},
    raster::RasterMeasurer,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Computed,
    Register,
    Typed,
    WebFont,
    Style,
    SetStyle,
    Get,
    Item,
    Priority,
    Set,
    Remove,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Owner {
    Element(NodeId),
    Rule(ObjectId),
}

type StyleTarget = Option<(NodeId, Option<PseudoElement>)>;

impl Realm {
    pub(super) fn css_quirks(&self) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|dom| dom.document.quirks_mode)
    }

    pub(super) fn install_css_register(&mut self, css: ObjectId) {
        let method =
            self.function_builtin("registerProperty", 1, Native::CssStyle(Method::Register));
        self.install_builtin_method(css, "registerProperty", method);
    }
    fn register_css_property(&mut self, options: Value) -> RuntimeResult<Value> {
        if !matches!(options, Value::Object(_)) {
            return Err(type_error("Expected a PropertyDefinition").into());
        }
        let value = self.read_property(&options, &"inherits".into())?;
        let inherits = value == Value::Undefined || value.truthy();
        let value = self.read_property(&options, &"initialValue".into())?;
        let initial = if value == Value::Undefined {
            None
        } else {
            Some(self.as_string(value)?.to_string_lossy())
        };
        let value = self.read_property(&options, &"name".into())?;
        if value == Value::Undefined {
            return Err(type_error("A property name is required").into());
        }
        let name = self.as_string(value)?.to_string_lossy();
        let value = self.read_property(&options, &"syntax".into())?;
        let syntax = if value == Value::Undefined {
            "*".into()
        } else {
            self.as_string(value)?.to_string_lossy()
        };
        self.charge(1 + name.len() + syntax.len() + initial.as_ref().map_or(0, String::len))?;
        if self
            .dom
            .as_ref()
            .unwrap()
            .document
            .registered_properties
            .contains_key(&name)
        {
            return Err(Fault::Throw(self.dom_exception(
                "InvalidModificationError".into(),
                "Already registered".into(),
            )?));
        }
        let Some(registration) = crate::css::Registration::from_script(
            name.clone(),
            syntax,
            inherits,
            initial.as_deref(),
        ) else {
            return Err(Fault::Throw(self.dom_exception(
                "SyntaxError".into(),
                "Invalid custom property registration".into(),
            )?));
        };
        let document = &mut self.dom.as_mut().unwrap().document;
        document.registered_properties.insert(name, registration);
        document.revision = document.revision.wrapping_add(1);
        Ok(Value::Undefined)
    }

    pub(super) fn install_font_loading(&mut self) -> ObjectId {
        let limits = self.limits;
        self.limits = super::Limits::default();
        let install = self
            .evaluate_builtin(&super::scripts::FONT_LOADING)
            .expect("the CSS Font Loading library parses");
        let load = self.function_builtin("document font", 5, Native::CssStyle(Method::WebFont));
        let set = self
            .call(install, Value::Undefined, vec![Value::Object(load)])
            .expect("the CSS Font Loading library installs");
        self.limits = limits;
        self.reset_budget();
        let Value::Object(id) = set else {
            unreachable!()
        };
        id
    }

    fn web_font(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let [
            Value::Number(key),
            Value::String(family),
            Value::Number(weight),
            Value::Boolean(italic),
            source,
        ] = args.as_slice()
        else {
            return Ok(Value::Boolean(false));
        };
        let family = family.to_string_lossy();
        if family.is_empty() || family.len() > 4096 || family.contains('\0') {
            return Ok(Value::Boolean(false));
        }
        let key = *key as u32;
        let dom = self.dom.as_ref().unwrap();
        if matches!(source, Value::Undefined) {
            return Ok(Value::Boolean(dom.css_resources.font_files.values().any(
                |file| {
                    file.face.family.eq_ignore_ascii_case(&family)
                        && file.face.italic == *italic
                        && (file.face.weight.0..=file.face.weight.1).contains(weight)
                },
            )));
        }
        let mut fonts = dom.document.script_fonts.clone();
        let ok = match source {
            Value::Object(object) => {
                let Some(bytes) = self.buffer_source(*object) else {
                    return Ok(Value::Boolean(false));
                };
                let face = crate::fonts::FontFace {
                    family,
                    weight: (*weight, *weight),
                    italic: *italic,
                    ranges: Vec::new(),
                };
                fonts.add(key, face, bytes, &dom.css_resources)
            }
            Value::Null => fonts.remove(key, &dom.css_resources),
            _ => false,
        };
        if ok {
            let dom = self.dom.as_mut().unwrap();
            dom.document.script_fonts = fonts;
            dom.document.revision = dom.document.revision.wrapping_add(1);
            dom.style_snapshot.get_mut().take();
            dom.query_containers.get_mut().take();
        }
        Ok(Value::Boolean(ok))
    }

    pub(super) fn install_typed_om(&mut self) {
        let limits = self.limits;
        self.limits = super::Limits::default();
        let install = self
            .evaluate_builtin(&super::scripts::TYPED_OM)
            .expect("the CSS Typed OM library parses");
        let read = self.function_builtin("computed value", 2, Native::CssStyle(Method::Typed));
        self.call(install, Value::Undefined, vec![Value::Object(read)])
            .expect("the CSS Typed OM library installs cleanly");
        self.limits = limits;
        self.reset_budget();
    }

    pub(super) fn install_computed_style(&mut self) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let base = self.builtin(ObjectKind::Ordinary);
        let ctor = self.function_builtin(
            "CSSStyleDeclaration",
            0,
            Native::CssSheet(super::stylesheet::Method::IllegalConstructor),
        );
        self.link_constructor(ctor, base);
        self.define_global("CSSStyleDeclaration", ctor);
        let properties = self.function_builtin(
            "CSSStyleProperties",
            0,
            Native::CssSheet(super::stylesheet::Method::IllegalConstructor),
        );
        self.objects[prototype.0].prototype = Some(base);
        self.objects[properties.0].prototype = Some(ctor);
        self.link_constructor(properties, prototype);
        self.define_global("CSSStyleProperties", properties);
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("CSSStyleProperties".into()),
            Attributes::data(false, false, true),
        );
        for (name, arity, method) in [
            ("getComputedStyle", 1, Method::Computed),
            ("getPropertyValue", 1, Method::Get),
            ("item", 1, Method::Item),
            ("getPropertyPriority", 1, Method::Priority),
            ("setProperty", 2, Method::Set),
            ("removeProperty", 1, Method::Remove),
        ] {
            let id = self.builtin(ObjectKind::Native(Native::CssStyle(method)));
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
            if matches!(method, Method::Computed) {
                self.define_global(name, id);
            } else {
                self.objects[base.0]
                    .properties
                    .insert(name.into(), Value::Object(id));
                self.objects[base.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(true, true, true));
            }
        }
        prototype
    }

    pub(super) fn install_style_property(&mut self, element: ObjectId) {
        let get = self.function_builtin("get style", 0, Native::CssStyle(Method::Style));
        let set = self.function_builtin("set style", 1, Native::CssStyle(Method::SetStyle));
        self.define_accessor(
            element,
            "style",
            Value::Object(get),
            Some(Value::Object(set)),
            true,
        );
    }

    fn inline_style_native(
        &mut self,
        method: Method,
        node: Owner,
        arguments: &[Value],
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let required = if matches!(method, Method::Set) { 2 } else { 1 };
        if arguments.len() < required {
            return Err(type_error("Missing style declaration argument").into());
        }
        match method {
            Method::Get => {
                let name = cssom::property(&self.as_string(arg(0))?.to_string_lossy());
                let value = cssom::get(&self.inline_declarations(node), &name)
                    .map(|(value, _)| value)
                    .unwrap_or_default();
                Ok(Value::String(value.as_str().into()))
            }
            Method::Item => {
                let index = to_u32(self.as_number(arg(0))?) as usize;
                let declarations = self.inline_declarations(node);
                Ok(Value::String(
                    declarations
                        .get(index)
                        .map_or("", |declaration| declaration.name.as_str())
                        .into(),
                ))
            }
            Method::Priority => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let name = cssom::property(&name);
                let important = cssom::get(&self.inline_declarations(node), &name)
                    .is_some_and(|(_, important)| important);
                Ok(Value::String(
                    if important { "important" } else { "" }.into(),
                ))
            }
            Method::Set => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let value = if matches!(arg(1), Value::Null) {
                    String::new()
                } else {
                    self.as_string(arg(1))?.to_string_lossy()
                };
                let priority = match arguments.get(2) {
                    Some(value) if !value.nullish() => {
                        self.as_string(value.clone())?.to_string_lossy()
                    }
                    _ => String::new(),
                };
                if value.is_empty()
                    || priority.is_empty()
                    || priority.eq_ignore_ascii_case("important")
                {
                    self.set_inline_property(node, &name, &value, !priority.is_empty());
                    self.run_custom_element_reactions()?;
                }
                Ok(Value::Undefined)
            }
            Method::Remove => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let value = self.remove_inline_property(node, &name);
                self.run_custom_element_reactions()?;
                Ok(Value::String(value.as_str().into()))
            }
            Method::Computed
            | Method::Register
            | Method::Typed
            | Method::WebFont
            | Method::Style
            | Method::SetStyle => unreachable!(),
        }
    }

    fn font_descriptors(&self, owner: Owner) -> bool {
        matches!(owner, Owner::Rule(id) if self.live_rule(id).font_face())
    }
    fn valid_inline_property(&self, owner: Owner, name: &str) -> bool {
        if self.font_descriptors(owner) {
            font_descriptors::known(name)
        } else {
            !name.starts_with("--") && cssom::known(name)
        }
    }

    pub(super) fn inline_style_own(
        &mut self,
        node: Owner,
        name: &JsString,
    ) -> RuntimeResult<Option<Value>> {
        if let Some(index) = array_index(name.units()) {
            let declarations = self.inline_declarations(node);
            return Ok(declarations
                .get(index as usize)
                .map(|d| Value::String(d.name.as_str().into())));
        }
        let name = name.to_string_lossy();
        if name == "length" {
            return Ok(Some(Value::Number(
                self.inline_declarations(node).len() as f64
            )));
        }
        if name == "cssText" {
            let declarations = self.inline_declarations(node);
            let text = cssom::serialize(&declarations);
            return Ok(Some(Value::String(text.as_str().into())));
        }
        if name == "parentRule" {
            return Ok(Some(match node {
                Owner::Element(_) => Value::Null,
                Owner::Rule(id) => Value::Object(id),
            }));
        }
        let property = cssom::property(&css_name(&name));
        if !self.valid_inline_property(node, &property) {
            return Ok(None);
        }
        let value = cssom::get(&self.inline_declarations(node), &property)
            .map(|(value, _)| value)
            .unwrap_or_default();
        Ok(Some(Value::String(value.as_str().into())))
    }

    pub(super) fn inline_style_assign(
        &mut self,
        node: Owner,
        name: &JsString,
        value: Value,
    ) -> RuntimeResult<bool> {
        let name = name.to_string_lossy();
        if name == "cssText" {
            let text = if matches!(value, Value::Null) {
                String::new()
            } else {
                self.as_string(value)?.to_string_lossy()
            };
            let declarations = if self.font_descriptors(node) {
                font_descriptors::parse_face(&text)
            } else {
                cssom::parse_in(&text, self.css_quirks())
            };
            self.write_inline_declarations(node, &declarations);
            return Ok(true);
        }
        let property = cssom::property(&css_name(&name));
        if !self.valid_inline_property(node, &property) {
            return Ok(false);
        }
        let value = if matches!(value, Value::Null) {
            String::new()
        } else {
            self.as_string(value)?.to_string_lossy()
        };
        self.set_inline_property(node, &property, &value, false);
        Ok(true)
    }

    fn inline_declarations(&self, node: Owner) -> Vec<Declaration> {
        let node = match node {
            Owner::Rule(rule) => return self.live_rule(rule).declarations.clone(),
            Owner::Element(node) => node,
        };
        let Some(dom) = &self.dom else {
            return Vec::new();
        };
        if let Some(style) = dom.document.inline_styles.get(&node) {
            return style.to_vec();
        }
        dom.document
            .node(node)
            .attribute("style")
            .map(|text| cssom::parse_in(text, dom.document.quirks_mode))
            .unwrap_or_default()
    }

    fn write_inline_declarations(&mut self, node: Owner, declarations: &[Declaration]) {
        let node = match node {
            Owner::Element(node) => node,
            Owner::Rule(rule) => {
                self.live_rule_mut(rule).declarations = declarations.to_vec();
                self.sync_rule(rule);
                return;
            }
        };
        let text = cssom::serialize(declarations);
        let document = &mut self.dom.as_mut().unwrap().document;
        let revision = document.revision;
        document.set_attribute(node, "style".into(), Some(text));
        if !declarations.is_empty() {
            document.inline_styles.insert(node, declarations.into());
            if revision == document.revision {
                document.revision = document.revision.wrapping_add(1);
            }
        }
    }

    fn set_inline_property(&mut self, node: Owner, name: &str, value: &str, important: bool) {
        let name = cssom::property(name);
        let mut declarations = self.inline_declarations(node);
        let changed = if self.font_descriptors(node) {
            font_descriptors::set(&mut declarations, &name, value, important)
        } else {
            cssom::set(
                &mut declarations,
                &name,
                value,
                important,
                self.css_quirks(),
            )
        };
        if changed {
            self.write_inline_declarations(node, &declarations);
        }
    }

    fn remove_inline_property(&mut self, node: Owner, name: &str) -> String {
        let property = cssom::property(name);
        let mut declarations = self.inline_declarations(node);
        let previous = cssom::get(&declarations, &property)
            .map(|(v, _)| v)
            .unwrap_or_default();
        if cssom::remove(&mut declarations, &property) {
            self.write_inline_declarations(node, &declarations);
        }
        previous
    }

    pub(super) fn css_style_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::WebFont) {
            return self.web_font(arguments);
        }
        if matches!(method, Method::Register) {
            return self.register_css_property(arg(0));
        }
        if matches!(method, Method::Style | Method::SetStyle) {
            let Value::Object(element) = &receiver else {
                return Err(type_error("Invalid style declaration receiver").into());
            };
            let ObjectKind::DomNode(node) = self.objects[element.0].kind else {
                return Err(type_error("Invalid style declaration receiver").into());
            };
            if self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .name()
                .is_none()
            {
                return Err(type_error("Invalid style declaration receiver").into());
            }
            if matches!(method, Method::SetStyle) {
                // CSSOM forwards assignment to cssText on the live declaration.
                self.inline_style_assign(Owner::Element(node), &"cssText".into(), arg(0))?;
                self.run_custom_element_reactions()?;
                return Ok(Value::Undefined);
            }
            if let Some(id) = self.dom.as_ref().unwrap().style_declarations.get(&node) {
                return Ok(Value::Object(*id));
            }
            let id = self.object(ObjectKind::InlineStyle(Owner::Element(node)))?;
            self.objects[id.0].prototype =
                Some(self.dom.as_ref().unwrap().computed_style_prototype);
            self.dom
                .as_mut()
                .unwrap()
                .style_declarations
                .insert(node, id);
            return Ok(Value::Object(id));
        }
        if !matches!(method, Method::Computed | Method::Typed)
            && let Value::Object(id) = &receiver
            && let ObjectKind::InlineStyle(node) = self.objects[id.0].kind
        {
            return self.inline_style_native(method, node, &arguments);
        }
        if matches!(method, Method::Computed | Method::Typed) {
            let Value::Object(element) = arg(0) else {
                return Err(type_error("getComputedStyle requires an Element").into());
            };
            if matches!(method, Method::Typed)
                && let ObjectKind::InlineStyle(owner) = self.objects[element.0].kind
            {
                let name = cssom::property(&self.as_string(arg(1))?.to_string_lossy());
                let value = cssom::typed(&self.inline_declarations(owner), &name);
                return Ok(value.map_or(Value::Undefined, |s| Value::String(s.as_str().into())));
            }
            let ObjectKind::DomNode(node) = self.objects[element.0].kind else {
                return Err(type_error("getComputedStyle requires an Element").into());
            };
            if self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .name()
                .is_none()
            {
                return Err(type_error("getComputedStyle requires an Element").into());
            }
            if matches!(method, Method::Typed) {
                let property = cssom::property(&self.as_string(arg(1))?.to_string_lossy());
                let value = self
                    .computed_css(Some((node, None)))?
                    .and_then(|style| style.typed_value(&property));
                return Ok(value.map_or(Value::Undefined, |s| Value::String(s.as_str().into())));
            }
            let pseudo = arg(1);
            let pseudo = if pseudo.nullish() {
                String::new()
            } else {
                self.as_string(pseudo)?.to_string_lossy()
            };
            let target = match pseudo.to_ascii_lowercase().as_str() {
                "" => Some((node, None)),
                ":before" | "::before" => Some((node, Some(PseudoElement::Before))),
                ":after" | "::after" => Some((node, Some(PseudoElement::After))),
                _ => None,
            };
            let id = self.object(ObjectKind::ComputedStyle(target))?;
            self.objects[id.0].prototype =
                Some(self.dom.as_ref().unwrap().computed_style_prototype);
            return Ok(Value::Object(id));
        }
        let Value::Object(receiver) = receiver else {
            return Err(type_error("Invalid style declaration receiver").into());
        };
        let ObjectKind::ComputedStyle(node) = self.objects[receiver.0].kind else {
            return Err(type_error("Invalid style declaration receiver").into());
        };
        let required = if matches!(method, Method::Set) { 2 } else { 1 };
        if arguments.len() < required {
            return Err(type_error("Missing style declaration argument").into());
        }
        match method {
            Method::Get => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let name = cssom::property(&name);
                let value = self.css_property_value(node, &name)?;
                Ok(Value::String(value.as_str().into()))
            }
            Method::Item => {
                let index = to_u32(self.as_number(arg(0))?) as usize;
                let value = self.css_property_at(node, index)?;
                Ok(Value::String(value.as_deref().unwrap_or("").into()))
            }
            Method::Priority => {
                self.as_string(arg(0))?;
                Ok(Value::String("".into()))
            }
            Method::Set | Method::Remove => Err(self.readonly_style_error()),
            Method::Computed
            | Method::Register
            | Method::Typed
            | Method::WebFont
            | Method::Style
            | Method::SetStyle => unreachable!(),
        }
    }

    pub(super) fn style_has_property(
        &mut self,
        id: ObjectId,
        name: &super::PropertyKey,
    ) -> RuntimeResult<bool> {
        let Some(name) = name.as_string() else {
            return Ok(false);
        };
        if let Some(index) = array_index(name.units()) {
            return Ok(match self.objects[id.0].kind {
                ObjectKind::ComputedStyle(node) => {
                    self.css_property_at(node, index as usize)?.is_some()
                }
                ObjectKind::InlineStyle(node) => {
                    self.inline_declarations(node).len() > index as usize
                }
                _ => false,
            });
        }
        let name = name.to_string_lossy();
        let property = cssom::property(&css_name(&name));
        Ok(matches!(name.as_str(), "length" | "cssText" | "parentRule")
            || !property.starts_with("--") && cssom::known(&property))
    }

    pub(super) fn computed_style_own(
        &mut self,
        node: StyleTarget,
        name: &JsString,
    ) -> RuntimeResult<Option<Value>> {
        if let Some(index) = array_index(name.units()) {
            return Ok(self
                .css_property_at(node, index as usize)?
                .map(|name| Value::String(name.as_str().into())));
        }
        let name = name.to_string_lossy();
        if name == "length" {
            let len = self
                .computed_css(node)?
                .map_or(0, |style| STYLE_NAMES.len() + style.custom_names().len());
            return Ok(Some(Value::Number(len as f64)));
        }
        if name == "cssText" {
            return Ok(Some(Value::String("".into())));
        }
        if name == "parentRule" {
            return Ok(Some(Value::Null));
        }
        let property = cssom::property(&css_name(&name));
        if !property.starts_with("--") && cssom::known(&property) {
            let value = self.css_property_value(node, &property)?;
            return Ok(Some(Value::String(value.as_str().into())));
        }
        Ok(None)
    }

    pub(super) fn readonly_style_error(&mut self) -> Fault {
        match self.error_object(
            "NoModificationAllowedError",
            "Computed styles are read-only",
        ) {
            Ok(value) => Fault::Throw(value),
            Err(fault) => fault,
        }
    }

    fn css_property_at(
        &mut self,
        node: StyleTarget,
        index: usize,
    ) -> RuntimeResult<Option<String>> {
        let Some(style) = self.computed_css(node)? else {
            return Ok(None);
        };
        let name = if index < STYLE_NAMES.len() {
            Some(STYLE_NAMES[index])
        } else {
            style.custom_names().get(index - STYLE_NAMES.len()).copied()
        };
        Ok(name.map(str::to_owned))
    }

    // CSS Sizing defines a compatibility resolved value for automatic
    // minimums. A display:contents ancestor does not generate a box and
    // therefore cannot be the formatting parent of a flex/grid item.
    fn automatic_minimum_is_zero(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
    ) -> RuntimeResult<bool> {
        use crate::css::Position;
        if matches!(style.display, Display::None | Display::Contents) {
            return Ok(true);
        }
        let in_flow = !matches!(style.position, Position::Absolute | Position::Fixed);
        let mut cursor = node;
        let mut item = None;
        while let Some(parent) = self.dom.as_ref().unwrap().document.dom_parent(cursor) {
            if self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(parent)
                .name()
                .is_none()
            {
                break;
            }
            let Some(ancestor) = self.computed_css(Some((parent, None)))? else {
                break;
            };
            if ancestor.display == Display::None {
                return Ok(true);
            }
            if item.is_none() && ancestor.display != Display::Contents {
                item = Some(
                    in_flow
                        && matches!(
                            ancestor.display,
                            Display::Grid
                                | Display::InlineGrid
                                | Display::Flex
                                | Display::InlineFlex
                        ),
                );
                if item == Some(false) && style.aspect_ratio.ratio.is_none() {
                    return Ok(true);
                }
            }
            cursor = parent;
        }
        Ok(!item.unwrap_or(false) && style.aspect_ratio.ratio.is_none())
    }

    fn css_property_value(&mut self, node: StyleTarget, property: &str) -> RuntimeResult<String> {
        if !cssom::known(property) {
            return Ok(String::new());
        }
        let Some(style) = self.computed_css(node)? else {
            return Ok(String::new());
        };
        if matches!(property, "grid-template-columns" | "grid-template-rows")
            && let Some((node, None)) = node
            && matches!(style.display, Display::Grid | Display::InlineGrid)
        {
            let row = property == "grid-template-rows";
            let subgrid = if row {
                style.subgrid_rows
            } else {
                style.subgrid_columns
            };
            if subgrid {
                return Ok("subgrid".into());
            }
            let crate::layout::UsedGridAxis {
                leading,
                sizes,
                names,
            } = self.used_grid_axis(node, usize::from(row))?;
            if sizes.is_empty() {
                return Ok("none".into());
            }
            let mut values = Vec::new();
            for index in 0..=sizes.len() {
                if let Some(line) = index
                    .checked_sub(leading)
                    .and_then(|line| names.get(line))
                    .filter(|line| !line.is_empty())
                {
                    values.push(format!("[{}]", line.join(" ")));
                }
                if let Some(size) = sizes.get(index) {
                    values.push(css_px(*size));
                }
            }
            return Ok(values.join(" "));
        }
        if matches!(property, "transform" | "transform-origin")
            && let Some((element, None)) = node
            && (property == "transform-origin" || !style.transform.is_empty())
        {
            let geometry = self.node_geometry(element)?;
            if geometry.layout_box {
                let rect = geometry.border;
                if property == "transform-origin" {
                    let mut origin = format!(
                        "{} {}",
                        css_px(style.transform_origin[0].resolve(rect.width)),
                        css_px(style.transform_origin[1].resolve(rect.height))
                    );
                    if style.transform_origin_z != 0.0 {
                        origin.push(' ');
                        origin.push_str(&css_px(style.transform_origin_z));
                    }
                    return Ok(origin);
                }
                let number = |n: f64| {
                    if n.abs() < 1e-12 {
                        "0".to_owned()
                    } else {
                        n.to_string()
                    }
                };
                if crate::layout::space::has_depth(&style.transform) {
                    let space = crate::layout::space::ops_matrix(rect, &style.transform);
                    if !space.is_flat() {
                        return Ok(format!("matrix3d({})", space.0.map(number).join(", ")));
                    }
                }
                let m = crate::layout::transform_matrix(rect, &style.transform);
                let numbers = [m.a, m.b, m.c, m.d, m.e, m.f].map(number);
                return Ok(format!("matrix({})", numbers.join(", ")));
            }
        }
        let vertical = style.writing_mode != crate::css::WritingMode::HorizontalTb;
        let property = match (property, vertical) {
            ("inline-size", false) | ("block-size", true) => "width",
            ("inline-size", true) | ("block-size", false) => "height",
            ("min-inline-size", false) | ("min-block-size", true) => "min-width",
            ("min-inline-size", true) | ("min-block-size", false) => "min-height",
            ("max-inline-size", false) | ("max-block-size", true) => "max-width",
            ("max-inline-size", true) | ("max-block-size", false) => "max-height",
            _ => property,
        };
        if let Some((element, None)) = node
            && ((property == "min-width" && style.min_width == crate::css::Size::Auto)
                || (property == "min-height" && style.min_height == crate::css::Size::Auto))
            && self.automatic_minimum_is_zero(element, &style)?
        {
            return Ok("0px".into());
        }
        let used = if style.display == Display::Inline
            || node.is_some_and(|(_, pseudo)| pseudo.is_some())
        {
            None
        } else {
            let axis = match property {
                "width" => Some(1),
                "height" => Some(0),
                _ => None,
            };
            if let Some(axis) = axis {
                // Reuse the cached layout: `getComputedStyle().width` used to
                // run a whole layout per read, which made measurement loops
                // quadratic and exhausted the step budget.
                self.charge(8)?;
                let element = node.unwrap().0;
                let geometry = self.node_geometry(element)?;
                if !geometry.layout_box {
                    // No box (display: none); report the computed value.
                    None
                } else if style.box_sizing == BoxSizing::Border {
                    Some(if axis == 1 {
                        geometry.border.width
                    } else {
                        geometry.border.height
                    })
                } else {
                    Some(if axis == 1 {
                        geometry.content.width
                    } else {
                        geometry.content.height
                    })
                }
            } else {
                None
            }
        };
        Ok(used
            .map(css_px)
            .or_else(|| style.serialized(property))
            .unwrap_or_default())
    }

    pub(super) fn computed_css(
        &mut self,
        target: StyleTarget,
    ) -> RuntimeResult<Option<ComputedStyle>> {
        let Some((node, pseudo)) = target else {
            return Ok(None);
        };
        if self.ensure_frame_layout(node)? {
            let dom = self.dom.as_ref().unwrap();
            let frame = dom.frame_layout.as_ref().unwrap();
            let Some(chain) = style_chain(&frame.document, None, node) else {
                return Ok(None);
            };
            let style = style_for_chain(
                frame.sheets.current(),
                None,
                &frame.document,
                &dom.forms,
                frame.viewport,
                &chain,
                node,
                pseudo,
            );
            self.charge(2 + chain.len())?;
            return Ok(Some(style));
        }
        let (revision, forms_revision, viewport) = {
            let dom = self.dom.as_ref().unwrap();
            (dom.document.revision, dom.forms.revision, dom.viewport)
        };
        // Scripts read geometry in tight loops (Bing's BM walks `offsetLeft`
        // and `offsetParent` for every match), so a cascade rebuilt per read
        // made the whole loop quadratic and blew the step budget. Reuse the
        // previous cascade and its computed results until the document,
        // form state or viewport changes.
        {
            let cached = {
                let dom = self.dom.as_ref().unwrap();
                dom.style_snapshot.borrow().as_ref().and_then(|snapshot| {
                    (snapshot.revision == revision
                        && snapshot.forms == forms_revision
                        && snapshot.viewport == viewport)
                        .then(|| {
                            snapshot
                                .styles
                                .get(&(node, pseudo))
                                .map(|style| (**style).clone())
                        })
                        .flatten()
                })
            };
            if let Some(style) = cached {
                self.charge(2)?;
                return Ok(Some(style));
            }
        }
        {
            let stale = {
                let dom = self.dom.as_ref().unwrap();
                dom.style_snapshot.borrow().as_ref().is_none_or(|snapshot| {
                    snapshot.revision != revision
                        || snapshot.forms != forms_revision
                        || snapshot.viewport != viewport
                })
            };
            if stale {
                self.charge(
                    32 + self
                        .dom
                        .as_ref()
                        .unwrap()
                        .document
                        .node_count()
                        .saturating_mul(2),
                )?;
                let dom = self.dom.as_mut().unwrap();
                let cascade =
                    dom.computed_cascade
                        .prepare(&dom.document, dom.viewport, &dom.css_resources);
                // Sample animations once per script task. A DOM mutation still
                // invalidates the entire snapshot, including container sizes.
                if let Some(start) = dom.animation_start {
                    cascade.animation_time = Some(start.elapsed().as_secs_f64());
                    cascade.transitions = Some(std::rc::Rc::clone(&dom.css_transitions));
                }
                let mut measured_layout = None;
                if cascade.has_container_queries {
                    let key = (dom.document.revision, dom.forms.revision, dom.viewport);
                    let mut cached = dom.query_containers.borrow_mut();
                    if let Some((_, containers)) =
                        cached.as_ref().filter(|(stamp, _)| *stamp == key)
                    {
                        cascade.containers.clone_from(containers);
                    } else {
                        // Container queries need used sizes. Keep text metrics across
                        // tasks and reuse the same layout for subsequent geometry reads.
                        if dom.style_text.is_none() {
                            dom.style_text =
                                Some(Box::new(RasterMeasurer::new().map_err(|error| {
                                    Error::new(ErrorKind::Type, error.to_string())
                                })?));
                        }
                        measured_layout = Some(crate::layout::layout_with_cascade(
                            &dom.document,
                            &dom.css_resources,
                            &dom.forms,
                            dom.viewport,
                            dom.style_text.as_deref_mut().unwrap(),
                            cascade,
                            false,
                            false,
                        ));
                        *cached = Some((key, cascade.containers.clone()));
                    }
                }
                *dom.style_snapshot.borrow_mut() = Some(Snapshot {
                    revision,
                    forms: forms_revision,
                    viewport,
                    shadow: crate::css::ShadowStyles::new(
                        &dom.document,
                        dom.viewport,
                        &dom.css_resources,
                        dom.computed_cascade.current(),
                    ),
                    styles: crate::hash::HashMap::default(),
                });
                if let Some(layout) = measured_layout {
                    self.remember_layout_geometry(&layout, viewport);
                }
            }
            let result = {
                let dom = self.dom.as_ref().unwrap();
                let mut slot = dom.style_snapshot.borrow_mut();
                let snapshot = slot.as_mut().unwrap();
                let Some(chain) = style_chain(&dom.document, snapshot.shadow.as_ref(), node) else {
                    return Ok(None);
                };
                let result = style_for_chain(
                    dom.computed_cascade.current(),
                    snapshot.shadow.as_ref(),
                    &dom.document,
                    &dom.forms,
                    dom.viewport,
                    &chain,
                    node,
                    pseudo,
                );
                snapshot
                    .styles
                    .insert((node, pseudo), std::rc::Rc::new(result.clone()));
                (result, chain.len())
            };
            self.charge(2 + result.1)?;
            Ok(Some(result.0))
        }
    }
}

/// Cascade shared by `computed_css` calls, invalidated by the document,
/// form and viewport revisions.
pub(super) struct Snapshot {
    pub(super) revision: u64,
    pub(super) forms: u64,
    pub(super) viewport: crate::css::Viewport,
    shadow: Option<crate::css::ShadowStyles>,
    pub(super) styles:
        crate::hash::HashMap<(NodeId, Option<PseudoElement>), std::rc::Rc<ComputedStyle>>,
}

fn style_chain(
    document: &Document,
    shadow: Option<&crate::css::ShadowStyles>,
    node: NodeId,
) -> Option<Vec<NodeId>> {
    let mut chain = Vec::new();
    let mut cursor = node;
    let flat = shadow.map_or(document, |tree| &tree.document);
    while cursor != Document::ROOT {
        chain.push(cursor);
        cursor = flat.node(cursor).parent?;
    }
    Some(chain)
}

fn style_for_chain(
    outer: &Cascade,
    shadow: Option<&crate::css::ShadowStyles>,
    document: &Document,
    forms: &crate::html::forms::FormState,
    viewport: crate::css::Viewport,
    chain: &[NodeId],
    node: NodeId,
    pseudo: Option<PseudoElement>,
) -> ComputedStyle {
    let mut result = std::rc::Rc::clone(&outer.initial);
    let mut root_size = result.font.size;
    for &step in chain.iter().rev() {
        let cascade = shadow.and_then(|tree| tree.scope(step)).unwrap_or(outer);
        result = if let Some(host) = shadow.and_then(|tree| tree.host(document, step, outer)) {
            cascade.computed_for_host(
                host,
                document,
                step,
                &result,
                root_size,
                viewport,
                Some(forms),
            )
        } else {
            cascade.computed_shared(document, step, &result, root_size, viewport, Some(forms))
        };
        if document.node(step).parent == Some(Document::ROOT)
            && document.node(step).name() == Some("html")
        {
            root_size = result.font.size;
        }
    }
    if let Some(pseudo) = pseudo {
        let cascade = shadow.and_then(|tree| tree.scope(node)).unwrap_or(outer);
        result = cascade
            .computed_pseudo(document, node, &result, root_size, viewport, forms, pseudo)
            .unwrap_or_else(|| std::rc::Rc::new(ComputedStyle::anonymous(&result)));
    }
    std::rc::Rc::unwrap_or_clone(result)
}

fn type_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Type, message)
}

fn css_name(name: &str) -> String {
    if name.starts_with("--") {
        return name.into();
    }
    if name == "cssFloat" {
        return "float".into();
    }
    let mut result = String::new();
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            result.push('-');
            result.push(ch.to_ascii_lowercase());
        } else {
            result.push(ch);
        }
    }
    // `webkitLineClamp` is the lowercase spelling of a `-webkit-` property.
    for prefix in ["webkit-", "moz-", "ms-"] {
        if result.starts_with(prefix) {
            return format!("-{result}");
        }
    }
    result
}

#[test]
fn animation_style_snapshot_tracks_task_and_mutation_boundaries() {
    use crate::js::{Limits, ScriptPage};
    let mut page = ScriptPage::parse(
        "<style>@keyframes fade{from{opacity:0}to{opacity:1}}div{animation:fade 2s linear forwards}</style><div></div>",
        Limits::default(),
    );
    page.enable_css_animations();
    let value = page
        .evaluate(
            r#"(() => {
        const el = document.querySelector("div");
        const style = getComputedStyle(el);
        const first = style.opacity;
        if (style.opacity !== first) return false;
        el.style.width = "125px";
        if (style.width !== "125px") return false;
        el.style.width = "150px";
        return style.width === "150px";
    })()"#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
    let before = page
        .evaluate("Number(getComputedStyle(document.querySelector('div')).opacity)")
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    let after = page
        .evaluate("Number(getComputedStyle(document.querySelector('div')).opacity)")
        .unwrap();
    assert!(matches!((before, after), (Value::Number(a), Value::Number(b)) if b > a));
}
