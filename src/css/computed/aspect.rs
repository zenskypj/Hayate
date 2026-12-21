//! CSS Sizing 4, preferred aspect ratios. Preserve the two components
//! (including zero) for CSSOM even when they provide no usable ratio.
use super::{Component, Numeric, Token, Units, ident, math_serialization, non_space, numeric};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectRatio {
    pub auto: bool,
    pub ratio: Option<[f64; 2]>,
}

impl Default for AspectRatio {
    fn default() -> Self {
        Self {
            auto: true,
            ratio: None,
        }
    }
}

impl AspectRatio {
    pub fn preferred(self, natural: Option<f64>) -> Option<f64> {
        let specified = self.ratio.and_then(|[w, h]| {
            let ratio = w / h;
            (ratio > 0.0 && ratio.is_finite()).then_some(ratio)
        });
        if self.auto {
            natural.or(specified)
        } else {
            specified.or(natural)
        }
    }

    pub(super) fn parse(input: &[Component], units: Units) -> Option<Self> {
        let number = |part: &Component| {
            if !matches!(
                part,
                Component::Token(Token::Number(_)) | Component::Function { .. }
            ) {
                return None;
            }
            let Numeric::Scalar(n) = numeric(
                part,
                Units {
                    length_percentage: false,
                    ..units
                },
            )?
            else {
                return None;
            };
            (n >= 0.0 || matches!(part, Component::Function { .. })).then_some(n.max(0.0))
        };
        let (auto, parts) = components(input)?;
        let ratio = match parts {
            Some((a, b)) => Some([number(a)?, b.map_or(Some(1.0), number)?]),
            None => None,
        };
        Some(Self { auto, ratio })
    }

    pub(super) fn css(self) -> String {
        let Some([width, height]) = self.ratio else {
            return "auto".into();
        };
        serialize(
            self.auto,
            math_serialization::number(width),
            math_serialization::number(height),
        )
    }
}

fn components(input: &[Component]) -> Option<(bool, Option<(&Component, Option<&Component>)>)> {
    let input = non_space(input);
    let auto = |part: &Component| ident(part).is_some_and(|word| word.eq_ignore_ascii_case("auto"));
    let (auto, parts) = match input.as_slice() {
        [first, rest @ ..] if auto(first) => (true, rest),
        [rest @ .., last] if auto(last) => (true, rest),
        parts => (false, parts),
    };
    let parts = match parts {
        [] if auto => None,
        [a] => Some((*a, None)),
        [a, Component::Token(Token::Delim('/')), b] => Some((*a, Some(*b))),
        _ => return None,
    };
    Some((auto, parts))
}

fn serialize(auto: bool, width: String, height: String) -> String {
    format!("{}{width} / {height}", if auto { "auto " } else { "" })
}

pub(in crate::css) fn specified(input: &[Component]) -> Option<String> {
    let (auto, parts) = components(input)?;
    let Some((a, b)) = parts else {
        return Some("auto".into());
    };
    let number = |part: &Component| match part {
        Component::Token(Token::Number(n)) => Some(math_serialization::number(n.value)),
        Component::Function { name, .. }
            if !matches!(name.to_ascii_lowercase().as_str(), "var" | "env" | "attr") =>
        {
            Some(math_serialization::math(part))
        }
        _ => None,
    };
    Some(serialize(
        auto,
        number(a)?,
        match b {
            Some(b) => number(b)?,
            None => "1".into(),
        },
    ))
}
