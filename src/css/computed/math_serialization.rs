//! Serialization of CSS numbers and math with unresolved components.
use super::{
    Component, Token, non_space,
    serialized::serialize_components,
    values::{Numeric, numeric, scalar_units},
};

pub(super) fn number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n.is_sign_negative() {
            "-infinity"
        } else {
            "infinity"
        }
        .into();
    }
    // Remove round-off from scaling percentages and matrix conversions.
    let n = if n.abs() < 1e7 {
        (n * 1e10).round() / 1e10
    } else {
        n
    };
    if n == 0.0 { "0".into() } else { n.to_string() }
}

pub(super) fn raw(value: &Component) -> String {
    serialize_components(std::slice::from_ref(value))
}

pub(super) fn math(value: &Component) -> String {
    if let Some(num) = numeric(value, scalar_units()) {
        let result = match num {
            Numeric::Scalar(v) => number(v),
            Numeric::Percentage(v) => format!("{}%", number(100.0 * v)),
            Numeric::Angle(v) => format!("{}deg", number(v)),
            Numeric::Resolution(v) => format!("{}dppx", number(v)),
            _ => return raw(value),
        };
        return format!("calc({result})");
    }
    if let Component::Function { name, arguments } = value
        && name.eq_ignore_ascii_case("calc")
        && let Some(result) = expression(&non_space(arguments))
    {
        return format!("calc({result})");
    }
    raw(value)
}

// Canonicalize operations involving unresolved channel keywords, tree
// functions or lengths. A numeric term precedes the symbolic terms.
fn expression(parts: &[&Component]) -> Option<String> {
    let atom = |v: &Component| match v {
        Component::Token(Token::Number(n)) => Some(number(n.value)),
        Component::Token(Token::Percentage(n)) => Some(format!("{}%", number(n.value))),
        Component::Token(Token::Dimension(n, u)) => Some(format!("{}{u}", number(n.value))),
        Component::Block { open: '(', values } => {
            Some(format!("({})", expression(&non_space(values))?))
        }
        _ => Some(raw(v)),
    };
    let numeric = |v: &Component| {
        matches!(
            v,
            Component::Token(Token::Number(_) | Token::Percentage(_) | Token::Dimension(..))
        )
    };
    let symbolic = |v: &Component| {
        matches!(
            v,
            Component::Token(Token::Ident(_)) | Component::Function { .. }
        )
    };
    let product = |v: &[&Component]| match v {
        [a] => atom(a),
        [a, Component::Token(Token::Delim('*')), b] if symbolic(a) && numeric(b) => {
            Some(format!("{} * {}", atom(b)?, atom(a)?))
        }
        [
            a,
            Component::Token(Token::Delim('/')),
            Component::Token(Token::Number(b)),
        ] if symbolic(a) && b.value != 0.0 => {
            Some(format!("{} * {}", number(1.0 / b.value), atom(a)?))
        }
        [a, Component::Token(Token::Delim(op @ ('*' | '/'))), b] => {
            Some(format!("{} {op} {}", atom(a)?, atom(b)?))
        }
        _ => None,
    };
    if let [
        a,
        Component::Token(Token::Delim(op @ ('+' | '-'))),
        Component::Token(Token::Number(b)),
    ] = parts
        && symbolic(a)
    {
        return Some(format!(
            "{} + {}",
            number(if *op == '-' { -b.value } else { b.value }),
            atom(a)?
        ));
    }
    if let Some(i) = parts
        .iter()
        .position(|v| matches!(v, Component::Token(Token::Delim('+' | '-'))))
    {
        let term = |parts: &[&Component]| {
            let value = product(parts)?;
            Some(if parts.len() > 1 {
                format!("({value})")
            } else {
                value
            })
        };
        return Some(format!(
            "{} {} {}",
            term(&parts[..i])?,
            raw(parts[i]),
            term(&parts[i + 1..])?
        ));
    }
    product(parts)
}
