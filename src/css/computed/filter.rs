use super::{
    Color, Component, Token, Units, color, ident, length, non_space, number, serialized,
    values::angle,
};

/// A shadow of glyphs, or of anything a filter covers. Lengths are pixels.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct InkShadow {
    pub offset: [f64; 2],
    pub blur: f64,
    pub color: Color,
}

impl InkShadow {
    pub(super) fn parse(values: &[&Component], current: Color, units: Units) -> Option<Self> {
        let units = Units {
            length_percentage: false,
            ..units
        };
        let mut lengths = Vec::new();
        let mut ink = None;
        let mut runs = 0;
        let mut within = false;
        for value in values {
            if let Some(size) = length(value, units).filter(|size| size.percent == 0.0) {
                runs += usize::from(!within);
                within = true;
                lengths.push(size.pixels);
            } else {
                within = false;
                if ink.replace(color(value, current)?).is_some() {
                    return None;
                }
            }
        }
        if runs != 1 || !(2..=3).contains(&lengths.len()) {
            return None;
        }
        let blur = lengths.get(2).copied().unwrap_or(0.0);
        (blur >= 0.0).then_some(Self {
            offset: [lengths[0], lengths[1]],
            blur,
            color: ink.unwrap_or(current),
        })
    }

    /// The comma-separated value of `text-shadow`.
    pub(super) fn list(
        input: &[Component],
        current: Color,
        units: Units,
    ) -> Option<Option<std::sync::Arc<Vec<Self>>>> {
        let values = non_space(input);
        if matches!(values.as_slice(), [v] if ident(v).is_some_and(|s| s.eq_ignore_ascii_case("none")))
        {
            return Some(None);
        }
        let shadows = values
            .split(|value| matches!(value, Component::Token(Token::Comma)))
            .map(|layer| Self::parse(layer, current, units))
            .collect::<Option<Vec<_>>>()?;
        (shadows.len() <= 64).then(|| Some(std::sync::Arc::new(shadows)))
    }

    pub(super) fn css(self) -> String {
        format!(
            "{} {} {} {}",
            serialized::color(self.color),
            serialized::css_px(self.offset[0]),
            serialized::css_px(self.offset[1]),
            serialized::css_px(self.blur)
        )
    }

    pub(super) fn mix(self, other: Self, at: f64) -> Self {
        let scalar = |a: f64, b: f64| a + (b - a) * at;
        let channels = |c: Color| [c.0, c.1, c.2, c.3].map(|v| f64::from(v) / 255.0);
        let [r, g, b, a] = super::gradient::mix(channels(self.color), channels(other.color), at)
            .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
        Self {
            offset: std::array::from_fn(|i| scalar(self.offset[i], other.offset[i])),
            blur: scalar(self.blur, other.blur).max(0.0),
            color: Color(r, g, b, a),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) enum ColorFilter {
    Brightness(f64),
    Invert(f64),
    HueRotate(f64),
    Contrast(f64),
    Grayscale(f64),
    Saturate(f64),
    Sepia(f64),
    Opacity(f64),
    /// Standard deviation in pixels.
    Blur(f64),
    DropShadow(InkShadow),
}

pub(super) fn parse(
    values: &[&Component],
    current: Color,
    units: Units,
) -> Option<Vec<ColorFilter>> {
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
                "contrast" => Some(ColorFilter::Contrast(amount()?)),
                "saturate" => Some(ColorFilter::Saturate(amount()?)),
                "grayscale" => Some(ColorFilter::Grayscale(amount()?.min(1.0))),
                "sepia" => Some(ColorFilter::Sepia(amount()?.min(1.0))),
                "opacity" => Some(ColorFilter::Opacity(amount()?.min(1.0))),
                "blur" => Some(ColorFilter::Blur(match args.as_slice() {
                    [] => 0.0,
                    [value] => {
                        length(
                            value,
                            Units {
                                length_percentage: false,
                                ..units
                            },
                        )
                        .filter(|size| size.percent == 0.0 && size.pixels >= 0.0)?
                        .pixels
                    }
                    _ => return None,
                })),
                "drop-shadow" => {
                    InkShadow::parse(&args, current, units).map(ColorFilter::DropShadow)
                }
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
            Self::Contrast(_) => Self::Contrast(1.0),
            Self::Saturate(_) => Self::Saturate(1.0),
            Self::Grayscale(_) => Self::Grayscale(0.0),
            Self::Sepia(_) => Self::Sepia(0.0),
            Self::Opacity(_) => Self::Opacity(1.0),
            Self::Blur(_) => Self::Blur(0.0),
            Self::DropShadow(_) => Self::DropShadow(InkShadow {
                offset: [0.0; 2],
                blur: 0.0,
                color: Color::TRANSPARENT,
            }),
        }
    }

    pub(super) fn css(self) -> String {
        match self {
            Self::Brightness(amount) => format!("brightness({amount})"),
            Self::Invert(amount) => format!("invert({amount})"),
            Self::HueRotate(radians) => format!("hue-rotate({}deg)", radians.to_degrees()),
            Self::Contrast(amount) => format!("contrast({amount})"),
            Self::Saturate(amount) => format!("saturate({amount})"),
            Self::Grayscale(amount) => format!("grayscale({amount})"),
            Self::Sepia(amount) => format!("sepia({amount})"),
            Self::Opacity(amount) => format!("opacity({amount})"),
            Self::Blur(radius) => format!("blur({})", serialized::css_px(radius)),
            Self::DropShadow(shadow) => format!("drop-shadow({})", shadow.css()),
        }
    }

    /// How far the filter moves ink past the pixels it reads.
    pub(crate) fn reach(self) -> f64 {
        match self {
            Self::Blur(radius) => radius * 3.0,
            Self::DropShadow(shadow) => {
                shadow.blur * 3.0 + shadow.offset[0].abs().max(shadow.offset[1].abs())
            }
            _ => 0.0,
        }
    }

    /// A matrix for premultiplied RGB. The fourth column is multiplied by alpha.
    pub(crate) fn matrix(self) -> [[f64; 4]; 3] {
        // Rows for a mix of a luminance or sepia matrix and the source color.
        let toward = |full: [[f64; 3]; 3], amount: f64| {
            std::array::from_fn(|row| {
                let at = |column: usize| {
                    full[row][column] * amount + f64::from(row == column) * (1.0 - amount)
                };
                [at(0), at(1), at(2), 0.0]
            })
        };
        const LUMINANCE: [[f64; 3]; 3] = [[0.2126, 0.7152, 0.0722]; 3];
        match self {
            Self::Contrast(amount) => std::array::from_fn(|row| {
                let mut line = [0.0, 0.0, 0.0, 0.5 - 0.5 * amount];
                line[row] = amount;
                line
            }),
            Self::Grayscale(amount) => toward(LUMINANCE, amount),
            Self::Saturate(amount) => toward([[0.213, 0.715, 0.072]; 3], 1.0 - amount),
            Self::Sepia(amount) => toward(
                [
                    [0.393, 0.769, 0.189],
                    [0.349, 0.686, 0.168],
                    [0.272, 0.534, 0.131],
                ],
                amount,
            ),
            // The painter handles these before asking for a matrix.
            Self::Opacity(_) | Self::Blur(_) | Self::DropShadow(_) => toward(LUMINANCE, 0.0),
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
                (Contrast(a), Contrast(b)) => Some(Contrast(scalar(a, b).max(0.0))),
                (Saturate(a), Saturate(b)) => Some(Saturate(scalar(a, b).max(0.0))),
                (Grayscale(a), Grayscale(b)) => Some(Grayscale(scalar(a, b).clamp(0.0, 1.0))),
                (Sepia(a), Sepia(b)) => Some(Sepia(scalar(a, b).clamp(0.0, 1.0))),
                (Opacity(a), Opacity(b)) => Some(Opacity(scalar(a, b).clamp(0.0, 1.0))),
                (Blur(a), Blur(b)) => Some(Blur(scalar(a, b).max(0.0))),
                (DropShadow(a), DropShadow(b)) => Some(DropShadow(a.mix(b, position))),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_else(|| if position < 0.5 { start } else { end }.to_vec())
}
