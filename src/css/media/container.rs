// https://drafts.csswg.org/css-conditional-5/#container-queries
use super::{
    Comparison, Component, Condition, Context, Domain, Feature, Numeric, Query, Token, Units,
    Viewport, ident, numeric, parse_condition, parse_feature, prefers_dark, whitespace,
};
use crate::{
    css::{Cascade, ContainerType, computed::QueryStyle, serialize_components},
    html::{Document, NodeId, forms::ancestors},
};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(crate) struct ContainerQueries(Rc<[NamedQuery]>);

#[derive(Debug)]
struct NamedQuery {
    name: Option<String>,
    query: Query,
}

pub(super) struct Container<'a> {
    style: &'a QueryStyle,
    document: &'a Document,
    node: NodeId,
    cascade: &'a Cascade,
    pub(super) vertical: bool,
}

impl ContainerQueries {
    pub(crate) fn parse(values: &[Component]) -> Option<Self> {
        let mut queries = Vec::new();
        for part in values.split(|value| matches!(value, Component::Token(Token::Comma))) {
            let parts = tokens(part);
            let (name, tail) = match parts.as_slice() {
                [Component::Token(Token::Ident(word)), tail @ ..]
                    if !word.eq_ignore_ascii_case("not") =>
                {
                    if matches!(
                        word.to_ascii_lowercase().as_str(),
                        "none"
                            | "and"
                            | "or"
                            | "default"
                            | "inherit"
                            | "initial"
                            | "unset"
                            | "revert"
                            | "revert-layer"
                    ) {
                        return None;
                    }
                    (Some(word.clone()), tail)
                }
                [] => return None,
                parts => (None, parts),
            };
            let query = if tail.is_empty() {
                Query {
                    condition: Condition::Constant(Some(true)),
                    text: String::new(),
                }
            } else {
                parse_condition(tail, true, Domain::Container)?
            };
            queries.push(NamedQuery { name, query });
        }
        Some(Self(queries.into()))
    }

    pub(crate) fn conditions(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|item| (item.name.as_deref().unwrap_or(""), item.query.text.as_str()))
    }

    pub(crate) fn serialized(&self) -> String {
        self.conditions()
            .map(|(name, query)| {
                if name.is_empty() {
                    return query.to_owned();
                }
                let name = serialize_components(&[Component::Token(Token::Ident(name.to_owned()))]);
                if query.is_empty() {
                    name
                } else {
                    format!("{name} {query}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(in crate::css) fn needs_size(&self) -> bool {
        self.0
            .iter()
            .any(|item| !item.query.condition.eligible(ContainerType::Normal, false))
    }

    pub(in crate::css) fn matches(
        &self,
        cascade: &Cascade,
        document: &Document,
        node: NodeId,
        pseudo: bool,
    ) -> bool {
        let styles = cascade.query_styles.borrow();
        self.0.iter().any(|item| {
            // Each comma-separated condition selects its own nearest eligible
            // ancestor. A failed match never retries a more distant ancestor.
            let test = &item.query.condition;
            for ancestor in pseudo
                .then_some(node)
                .into_iter()
                .chain(ancestors(document, node))
            {
                let Some(style) = styles.get(&ancestor) else {
                    continue;
                };
                if item
                    .name
                    .as_ref()
                    .is_some_and(|name| !style.names.contains(name))
                    || !test.eligible(style.kind, style.vertical)
                {
                    continue;
                }
                let size = if let Some(layout) = cascade.containers.get(&ancestor) {
                    layout.size
                } else if test.eligible(ContainerType::Normal, style.vertical) {
                    Viewport::default()
                } else {
                    return false;
                };
                let context = Context {
                    size,
                    units: style.units,
                    dark: prefers_dark(),
                    container: Some(Container {
                        style,
                        document,
                        node: ancestor,
                        cascade,
                        vertical: style.vertical,
                    }),
                };
                return test.evaluate(&context) == Some(true);
            }
            false
        })
    }
}

impl Condition {
    fn eligible(&self, kind: ContainerType, vertical: bool) -> bool {
        match self {
            Self::Not(inner) => inner.eligible(kind, vertical),
            Self::Group { terms, .. } => terms.iter().all(|term| term.eligible(kind, vertical)),
            Self::Feature(feature, _) | Self::DeferredSize(feature, _) => {
                kind == ContainerType::Size
                    || kind == ContainerType::InlineSize
                        && match feature {
                            Feature::InlineSize => true,
                            Feature::Width => !vertical,
                            Feature::Height => vertical,
                            _ => false,
                        }
            }
            Self::Orientation(_) => kind == ContainerType::Size,
            _ => true,
        }
    }
}

fn tokens(values: &[Component]) -> Vec<&Component> {
    values.iter().filter(|v| !whitespace(v)).collect()
}

pub(super) fn deferred_size(values: &[Component]) -> Option<Query> {
    fn dynamic(value: &Component) -> bool {
        match value {
            Component::Function { name, arguments } => {
                matches!(
                    name.to_ascii_lowercase().as_str(),
                    "var" | "env" | "sibling-index" | "sibling-count" | "attr"
                ) || arguments.iter().any(dynamic)
            }
            Component::Block { values, .. } => values.iter().any(dynamic),
            _ => false,
        }
    }
    if !values.iter().any(dynamic) {
        return None;
    }
    let feature = values.iter().find_map(|value| {
        let name = ident(value)?;
        let base = name
            .strip_prefix("min-")
            .or_else(|| name.strip_prefix("max-"))
            .unwrap_or(&name);
        Feature::parse(base, Domain::Container)
    })?;
    Some(Query {
        condition: Condition::DeferredSize(feature, values.to_vec()),
        text: serialize_components(values).trim().to_owned(),
    })
}

pub(super) fn evaluate_size(values: &[Component], context: &Context<'_>) -> Option<bool> {
    let c = context.container.as_ref()?;
    let resolved = c.style.resolve(c.document, c.node, values)?;
    parse_feature(&tokens(&resolved), Domain::Container)?
        .condition
        .evaluate(context)
}

pub(super) fn style_condition(values: &[Component]) -> Option<Query> {
    style_feature(values).or_else(|| parse_condition(&tokens(values), true, Domain::Style))
}

#[derive(Debug)]
pub(super) enum StyleTest {
    Custom(String, Option<Vec<Component>>),
    Range {
        first: Component,
        rest: Vec<(Comparison, Component)>,
    },
}

pub(super) fn style_feature(values: &[Component]) -> Option<Query> {
    let parts = tokens(values);
    if let [key @ Component::Token(Token::Ident(name)), tail @ ..] = parts.as_slice()
        && name.starts_with("--")
        && name.len() > 2
    {
        let mut text = serialize_components(std::slice::from_ref(*key));
        if tail.is_empty() {
            return Some(Query {
                condition: Condition::Style(StyleTest::Custom(name.clone(), None)),
                text,
            });
        }
        if matches!(tail[0], Component::Token(Token::Colon)) {
            let colon = values
                .iter()
                .position(|v| matches!(v, Component::Token(Token::Colon)))?;
            let value = &values[colon + 1..];
            text.push_str(": ");
            text.push_str(serialize_components(value).trim());
            return Some(Query {
                condition: Condition::Style(StyleTest::Custom(name.clone(), Some(value.to_vec()))),
                text,
            });
        }
    }
    let (first, mut tail) = parts.split_first()?;
    let mut text = serialize_components(std::slice::from_ref(*first));
    let mut rest = Vec::new();
    while !tail.is_empty() {
        let (operator, symbol, n) = Comparison::parse(tail)?;
        let (second, after) = tail[n..].split_first()?;
        if let Some((previous, _)) = rest.last()
            && !matches!(
                (previous, operator),
                (
                    Comparison::Less | Comparison::AtMost,
                    Comparison::Less | Comparison::AtMost
                ) | (
                    Comparison::Greater | Comparison::AtLeast,
                    Comparison::Greater | Comparison::AtLeast
                )
            )
        {
            return None;
        }
        if rest.len() >= 2 {
            return None;
        }
        text.push_str(&format!(
            " {symbol} {}",
            serialize_components(std::slice::from_ref(*second))
        ));
        rest.push((operator, (*second).clone()));
        tail = after;
    }
    if rest.is_empty() {
        return None;
    }
    Some(Query {
        condition: Condition::Style(StyleTest::Range {
            first: (*first).clone(),
            rest,
        }),
        text,
    })
}

impl StyleTest {
    pub(super) fn matches(&self, c: &Container<'_>, units: Units) -> Option<bool> {
        match self {
            Self::Custom(name, expected) => Some(c.style.matches_custom(
                c.cascade,
                c.document,
                c.node,
                name,
                expected.as_deref(),
            )),
            Self::Range { first, rest } => {
                let number = |part: &Component| {
                    let values = match part {
                        Component::Token(Token::Ident(name)) if name.starts_with("--") => {
                            c.style.custom_value(name)?
                        }
                        _ => std::slice::from_ref(part),
                    };
                    let resolved = c.style.resolve(c.document, c.node, values)?;
                    let [value] = tokens(&resolved)[..] else {
                        return None;
                    };
                    if let Component::Token(Token::Dimension(number, unit)) = value {
                        match unit.to_ascii_lowercase().as_str() {
                            "s" => return Some(("time", number.value)),
                            "ms" => return Some(("time", number.value / 1000.0)),
                            _ => (),
                        }
                    }
                    match numeric(value, units)? {
                        Numeric::Measure(length) if length.percent == 0.0 => {
                            Some(("length", length.pixels))
                        }
                        Numeric::Scalar(n) => Some(("number", n)),
                        Numeric::Angle(n) => Some(("angle", n)),
                        Numeric::Resolution(n) => Some(("resolution", n)),
                        Numeric::Percentage(n) => Some(("percentage", n)),
                        _ => None,
                    }
                };
                let (mut kind, mut left) = number(first)?;
                for (operator, right) in rest {
                    let (other, n) = number(right)?;
                    if other != kind
                        && !(kind == "number" && left == 0.0 && other == "length")
                        && !(other == "number" && n == 0.0 && kind == "length")
                    {
                        return None;
                    }
                    if !operator.compare(left, n) {
                        return Some(false);
                    }
                    left = n;
                    kind = other;
                }
                Some(true)
            }
        }
    }
}
