mod media_list;

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult,
    Value, array_index, is_ascii, properties::Attributes, to_u32,
};
use crate::{
    css::{
        Declaration, Rule, cssom, font_descriptors, nesting, parse_stylesheet, serialize_components,
    },
    html::{CssomRule, CssomSheet, Document, NodeId, NodeKind},
};

use crate::hash::HashMap;

#[derive(Clone, Copy, Debug)]
pub(super) enum List {
    Sheet(NodeId),
    Rule(ObjectId),
}

type Prototypes = HashMap<&'static str, ObjectId>;

#[derive(Clone, Debug)]
pub(super) struct LiveRule {
    kind: &'static str,
    parent: Option<List>,
    prelude: String,
    pub(super) declarations: Vec<Declaration>,
    style: Option<ObjectId>,
    media: Option<ObjectId>,
    children: Vec<ObjectId>,
}
impl LiveRule {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(List::Rule(id)) = self.parent {
            mark.object(id)
        }
        if let Some(id) = self.media {
            mark.object(id)
        }
        if let Some(id) = self.style {
            mark.object(id)
        }
        for &child in &self.children {
            mark.object(child)
        }
    }
    fn condition_text(&self) -> &str {
        self.prelude.split_once(' ').map_or("", |(_, text)| text)
    }
    fn grouping(&self) -> bool {
        !matches!(
            self.kind,
            "CSSNestedDeclarations"
                | "CSSRule"
                | "CSSImportRule"
                | "CSSNamespaceRule"
                | "CSSPropertyRule"
                | "CSSFontFaceRule"
                | "CSSFontPaletteValuesRule"
        )
    }
    pub(super) fn font_face(&self) -> bool {
        self.kind == "CSSFontFaceRule"
    }
    fn style_rule(&self) -> bool {
        self.kind == "CSSStyleRule"
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    IllegalConstructor,
    Replace,
    ReplaceSync,
    Disabled(bool),
    Media(bool),
    MediaText(bool),
    Length,
    AppendMedium,
    DeleteMedium,
    Condition,
    InsertRule,
    DeleteRule,
    Item,
    Selector(bool),
    Style(bool),
    Text(bool),
    Parent(bool),
}

impl Realm {
    pub(super) fn install_stylesheets(&mut self) -> (ObjectId, Prototypes) {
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
        self.install_media_list(prototype, &rule_prototype);
        (prototype, rule_prototype)
    }

    fn install_css_rule(&mut self) -> Prototypes {
        let mut prototypes = HashMap::default();
        let mut constructors = HashMap::default();
        for (name, parent) in [
            ("CSSRule", ""),
            ("CSSGroupingRule", "CSSRule"),
            ("CSSStyleRule", "CSSGroupingRule"),
            ("CSSConditionRule", "CSSGroupingRule"),
            ("CSSMediaRule", "CSSConditionRule"),
            ("CSSSupportsRule", "CSSConditionRule"),
            ("CSSContainerRule", "CSSConditionRule"),
            ("CSSScopeRule", "CSSGroupingRule"),
            ("CSSLayerBlockRule", "CSSGroupingRule"),
            ("CSSStartingStyleRule", "CSSGroupingRule"),
            ("CSSNestedDeclarations", "CSSRule"),
            ("CSSPropertyRule", "CSSRule"),
            ("CSSImportRule", "CSSRule"),
            ("CSSNamespaceRule", "CSSRule"),
            ("CSSFontFaceRule", "CSSRule"),
            ("CSSFontPaletteValuesRule", "CSSRule"),
            ("CSSRuleList", ""),
            ("MediaList", ""),
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let ctor = self.function_builtin(name, 0, Native::CssSheet(Method::IllegalConstructor));
            if !parent.is_empty() {
                self.objects[prototype.0].prototype = Some(prototypes[parent]);
                self.objects[ctor.0].prototype = Some(constructors[parent]);
            }
            self.link_constructor(ctor, prototype);
            self.define_global(name, ctor);
            self.symbol_property(
                prototype,
                self.symbol_key(super::symbols::WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            prototypes.insert(name, prototype);
            constructors.insert(name, ctor);
        }
        let array = self.intrinsics.array_prototype.unwrap();
        if let Some(Value::Object(values)) = self.own_property(array, &"values".into()) {
            for name in ["CSSRuleList", "MediaList"] {
                self.install_iterator_alias(prototypes[name], values);
            }
        }
        let base = prototypes["CSSRule"];
        let base_constructor = constructors["CSSRule"];
        for (class, name, get, set) in [
            (
                "CSSRule",
                "cssText",
                Method::Text(false),
                Some(Method::Text(true)),
            ),
            ("CSSRule", "parentRule", Method::Parent(false), None),
            ("CSSConditionRule", "conditionText", Method::Condition, None),
            ("MediaList", "length", Method::Length, None),
            (
                "MediaList",
                "mediaText",
                Method::MediaText(false),
                Some(Method::MediaText(true)),
            ),
            ("CSSRule", "parentStyleSheet", Method::Parent(true), None),
            (
                "CSSStyleRule",
                "selectorText",
                Method::Selector(false),
                Some(Method::Selector(true)),
            ),
            (
                "CSSStyleRule",
                "style",
                Method::Style(false),
                Some(Method::Style(true)),
            ),
            (
                "CSSFontFaceRule",
                "style",
                Method::Style(false),
                Some(Method::Style(true)),
            ),
            (
                "CSSNestedDeclarations",
                "style",
                Method::Style(false),
                Some(Method::Style(true)),
            ),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::CssSheet(get));
            let setter = set.map(|method| {
                Value::Object(self.function_builtin(
                    &format!("set {name}"),
                    1,
                    Native::CssSheet(method),
                ))
            });
            self.define_accessor(prototypes[class], name, Value::Object(getter), setter, true);
        }
        for (name, method) in [
            ("insertRule", Method::InsertRule),
            ("deleteRule", Method::DeleteRule),
        ] {
            let function = self.function_builtin(name, 1, Native::CssSheet(method));
            self.install_builtin_method(prototypes["CSSGroupingRule"], name, function);
        }
        let item = self.function_builtin("item", 1, Native::CssSheet(Method::Item));
        self.install_builtin_method(prototypes["CSSRuleList"], "item", item);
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
        prototypes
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

    pub(super) fn adopted_stylesheets(&mut self, root: NodeId) -> RuntimeResult<Value> {
        let dom = self.dom.as_ref().unwrap();
        if let Some(&array) = dom.adopted_styles_arrays.get(&root) {
            return Ok(Value::Object(array));
        }
        let sheets = if root == Document::ROOT {
            dom.document.adopted_style_sheets.as_slice()
        } else {
            dom.document
                .node(root)
                .platform
                .as_ref()
                .map_or(&[][..], |s| s.sheets.as_slice())
        };
        let values = sheets
            .iter()
            .map(|id| Value::Object(dom.style_sheets[id]))
            .collect::<Vec<_>>();
        let array = self.array_values(values.into_iter())?;
        if let Value::Object(array) = array {
            self.dom
                .as_mut()
                .unwrap()
                .adopted_styles_arrays
                .insert(root, array);
        }
        Ok(array)
    }

    pub(super) fn adopt_stylesheets(&mut self, root: NodeId, value: Value) -> RuntimeResult<()> {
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
        if let Value::Object(array) = self.adopted_stylesheets(root)? {
            let object = &mut self.objects[array.0];
            object.kind = ObjectKind::Array(sheets.len() as u32);
            object.properties.truncate_array(0);
            object
                .descriptors
                .retain(|name, _| array_index(name.units()).is_none());
            for (index, value) in values.into_iter().enumerate() {
                object
                    .properties
                    .insert(index.to_string().as_str().into(), value);
            }
        }
        self.commit_adopted_sheets(root, sheets);
        Ok(())
    }

    pub(super) fn is_adopted_styles_array(&self, id: ObjectId) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|dom| dom.adopted_styles_arrays.values().any(|&array| array == id))
    }

    pub(super) fn validate_adopted_sheet(&mut self, value: &Value) -> RuntimeResult<NodeId> {
        if let Value::Object(id) = value
            && let ObjectKind::CssSheet(node, _) = self.objects[id.0].kind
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
                let ObjectKind::CssSheet(node, _) = self.objects[id.0].kind else {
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
        if let Some((&root, _)) = self
            .dom
            .as_ref()
            .unwrap()
            .adopted_styles_arrays
            .iter()
            .find(|&(_, id)| *id == array)
        {
            self.commit_adopted_sheets(root, nodes.into_iter().map(|(_, node)| node).collect());
        }
    }

    fn commit_adopted_sheets(&mut self, root: NodeId, sheets: Vec<NodeId>) {
        let document = &mut self.dom.as_mut().unwrap().document;
        if root != Document::ROOT {
            document.update_element_state(root, |state| state.sheets = sheets);
            return;
        }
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
        let list = self.rule_list(List::Sheet(node))?;
        let id = self.object(ObjectKind::CssSheet(node, None))?;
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
        self.forget_sheet_rules(node);
        let (rules, namespaces) = sheet_rules(&source, false);
        self.dom.as_mut().unwrap().document.cssom_sheets.insert(
            node,
            CssomSheet {
                namespaces,
                source,
                rules,
                media: None,
            },
        );
        Ok(())
    }

    fn rule_list(&mut self, owner: List) -> RuntimeResult<ObjectId> {
        let list = self.object(ObjectKind::CssRuleList(owner))?;
        self.objects[list.0].prototype =
            Some(self.dom.as_ref().unwrap().rule_prototypes["CSSRuleList"]);
        Ok(list)
    }
    fn rule_count(&mut self, owner: List) -> RuntimeResult<usize> {
        Ok(match owner {
            List::Sheet(node) => {
                self.update_sheet_source(node)?;
                self.dom.as_ref().unwrap().document.cssom_sheets[&node]
                    .rules
                    .len()
            }
            List::Rule(rule) => self.live_rule(rule).children.len(),
        })
    }
    pub(super) fn css_rule_list_has_property(
        &mut self,
        owner: List,
        key: &PropertyKey,
    ) -> RuntimeResult<bool> {
        if is_ascii(key.units(), "length") {
            return Ok(true);
        }
        let Some(index) = array_index(key.units()) else {
            return Ok(false);
        };
        Ok((index as usize) < self.rule_count(owner)?)
    }
    pub(super) fn css_rule_list_property(
        &mut self,
        owner: List,
        key: &PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        if is_ascii(key.units(), "length") {
            return Ok(Some(Value::Number(self.rule_count(owner)? as f64)));
        }
        if let Some(index) = array_index(key.units()) {
            return self.css_rule(owner, index as usize);
        }
        Ok(None)
    }
    pub(super) fn live_rule(&self, id: ObjectId) -> &LiveRule {
        let ObjectKind::CssRule(rule) = &self.objects[id.0].kind else {
            unreachable!()
        };
        rule
    }
    pub(super) fn live_rule_mut(&mut self, id: ObjectId) -> &mut LiveRule {
        let ObjectKind::CssRule(rule) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        rule
    }
    fn css_rule(&mut self, owner: List, index: usize) -> RuntimeResult<Option<Value>> {
        let List::Sheet(node) = owner else {
            let List::Rule(rule) = owner else {
                unreachable!()
            };
            return Ok(self
                .live_rule(rule)
                .children
                .get(index)
                .copied()
                .map(Value::Object));
        };
        self.update_sheet_source(node)?;
        let dom = self.dom.as_ref().unwrap();
        if let Some(id) = dom.style_rules.get(&(node, index)) {
            return Ok(Some(Value::Object(*id)));
        }
        let Some(rule) = dom.document.cssom_sheets[&node].rules.get(index) else {
            return Ok(None);
        };
        let source = rule.text.clone();
        self.charge(1 + source.len())?;
        let Some(parsed) = parse_stylesheet(&source).rules.pop() else {
            return Ok(None);
        };
        let id = self.build_rule(owner, &parsed, 0, false)?;
        self.dom
            .as_mut()
            .unwrap()
            .style_rules
            .insert((node, index), id);
        Ok(Some(Value::Object(id)))
    }
    fn alloc_rule(
        &mut self,
        owner: List,
        kind: &'static str,
        prelude: String,
        declarations: Vec<Declaration>,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::CssRule(Box::new(LiveRule {
            kind,
            parent: Some(owner),
            prelude,
            declarations,
            style: None,
            media: None,
            children: Vec::new(),
        })))?;
        self.objects[id.0].prototype = Some(self.dom.as_ref().unwrap().rule_prototypes[kind]);
        let code = match kind {
            "CSSStyleRule" => 1,
            "CSSImportRule" => 3,
            "CSSFontFaceRule" => 5,
            "CSSNamespaceRule" => 10,
            "CSSMediaRule" => 4,
            "CSSSupportsRule" => 12,
            _ => 0,
        };
        self.rule_constant(id, "type", Value::Number(code as f64));
        if self.live_rule(id).grouping() {
            let list = self.rule_list(List::Rule(id))?;
            self.rule_constant(id, "cssRules", Value::Object(list));
        }
        Ok(id)
    }
    fn rule_constant(&mut self, id: ObjectId, name: &str, value: Value) {
        let object = &mut self.objects[id.0];
        object.properties.insert(name.into(), value);
        object
            .descriptors
            .insert(name.into(), Attributes::data(false, true, true));
    }
    fn rule_namespaces(&self, mut list: Option<List>) -> Option<&cssom::Namespaces> {
        loop {
            match list? {
                List::Sheet(node) => {
                    return self
                        .dom
                        .as_ref()?
                        .document
                        .cssom_sheets
                        .get(&node)?
                        .namespaces
                        .as_deref();
                }
                List::Rule(id) => list = self.live_rule(id).parent,
            }
        }
    }

    fn build_rule(
        &mut self,
        owner: List,
        source: &Rule,
        depth: u8,
        nested: bool,
    ) -> RuntimeResult<ObjectId> {
        let mut container_queries = None;
        let (kind, prelude, block) = match source {
            Rule::Qualified { prelude, block } => (
                "CSSStyleRule",
                cssom::selector_text(prelude, nested, self.rule_namespaces(Some(owner))),
                block,
            ),
            Rule::At {
                name,
                prelude,
                block: None,
            } if name.eq_ignore_ascii_case("import") => {
                let id =
                    self.alloc_rule(owner, "CSSImportRule", serialize_rule(source), Vec::new())?;
                if let Some(import) = crate::css::import_prelude(prelude) {
                    self.rule_constant(id, "href", Value::String(import.path.into()));
                }
                return Ok(id);
            }
            Rule::At {
                name,
                prelude,
                block: None,
            } if name.eq_ignore_ascii_case("namespace") => {
                let Some((prefix, uri)) = cssom::namespace_declaration(prelude) else {
                    return self.alloc_rule(owner, "CSSRule", serialize_rule(source), Vec::new());
                };
                let id = self.alloc_rule(
                    owner,
                    "CSSNamespaceRule",
                    cssom::namespace_text(prefix, uri),
                    Vec::new(),
                )?;
                self.rule_constant(id, "prefix", Value::String(prefix.into()));
                self.rule_constant(id, "namespaceURI", Value::String(uri.into()));
                return Ok(id);
            }
            Rule::At {
                name,
                prelude,
                block: Some(block),
            } => {
                if name.eq_ignore_ascii_case("font-face") {
                    return self.alloc_rule(
                        owner,
                        "CSSFontFaceRule",
                        "@font-face".into(),
                        font_descriptors::face(block),
                    );
                }
                if name.eq_ignore_ascii_case("font-palette-values")
                    && let Some(palette) = font_descriptors::palette_name(prelude)
                {
                    let descriptors = font_descriptors::Palette::parse(block);
                    let id = self.alloc_rule(
                        owner,
                        "CSSFontPaletteValuesRule",
                        descriptors.text(prelude),
                        Vec::new(),
                    )?;
                    for (key, value) in [
                        ("name", palette),
                        ("fontFamily", &descriptors.family),
                        ("basePalette", &descriptors.base),
                        ("overrideColors", &descriptors.overrides),
                    ] {
                        self.rule_constant(id, key, Value::String(value.into()));
                    }
                    return Ok(id);
                }
                if name.eq_ignore_ascii_case("property")
                    && let Some(reg) = crate::css::Registration::from_rule(prelude, block)
                {
                    let id = self.alloc_rule(owner, "CSSPropertyRule", reg.rule_text(), vec![])?;
                    self.rule_constant(id, "name", Value::String(reg.name.as_str().into()));
                    self.rule_constant(id, "syntax", Value::String(reg.syntax.as_str().into()));
                    self.rule_constant(id, "inherits", Value::Boolean(reg.inherits));
                    self.rule_constant(
                        id,
                        "initialValue",
                        reg.initial.as_ref().map_or(Value::Null, |value| {
                            Value::String(serialize_components(value).as_str().into())
                        }),
                    );
                    return Ok(id);
                }
                let kind = match name.to_ascii_lowercase().as_str() {
                    "media" => "CSSMediaRule",
                    "supports" => "CSSSupportsRule",
                    "container" => "CSSContainerRule",
                    "scope" => "CSSScopeRule",
                    "layer" => "CSSLayerBlockRule",
                    "starting-style" => "CSSStartingStyleRule",
                    _ => return self.alloc_rule(owner, "CSSRule", serialize_rule(source), vec![]),
                };
                let condition = if kind == "CSSMediaRule" {
                    crate::css::MediaQueries::from_components(prelude).serialized()
                } else if kind == "CSSContainerRule" {
                    container_queries = crate::css::ContainerQueries::parse(prelude);
                    container_queries
                        .as_ref()
                        .map_or_else(String::new, crate::css::ContainerQueries::serialized)
                } else {
                    serialize_components(prelude)
                };
                (
                    kind,
                    format!("@{} {}", name.to_ascii_lowercase(), condition.trim())
                        .trim_end()
                        .to_owned(),
                    block,
                )
            }
            _ => return self.alloc_rule(owner, "CSSRule", serialize_rule(source), vec![]),
        };
        let id = self.alloc_rule(owner, kind, prelude, vec![])?;
        if let Some(queries) = container_queries {
            let mut conditions = queries.conditions();
            let (name, query) = if conditions.len() == 1 {
                conditions.next().unwrap()
            } else {
                ("", "")
            };
            self.rule_constant(id, "containerName", Value::String(name.into()));
            self.rule_constant(id, "containerQuery", Value::String(query.into()));
            let mut list = Vec::new();
            for (name, query) in queries.conditions() {
                let entry = self.object(ObjectKind::Ordinary)?;
                self.rule_constant(entry, "name", Value::String(name.into()));
                self.rule_constant(entry, "query", Value::String(query.into()));
                list.push(Value::Object(entry));
            }
            let conditions = self.array_values(list.into_iter())?;
            self.set_integrity(conditions.clone(), super::properties::Method::Freeze)?;
            self.rule_constant(id, "conditions", conditions);
        }
        if depth >= 32 {
            return Ok(id);
        }
        let style = kind == "CSSStyleRule";
        let nested = (nested || style) && kind != "CSSScopeRule";
        let mut can_declare = style;
        for item in nesting::Items(block) {
            let child = match item {
                nesting::Item::Declarations(parts) => {
                    let declarations = cssom::parse_components(parts, self.css_quirks());
                    if declarations.is_empty() {
                        continue;
                    }
                    if can_declare {
                        self.live_rule_mut(id).declarations = declarations;
                        continue;
                    }
                    if !(nested || kind == "CSSScopeRule") {
                        continue;
                    }
                    self.alloc_rule(
                        List::Rule(id),
                        "CSSNestedDeclarations",
                        String::new(),
                        declarations,
                    )?
                }
                nesting::Item::Nested {
                    name,
                    prelude,
                    block,
                } => {
                    let rule = if let Some(name) = name {
                        if name.eq_ignore_ascii_case("namespace")
                            || name.eq_ignore_ascii_case("import")
                            || nested && !is_nested_at_rule(name)
                        {
                            continue;
                        }
                        Rule::At {
                            name: name.into(),
                            prelude: prelude.to_vec(),
                            block: Some(block.to_vec()),
                        }
                    } else {
                        if !cssom::valid_selector(
                            prelude,
                            nested,
                            self.rule_namespaces(Some(owner)),
                        ) {
                            continue;
                        }
                        Rule::Qualified {
                            prelude: prelude.to_vec(),
                            block: block.to_vec(),
                        }
                    };
                    self.build_rule(List::Rule(id), &rule, depth + 1, nested)?
                }
            };
            can_declare = false;
            self.live_rule_mut(id).children.push(child);
        }
        Ok(id)
    }

    fn rule_text(&self, id: ObjectId) -> String {
        let rule = self.live_rule(id);
        if rule.font_face() {
            return format!("@font-face {{ {} }}", cssom::serialize(&rule.declarations));
        }
        if !rule.grouping() && rule.kind != "CSSNestedDeclarations" {
            return rule.prelude.clone();
        }
        let declarations = cssom::serialize(&rule.declarations);
        if rule.kind == "CSSNestedDeclarations" {
            return declarations;
        }
        let mut text = format!("{} {{", rule.prelude);
        if rule.style_rule() && rule.children.is_empty() {
            if !declarations.is_empty() {
                text.push(' ');
                text.push_str(&declarations)
            }
            text.push_str(" }");
        } else {
            if !declarations.is_empty() {
                text.push_str("\n  ");
                text.push_str(&declarations)
            }
            for &child in &rule.children {
                text.push_str("\n  ");
                text.push_str(&self.rule_text(child));
            }
            text.push_str("\n}");
        }
        text
    }

    fn containing_sheet(&self, mut rule: ObjectId) -> Option<(NodeId, usize, ObjectId)> {
        loop {
            match self.live_rule(rule).parent? {
                List::Rule(parent) => rule = parent,
                List::Sheet(node) => {
                    let dom = self.dom.as_ref()?;
                    dom.document.cssom_sheets.get(&node)?;
                    let index = dom
                        .style_rules
                        .iter()
                        .find_map(|(&(n, i), &id)| (n == node && id == rule).then_some(i))?;
                    return Some((node, index, rule));
                }
            }
        }
    }
    pub(super) fn sync_rule(&mut self, rule: ObjectId) {
        let Some((node, index, root)) = self.containing_sheet(rule) else {
            return;
        };
        let text = self.rule_text(root);
        let document = &mut self.dom.as_mut().unwrap().document;
        if let Some(entry) = document
            .cssom_sheets
            .get_mut(&node)
            .and_then(|sheet| sheet.rules.get_mut(index))
        {
            *entry = CssomRule { text };
            document.revision = document.revision.wrapping_add(1);
        }
    }

    fn forget_sheet_rules(&mut self, node: NodeId) {
        self.dom
            .as_mut()
            .unwrap()
            .style_rules
            .retain(|&(n, _), _| n != node);
    }
    fn shift_sheet_rules(&mut self, node: NodeId, index: usize, insert: bool) {
        let map = &mut self.dom.as_mut().unwrap().style_rules;
        let mut shifted = vec![];
        map.retain(|&(n, i), id| {
            if n != node || i < index {
                return true;
            }
            if insert || i > index {
                shifted.push(((n, if insert { i + 1 } else { i - 1 }), *id))
            }
            false
        });
        map.extend(shifted);
    }
    fn rule_context(&self, mut parent: Option<List>) -> (u8, bool) {
        let mut depth = 0u8;
        let mut nested = None;
        while let Some(List::Rule(id)) = parent {
            depth += 1;
            let rule = self.live_rule(id);
            if nested.is_none() && (rule.style_rule() || rule.kind == "CSSScopeRule") {
                nested = Some(rule.style_rule())
            }
            parent = rule.parent;
        }
        (depth, nested.unwrap_or(false))
    }

    fn rule_native(
        &mut self,
        id: ObjectId,
        method: Method,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Style(set)
                if matches!(
                    self.live_rule(id).kind,
                    "CSSStyleRule" | "CSSNestedDeclarations" | "CSSFontFaceRule"
                ) =>
            {
                if set {
                    self.inline_style_assign(
                        super::styles::Owner::Rule(id),
                        &"cssText".into(),
                        first,
                    )?;
                    return Ok(Value::Undefined);
                }
                if let Some(style) = self.live_rule(id).style {
                    return Ok(Value::Object(style));
                }
                let style = self.object(ObjectKind::InlineStyle(super::styles::Owner::Rule(id)))?;
                self.objects[style.0].prototype =
                    Some(self.dom.as_ref().unwrap().computed_style_prototype);
                self.live_rule_mut(id).style = Some(style);
                Ok(Value::Object(style))
            }
            Method::Condition
                if matches!(
                    self.live_rule(id).kind,
                    "CSSMediaRule" | "CSSSupportsRule" | "CSSContainerRule"
                ) =>
            {
                Ok(Value::String(self.live_rule(id).condition_text().into()))
            }
            Method::Text(true) => Ok(Value::Undefined),
            Method::Text(false) => {
                let text = self.rule_text(id);
                self.charge(1 + text.len())?;
                Ok(Value::String(text.as_str().into()))
            }
            Method::Selector(set) if self.live_rule(id).style_rule() => {
                if !set {
                    return Ok(Value::String(self.live_rule(id).prelude.as_str().into()));
                }
                let selector = self.as_string(first)?.to_string_lossy();
                self.charge(1 + selector.len())?;
                let (_, nested) = self.rule_context(self.live_rule(id).parent);
                if let Some(text) = cssom::valid_selector_text(
                    &selector,
                    nested,
                    self.rule_namespaces(self.live_rule(id).parent),
                ) {
                    self.live_rule_mut(id).prelude = text;
                    self.sync_rule(id);
                }
                Ok(Value::Undefined)
            }
            Method::Parent(false) => Ok(match self.live_rule(id).parent {
                Some(List::Rule(id)) => Value::Object(id),
                _ => Value::Null,
            }),
            Method::Parent(true) => match self.containing_sheet(id) {
                Some((node, ..)) => self.css_sheet(node),
                None => Ok(Value::Null),
            },
            Method::InsertRule | Method::DeleteRule if self.live_rule(id).grouping() => {
                if args.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "CSS rule argument required").into());
                }
                let insert = matches!(method, Method::InsertRule);
                let text = if insert {
                    self.as_string(first.clone())?.to_string_lossy()
                } else {
                    String::new()
                };
                let index = to_u32(self.as_number(if insert {
                    args.get(1).cloned().unwrap_or(Value::Undefined)
                } else {
                    first
                })?) as usize;
                let count = self.live_rule(id).children.len();
                if index > count || (!insert && index == count) {
                    return Err(Fault::Throw(self.dom_exception(
                        "IndexSizeError".into(),
                        "CSS rule index is out of range".into(),
                    )?));
                }
                self.charge(1 + text.len() + (count - index) / 16)?;
                let result = if insert {
                    let (depth, nested) = self.rule_context(Some(List::Rule(id)));
                    let mut rules = parse_stylesheet(&text).rules;
                    let child = if depth < 32
                        && rules.len() == 1
                        && valid_rule(
                            &rules[0],
                            nested,
                            self.rule_namespaces(Some(List::Rule(id))),
                        ) {
                        self.build_rule(List::Rule(id), &rules.pop().unwrap(), depth, nested)?
                    } else if nested
                        && rules.is_empty()
                        && let declarations = cssom::parse_in(&text, self.css_quirks())
                        && !declarations.is_empty()
                    {
                        self.alloc_rule(
                            List::Rule(id),
                            "CSSNestedDeclarations",
                            String::new(),
                            declarations,
                        )?
                    } else {
                        return Err(Fault::Throw(self.dom_exception(
                            "SyntaxError".into(),
                            "Invalid nested rule".into(),
                        )?));
                    };
                    self.live_rule_mut(id).children.insert(index, child);
                    Value::Number(index as f64)
                } else {
                    let removed = self.live_rule_mut(id).children.remove(index);
                    self.live_rule_mut(removed).parent = None;
                    Value::Undefined
                };
                self.sync_rule(id);
                Ok(result)
            }
            _ => Err(Error::new(ErrorKind::Type, "Invalid rule operation").into()),
        }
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
        if let Method::Media(set) = method {
            return self.sheet_media(id, set, args);
        }
        if let ObjectKind::CssMediaList(owner) = self.objects[id.0].kind {
            return self.media_list_native(owner, method, args);
        }
        if matches!(self.objects[id.0].kind, ObjectKind::CssRule(_)) {
            return self.rule_native(id, method, args);
        }
        if let Method::Disabled(set) = method
            && let ObjectKind::CssSheet(node, _) = self.objects[id.0].kind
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
        let ObjectKind::CssSheet(node, _) = self.objects[id.0].kind else {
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
                self.update_sheet_source(node)?;
                if rules.len() != 1
                    || !valid_rule(
                        &rules[0],
                        false,
                        self.rule_namespaces(Some(List::Sheet(node))),
                    )
                {
                    return Err(Fault::Throw(self.dom_exception(
                        "SyntaxError".into(),
                        "Expected one CSS rule".into(),
                    )?));
                }
                (
                    rules.pop().as_ref().map(|rule| {
                        cssom_rule(rule, self.rule_namespaces(Some(List::Sheet(node))))
                    }),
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
        let order = if let Some(new) = &rule {
            let order = rule_order(new);
            if (index > 0 && rule_order(&sheet.rules[index - 1]) > order)
                || sheet
                    .rules
                    .get(index)
                    .is_some_and(|next| rule_order(next) < order)
            {
                return Err(Fault::Throw(self.dom_exception(
                    "HierarchyRequestError".into(),
                    "Invalid rule order".into(),
                )?));
            }
            order
        } else {
            rule_order(&sheet.rules[index])
        };
        if order == RuleOrder::Namespace
            && sheet
                .rules
                .last()
                .is_some_and(|last| rule_order(last) == RuleOrder::Style)
        {
            return Err(Fault::Throw(self.dom_exception(
                "InvalidStateError".into(),
                "Cannot change namespace bindings after style rules".into(),
            )?));
        }
        self.charge(1 + (sheet.rules.len() - index) / 16)?;
        self.shift_sheet_rules(node, index, rule.is_some());
        let document = &mut self.dom.as_mut().unwrap().document;
        let sheet = document.cssom_sheets.get_mut(&node).unwrap();
        let result = if let Some(rule) = rule {
            sheet.rules.insert(index, rule);
            Value::Number(index as f64)
        } else {
            sheet.rules.remove(index);
            Value::Undefined
        };
        if order == RuleOrder::Namespace {
            let declarations = sheet
                .rules
                .iter()
                .filter(|rule| rule_order(rule) == RuleOrder::Namespace)
                .flat_map(|rule| parse_stylesheet(&rule.text).rules)
                .collect::<Vec<_>>();
            sheet.namespaces = cssom::Namespaces::for_sheet(&declarations);
        }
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
        self.forget_sheet_rules(node);
        let (rules, namespaces) = sheet_rules(&source, true);
        let document = &mut self.dom.as_mut().unwrap().document;
        document.cssom_sheets.insert(
            node,
            CssomSheet {
                namespaces,
                media: None,
                source: String::new(),
                rules,
            },
        );
        document.revision = document.revision.wrapping_add(1);
        Ok(())
    }
}

fn is_nested_at_rule(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "media" | "supports" | "layer" | "scope" | "container" | "starting-style"
    )
}
fn valid_registration(rule: &Rule) -> bool {
    match rule {
        Rule::At {
            name,
            prelude,
            block,
        } if name.eq_ignore_ascii_case("container") => {
            block.is_some() && crate::css::ContainerQueries::parse(prelude).is_some()
        }
        Rule::At {
            name,
            prelude,
            block,
        } if name.eq_ignore_ascii_case("font-face") => {
            block.is_some() && serialize_components(prelude).trim().is_empty()
        }
        Rule::At {
            name,
            prelude,
            block,
        } if name.eq_ignore_ascii_case("font-palette-values") => {
            block.is_some() && font_descriptors::palette_name(prelude).is_some()
        }
        Rule::At {
            name,
            prelude,
            block,
        } if name.eq_ignore_ascii_case("property") => block
            .as_ref()
            .and_then(|v| crate::css::Registration::from_rule(prelude, v))
            .is_some(),
        _ => true,
    }
}
#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
enum RuleOrder {
    Import,
    Namespace,
    Style,
}

fn rule_order(rule: &CssomRule) -> RuleOrder {
    if rule.text.starts_with('@') {
        let name = rule
            .text
            .split_ascii_whitespace()
            .next()
            .unwrap_or_default();
        if name.eq_ignore_ascii_case("@import") {
            return RuleOrder::Import;
        }
        if name.eq_ignore_ascii_case("@namespace") {
            return RuleOrder::Namespace;
        }
    }
    RuleOrder::Style
}

fn sheet_rules(
    source: &str,
    constructed: bool,
) -> (Vec<CssomRule>, Option<std::sync::Arc<cssom::Namespaces>>) {
    let sheet = parse_stylesheet(source);
    let namespaces = cssom::Namespaces::for_sheet(&sheet.rules);
    let mut previous = RuleOrder::Import;
    let rules = sheet
        .rules
        .iter()
        .filter(|rule| {
            !constructed
                || !matches!(rule, Rule::At { name, .. } if name.eq_ignore_ascii_case("import"))
        })
        .filter(|rule| valid_rule(rule, false, namespaces.as_deref()))
        .map(|rule| cssom_rule(rule, namespaces.as_deref()))
        .filter(|rule| {
            let current = rule_order(rule);
            if current < previous {
                return false;
            }
            previous = current;
            true
        })
        .collect();
    (rules, namespaces)
}

fn valid_rule(rule: &Rule, nested: bool, namespaces: Option<&cssom::Namespaces>) -> bool {
    match rule {
        Rule::Qualified { prelude, .. } => cssom::valid_selector(prelude, nested, namespaces),
        Rule::At {
            name,
            block,
            prelude,
        } if name.eq_ignore_ascii_case("namespace") => {
            !nested && block.is_none() && cssom::namespace_declaration(prelude).is_some()
        }
        Rule::At {
            name,
            block,
            prelude,
        } if name.eq_ignore_ascii_case("import") => {
            !nested && block.is_none() && crate::css::import_prelude(prelude).is_some()
        }
        Rule::At { name, .. } => (!nested || is_nested_at_rule(name)) && valid_registration(rule),
        _ => false,
    }
}

fn cssom_rule(rule: &Rule, namespaces: Option<&cssom::Namespaces>) -> CssomRule {
    let text = match rule {
        Rule::Qualified { prelude, block } => format!(
            "{} {{{}}}",
            cssom::selector_text(prelude, false, namespaces),
            serialize_components(block)
        ),
        _ => serialize_rule(rule),
    };
    CssomRule { text }
}

fn serialize_rule(rule: &Rule) -> String {
    match rule {
        Rule::Qualified { .. } => {
            unreachable!("qualified rules are serialized with their namespaces")
        }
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
