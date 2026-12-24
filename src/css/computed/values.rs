include!("colors.rs");

pub(in crate::css) fn is_named_color(input: &str) -> bool {
    input.len() <= 32
        && NAMED
            .binary_search_by_key(&input.to_ascii_lowercase().as_str(), |(name, _)| *name)
            .is_ok()
}

use crate::css::{Component, Token, Viewport};

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Length {
    pub pixels: f64,
    pub percent: f64,
}

impl Length {
    pub const ZERO: Self = Self::px(0.0);

    pub const fn px(pixels: f64) -> Self {
        Self {
            pixels,
            percent: 0.0,
        }
    }

    pub const fn percent(percent: f64) -> Self {
        Self {
            pixels: 0.0,
            percent,
        }
    }

    pub fn resolve(self, base: f64) -> f64 {
        (self.pixels + self.percent * base).clamp(-1_000_000.0, 1_000_000.0)
    }

    fn add(self, value: Self) -> Self {
        Self {
            pixels: self.pixels + value.pixels,
            percent: self.percent + value.percent,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Size {
    #[default]
    Auto,
    Length(Length),
    ZeroPercent,
    MinContent,
    MaxContent,
    FitContent,
    FitContentLimit(Length),
    Content,
    Stretch,
    StretchLimit(Length),
    Min(Length, Length),
    Max(Length, Length),
    Clamp(Length, Length, Length),
}

impl Size {
    pub fn resolve(self, base: f64) -> Option<f64> {
        self.definite(Some(base))
    }

    pub fn definite(self, base: Option<f64>) -> Option<f64> {
        let resolve = |length: Length| {
            if length.percent == 0.0 {
                Some(length.resolve(0.0))
            } else {
                base.map(|base| length.resolve(base))
            }
        };
        match self {
            Self::Auto
            | Self::MinContent
            | Self::MaxContent
            | Self::FitContent
            | Self::FitContentLimit(_)
            | Self::Stretch
            | Self::StretchLimit(_)
            | Self::Content => None,
            Self::Length(value) => resolve(value),
            Self::ZeroPercent => base.map(|_| 0.0),
            Self::Min(a, b) => Some(resolve(a)?.min(resolve(b)?)),
            Self::Max(a, b) => Some(resolve(a)?.max(resolve(b)?)),
            Self::Clamp(a, b, c) => Some(resolve(b)?.min(resolve(c)?).max(resolve(a)?)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::css) struct Units {
    // Only a length-percentage context gives percentages a length hint.
    pub length_percentage: bool,
    pub font: f64,
    pub root: f64,
    /// Scale of absolute and viewport units. The others already include it.
    pub zoom: f64,
    pub viewport: Viewport,
    pub container: Option<[f64; 4]>,
}

include!("numeric.rs");

pub(super) fn ident(value: &Component) -> Option<&str> {
    match value {
        Component::Token(Token::Ident(word)) => Some(word),
        _ => None,
    }
}

pub(super) fn non_space(values: &[Component]) -> Vec<&Component> {
    values
        .iter()
        .filter(|value| !matches!(value, Component::Token(Token::Whitespace)))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Color(pub u8, pub u8, pub u8, pub u8);

impl Color {
    pub const BLACK: Self = Self(0, 0, 0, 255);
    pub const WHITE: Self = Self(255, 255, 255, 255);
    pub const TRANSPARENT: Self = Self(0, 0, 0, 0);
}

#[path = "color_space.rs"]
pub(super) mod color_space;

pub(super) fn color(value: &Component, current: Color) -> Option<Color> {
    color_space::parse(value, current)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

impl ObjectFit {
    pub(crate) fn as_css(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Contain => "contain",
            Self::Cover => "cover",
            Self::None => "none",
            Self::ScaleDown => "scale-down",
        }
    }

    pub(super) fn parse(value: &Component) -> Option<Self> {
        match ident(value)?.to_ascii_lowercase().as_str() {
            "fill" => Some(Self::Fill),
            "contain" => Some(Self::Contain),
            "cover" => Some(Self::Cover),
            "none" => Some(Self::None),
            "scale-down" => Some(Self::ScaleDown),
            _ => None,
        }
    }
}

pub(in crate::css) fn specified_opacity(input: &[Component]) -> Option<String> {
    let args = non_space(input);
    let [v] = args.as_slice() else {
        return None;
    };
    let calc = matches!(v, Component::Function { .. });
    let s = match numeric(v, scalar_units())? {
        Numeric::Scalar(n) if n.is_finite() => n.to_string(),
        Numeric::Percentage(n) if n.is_finite() => {
            if calc {
                format!("{}%", (n * 1e12).round() / 1e10)
            } else {
                n.to_string()
            }
        }
        _ => return None,
    };
    Some(if calc { format!("calc({s})") } else { s })
}

pub(super) fn opacity(value: &Component) -> Option<f64> {
    number_or_percentage(value).map(|value| value.clamp(0.0, 1.0))
}

pub(super) fn radius(values: &[&Component], units: Units) -> Option<[[Length; 2]; 4]> {
    let mut axes = values.splitn(2, |value| {
        matches!(value, Component::Token(Token::Delim('/')))
    });
    let parse = |values: &[&Component]| {
        super::sides(values, |value| super::non_negative_length(value, units))
    };
    let horizontal = parse(axes.next()?)?;
    let vertical = match axes.next() {
        Some(values) => parse(values)?,
        None => horizontal,
    };
    Some(std::array::from_fn(|corner| {
        [horizontal[corner], vertical[corner]]
    }))
}

pub(super) fn corner_radius(values: &[&Component], units: Units) -> Option<[Length; 2]> {
    let parse = |value| super::non_negative_length(value, units);
    match values {
        [both] => Some([parse(both)?; 2]),
        [horizontal, vertical] => Some([parse(horizontal)?, parse(vertical)?]),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TransformOp {
    Translate(Length, Length),
    Scale(f64, f64),
    Rotate(f64),
    Matrix([f64; 6]),
    Translate3(Length, Length, f64),
    Scale3(f64, f64, f64),
    Rotate3([f64; 3], f64),
    Matrix3([f64; 16]),
    /// Infinite for `perspective(none)`.
    Perspective(f64),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BoxShadow {
    pub offset: [Length; 2],
    pub blur: f64,
    pub spread: f64,
    pub color: Color,
    /// Drawn inside the padding box instead of around the border box.
    #[serde(default)]
    pub inset: bool,
}

/// A line around the border box that takes up no space.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Outline {
    pub width: f64,
    pub offset: f64,
    pub color: Color,
    /// `None` is the ring that the browser draws for `auto`.
    pub style: Option<super::BorderStyle>,
}

pub(super) fn translate(values: &[&Component], units: Units) -> Option<[Length; 2]> {
    match values {
        [x] => Some([length(x, units)?, Length::ZERO]),
        [x, y] => Some([length(x, units)?, length(y, units)?]),
        [x, y, z] if length(z, units)? == Length::ZERO => {
            Some([length(x, units)?, length(y, units)?])
        }
        _ => None,
    }
}

pub(super) fn scale(values: &[&Component]) -> Option<[f64; 2]> {
    match values {
        [x] => Some([scale_factor(x)?; 2]),
        [x, y] => Some([scale_factor(x)?, scale_factor(y)?]),
        [x, y, z] if scale_factor(z)? == 1.0 => Some([scale_factor(x)?, scale_factor(y)?]),
        _ => None,
    }
}

pub(super) fn rotate(values: &[&Component]) -> Option<f64> {
    match values {
        [value] => signed_angle(value),
        [z, value] if ident(z).is_some_and(|s| s.eq_ignore_ascii_case("z")) => signed_angle(value),
        [value, z] if ident(z).is_some_and(|s| s.eq_ignore_ascii_case("z")) => signed_angle(value),
        [x, y, z, value] if number(x)? == 0.0 && number(y)? == 0.0 && number(z)? != 0.0 => {
            Some(signed_angle(value)? * number(z)?.signum())
        }
        _ => None,
    }
}

pub(super) fn signed_angle(value: &Component) -> Option<f64> {
    match numeric(value, scalar_units())? {
        Numeric::Angle(value) => Some(canonical_number(value)),
        Numeric::Scalar(0.0) if matches!(value, Component::Token(Token::Number(_))) => Some(0.0),
        _ => None,
    }
}

pub(super) fn transform_ops(values: &[&Component], units: Units) -> Option<Vec<TransformOp>> {
    let mut ops = Vec::new();
    for value in values {
        let Component::Function { name, arguments } = value else {
            return None;
        };
        let args = arguments
            .split(|v| matches!(v, Component::Token(Token::Comma)))
            .map(|arg| match non_space(arg).as_slice() {
                [value] => Some(*value),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let op = match name.to_ascii_lowercase().as_str() {
            "translate" => match args.as_slice() {
                [x] => TransformOp::Translate(length(x, units)?, Length::ZERO),
                [x, y] => TransformOp::Translate(length(x, units)?, length(y, units)?),
                _ => return None,
            },
            "translatex" => match args.as_slice() {
                [x] => TransformOp::Translate(length(x, units)?, Length::ZERO),
                _ => return None,
            },
            "translatey" => match args.as_slice() {
                [y] => TransformOp::Translate(Length::ZERO, length(y, units)?),
                _ => return None,
            },
            "scale" => match args.as_slice() {
                [value] => {
                    let factor = scale_factor(value)?;
                    TransformOp::Scale(factor, factor)
                }
                [x, y] => TransformOp::Scale(scale_factor(x)?, scale_factor(y)?),
                _ => return None,
            },
            "translate3d" if args.len() == 3 => {
                let (x, y) = (length(args[0], units)?, length(args[1], units)?);
                match depth(args[2], units)? {
                    0.0 => TransformOp::Translate(x, y),
                    z => TransformOp::Translate3(x, y, z),
                }
            }
            "translatez" if args.len() == 1 => match depth(args[0], units)? {
                0.0 => TransformOp::Translate(Length::ZERO, Length::ZERO),
                z => TransformOp::Translate3(Length::ZERO, Length::ZERO, z),
            },
            "scalez" if args.len() == 1 => {
                TransformOp::Scale3(1.0, 1.0, scale_factor(args[0])?)
            }
            "rotatex" if args.len() == 1 => {
                TransformOp::Rotate3([1.0, 0.0, 0.0], signed_angle(args[0])?)
            }
            "rotatey" if args.len() == 1 => {
                TransformOp::Rotate3([0.0, 1.0, 0.0], signed_angle(args[0])?)
            }
            "perspective" if args.len() == 1 => {
                if ident(args[0]).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
                    TransformOp::Perspective(f64::INFINITY)
                } else {
                    TransformOp::Perspective(depth(args[0], units).filter(|v| *v >= 0.0)?)
                }
            }
            "scalex" if args.len() == 1 => TransformOp::Scale(scale_factor(args[0])?, 1.0),
            "scaley" if args.len() == 1 => TransformOp::Scale(1.0, scale_factor(args[0])?),
            "scale3d" if args.len() == 3 => {
                let [x, y, z] = [args[0], args[1], args[2]].map(scale_factor);
                match z? {
                    1.0 => TransformOp::Scale(x?, y?),
                    z => TransformOp::Scale3(x?, y?, z),
                }
            }
            "rotate" | "rotatez" if args.len() == 1 => TransformOp::Rotate(signed_angle(args[0])?),
            "rotate3d" if args.len() == 4 => {
                let axis = [number(args[0])?, number(args[1])?, number(args[2])?];
                let degrees = signed_angle(args[3])?;
                if axis[0] == 0.0 && axis[1] == 0.0 && axis[2] != 0.0 {
                    TransformOp::Rotate(degrees * axis[2].signum())
                } else {
                    TransformOp::Rotate3(axis, degrees)
                }
            }
            "skew" | "skewx" | "skewy" => {
                let tangent = |arg| Some(signed_angle(arg)?.to_radians().tan());
                let (x, y) = match (name.to_ascii_lowercase().as_str(), args.as_slice()) {
                    ("skew" | "skewx", [x]) => (tangent(x)?, 0.0),
                    ("skewy", [y]) => (0.0, tangent(y)?),
                    ("skew", [x, y]) => (tangent(x)?, tangent(y)?),
                    _ => return None,
                };
                TransformOp::Matrix([1.0, y, x, 1.0, 0.0, 0.0])
            }
            "matrix" if args.len() == 6 => {
                let mut matrix = [0.0; 6];
                for (item, value) in matrix.iter_mut().zip(args) {
                    *item = number(value)?;
                }
                TransformOp::Matrix(matrix)
            }
            "matrix3d" if args.len() == 16 => {
                let values = args.into_iter().map(number).collect::<Option<Vec<_>>>()?;
                let [
                    a,
                    b,
                    0.0,
                    0.0,
                    c,
                    d,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    e,
                    f,
                    0.0,
                    1.0,
                ] = values.as_slice()
                else {
                    ops.push(TransformOp::Matrix3(values.try_into().ok()?));
                    continue;
                };
                TransformOp::Matrix([*a, *b, *c, *d, *e, *f])
            }
            _ => return None,
        };
        ops.push(op);
    }
    (!ops.is_empty()).then_some(ops)
}

/// A length along the z axis, which has no percentage basis.
fn depth(value: &Component, units: Units) -> Option<f64> {
    length(value, units)
        .filter(|at| at.percent == 0.0 && !matches!(value, Component::Token(Token::Percentage(_))))
        .map(|at| at.pixels)
}

fn scale_factor(value: &Component) -> Option<f64> {
    number_or_percentage(value)
}

pub(super) fn angle(value: &Component) -> Option<f64> {
    if !matches!(
        value,
        Component::Token(Token::Dimension(..)) | Component::Function { .. }
    ) {
        return None;
    }
    match numeric(value, scalar_units())? {
        Numeric::Angle(value) => Some(canonical_number(value).rem_euclid(360.0)),
        _ => None,
    }
}

pub(super) fn transform_origin(values: &[&Component], units: Units) -> Option<[Length; 2]> {
    let mut x = None;
    let mut y = None;
    for value in values {
        if let Some(word) = ident(value) {
            match word.to_ascii_lowercase().as_str() {
                "left" => x = Some(Length::percent(0.0)),
                "right" => x = Some(Length::percent(1.0)),
                "top" => y = Some(Length::percent(0.0)),
                "bottom" => y = Some(Length::percent(1.0)),
                "center" => {
                    if x.is_none() {
                        x = Some(Length::percent(0.5));
                    } else if y.is_none() {
                        y = Some(Length::percent(0.5));
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        } else if let Some(length) = length(value, units) {
            if x.is_none() {
                x = Some(length);
            } else if y.is_none() {
                y = Some(length);
            } else {
                return None;
            }
        } else {
            return None;
        }
    }
    Some([
        x.unwrap_or(Length::percent(0.5)),
        y.unwrap_or(Length::percent(0.5)),
    ])
}

pub(super) fn box_shadow(values: &[&Component], current: Color, units: Units) -> Option<BoxShadow> {
    let mut lengths = Vec::new();
    let mut shadow_color = None;
    let mut inset = false;
    for value in values {
        if !inset && ident(value).is_some_and(|word| word.eq_ignore_ascii_case("inset")) {
            inset = true;
        } else if let Some(color_value) = color(value, current) {
            shadow_color = Some(color_value);
        } else if let Some(length) = length(value, units) {
            lengths.push(length);
        } else {
            return None;
        }
    }
    if lengths.len() < 2 || lengths.len() > 4 {
        return None;
    }
    if lengths.iter().any(|length| length.percent != 0.0) {
        return None;
    }
    Some(BoxShadow {
        offset: [lengths[0], lengths[1]],
        blur: lengths.get(2).map_or(0.0, |length| length.pixels).max(0.0),
        spread: lengths.get(3).map_or(0.0, |length| length.pixels),
        color: shadow_color.unwrap_or(current),
        inset,
    })
}
