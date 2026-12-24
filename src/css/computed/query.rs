// Computed inputs for container conditions. These are recorded in ancestor
// order so style() needs neither a box nor another layout pass.
use super::*;

#[derive(Debug)]
pub(in crate::css) struct QueryStyle {
    pub(in crate::css) names: Vec<String>,
    pub(in crate::css) kind: super::ContainerType,
    pub(in crate::css) vertical: bool,
    pub(in crate::css) units: Units,
    current: Color,
    dark: bool,
    custom: Rc<CustomProperties>,
    inherited: Rc<CustomProperties>,
}

impl Cascade {
    pub(crate) fn record_query_style(
        &self,
        document: &Document,
        node: NodeId,
        style: &ComputedStyle,
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
    ) {
        if !self.has_container_rules {
            return;
        }
        let vertical = style.writing_mode != WritingMode::HorizontalTb;
        let font = style.font.size;
        let root = if document.node(node).parent == Some(Document::ROOT) {
            font
        } else {
            root_font
        };
        let container = self.container_units(document, node, viewport, false, vertical);
        self.query_styles.borrow_mut().insert(
            node,
            QueryStyle {
                names: style.container_names.clone(),
                kind: style.container_type,
                vertical,
                units: Units {
                    font,
                    root,
                    container,
                    ..Units::media(viewport)
                },
                current: style.color,
                dark: style.color_scheme.is_dark(),
                custom: Rc::clone(&style.custom),
                inherited: Rc::clone(&parent.custom),
            },
        );
    }
}

impl QueryStyle {
    pub(in crate::css) fn resolve(
        &self,
        document: &Document,
        node: NodeId,
        input: &[Component],
    ) -> Option<Vec<Component>> {
        let mut remaining = 8192;
        let mut result = substitute(
            input,
            &self.custom,
            &mut HashSet::default(),
            &mut remaining,
            0,
        )?;
        if has_sibling_function(&result) {
            let (before, after) = document.sibling_slices(node);
            let elements = |nodes: &[NodeId]| {
                nodes
                    .iter()
                    .filter(|id| document.node(**id).name().is_some())
                    .count()
            };
            let index = elements(before) + 1;
            resolve_sibling_functions(&mut result, index, index + elements(after));
        }
        Some(result)
    }

    pub(in crate::css) fn custom_value(&self, name: &str) -> Option<&[Component]> {
        self.custom.get(name).map(Vec::as_slice)
    }

    pub(in crate::css) fn matches_custom(
        &self,
        cascade: &Cascade,
        document: &Document,
        node: NodeId,
        name: &str,
        expected: Option<&[Component]>,
    ) -> bool {
        let registered = document
            .registered_properties
            .get(name)
            .or_else(|| cascade.registrations.get(name));
        let current = self.custom_value(name);
        let compute = |r: &super::Registration, v: &[Component]| {
            r.computed(v, self.units, self.current, self.dark)
        };
        let initial = || registered.and_then(|r| compute(r, r.initial.as_deref()?));
        let equal = |other: Option<&[Component]>| current.map(trim) == other.map(trim);
        let Some(expected) = expected else {
            return !equal(initial().as_deref());
        };
        let Some(expected) = self.resolve(document, node, expected) else {
            return false;
        };
        if let [word] = non_space(&expected).as_slice()
            && let Some(keyword) = ident(word)
        {
            match keyword.to_ascii_lowercase().as_str() {
                "revert" | "revert-layer" => return false,
                "initial" => return equal(initial().as_deref()),
                "unset" if registered.is_some_and(|r| !r.inherits) => {
                    return equal(initial().as_deref());
                }
                "inherit" | "unset" => {
                    let initial = initial();
                    let inherited = self.inherited.get(name).map(Vec::as_slice);
                    return equal(inherited.or(initial.as_deref()));
                }
                _ => {}
            }
        }
        if let Some(reg) = registered {
            return compute(reg, &expected).is_some_and(|v| equal(Some(&v)));
        }
        equal(Some(&expected))
    }
}

fn trim(mut input: &[Component]) -> &[Component] {
    while let [Component::Token(Token::Whitespace), tail @ ..] = input {
        input = tail;
    }
    while let [head @ .., Component::Token(Token::Whitespace)] = input {
        input = head;
    }
    input
}
