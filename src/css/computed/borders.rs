//! Border shorthands retain tokens for later unit resolution. The two axes
//! of a corner radius are compressed independently when rebuilding cssText.
use super::{
    Component, Token, Units, decorations::specified_length, ident, math_serialization as math,
    non_space,
};
use crate::css::syntax;

pub(in crate::css) const IMAGE: &[&str] = &[
    "border-image-source",
    "border-image-slice",
    "border-image-width",
    "border-image-outset",
    "border-image-repeat",
];
const INITIAL: [&str; 5] = ["none", "100%", "1", "0", "stretch"];

fn compact(mut v: Vec<String>) -> String {
    if v.len() == 4 && v[1] == v[3] {
        v.pop();
    }
    if v.len() == 3 && v[0] == v[2] {
        v.pop();
    }
    if v.len() == 2 && v[0] == v[1] {
        v.pop();
    }
    v.join(" ")
}

fn join(parts: &[&Component]) -> Vec<Component> {
    let mut out = Vec::new();
    for part in parts {
        if !out.is_empty() {
            out.push(Component::Token(Token::Whitespace))
        }
        out.push((*part).clone());
    }
    out
}

pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let values = non_space(input);
    if matches!(values.as_slice(),[v] if ident(v).is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(),"inherit"|"initial"|"unset"|"revert"|"revert-layer")))
    {
        return Some(vec![input.to_vec(); crate::css::cssom::group(name).len()]);
    }
    if name == "border-radius" {
        let mut axes = values.split(|v| matches!(v, Component::Token(Token::Delim('/'))));
        fn four<'a>(parts: &[&'a Component]) -> Option<[&'a Component; 4]> {
            match parts {
                [a] => Some([*a; 4]),
                [a, b] => Some([*a, *b, *a, *b]),
                [a, b, c] => Some([*a, *b, *c, *b]),
                [a, b, c, d] => Some([*a, *b, *c, *d]),
                _ => None,
            }
        }
        let x = four(axes.next()?)?;
        let y = if let Some(part) = axes.next() {
            four(part)?
        } else {
            x
        };
        return Some(
            (0..4)
                .map(|i| {
                    if x[i] == y[i] {
                        vec![x[i].clone()]
                    } else {
                        join(&[x[i], y[i]])
                    }
                })
                .collect(),
        );
    }
    if name == "border-image" {
        return image_parts(&values);
    }
    let mut out = ["medium", "none", "currentcolor"].map(syntax::group);
    for v in values {
        let i = if super::border_width(v, super::validation_units()).is_some() {
            0
        } else if super::BorderStyle::parse(v).is_some() {
            1
        } else if super::border_color(v, super::Color::BLACK).is_some() {
            2
        } else {
            return None;
        };
        out[i] = vec![v.clone()];
    }
    if name == "border" {
        let mut all = Vec::with_capacity(17);
        for _ in 0..4 {
            all.extend(out.clone());
        }
        all.extend(INITIAL.map(syntax::group));
        return Some(all);
    }
    Some(Vec::from(out))
}

pub(in crate::css) fn compose(name: &str, values: &[String]) -> Option<String> {
    if name == "border-radius" {
        let mut x = Vec::new();
        let mut y = Vec::new();
        for value in values {
            let tokens = syntax::group(value);
            let parts = non_space(&tokens);
            x.push(specified_length(parts.first()?));
            y.push(specified_length(parts.last()?));
        }
        let x = compact(x);
        let y = compact(y);
        return Some(if x == y { x } else { format!("{x} / {y}") });
    }
    if name == "border-image" {
        let mut out = Vec::new();
        if values[0] != "none" {
            out.push(values[0].as_str());
        }
        if values[1..4] != INITIAL[1..4] {
            out.push(&values[1]);
            if values[2] != "1" || values[3] != "0" {
                out.push("/");
            }
            if values[2] != "1" {
                out.push(&values[2]);
            }
            if values[3] != "0" {
                out.extend(["/", &values[3]]);
            }
        }
        if values[4] != "stretch" {
            out.push(&values[4]);
        }
        return Some(if out.is_empty() {
            "none".into()
        } else {
            out.join(" ")
        });
    }
    if name == "border"
        && (values[12..] != INITIAL || values[..12].chunks(3).any(|side| side != &values[..3]))
    {
        return None;
    }
    Some(super::decorations::compose("column-rule", &values[..3]))
}

fn repeat(v: &Component) -> bool {
    ident(v).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "stretch" | "repeat" | "round" | "space"
        )
    })
}

fn source(v: &Component) -> bool {
    super::paint_image::source(v).is_some()
        || super::gradient::parse(v, super::Color::BLACK, super::validation_units()).is_some()
}

fn image_parts(values: &[&Component]) -> Option<Vec<Vec<Component>>> {
    if values.is_empty() {
        return None;
    }
    let mut out = INITIAL.map(syntax::group);
    let mut seen = [false; 5];
    let mut rest = values;
    while let Some(&v) = rest.first() {
        let (slot, n) = if source(v) {
            (0, 1)
        } else if repeat(v) {
            (4, rest.iter().take_while(|v| repeat(v)).count())
        } else {
            (
                1,
                rest.iter().take_while(|v| !source(v) && !repeat(v)).count(),
            )
        };
        if std::mem::replace(&mut seen[slot], true) {
            return None;
        }
        let chunk = &rest[..n];
        rest = &rest[n..];
        if slot == 1 {
            let parts: Vec<_> = chunk
                .split(|v| matches!(v, Component::Token(Token::Delim('/'))))
                .collect();
            if parts.len() > 3 {
                return None;
            }
            for (i, part) in parts.iter().enumerate() {
                if i == 1 && part.is_empty() && parts.len() == 3 {
                    continue;
                }
                out[1 + i] = join(part);
                value(IMAGE[1 + i], &out[1 + i], None)?;
            }
        } else {
            out[slot] = join(chunk);
            value(IMAGE[slot], &out[slot], None)?;
        }
    }
    Some(Vec::from(out))
}

pub(super) fn value(name: &str, input: &[Component], units: Option<Units>) -> Option<String> {
    let values = non_space(input);
    if name == "border-image-source" {
        let [v] = values.as_slice() else { return None };
        return source(v).then(|| math::raw(v));
    }
    if name == "border-image-repeat" {
        if !(1..=2).contains(&values.len()) || !values.iter().all(|v| repeat(v)) {
            return None;
        }
        return Some(compact(
            values
                .iter()
                .map(|v| ident(v).unwrap().to_ascii_lowercase())
                .collect(),
        ));
    }
    let u = units.unwrap_or_else(super::validation_units);
    let mut out = Vec::new();
    let mut fill = false;
    for (i, v) in values.iter().enumerate() {
        if let Some(word) = ident(v) {
            if name == "border-image-slice"
                && word.eq_ignore_ascii_case("fill")
                && !fill
                && (i == 0 || i + 1 == values.len())
            {
                fill = true;
                continue;
            }
            if name == "border-image-width" && word.eq_ignore_ascii_case("auto") {
                out.push("auto".into());
                continue;
            }
            return None;
        }
        let computed = match super::numeric(v, u)? {
            super::Numeric::Scalar(n) if n >= 0. || matches!(v, Component::Function { .. }) => {
                math::number(n.max(0.))
            }
            super::Numeric::Percentage(n)
                if name != "border-image-outset"
                    && (n >= 0. || matches!(v, Component::Function { .. })) =>
            {
                format!("{}%", math::number(n.max(0.) * 100.))
            }
            super::Numeric::Measure(_) if name != "border-image-slice" => {
                let length = super::non_negative_length(v, u)?;
                if name == "border-image-outset" && length.percent != 0. {
                    return None;
                }
                super::serialized::length(length)
            }
            _ => return None,
        };
        out.push(if units.is_some() {
            computed
        } else {
            math::raw(v)
        });
    }
    if !(1..=4).contains(&out.len()) {
        return None;
    }
    let mut text = compact(out);
    if fill {
        text.push_str(" fill")
    }
    Some(text)
}
