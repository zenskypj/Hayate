//! List markers, including anonymous counter styles from symbols().
use super::{
    Component, ListStylePosition, ListStyleType, Token, ident, math_serialization::raw, non_space,
};
use crate::css::syntax;

fn symbols(input: &[Component]) -> Option<(&str, Vec<&str>)> {
    let values = non_space(input);
    let (system, values) = if let Some(s) = values.first().and_then(|v| ident(v)) {
        let system = ["cyclic", "numeric", "alphabetic", "symbolic", "fixed"]
            .into_iter()
            .find(|v| s.eq_ignore_ascii_case(v))?;
        (system, &values[1..])
    } else {
        ("symbolic", values.as_slice())
    };
    if values.is_empty() || values.len() < 2 && matches!(system, "numeric" | "alphabetic") {
        return None;
    }
    let symbols = values
        .iter()
        .map(|v| {
            if let Component::Token(Token::String(s)) = v {
                Some(s.as_str())
            } else {
                None
            }
        })
        .collect::<Option<Vec<_>>>()?;
    Some((system, symbols))
}

pub(super) fn kind(v: &Component) -> Option<String> {
    if let Some(k) = ListStyleType::parse(v) {
        return Some(k.as_css().into());
    }
    match v {
        Component::Token(Token::String(_)) => Some(raw(v)),
        Component::Token(Token::Ident(word))
            if !matches!(
                word.to_ascii_lowercase().as_str(),
                "default" | "initial" | "inherit" | "revert" | "revert-layer" | "unset"
            ) =>
        {
            Some(raw(v))
        }
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("symbols") => {
            let (system, items) = symbols(arguments)?;
            let mut parts = Vec::new();
            if system != "symbolic" {
                parts.push(system.to_owned())
            }
            parts.extend(
                items
                    .into_iter()
                    .map(|s| raw(&Component::Token(Token::String(s.to_owned())))),
            );
            Some(format!("symbols({})", parts.join(" ")))
        }
        _ => None,
    }
}

pub(super) fn image(v: &Component) -> Option<String> {
    if super::paint_image::source(v).is_some() {
        return Some(raw(v));
    }
    let Component::Function { name, arguments } = v else {
        return None;
    };
    if name.eq_ignore_ascii_case("radial-gradient") {
        let mut groups = arguments
            .split(|v| matches!(v, Component::Token(Token::Comma)))
            .peekable();
        if let [v] = non_space(groups.peek()?).as_slice()
            && ident(v)
                .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "circle" | "ellipse"))
        {
            groups.next();
        }
        let mut count = 0;
        for group in groups {
            let values = non_space(group);
            let (color, offsets) = values.split_first()?;
            super::values::color(color, super::Color::BLACK)?;
            if offsets.len() > 2 {
                return None;
            }
            for offset in offsets {
                super::length(offset, super::validation_units())?;
            }
            count += 1;
        }
        if count < 2 {
            return None;
        }
    } else if super::values::linear_gradient(v, super::Color::BLACK).is_none() {
        return None;
    }
    let stops = arguments
        .split(|v| matches!(v, Component::Token(Token::Comma)))
        .map(|group| {
            non_space(group)
                .into_iter()
                .map(|v| super::specified_color(v).unwrap_or_else(|| raw(v)))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>();
    Some(format!(
        "{}({})",
        name.to_ascii_lowercase(),
        stops.join(", ")
    ))
}

pub(super) fn expand(values: &[&Component]) -> Option<Vec<Vec<Component>>> {
    let mut slots = [None, None, None];
    let mut none = 0;
    for &v in values {
        let slot = if ident(v).is_some_and(|s| s.eq_ignore_ascii_case("none")) {
            none += 1;
            continue;
        } else if slots[0].is_none() && ListStylePosition::parse(v).is_some() {
            0
        } else if image(v).is_some() {
            1
        } else {
            kind(v)?;
            2
        };
        if slots[slot].replace(v).is_some() {
            return None;
        }
    }
    if none > slots[1..].iter().filter(|s| s.is_none()).count() {
        return None;
    }
    let defaults = ["outside", "none", if none > 0 { "none" } else { "disc" }];
    Some(
        slots
            .into_iter()
            .zip(defaults)
            .map(|(v, d)| v.map_or_else(|| syntax::group(d), |v| vec![v.clone()]))
            .collect(),
    )
}

impl super::ComputedStyle {
    pub(crate) fn custom_marker(&self, ordinal: i64) -> Option<String> {
        let text = self.typography.get("list-style-type")?;
        let tokens = syntax::group(text);
        let (system, symbols) = match tokens.as_slice() {
            [Component::Token(Token::String(s))] => return Some(s.clone()),
            [Component::Function { arguments, .. }] => symbols(arguments)?,
            _ if text == "lower-greek" => (
                "alphabetic",
                vec![
                    "α", "β", "γ", "δ", "ε", "ζ", "η", "θ", "ι", "κ", "λ", "μ", "ν", "ξ", "ο", "π",
                    "ρ", "σ", "τ", "υ", "φ", "χ", "ψ", "ω",
                ],
            ),
            _ => return None,
        };
        let radix = symbols.len() as i64;
        let mut n = ordinal;
        match system {
            "cyclic" => Some(symbols[((n.rem_euclid(radix) + radix - 1) % radix) as usize].into()),
            "fixed" if (1..=radix).contains(&n) => Some(symbols[n as usize - 1].into()),
            "symbolic" if n > 0 => {
                let times = ((n - 1) / radix + 1) as usize;
                let mark = symbols[((n - 1) % radix) as usize];
                (times <= 4096 && times.saturating_mul(mark.len()) <= 65536)
                    .then(|| mark.repeat(times))
            }
            "alphabetic" | "numeric" if n > 0 || n == 0 && system == "numeric" => {
                let mut parts = Vec::new();
                loop {
                    if system == "alphabetic" {
                        n -= 1
                    }
                    parts.push(symbols[(n % radix) as usize]);
                    n /= radix;
                    if n == 0 {
                        break;
                    }
                }
                parts.reverse();
                let mut result = parts.concat();
                if text == "lower-greek" {
                    result.push('.')
                }
                Some(result)
            }
            _ => None,
        }
    }
}
