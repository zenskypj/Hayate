use super::{Component, Token, ident, non_space, number, values::angle};

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) enum ColorFilter {
    Brightness(f64),
    Invert(f64),
    HueRotate(f64),
}

pub(super) fn parse(values: &[&Component]) -> Option<Vec<ColorFilter>> {
    if matches!(values, [single] if ident(single).is_some_and(|value| value.eq_ignore_ascii_case("none")))
    {
        return Some(Vec::new());
    }
    if values.is_empty() || values.len() > 16 {
        return None;
    }
    values
        .iter()
        .map(|value| {
            let Component::Function { name, arguments } = value else {
                return None;
            };
            let args = non_space(arguments);
            let amount = || {
                match args.as_slice() {
                    [] => Some(1.0),
                    [Component::Token(Token::Percentage(value))] => Some(value.value / 100.0),
                    [value] => number(value),
                    _ => None,
                }
                .filter(|number| number.is_finite() && *number >= 0.0)
            };
            match name.to_ascii_lowercase().as_str() {
                "brightness" => Some(ColorFilter::Brightness(amount()?)),
                "invert" => Some(ColorFilter::Invert(amount()?.min(1.0))),
                "hue-rotate" => Some(ColorFilter::HueRotate(match args.as_slice() {
                    [] => 0.0,
                    [value] => {
                        if number(value) == Some(0.0) {
                            0.0
                        } else {
                            angle(value)?.to_radians()
                        }
                    }
                    _ => return None,
                })),
                _ => None,
            }
        })
        .collect()
}

impl ColorFilter {
    fn identity(self) -> Self {
        match self {
            Self::Brightness(_) => Self::Brightness(1.0),
            Self::Invert(_) => Self::Invert(0.0),
            Self::HueRotate(_) => Self::HueRotate(0.0),
        }
    }

    pub(super) fn css(self) -> String {
        match self {
            Self::Brightness(amount) => format!("brightness({amount})"),
            Self::Invert(amount) => format!("invert({amount})"),
            Self::HueRotate(radians) => format!("hue-rotate({}deg)", radians.to_degrees()),
        }
    }

    /// A matrix for premultiplied RGB. The fourth column is multiplied by alpha.
    pub(crate) fn matrix(self) -> [[f64; 4]; 3] {
        match self {
            Self::Brightness(amount) => [
                [amount, 0.0, 0.0, 0.0],
                [0.0, amount, 0.0, 0.0],
                [0.0, 0.0, amount, 0.0],
            ],
            Self::Invert(amount) => {
                let slope = 1.0 - 2.0 * amount;
                [
                    [slope, 0.0, 0.0, amount],
                    [0.0, slope, 0.0, amount],
                    [0.0, 0.0, slope, amount],
                ]
            }
            Self::HueRotate(radians) => {
                let (sin, cos) = radians.sin_cos();
                [
                    [
                        0.213 + 0.787 * cos - 0.213 * sin,
                        0.715 - 0.715 * cos - 0.715 * sin,
                        0.072 - 0.072 * cos + 0.928 * sin,
                        0.0,
                    ],
                    [
                        0.213 - 0.213 * cos + 0.143 * sin,
                        0.715 + 0.285 * cos + 0.140 * sin,
                        0.072 - 0.072 * cos - 0.283 * sin,
                        0.0,
                    ],
                    [
                        0.213 - 0.213 * cos - 0.787 * sin,
                        0.715 - 0.715 * cos + 0.715 * sin,
                        0.072 + 0.928 * cos + 0.072 * sin,
                        0.0,
                    ],
                ]
            }
        }
    }
}

pub(super) fn interpolate(
    start: &[ColorFilter],
    end: &[ColorFilter],
    position: f64,
) -> Vec<ColorFilter> {
    use ColorFilter::*;
    let scalar = |a, b| a + (b - a) * position;
    (0..start.len().max(end.len()))
        .map(|index| {
            let a = start.get(index).copied();
            let b = end.get(index).copied();
            match (
                a.or_else(|| b.map(ColorFilter::identity))?,
                b.or_else(|| a.map(ColorFilter::identity))?,
            ) {
                (Brightness(a), Brightness(b)) => Some(Brightness(scalar(a, b))),
                (Invert(a), Invert(b)) => Some(Invert(scalar(a, b))),
                (HueRotate(a), HueRotate(b)) => Some(HueRotate(scalar(a, b))),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_else(|| if position < 0.5 { start } else { end }.to_vec())
}
