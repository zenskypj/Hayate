use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    array_index, properties::Attributes, to_u32,
};
use crate::{
    css::{
        BoxSizing, Cascade, ComputedStyle, Declaration, Display, PseudoElement, STYLE_NAMES,
        USER_AGENT_CSS, css_px, parse_inline_declaration, parse_inline_declarations,
        serialize_components, serialize_declarations,
    },
    html::{Document, NodeId},
    raster::RasterMeasurer,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Computed,
    Style,
    Get,
    Item,
    Priority,
    Set,
    Remove,
}

type StyleTarget = Option<(NodeId, Option<PseudoElement>)>;

impl Realm {
    pub(super) fn install_computed_style(&mut self) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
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
                self.objects[prototype.0]
                    .properties
                    .insert(name.into(), Value::Object(id));
                self.objects[prototype.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(true, true, true));
            }
        }
        prototype
    }

    pub(super) fn install_style_property(&mut self, element: ObjectId) {
        let getter = self.builtin(ObjectKind::Native(Native::CssStyle(Method::Style)));
        let function = &mut self.objects[getter.0];
        function
            .properties
            .insert("name".into(), Value::String("get style".into()));
        function
            .properties
            .insert("length".into(), Value::Number(0.0));
        for property in ["name", "length"] {
            function
                .descriptors
                .insert(property.into(), Attributes::data(false, false, true));
        }
        let object = &mut self.objects[element.0];
        object.properties.insert("style".into(), Value::Undefined);
        object.descriptors.insert(
            "style".into(),
            Attributes::accessor(Value::Object(getter), Value::Undefined),
        );
    }

    fn inline_style_native(
        &mut self,
        method: Method,
        node: NodeId,
        arguments: &[Value],
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Get => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let name = inline_property_name(&name);
                let declarations = self.inline_declarations(node);
                let value = inline_property_value(&declarations, &name).unwrap_or_default();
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
                let name = inline_property_name(&name);
                let declarations = self.inline_declarations(node);
                let important = declarations.iter().any(|declaration| {
                    declaration.important && declaration.name.eq_ignore_ascii_case(&name)
                });
                Ok(Value::String(
                    if important { "important" } else { "" }.into(),
                ))
            }
            Method::Set => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let value = self.as_string(arg(1))?.to_string_lossy();
                let priority = match arguments.get(2) {
                    Some(value) if !value.nullish() => {
                        self.as_string(value.clone())?.to_string_lossy()
                    }
                    _ => String::new(),
                };
                self.set_inline_property(
                    node,
                    &name,
                    &value,
                    priority.eq_ignore_ascii_case("important"),
                )?;
                Ok(Value::Undefined)
            }
            Method::Remove => {
                let name = self.as_string(arg(0))?.to_string_lossy();
                let value = self.remove_inline_property(node, &name);
                Ok(Value::String(value.as_str().into()))
            }
            Method::Computed | Method::Style => unreachable!(),
        }
    }

    pub(super) fn inline_style_own(
        &mut self,
        node: NodeId,
        name: &JsString,
    ) -> RuntimeResult<Option<Value>> {
        if let Some(index) = array_index(name.units()) {
            let declarations = self.inline_declarations(node);
            return Ok(Some(Value::String(
                declarations
                    .get(index as usize)
                    .map_or("", |declaration| declaration.name.as_str())
                    .into(),
            )));
        }
        let name = name.to_string_lossy();
        if name == "length" {
            return Ok(Some(Value::Number(
                self.inline_declarations(node).len() as f64
            )));
        }
        if name == "cssText" {
            let declarations = self.inline_declarations(node);
            let text = serialize_declarations(&declarations);
            return Ok(Some(Value::String(text.as_str().into())));
        }
        let property = inline_property_name(&css_name(&name));
        if !inline_property_name_supported(&property) || STYLE_API_NAMES.contains(&name.as_str()) {
            return Ok(None);
        }
        let declarations = self.inline_declarations(node);
        let value = inline_property_value(&declarations, &property).unwrap_or_default();
        Ok(Some(Value::String(value.as_str().into())))
    }

    pub(super) fn inline_style_assign(
        &mut self,
        node: NodeId,
        name: &JsString,
        value: Value,
    ) -> RuntimeResult<bool> {
        let name = name.to_string_lossy();
        if name == "cssText" {
            let text = self.as_string(value)?.to_string_lossy();
            let declarations = parse_inline_declarations(&text);
            self.write_inline_declarations(node, &declarations);
            return Ok(true);
        }
        let property = inline_property_name(&css_name(&name));
        if !inline_property_name_supported(&property) {
            return Ok(false);
        }
        let value = self.as_string(value)?.to_string_lossy();
        self.set_inline_property(node, &property, &value, false)?;
        Ok(true)
    }

    fn inline_declarations(&self, node: NodeId) -> Vec<Declaration> {
        self.dom
            .as_ref()
            .and_then(|dom| dom.document.node(node).attribute("style"))
            .map(parse_inline_declarations)
            .unwrap_or_default()
    }

    fn write_inline_declarations(&mut self, node: NodeId, declarations: &[Declaration]) {
        let text = serialize_declarations(declarations);
        let value = (!text.is_empty()).then_some(text);
        self.dom
            .as_mut()
            .unwrap()
            .document
            .set_attribute(node, "style".into(), value);
    }

    fn set_inline_property(
        &mut self,
        node: NodeId,
        name: &str,
        value: &str,
        important: bool,
    ) -> RuntimeResult<()> {
        let property = inline_property_name(name);
        if !inline_property_name_supported(&property) {
            return Ok(());
        }
        let mut declarations = self.inline_declarations(node);
        declarations.retain(|declaration| !declaration.name.eq_ignore_ascii_case(&property));
        let value = value.trim();
        if !value.is_empty() {
            if matches!(
                property.as_str(),
                "grid-template-columns" | "grid-template-rows" | "text-align-last"
            ) && !crate::css::supports_property(&property, value)
            {
                return Ok(());
            }
            let Some(mut declaration) = parse_inline_declaration(&property, value) else {
                return Ok(());
            };
            declaration.important = important;
            declarations.push(declaration);
        }
        self.write_inline_declarations(node, &declarations);
        Ok(())
    }

    fn remove_inline_property(&mut self, node: NodeId, name: &str) -> String {
        let property = inline_property_name(name);
        let mut declarations = self.inline_declarations(node);
        let previous = inline_property_value(&declarations, &property).unwrap_or_default();
        declarations.retain(|declaration| !declaration.name.eq_ignore_ascii_case(&property));
        self.write_inline_declarations(node, &declarations);
        previous
    }

    pub(super) fn css_style_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::Style) {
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
            if let Some(id) = self.dom.as_ref().unwrap().style_declarations.get(&node) {
                return Ok(Value::Object(*id));
            }
            let id = self.object(ObjectKind::InlineStyle(node))?;
            self.objects[id.0].prototype =
                Some(self.dom.as_ref().unwrap().computed_style_prototype);
            self.dom
                .as_mut()
                .unwrap()
                .style_declarations
                .insert(node, id);
            return Ok(Value::Object(id));
        }
        if let Value::Object(id) = &receiver
            && let ObjectKind::InlineStyle(node) = self.objects[id.0].kind
        {
            return self.inline_style_native(method, node, &arguments);
        }
        if matches!(method, Method::Computed) {
            let Value::Object(element) = arg(0) else {
                return Err(type_error("getComputedStyle requires an Element").into());
            };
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
                let name = if name.starts_with("--") {
                    name
                } else {
                    name.to_ascii_lowercase()
                };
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
            Method::Computed | Method::Style => unreachable!(),
        }
    }

    pub(super) fn computed_style_has_property(name: &super::PropertyKey) -> bool {
        name.as_string().is_some_and(|name| {
            let name = name.to_string_lossy();
            matches!(name.as_str(), "length" | "cssText")
                || STYLE_NAMES.contains(&css_name(&name).as_str())
        })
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
        let property = css_name(&name);
        if property.starts_with("--") || STYLE_NAMES.contains(&property.as_str()) {
            let value = self.css_property_value(node, &property)?;
            return Ok(Some(Value::String(value.as_str().into())));
        }
        // Any other identifier-shaped name reads as the empty string, which is
        // what the platform reports for properties without a computed value.
        // Declaration API members must fall through to the prototype.
        if !STYLE_API_NAMES.contains(&name.as_str())
            && property
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            return Ok(Some(Value::String("".into())));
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

    fn css_property_value(&mut self, node: StyleTarget, property: &str) -> RuntimeResult<String> {
        if !property.starts_with("--") && !STYLE_NAMES.contains(&property) {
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
            let (names, subgrid, explicit) = if row {
                (&style.grid_row_lines, style.subgrid_rows, &style.grid_rows)
            } else {
                (
                    &style.grid_column_lines,
                    style.subgrid_columns,
                    &style.grid_columns,
                )
            };
            if subgrid {
                return Ok("subgrid".into());
            }
            let sizes = self.grid_track_sizes(node, usize::from(row))?;
            if sizes.is_empty()
                || explicit.is_empty()
                    && sizes == [0.0]
                    && self
                        .dom
                        .as_ref()
                        .unwrap()
                        .document
                        .node(node)
                        .children
                        .is_empty()
            {
                return Ok("none".into());
            }
            let mut values = Vec::new();
            for index in 0..=sizes.len() {
                if let Some(line) = names.get(index).filter(|line| !line.is_empty()) {
                    values.push(format!("[{}]", line.join(" ")));
                }
                if let Some(size) = sizes.get(index) {
                    values.push(css_px(*size));
                }
            }
            return Ok(values.join(" "));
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
        let (revision, forms_revision, viewport, cacheable) = {
            let dom = self.dom.as_ref().unwrap();
            (
                dom.document.revision,
                dom.forms.revision,
                dom.viewport,
                dom.animation_start.is_none(),
            )
        };
        // Scripts read geometry in tight loops (Bing's BM walks `offsetLeft`
        // and `offsetParent` for every match), so a cascade rebuilt per read
        // made the whole loop quadratic and blew the step budget. Reuse the
        // previous cascade and its computed results until the document,
        // form state or viewport changes.
        if cacheable {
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
        if cacheable {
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
                let dom = self.dom.as_ref().unwrap();
                let mut cascade = Cascade::for_viewport_with_styles(
                    &dom.document,
                    dom.viewport,
                    &dom.css_resources,
                );
                cascade.animation_time = None;
                cascade.add_user_agent_css(USER_AGENT_CSS);
                if cascade.has_container_queries {
                    let key = (dom.document.revision, dom.forms.revision, dom.viewport);
                    let mut cached = dom.query_containers.borrow_mut();
                    if let Some((_, containers)) =
                        cached.as_ref().filter(|(stamp, _)| *stamp == key)
                    {
                        cascade.containers.clone_from(containers);
                    } else {
                        let mut measure = RasterMeasurer::new()
                            .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
                        crate::layout::layout_with_cascade(
                            &dom.document,
                            &dom.css_resources,
                            &dom.forms,
                            dom.viewport,
                            &mut measure,
                            &mut cascade,
                            false,
                            false,
                        );
                        *cached = Some((key, cascade.containers.clone()));
                    }
                }
                *dom.style_snapshot.borrow_mut() = Some(Snapshot {
                    revision,
                    forms: forms_revision,
                    viewport,
                    cascade,
                    shadow: crate::css::ShadowStyles::new(
                        &dom.document,
                        dom.viewport,
                        &dom.css_resources,
                    ),
                    styles: std::collections::HashMap::new(),
                });
            }
            let result = {
                let dom = self.dom.as_ref().unwrap();
                let mut slot = dom.style_snapshot.borrow_mut();
                let snapshot = slot.as_mut().unwrap();
                let Some(chain) = style_chain(&dom.document, snapshot.shadow.as_ref(), node) else {
                    return Ok(None);
                };
                let result = style_for_chain(
                    &snapshot.cascade,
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
            return Ok(Some(result.0));
        }
        // While a CSS animation is running the computed style changes every
        // frame, so there is nothing to reuse.
        self.charge(
            32 + self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node_count()
                .saturating_mul(2),
        )?;
        let dom = self.dom.as_ref().unwrap();
        let mut cascade =
            Cascade::for_viewport_with_styles(&dom.document, dom.viewport, &dom.css_resources);
        cascade.animation_time = dom
            .animation_start
            .map(|start| start.elapsed().as_secs_f64());
        cascade.transitions = Some(std::rc::Rc::clone(&dom.css_transitions));
        cascade.add_user_agent_css(USER_AGENT_CSS);
        if cascade.has_container_queries {
            let key = (dom.document.revision, dom.forms.revision, dom.viewport);
            let mut cached = dom.query_containers.borrow_mut();
            if let Some((_, containers)) = cached
                .as_ref()
                .filter(|(stamp, _)| *stamp == key && dom.animation_start.is_none())
            {
                cascade.containers.clone_from(containers);
            } else {
                let mut measure = RasterMeasurer::new()
                    .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?;
                crate::layout::layout_with_cascade(
                    &dom.document,
                    &dom.css_resources,
                    &dom.forms,
                    dom.viewport,
                    &mut measure,
                    &mut cascade,
                    false,
                    false,
                );
                if dom.animation_start.is_none() {
                    *cached = Some((key, cascade.containers.clone()));
                }
            }
        }
        let shadow = crate::css::ShadowStyles::new(&dom.document, dom.viewport, &dom.css_resources);
        let Some(chain) = style_chain(&dom.document, shadow.as_ref(), node) else {
            return Ok(None);
        };
        Ok(Some(style_for_chain(
            &cascade,
            shadow.as_ref(),
            &dom.document,
            &dom.forms,
            dom.viewport,
            &chain,
            node,
            pseudo,
        )))
    }
}

/// Cascade shared by `computed_css` calls, invalidated by the document,
/// form and viewport revisions.
pub(super) struct Snapshot {
    pub(super) revision: u64,
    pub(super) forms: u64,
    pub(super) viewport: crate::css::Viewport,
    pub(super) cascade: Cascade,
    shadow: Option<crate::css::ShadowStyles>,
    pub(super) styles:
        std::collections::HashMap<(NodeId, Option<PseudoElement>), std::rc::Rc<ComputedStyle>>,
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
    let mut result = ComputedStyle::default();
    let mut root_size = result.font.size;
    for &step in chain.iter().rev() {
        let cascade = shadow.and_then(|tree| tree.scope(step)).unwrap_or(outer);
        result = if let Some(host) = shadow.and_then(|tree| tree.host(document, step)) {
            (*cascade.computed_for_host(
                host,
                document,
                step,
                &result,
                root_size,
                viewport,
                Some(forms),
            ))
            .clone()
        } else {
            cascade.computed_with_forms(document, step, &result, root_size, viewport, Some(forms))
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
            .unwrap_or_else(|| ComputedStyle::anonymous(&result));
    }
    result
}

fn type_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Type, message)
}

/// Any identifier-shaped property is accepted: the cascade ignores names it
/// does not implement, and a whitelist silently dropped real properties such
/// as `border`, `background` and the logical border longhands.
/// Declaration members that live on the prototype, not as CSS properties.
const STYLE_API_NAMES: &[&str] = &[
    "getPropertyValue",
    "getPropertyPriority",
    "setProperty",
    "removeProperty",
    "item",
    "parentRule",
];

fn inline_property_name(name: &str) -> String {
    if name.starts_with("--") {
        return name.into();
    }
    let name = name.to_ascii_lowercase();
    if name == "word-wrap" {
        "overflow-wrap".into()
    } else {
        name
    }
}

fn inline_property_name_supported(name: &str) -> bool {
    if name.starts_with("--") {
        return true;
    }
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphabetic() && characters.all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn inline_property_value(declarations: &[Declaration], property: &str) -> Option<String> {
    let mut normal = None;
    let mut important = None;
    for declaration in declarations {
        if declaration.name.eq_ignore_ascii_case(property) {
            let value = serialize_components(&declaration.value);
            if declaration.important {
                important = Some(value);
            } else {
                normal = Some(value);
            }
        }
    }
    important.or(normal)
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
