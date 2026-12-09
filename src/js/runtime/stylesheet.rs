use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult,
    Value, array_index, is_ascii, properties::Attributes, to_u32,
};
use crate::{
    css::{Rule, parse_stylesheet, serialize_components},
    html::{CssomRule, CssomSheet, Document, NodeId, NodeKind},
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    IllegalConstructor,
    Replace,
    ReplaceSync,
    Disabled(bool),
    InsertRule,
    DeleteRule,
    Item,
}

impl Realm {
    pub(super) fn install_stylesheets(&mut self) -> (ObjectId, ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor =
            self.function_builtin("CSSStyleSheet", 0, Native::CssSheet(Method::Constructor));
        self.link_constructor(constructor, prototype);
        self.define_global("CSSStyleSheet", constructor);
        for (name, method) in [
            ("insertRule", Method::InsertRule),
            ("deleteRule", Method::DeleteRule),
            ("replace", Method::Replace),
            ("replaceSync", Method::ReplaceSync),
        ] {
            let function = self.function_builtin(name, 1, Native::CssSheet(method));
            self.install_builtin_method(prototype, name, function);
        }
        let get =
            self.function_builtin("get disabled", 0, Native::CssSheet(Method::Disabled(false)));
        let set =
            self.function_builtin("set disabled", 1, Native::CssSheet(Method::Disabled(true)));
        self.objects[prototype.0].descriptors.insert(
            "disabled".into(),
            Attributes::accessor(Value::Object(get), Value::Object(set)),
        );
        let rule_prototype = self.install_css_rule();
        (prototype, rule_prototype)
    }

    /// `CSSRule` / `CSSStyleRule` exist so that `instanceof` checks and the
    /// `CSSRule.*_RULE` constants work; both constructors are illegal, as in
    /// the CSSOM specification.
    fn install_css_rule(&mut self) -> ObjectId {
        let base = self.builtin(ObjectKind::Ordinary);
        let base_constructor =
            self.function_builtin("CSSRule", 0, Native::CssSheet(Method::IllegalConstructor));
        self.link_constructor(base_constructor, base);
        self.define_global("CSSRule", base_constructor);
        let style = self.builtin(ObjectKind::Ordinary);
        self.objects[style.0].prototype = Some(base);
        let style_constructor = self.function_builtin(
            "CSSStyleRule",
            0,
            Native::CssSheet(Method::IllegalConstructor),
        );
        self.link_constructor(style_constructor, style);
        self.define_global("CSSStyleRule", style_constructor);
        for (name, value) in [
            ("STYLE_RULE", 1.0),
            ("CHARSET_RULE", 2.0),
            ("IMPORT_RULE", 3.0),
            ("MEDIA_RULE", 4.0),
            ("FONT_FACE_RULE", 5.0),
            ("PAGE_RULE", 6.0),
            ("KEYFRAMES_RULE", 7.0),
            ("KEYFRAME_RULE", 8.0),
            ("NAMESPACE_RULE", 10.0),
            ("COUNTER_STYLE_RULE", 11.0),
            ("SUPPORTS_RULE", 12.0),
            ("FONT_FEATURE_VALUES_RULE", 14.0),
            ("VIEWPORT_RULE", 15.0),
            ("REGION_STYLE_RULE", 16.0),
        ] {
            for owner in [base_constructor, base] {
                self.objects[owner.0]
                    .properties
                    .insert(name.into(), Value::Number(value));
                self.objects[owner.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, false, false));
            }
        }
        self.symbol_property(
            base,
            self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag),
            Value::String("CSSRule".into()),
            Attributes::data(false, false, true),
        );
        self.symbol_property(
            style,
            self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag),
            Value::String("CSSStyleRule".into()),
            Attributes::data(false, false, true),
        );
        style
    }

    pub(super) fn construct_stylesheet(&mut self, options: Value) -> RuntimeResult<Value> {
        let node = self.create_dom_node(NodeKind::Fragment, Document::ROOT)?;
        if !options.nullish() {
            let media = self.read_property(&options, &"media".into())?;
            let disabled = self.read_property(&options, &"disabled".into())?;
            let media = (media != Value::Undefined)
                .then(|| self.as_string(media).map(|text| text.to_string_lossy()))
                .transpose()?;
            let document = &mut self.dom.as_mut().unwrap().document;
            document
                .constructed_stylesheets
                .insert(node, (media, disabled.truthy()));
        } else {
            self.dom
                .as_mut()
                .unwrap()
                .document
                .constructed_stylesheets
                .insert(node, (None, false));
        }
        self.css_sheet(node)
    }

    pub(super) fn document_style_sheets(&mut self) -> RuntimeResult<Value> {
        let nodes = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .walk(Document::ROOT)
            .filter_map(|(id, node)| {
                (crate::html::forms::is_html(node, "style")
                    && node.attribute("type").is_none_or(|kind| {
                        kind.is_empty() || kind.eq_ignore_ascii_case("text/css")
                    }))
                .then_some(id)
            })
            .collect::<Vec<_>>();
        let sheets = nodes
            .into_iter()
            .map(|node| self.css_sheet(node))
            .collect::<RuntimeResult<Vec<_>>>()?;
        self.array_values(sheets.into_iter())
    }

    pub(super) fn adopted_stylesheets(&mut self) -> RuntimeResult<Value> {
        let dom = self.dom.as_ref().unwrap();
        if let Some(array) = dom.adopted_styles_array {
            return Ok(Value::Object(array));
        }
        let values = dom
            .document
            .adopted_style_sheets
            .iter()
            .map(|id| Value::Object(dom.style_sheets[id]))
            .collect::<Vec<_>>();
        let array = self.array_values(values.into_iter())?;
        if let Value::Object(array) = array {
            self.dom.as_mut().unwrap().adopted_styles_array = Some(array);
        }
        Ok(array)
    }

    pub(super) fn adopt_stylesheets(&mut self, value: Value) -> RuntimeResult<()> {
        let Value::Object(source) = value else {
            return Err(Error::new(
                ErrorKind::Type,
                "Expected a sequence of CSSStyleSheet objects",
            )
            .into());
        };
        let length = self.array_like_length(source)?;
        self.charge(
            1 + usize::try_from(length)
                .unwrap_or(usize::MAX)
                .min(self.limits.steps),
        )?;
        let mut sheets = Vec::new();
        for index in 0..length {
            let value =
                self.read_property(&Value::Object(source), &index.to_string().as_str().into())?;
            sheets.push(self.validate_adopted_sheet(&value)?);
        }
        let dom = self.dom.as_ref().unwrap();
        let values = sheets
            .iter()
            .map(|node| Value::Object(dom.style_sheets[node]))
            .collect::<Vec<_>>();
        if let Value::Object(array) = self.adopted_stylesheets()? {
            let object = &mut self.objects[array.0];
            object.kind = ObjectKind::Array(sheets.len() as u32);
            object
                .properties
                .retain(|name, _| array_index(name.units()).is_none());
            object
                .descriptors
                .retain(|name, _| array_index(name.units()).is_none());
            for (index, value) in values.into_iter().enumerate() {
                object
                    .properties
                    .insert(index.to_string().as_str().into(), value);
            }
        }
        self.commit_adopted_sheets(sheets);
        Ok(())
    }

    pub(super) fn is_adopted_styles_array(&self, id: ObjectId) -> bool {
        self.dom.as_ref().and_then(|dom| dom.adopted_styles_array) == Some(id)
    }

    pub(super) fn validate_adopted_sheet(&mut self, value: &Value) -> RuntimeResult<NodeId> {
        if let Value::Object(id) = value
            && let ObjectKind::CssSheet(node) = self.objects[id.0].kind
            && self
                .dom
                .as_ref()
                .unwrap()
                .document
                .constructed_stylesheets
                .contains_key(&node)
        {
            return Ok(node);
        }
        Err(Fault::Throw(self.dom_exception(
            "NotAllowedError".into(),
            "Only constructed stylesheets can be adopted".into(),
        )?))
    }

    pub(super) fn update_adopted_styles_array(&mut self, array: ObjectId) {
        if !self.is_adopted_styles_array(array) {
            return;
        }
        let mut nodes = self.objects[array.0]
            .properties
            .iter()
            .filter_map(|(key, value)| {
                let index = array_index(key.units())?;
                let Value::Object(id) = value else {
                    return None;
                };
                let ObjectKind::CssSheet(node) = self.objects[id.0].kind else {
                    return None;
                };
                self.dom
                    .as_ref()
                    .unwrap()
                    .document
                    .constructed_stylesheets
                    .contains_key(&node)
                    .then_some((index, node))
            })
            .collect::<Vec<_>>();
        nodes.sort_by_key(|&(index, _)| index);
        self.commit_adopted_sheets(nodes.into_iter().map(|(_, node)| node).collect());
    }

    fn commit_adopted_sheets(&mut self, sheets: Vec<NodeId>) {
        let document = &mut self.dom.as_mut().unwrap().document;
        if document.adopted_style_sheets == sheets {
            return;
        }
        document.adopted_style_sheets = sheets;
        document.revision = document.revision.wrapping_add(1);
    }

    pub(super) fn css_sheet(&mut self, node: NodeId) -> RuntimeResult<Value> {
        if let Some(&id) = self.dom.as_ref().unwrap().style_sheets.get(&node) {
            return Ok(Value::Object(id));
        }
        self.update_sheet_source(node)?;
        let list = self.object(ObjectKind::CssRuleList(node))?;
        let item = self.function_builtin("item", 1, Native::CssSheet(Method::Item));
        self.install_builtin_method(list, "item", item);
        let id = self.object(ObjectKind::CssSheet(node))?;
        self.objects[id.0].prototype = Some(self.dom.as_ref().unwrap().stylesheet_prototype);
        let object = &mut self.objects[id.0];
        for name in ["cssRules", "rules"] {
            object.properties.insert(name.into(), Value::Object(list));
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, true, false));
        }
        self.dom.as_mut().unwrap().style_sheets.insert(node, id);
        Ok(Value::Object(id))
    }

    fn update_sheet_source(&mut self, node: NodeId) -> RuntimeResult<()> {
        let document = &self.dom.as_ref().unwrap().document;
        let source = document.text_content(node);
        if document
            .cssom_sheets
            .get(&node)
            .is_some_and(|sheet| sheet.source == source)
        {
            return Ok(());
        }
        self.charge(1 + source.len())?;
        let rules = parse_stylesheet(&source)
            .rules
            .iter()
            .map(cssom_rule)
            .collect();
        self.dom
            .as_mut()
            .unwrap()
            .document
            .cssom_sheets
            .insert(node, CssomSheet { source, rules });
        Ok(())
    }

    pub(super) fn css_rule_list_has_property(
        &mut self,
        node: NodeId,
        key: &PropertyKey,
    ) -> RuntimeResult<bool> {
        if is_ascii(key.units(), "length") {
            return Ok(true);
        }
        let Some(index) = array_index(key.units()) else {
            return Ok(false);
        };
        self.update_sheet_source(node)?;
        let sheet = &self.dom.as_ref().unwrap().document.cssom_sheets[&node];
        Ok((index as usize) < sheet.rules.len())
    }

    pub(super) fn css_rule_list_property(
        &mut self,
        node: NodeId,
        key: &PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        if is_ascii(key.units(), "length") {
            self.update_sheet_source(node)?;
            let sheet = &self.dom.as_ref().unwrap().document.cssom_sheets[&node];
            return Ok(Some(Value::Number(sheet.rules.len() as f64)));
        }
        if let Some(index) = array_index(key.units()) {
            return self.css_rule(node, index as usize);
        }
        Ok(None)
    }

    fn css_rule(&mut self, node: NodeId, index: usize) -> RuntimeResult<Option<Value>> {
        self.update_sheet_source(node)?;
        let sheet = &self.dom.as_ref().unwrap().document.cssom_sheets[&node];
        let Some(rule) = sheet.rules.get(index) else {
            return Ok(None);
        };
        let CssomRule { text, selector } = rule.clone();
        let object = self.object(ObjectKind::Ordinary)?;
        self.objects[object.0].prototype = Some(self.dom.as_ref().unwrap().style_rule_prototype);
        self.create_data_property(object, "type".into(), Value::Number(1.0))?;
        self.create_data_property(
            object,
            "cssText".into(),
            Value::String(text.as_str().into()),
        )?;
        if let Some(selector) = selector {
            self.create_data_property(
                object,
                "selectorText".into(),
                Value::String(selector.as_str().into()),
            )?;
        }
        Ok(Some(Value::Object(object)))
    }

    pub(super) fn css_sheet_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "Stylesheet receiver required").into());
        };
        if matches!(method, Method::IllegalConstructor) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        if let Method::Disabled(set) = method
            && let ObjectKind::CssSheet(node) = self.objects[id.0].kind
        {
            let document = &mut self.dom.as_mut().unwrap().document;
            if let Some((_, disabled)) = document.constructed_stylesheets.get_mut(&node) {
                if set {
                    *disabled = args.first().is_some_and(Value::truthy);
                    document.revision = document.revision.wrapping_add(1);
                    return Ok(Value::Undefined);
                }
                return Ok(Value::Boolean(*disabled));
            }
            if set {
                let disabled = args.first().is_some_and(Value::truthy);
                document.set_attribute(node, "disabled".into(), disabled.then(String::new));
                return Ok(Value::Undefined);
            }
            return Ok(Value::Boolean(
                document.node(node).attribute("disabled").is_some(),
            ));
        }
        let mut args = args.into_iter();
        let first = args
            .next()
            .ok_or_else(|| Error::new(ErrorKind::Type, "CSS rule argument required"))?;
        if let (Method::Item, ObjectKind::CssRuleList(node)) = (method, &self.objects[id.0].kind) {
            let node = *node;
            let index = to_u32(self.as_number(first)?) as usize;
            return Ok(self.css_rule(node, index)?.unwrap_or(Value::Null));
        }
        let ObjectKind::CssSheet(node) = self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "Stylesheet receiver required").into());
        };
        if matches!(method, Method::Replace | Method::ReplaceSync) {
            let result = self.replace_stylesheet(node, first);
            if matches!(method, Method::ReplaceSync) {
                return result.map(|()| Value::Undefined);
            }
            let promise = self.host_promise()?;
            self.settle_host_promise(promise, result.map(|()| receiver))?;
            return Ok(Value::Object(promise));
        }
        let (rule, index) = match method {
            Method::InsertRule => {
                let text = self.as_string(first)?.to_string_lossy();
                self.charge(1 + text.len())?;
                let mut rules = parse_stylesheet(&text).rules;
                if rules.len() != 1 {
                    return Err(Fault::Throw(self.dom_exception(
                        "SyntaxError".into(),
                        "Expected one CSS rule".into(),
                    )?));
                }
                (
                    rules.pop().as_ref().map(cssom_rule),
                    to_u32(self.as_number(args.next().unwrap_or(Value::Undefined))?) as usize,
                )
            }
            Method::DeleteRule => (None, to_u32(self.as_number(first)?) as usize),
            _ => {
                return Err(Error::new(ErrorKind::Type, "Invalid CSSStyleSheet operation").into());
            }
        };
        self.update_sheet_source(node)?;
        let sheet = &self.dom.as_ref().unwrap().document.cssom_sheets[&node];
        if index > sheet.rules.len() || rule.is_none() && index == sheet.rules.len() {
            return Err(Fault::Throw(self.dom_exception(
                "IndexSizeError".into(),
                "CSS rule index is out of range".into(),
            )?));
        }
        self.charge(1 + (sheet.rules.len() - index) / 16)?;
        let document = &mut self.dom.as_mut().unwrap().document;
        let sheet = document.cssom_sheets.get_mut(&node).unwrap();
        let result = if let Some(rule) = rule {
            sheet.rules.insert(index, rule);
            Value::Number(index as f64)
        } else {
            sheet.rules.remove(index);
            Value::Undefined
        };
        document.revision = document.revision.wrapping_add(1);
        Ok(result)
    }
    fn replace_stylesheet(&mut self, node: NodeId, value: Value) -> RuntimeResult<()> {
        if !self
            .dom
            .as_ref()
            .unwrap()
            .document
            .constructed_stylesheets
            .contains_key(&node)
        {
            return Err(Fault::Throw(self.dom_exception(
                "NotAllowedError".into(),
                "Only constructed stylesheets can be replaced".into(),
            )?));
        }
        let source = self.as_string(value)?.to_string_lossy();
        self.charge(1 + source.len())?;
        let rules = parse_stylesheet(&source).rules.iter()
            .filter(|rule| !matches!(rule, Rule::At { name, .. } if name.eq_ignore_ascii_case("import")))
            .map(cssom_rule)
            .collect();
        let document = &mut self.dom.as_mut().unwrap().document;
        document.cssom_sheets.insert(
            node,
            CssomSheet {
                source: String::new(),
                rules,
            },
        );
        document.revision = document.revision.wrapping_add(1);
        Ok(())
    }
}

fn cssom_rule(rule: &Rule) -> CssomRule {
    CssomRule {
        text: serialize_rule(rule),
        selector: match rule {
            Rule::Qualified { prelude, .. } => {
                Some(serialize_components(prelude).trim().to_owned())
            }
            _ => None,
        },
    }
}

fn serialize_rule(rule: &Rule) -> String {
    match rule {
        Rule::Qualified { prelude, block } => format!(
            "{} {{{}}}",
            serialize_components(prelude),
            serialize_components(block)
        ),
        Rule::At {
            name,
            prelude,
            block,
        } => {
            let prelude = serialize_components(prelude);
            if let Some(block) = block {
                format!("@{name} {prelude} {{{}}}", serialize_components(block))
            } else {
                format!("@{name} {prelude};")
            }
        }
        Rule::Imported { .. } => unreachable!("CSSOM rules originate from unexpanded stylesheets"),
    }
}
