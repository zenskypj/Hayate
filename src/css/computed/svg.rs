//! Presentation properties that only affect SVG content. Their computed
//! text is handed to the SVG rasterizer as attributes.
use super::{Component, Token, Units, ident, non_space, serialized, values::specified_opacity};

/// The properties kept as text, and whether they inherit.
pub(super) fn inherited(name: &str) -> Option<bool> {
    Some(match name {
        "stroke-width" | "stroke-dasharray" | "stroke-dashoffset" | "stroke-miterlimit"
        | "stroke-opacity" | "fill-opacity" | "marker-start" | "marker-mid" | "marker-end" => true,
        "stop-color" | "stop-opacity" | "flood-opacity" => false,
        _ => return None,
    })
}

fn number(value: &Component) -> Option<f64> {
    match value {
        Component::Token(Token::Number(number)) => Some(number.value),
        _ => None,
    }
}

/// A length or an SVG number, which counts user units.
fn extent(value: &Component, units: Option<Units>) -> Option<String> {
    if let Some(number) = number(value) {
        return Some(serialized::css_px(number));
    }
    let length = super::length(value, units.unwrap_or_else(super::validation_units))?;
    Some(match units {
        Some(_) => serialized::length(length),
        None => super::math_serialization::raw(value),
    })
}

/// The computed value, or the specified one without `units`.
pub(super) fn value(name: &str, input: &[Component], units: Option<Units>) -> Option<String> {
    let values = non_space(input);
    let word = |value: &Component| ident(value).map(str::to_ascii_lowercase);
    if name == "stroke-dasharray" {
        if let [only] = values.as_slice()
            && word(only).as_deref() == Some("none")
        {
            return Some("none".into());
        }
        let lengths = values
            .iter()
            .filter(|value| !matches!(value, Component::Token(Token::Comma)))
            .map(|value| extent(value, units).filter(|text| !text.starts_with('-')))
            .collect::<Option<Vec<_>>>()?;
        return (!lengths.is_empty()).then(|| lengths.join(", "));
    }
    let [value] = values.as_slice() else {
        return None;
    };
    match name {
        "stroke-width" => extent(value, units).filter(|text| !text.starts_with('-')),
        "stroke-dashoffset" => extent(value, units),
        "stroke-miterlimit" => number(value)
            .filter(|limit| *limit >= 0.0)
            .map(serialized::number),
        "stop-color" => Some(match word(value).as_deref() {
            Some("currentcolor") => "currentcolor".into(),
            _ => serialized::color(super::color(value, super::Color::BLACK)?),
        }),
        "marker-start" | "marker-mid" | "marker-end" => {
            if word(value).as_deref() == Some("none") {
                Some("none".into())
            } else {
                reference(value)
            }
        }
        _ => {
            let text = specified_opacity(input)?;
            match (units, text.parse::<f64>()) {
                (Some(_), Ok(opacity)) => Some(serialized::number(opacity.clamp(0.0, 1.0))),
                _ => Some(text),
            }
        }
    }
}

/// `url(#name)`, the only kind of paint server or marker reference that the
/// rasterizer can follow.
pub(super) fn reference(value: &Component) -> Option<String> {
    let target = match value {
        Component::Token(Token::Url(target)) => target,
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("url") => {
            match non_space(arguments).as_slice() {
                [Component::Token(Token::String(target))] => target,
                _ => return None,
            }
        }
        _ => return None,
    };
    let name = target.strip_prefix('#')?;
    (!name.is_empty() && !name.contains(['(', ')', '"', '\'', '\\', ' ']))
        .then(|| format!("url(#{name})"))
}

/// Marks a declared transform-origin. Its initial value is the center of an
/// HTML box but the origin of the coordinates of SVG content.
pub(super) const ORIGIN: &str = "-hayate-origin";

/// Properties of the style that the rasterizer takes as attributes.
pub(crate) const ATTRIBUTES: [&str; 20] = [
    "fill",
    "stroke",
    "stroke-width",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "paint-order",
    "marker-start",
    "marker-mid",
    "marker-end",
    "stop-color",
    "stop-opacity",
    "flood-opacity",
    "vector-effect",
];

impl super::ComputedStyle {
    /// The value of one of `ATTRIBUTES` when a style sheet set it here or
    /// on an ancestor.
    pub(crate) fn svg_attribute(&self, name: &str) -> Option<String> {
        if let Some(text) = self.typography.get(name) {
            return Some(text.to_owned());
        }
        let super::Color(red, green, blue, alpha) = match name {
            "fill" => self.svg_fill?,
            "stroke" => self.svg_stroke?,
            _ => return None,
        };
        Some(if alpha == 0 {
            "none".into()
        } else {
            format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
        })
    }

    /// Whether every one of `ATTRIBUTES` is known to have the same value,
    /// as in most elements that only inherit them.
    pub(crate) fn same_svg_attributes(&self, other: &Self) -> bool {
        self.typography.shares(&other.typography)
            && self.svg_fill == other.svg_fill
            && self.svg_stroke == other.svg_stroke
    }

    /// The declared origin of transforms, or the start of the coordinates.
    pub(crate) fn svg_origin(&self) -> [super::Length; 2] {
        if self.typography.get(ORIGIN).is_some() {
            self.transform_origin
        } else {
            [super::Length::ZERO; 2]
        }
    }

    pub(crate) fn svg_text(&self, name: &str) -> Option<&str> {
        self.typography.get(name)
    }
}
