//! Flex shorthand parsing shared by style computation and CSSOM.
//! A basis can come before or after the adjacent grow/shrink factors.
use super::{
    Component, FlexDirection, FlexWrap, Numeric, Size, Token, Units, flex_flow, ident,
    intrinsic_size, math_serialization, non_negative_size, non_space, numeric,
};
use crate::css::syntax;

pub(super) fn factor(value: &Component, units: Units) -> Option<f64> {
    if !matches!(
        value,
        Component::Token(Token::Number(_)) | Component::Function { .. }
    ) {
        return None;
    }
    let Numeric::Scalar(n) = numeric(value, units)? else {
        return None;
    };
    if n.is_finite() && (n >= 0.0 || matches!(value, Component::Function { .. })) {
        Some(n.max(0.0))
    } else {
        None
    }
}

pub(super) fn basis(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|name| name.eq_ignore_ascii_case("content")) {
        return Some(Size::Content);
    }
    intrinsic_size(value, units).or_else(|| non_negative_size(value, units))
}

struct Parts<'a> {
    values: (f64, f64, Size),
    input: [Option<&'a Component>; 3],
}

fn parse<'a>(values: &[&'a Component], units: Units) -> Option<Parts<'a>> {
    let (&first, rest) = values.split_first()?;
    if rest.is_empty() && ident(first).is_some_and(|s| s.eq_ignore_ascii_case("none")) {
        return Some(Parts {
            values: (0.0, 0.0, Size::Auto),
            input: [None; 3],
        });
    }
    let (grow, shrink, base) = if factor(first, units).is_some() {
        match rest {
            [] => (Some(first), None, None),
            [second] if factor(second, units).is_some() => (Some(first), Some(*second), None),
            [base] => (Some(first), None, Some(*base)),
            [second, base] => (Some(first), Some(*second), Some(*base)),
            _ => return None,
        }
    } else {
        match rest {
            [] => (None, None, Some(first)),
            [grow] => (Some(*grow), None, Some(first)),
            [grow, shrink] => (Some(*grow), Some(*shrink), Some(first)),
            _ => return None,
        }
    };
    let values = (
        grow.map_or(Some(1.0), |value| factor(value, units))?,
        shrink.map_or(Some(1.0), |value| factor(value, units))?,
        base.map_or(Some(Size::ZeroPercent), |value| basis(value, units))?,
    );
    Some(Parts {
        values,
        input: [grow, shrink, base],
    })
}

pub(super) fn computed(values: &[&Component], units: Units) -> Option<(f64, f64, Size)> {
    Some(parse(values, units)?.values)
}

pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let values = non_space(input);
    if let [one] = values.as_slice()
        && ident(one).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "initial" | "inherit" | "revert" | "revert-layer" | "unset"
            )
        })
    {
        return Some(vec![input.to_vec(); if name == "flex" { 3 } else { 2 }]);
    }
    if name == "flex-flow" {
        let (direction, wrap) = flex_flow(&values)?;
        return Some(vec![
            vec![Component::Token(Token::Ident(direction.as_css().into()))],
            vec![Component::Token(Token::Ident(wrap.as_css().into()))],
        ]);
    }
    let parts = parse(&values, super::validation_units())?;
    let defaults = if parts.values == (0.0, 0.0, Size::Auto) {
        ["0", "0", "auto"]
    } else {
        ["1", "1", "0%"]
    };
    Some(
        parts
            .input
            .into_iter()
            .zip(defaults)
            .map(|(part, default)| {
                part.map_or_else(|| syntax::group(default), |part| vec![part.clone()])
            })
            .collect(),
    )
}

pub(in crate::css) fn flow_text(direction: &str, wrap: &str) -> String {
    if wrap == FlexWrap::NoWrap.as_css() {
        direction.to_owned()
    } else if direction == FlexDirection::Row.as_css() {
        wrap.to_owned()
    } else {
        format!("{direction} {wrap}")
    }
}

pub(in crate::css) fn specified(input: &[Component]) -> Option<String> {
    match non_space(input).as_slice() {
        [Component::Token(Token::Ident(word))] => Some(word.to_ascii_lowercase()),
        [part @ Component::Function { name, .. }]
            if !matches!(name.to_ascii_lowercase().as_str(), "var" | "env" | "attr") =>
        {
            Some(math_serialization::math(part))
        }
        _ => None,
    }
}
