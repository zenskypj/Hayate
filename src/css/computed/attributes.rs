//! `attr()` in any property, CSS Values 5.
use super::{Component, Token, Units, ident, non_space, registration::Registration};
use crate::{css::syntax, html::Node};

pub(super) fn used_in(values: &[Component]) -> bool {
    values.iter().any(|value| match value {
        Component::Function { name, arguments } => {
            name.eq_ignore_ascii_case("attr") || used_in(arguments)
        }
        Component::Block { values, .. } => used_in(values),
        _ => false,
    })
}

enum Kind {
    Text,
    Number(Option<String>),
    Syntax(Registration),
}

fn parts(arguments: &[Component]) -> Option<(&str, Kind, Option<&[Component]>)> {
    let mut halves = arguments.splitn(2, |v| matches!(v, Component::Token(Token::Comma)));
    let head = non_space(halves.next()?);
    let (name, kind) = match head.as_slice() {
        [name] => (name, Kind::Text),
        [
            name,
            Component::Function {
                name: kind,
                arguments,
            },
        ] if kind.eq_ignore_ascii_case("type") => {
            let syntax = match non_space(arguments).as_slice() {
                [Component::Token(Token::String(text))] => text.clone(),
                _ => super::super::serialize_components(arguments),
            };
            let kind = Registration::from_script("--attr".into(), syntax, false, None)?;
            (name, Kind::Syntax(kind))
        }
        [name, Component::Token(Token::Delim('%'))] => (name, Kind::Number(Some("%".into()))),
        [name, unit] => (
            name,
            match ident(unit)?.to_ascii_lowercase().as_str() {
                "raw-string" | "string" => Kind::Text,
                "number" => Kind::Number(None),
                unit => Kind::Number(Some(unit.to_owned())),
            },
        ),
        _ => return None,
    };
    Some((ident(name)?, kind, halves.next()))
}

/// Whether the arguments of an `attr()` follow its grammar.
pub(super) fn valid(arguments: &[Component]) -> bool {
    parts(arguments).is_some()
}

/// Replaces each `attr()`. `None` makes the declaration invalid.
pub(super) fn substitute(
    values: &[Component],
    element: &Node,
    units: Units,
    depth: usize,
) -> Option<Vec<Component>> {
    if depth > 32 {
        return None;
    }
    let mut result = Vec::with_capacity(values.len());
    for value in values {
        match value {
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("attr") => {
                let (name, kind, fallback) = parts(arguments)?;
                let text = element.attribute(name);
                let found = match &kind {
                    Kind::Text => {
                        text.map(|text| vec![Component::Token(Token::String(text.into()))])
                    }
                    Kind::Number(unit) => text
                        .map(str::trim)
                        .filter(|text| text.parse::<f64>().is_ok_and(f64::is_finite))
                        .map(|text| {
                            syntax::group(&format!("{text}{}", unit.as_deref().unwrap_or("")))
                        }),
                    Kind::Syntax(kind) => text.and_then(|text| {
                        let values = syntax::group(text);
                        // The attribute must not smuggle in other references.
                        (!used_in(&values) && !super::contains_var(&values)).then_some(())?;
                        kind.computed(&values, units, super::Color::BLACK, false)
                            .map(|_| values)
                    }),
                };
                match (found, fallback) {
                    (Some(found), _) => result.extend(found),
                    (None, Some(fallback)) => {
                        result.extend(substitute(fallback, element, units, depth + 1)?);
                    }
                    (None, None) if matches!(kind, Kind::Text) => {
                        result.push(Component::Token(Token::String(String::new())));
                    }
                    (None, None) => return None,
                }
            }
            Component::Function { name, arguments } => result.push(Component::Function {
                name: name.clone(),
                arguments: substitute(arguments, element, units, depth + 1)?,
            }),
            Component::Block { open, values } => result.push(Component::Block {
                open: *open,
                values: substitute(values, element, units, depth + 1)?,
            }),
            other => result.push(other.clone()),
        }
    }
    Some(result)
}
