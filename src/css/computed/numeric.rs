// CSS Values 4 math expressions. Keep the numeric type until a property's
// parser consumes it: a zero length must not silently become a zero number.
// https://www.w3.org/TR/css-values-4/#math
#[derive(Clone, Copy, Debug)]
pub(in crate::css) enum Numeric {
    Scalar(f64),
    Percentage(f64),
    Measure(Length),
    Angle(f64),
    Resolution(f64),
}

impl Numeric {
    fn scale(self, factor: f64) -> Self {
        match self {
            Self::Scalar(value) => Self::Scalar(value * factor),
            Self::Percentage(value) => Self::Percentage(value * factor),
            Self::Angle(value) => Self::Angle(value * factor),
            Self::Resolution(value) => Self::Resolution(value * factor),
            Self::Measure(value) => Self::Measure(Length {
                pixels: if value.pixels == 0.0 && value.percent != 0.0 {
                    0.0
                } else {
                    value.pixels * factor
                },
                // Zero here denotes an absent percentage term, not a second
                // factor in calc(1px * infinity).
                percent: if value.percent == 0.0 {
                    0.0
                } else {
                    value.percent * factor
                },
            }),
        }
    }

    fn sum(self, other: Self, length_percentage: bool) -> Option<Self> {
        Some(match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => Self::Scalar(a + b),
            (Self::Percentage(a), Self::Percentage(b)) => Self::Percentage(a + b),
            (Self::Angle(a), Self::Angle(b)) => Self::Angle(a + b),
            (Self::Resolution(a), Self::Resolution(b)) => Self::Resolution(a + b),
            (Self::Measure(a), Self::Measure(b)) => Self::Measure(a.add(b)),
            (Self::Measure(a), Self::Percentage(b)) | (Self::Percentage(b), Self::Measure(a))
                if length_percentage =>
            {
                Self::Measure(a.add(Length::percent(b)))
            }
            _ => return None,
        })
    }

    fn length(self) -> Option<Length> {
        match self {
            Self::Measure(value) => Some(value),
            Self::Percentage(value) => Some(Length::percent(value)),
            _ => None,
        }
    }
}

pub(super) fn scalar_units() -> Units {
    Units {
        zoom: 1.0,
        length_percentage: false,
        // Some callers (e.g. Canvas color parsing) have no layout context.
        // Reject relative-unit calculations there instead of evaluating them
        // against an invented zero-size font or viewport.
        font: f64::NAN,
        root: f64::NAN,
        container: None,
        viewport: Viewport {
            width: f64::NAN,
            height: f64::NAN,
        },
    }
}

pub(in crate::css) fn numeric(value: &Component, units: Units) -> Option<Numeric> {
    match value {
        Component::Token(Token::Number(number)) if number.value.is_finite() => {
            Some(Numeric::Scalar(number.value))
        }
        Component::Token(Token::Ident(word)) => {
            Some(Numeric::Scalar(match word.to_ascii_lowercase().as_str() {
                "infinity" => f64::INFINITY,
                "-infinity" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                "e" => std::f64::consts::E,
                "pi" => std::f64::consts::PI,
                _ => return None,
            }))
        }
        Component::Token(Token::Percentage(number)) if number.value.is_finite() => {
            Some(Numeric::Percentage(number.value / 100.0))
        }
        Component::Token(Token::Dimension(number, unit)) if number.value.is_finite() => {
            let unit = unit.to_ascii_lowercase();
            let angle = match unit.as_str() {
                "deg" => Some(number.value),
                "grad" => Some(number.value * 0.9),
                "rad" => Some(number.value.to_degrees()),
                "turn" => Some(number.value * 360.0),
                _ => None,
            };
            if let Some(angle) = angle {
                return Some(Numeric::Angle(angle));
            }
            match unit.as_str() {
                "dppx" | "x" => return Some(Numeric::Resolution(number.value)),
                "dpi" => return Some(Numeric::Resolution(number.value / 96.0)),
                "dpcm" => return Some(Numeric::Resolution(number.value * 2.54 / 96.0)),
                _ => (),
            }
            let factor = match unit.as_str() {
                "px" => units.zoom,
                "pt" => units.zoom * 96.0 / 72.0,
                "pc" => units.zoom * 16.0,
                "in" => units.zoom * 96.0,
                "cm" => units.zoom * 96.0 / 2.54,
                "mm" => units.zoom * 96.0 / 25.4,
                "q" => units.zoom * 96.0 / 101.6,
                "em" => units.font,
                "rem" => units.root,
                // CSS fallback metrics when the active font is not available
                // during style resolution.
                "ex" | "ch" => units.font * 0.5,
                "rex" | "rch" => units.root * 0.5,
                "cap" => units.font * 0.7,
                "rcap" => units.root * 0.7,
                "ic" => units.font,
                "ric" => units.root,
                "lh" => units.font * 1.2,
                "rlh" => units.root * 1.2,
                "vw" | "dvw" | "svw" | "lvw" | "vi" | "dvi" | "svi" | "lvi" => {
                    units.viewport.width / 100.0 * units.zoom
                }
                "vh" | "dvh" | "svh" | "lvh" | "vb" | "dvb" | "svb" | "lvb" => {
                    units.viewport.height / 100.0 * units.zoom
                }
                "vmin" | "svmin" | "lvmin" | "dvmin" => {
                    units.viewport.width.min(units.viewport.height) / 100.0 * units.zoom
                }
                "vmax" | "svmax" | "lvmax" | "dvmax" => {
                    units.viewport.width.max(units.viewport.height) / 100.0 * units.zoom
                }
                "cqw" | "cqh" | "cqi" | "cqb" | "cqmin" | "cqmax" => {
                    let [width, height, inline, block] = units.container.unwrap_or([
                        units.viewport.width,
                        units.viewport.height,
                        units.viewport.width,
                        units.viewport.height,
                    ]);
                    (match unit.as_str() {
                        "cqw" => width,
                        "cqh" => height,
                        "cqi" => inline,
                        "cqb" => block,
                        "cqmin" => inline.min(block),
                        _ => inline.max(block),
                    }) / 100.0
                }
                _ => return None,
            };
            (!factor.is_nan()).then_some(Numeric::Measure(Length::px(number.value * factor)))
        }
        Component::Function { name, arguments } => match name.to_ascii_lowercase().as_str() {
            "calc" => calculation(arguments, units),
            "min" | "max" | "clamp" => comparison(name, arguments, units),
            name => math_function(name, arguments, units),
        },
        Component::Block { open: '(', values } => calculation(values, units),
        _ => None,
    }
}

fn comparison(name: &str, arguments: &[Component], units: Units) -> Option<Numeric> {
    let values = arguments
        .split(|value| matches!(value, Component::Token(Token::Comma)))
        .map(|value| calculation(value, units))
        .collect::<Option<Vec<_>>>()?;
    let first = *values.first()?;
    // Mixed length/percentage comparisons whose order depends on the containing
    // block stay in deferred_size; never guess a percentage basis here.
    let numbers = values
        .iter()
        .map(|value| match (first, *value) {
            (Numeric::Scalar(_), Numeric::Scalar(b))
            | (Numeric::Percentage(_), Numeric::Percentage(b))
            | (Numeric::Resolution(_), Numeric::Resolution(b))
            | (Numeric::Angle(_), Numeric::Angle(b)) => Some(b),
            (Numeric::Measure(a), Numeric::Measure(b)) if a.percent == b.percent => Some(b.pixels),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let result = if name.eq_ignore_ascii_case("clamp") {
        let [minimum, preferred, maximum] = numbers.as_slice() else {
            return None;
        };
        css_max(*minimum, css_min(*preferred, *maximum))
    } else {
        numbers[1..].iter().fold(numbers[0], |a, b| {
            if name.eq_ignore_ascii_case("min") {
                css_min(a, *b)
            } else {
                css_max(a, *b)
            }
        })
    };
    Some(match first {
        Numeric::Scalar(_) => Numeric::Scalar(result),
        Numeric::Percentage(_) => Numeric::Percentage(result),
        Numeric::Angle(_) => Numeric::Angle(result),
        Numeric::Resolution(_) => Numeric::Resolution(result),
        Numeric::Measure(value) => Numeric::Measure(Length {
            pixels: result,
            percent: value.percent,
        }),
    })
}

fn css_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn css_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn calculation(values: &[Component], units: Units) -> Option<Numeric> {
    let parts = non_space(values);
    let mut cursor = 0;
    let value = arithmetic(&parts, &mut cursor, units, 0)?;
    (cursor == parts.len()).then_some(value)
}

fn arithmetic(
    parts: &[&Component],
    cursor: &mut usize,
    units: Units,
    minimum: u8,
) -> Option<Numeric> {
    let mut left = numeric(parts.get(*cursor)?, units)?;
    *cursor += 1;
    loop {
        let Some(Component::Token(Token::Delim(operator @ ('+' | '-' | '*' | '/')))) =
            parts.get(*cursor)
        else {
            break;
        };
        let binding = if matches!(operator, '+' | '-') { 1 } else { 2 };
        if binding < minimum {
            break;
        }
        *cursor += 1;
        let right = arithmetic(parts, cursor, units, binding + 1)?;
        left = match (operator, left, right) {
            ('+', a, b) => a.sum(b, units.length_percentage)?,
            ('-', a, b) => a.sum(b.scale(-1.0), units.length_percentage)?,
            ('*', value, Numeric::Scalar(factor)) | ('*', Numeric::Scalar(factor), value) => {
                value.scale(factor)
            }
            ('/', value, Numeric::Scalar(divisor)) => value.scale(1.0 / divisor),
            ('/', a, b) => {
                let (_, values) = same_dimension(&[a, b])?;
                Numeric::Scalar(values[0] / values[1])
            }
            _ => return None,
        };
    }
    Some(left)
}

#[derive(Clone, Copy, PartialEq)]
enum Dimension {
    Scalar,
    Length,
    Percentage,
    Angle,
    Resolution,
}

impl Dimension {
    fn value(self, value: f64) -> Numeric {
        match self {
            Self::Scalar => Numeric::Scalar(value),
            Self::Length => Numeric::Measure(Length::px(value)),
            Self::Percentage => Numeric::Percentage(value),
            Self::Angle => Numeric::Angle(value),
            Self::Resolution => Numeric::Resolution(value),
        }
    }
}

fn single_dimension(value: Numeric) -> Option<(Dimension, f64)> {
    Some(match value {
        Numeric::Scalar(value) => (Dimension::Scalar, value),
        Numeric::Percentage(value) => (Dimension::Percentage, value),
        Numeric::Angle(value) => (Dimension::Angle, value),
        Numeric::Resolution(value) => (Dimension::Resolution, value),
        Numeric::Measure(value) if value.percent == 0.0 => (Dimension::Length, value.pixels),
        _ => return None,
    })
}

fn same_dimension(values: &[Numeric]) -> Option<(Dimension, Vec<f64>)> {
    let (dimension, _) = single_dimension(*values.first()?)?;
    let values = values
        .iter()
        .map(|value| {
            let (other, value) = single_dimension(*value)?;
            (other == dimension).then_some(value)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((dimension, values))
}

fn math_function(name: &str, arguments: &[Component], units: Units) -> Option<Numeric> {
    let mut arguments = arguments
        .split(|value| matches!(value, Component::Token(Token::Comma)))
        .collect::<Vec<_>>();
    let mut strategy = "nearest";
    if name == "round" {
        let head = non_space(arguments.first()?);
        if let [word] = head.as_slice()
            && let Some(word) = ident(word)
            && matches!(
                word.to_ascii_lowercase().as_str(),
                "nearest" | "up" | "down" | "to-zero"
            )
        {
            strategy = match word.to_ascii_lowercase().as_str() {
                "nearest" => "nearest",
                "up" => "up",
                "down" => "down",
                "to-zero" => "to-zero",
                _ => unreachable!(),
            };
            arguments.remove(0);
        }
    }
    let values = arguments
        .into_iter()
        .map(|value| calculation(value, units))
        .collect::<Option<Vec<_>>>()?;
    match name {
        "round" | "mod" | "rem" | "hypot" | "atan2" => {
            let (dimension, values) = same_dimension(&values)?;
            let value = match (name, values.as_slice()) {
                ("round", [a]) if dimension == Dimension::Scalar => round_to(*a, 1.0, strategy),
                ("round", [a, b]) => round_to(*a, *b, strategy),
                ("mod", [a, b]) => modulus(*a, *b),
                ("rem", [a, b]) => a % b,
                ("atan2", [a, b]) => return Some(Numeric::Angle(a.atan2(*b).to_degrees())),
                ("hypot", _) if values.iter().any(|value| value.is_nan()) => f64::NAN,
                ("hypot", [first, rest @ ..]) => rest
                    .iter()
                    .fold(first.abs(), |sum, value| sum.hypot(*value)),
                _ => return None,
            };
            Some(dimension.value(value))
        }
        "abs" | "sign" => {
            let [value] = values.as_slice() else {
                return None;
            };
            // abs() of a sum is only affine when its terms have the same sign.
            // Otherwise its used value depends on layout and is not supported.
            if let Numeric::Measure(length) = *value
                && length.percent != 0.0
            {
                let sign = if length.pixels.is_nan() || length.percent.is_nan() {
                    f64::NAN
                } else if length.pixels == 0.0 {
                    length.percent.signum()
                } else if length.pixels.signum() == length.percent.signum() {
                    length.pixels.signum()
                } else {
                    return None;
                };
                return Some(if name == "abs" {
                    value.scale(sign)
                } else {
                    Numeric::Scalar(sign)
                });
            }
            let (dimension, value) = single_dimension(*value)?;
            Some(if name == "abs" {
                dimension.value(value.abs())
            } else {
                Numeric::Scalar(if value == 0.0 || value.is_nan() {
                    value
                } else {
                    value.signum()
                })
            })
        }
        "sin" | "cos" | "tan" => {
            let [value] = values.as_slice() else {
                return None;
            };
            let radians = match *value {
                Numeric::Scalar(value) => value,
                Numeric::Angle(degrees) => {
                    if degrees == 0.0 && name != "cos" {
                        return Some(Numeric::Scalar(degrees));
                    }
                    let reduced = degrees.rem_euclid(360.0);
                    let exact = match (name, reduced) {
                        ("sin", 0.0 | 180.0) | ("cos", 90.0 | 270.0) | ("tan", 0.0 | 180.0) => {
                            Some(0.0)
                        }
                        ("sin", 90.0) | ("cos", 0.0) => Some(1.0),
                        ("sin", 270.0) | ("cos", 180.0) => Some(-1.0),
                        ("tan", 90.0) => Some(f64::INFINITY),
                        ("tan", 270.0) => Some(f64::NEG_INFINITY),
                        _ => None,
                    };
                    if let Some(value) = exact {
                        return Some(Numeric::Scalar(value));
                    }
                    degrees.to_radians()
                }
                _ => return None,
            };
            Some(Numeric::Scalar(match name {
                "sin" => radians.sin(),
                "cos" => radians.cos(),
                _ => radians.tan(),
            }))
        }
        "asin" | "acos" | "atan" | "pow" | "sqrt" | "log" | "exp" => {
            let values = values
                .into_iter()
                .map(|value| match value {
                    Numeric::Scalar(value) => Some(value),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let value = match (name, values.as_slice()) {
                ("asin", [value]) => return Some(Numeric::Angle(value.asin().to_degrees())),
                ("acos", [value]) => return Some(Numeric::Angle(value.acos().to_degrees())),
                ("atan", [value]) => return Some(Numeric::Angle(value.atan().to_degrees())),
                ("pow", [base, exponent]) => {
                    if exponent.is_infinite() && base.abs() == 1.0 {
                        f64::NAN
                    } else {
                        base.powf(*exponent)
                    }
                }
                ("sqrt", [value]) => value.sqrt(),
                ("log", [value]) => value.ln(),
                ("log", [value, base]) => {
                    if *base == 1.0 || *base < 0.0 || *value < 0.0 {
                        f64::NAN
                    } else if *value == 0.0 {
                        f64::NEG_INFINITY
                    } else if *value == 1.0 {
                        0.0
                    } else if value.is_infinite() {
                        f64::INFINITY
                    } else {
                        value.log(*base)
                    }
                }
                ("exp", [value]) => value.exp(),
                _ => return None,
            };
            Some(Numeric::Scalar(
                if values.iter().any(|value| value.is_nan()) {
                    f64::NAN
                } else {
                    value
                },
            ))
        }
        _ => None,
    }
}

fn round_to(value: f64, interval: f64, strategy: &str) -> f64 {
    let interval = interval.abs();
    if interval == 0.0
        || value.is_nan()
        || interval.is_nan()
        || (value.is_infinite() && interval.is_infinite())
    {
        return f64::NAN;
    }
    if value.is_infinite() || value == 0.0 {
        return value;
    }
    if interval.is_infinite() {
        return match strategy {
            "up" if value > 0.0 => f64::INFINITY,
            "down" if value < 0.0 => f64::NEG_INFINITY,
            _ => 0.0_f64.copysign(value),
        };
    }
    let quotient = value / interval;
    // Here the interval is below binary64 precision at value. Avoid overflow
    // of a finite ratio turning an unchanged result into infinity.
    if quotient.abs() >= 4_503_599_627_370_496.0 {
        return value;
    }
    let rounded = match strategy {
        "up" => quotient.ceil(),
        "down" => quotient.floor(),
        "to-zero" => quotient.trunc(),
        _ => {
            let lower = quotient.floor();
            if quotient - lower < 0.5 {
                lower
            } else {
                lower + 1.0
            }
        }
    };
    if rounded == 0.0 {
        0.0_f64.copysign(value)
    } else {
        rounded * interval
    }
}

fn modulus(value: f64, divisor: f64) -> f64 {
    if divisor.is_infinite() {
        return if value.is_infinite() || value.is_sign_negative() != divisor.is_sign_negative() {
            f64::NAN
        } else {
            value
        };
    }
    let remainder = value % divisor;
    if remainder == 0.0 {
        0.0_f64.copysign(divisor)
    } else if remainder.is_sign_negative() != divisor.is_sign_negative() {
        remainder + divisor
    } else {
        remainder
    }
}

fn canonical_number(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-f64::from(f32::MAX), f64::from(f32::MAX))
    }
}

pub(super) fn length(value: &Component, units: Units) -> Option<Length> {
    numeric_length(numeric(value, units)?, value)
}

fn numeric_length(number: Numeric, value: &Component) -> Option<Length> {
    let result = match number {
        Numeric::Scalar(0.0) if matches!(value, Component::Token(Token::Number(_))) => Length::ZERO,
        Numeric::Measure(value) => value,
        Numeric::Percentage(value) => Length::percent(value),
        _ => return None,
    };
    Some(if result.pixels.is_nan() || result.percent.is_nan() {
        Length::ZERO
    } else {
        Length {
            pixels: canonical_number(result.pixels),
            percent: canonical_number(result.percent),
        }
    })
}

// Keep pure percentages distinct from absolute lengths even when a
// calculation cancels to zero. Mixed expressions still need a layout basis.
pub(super) fn length_size(value: &Component, units: Units, non_negative: bool) -> Option<Size> {
    let number = numeric(value, units)?;
    let mut length = numeric_length(number, value)?;
    if non_negative {
        if !matches!(value, Component::Function { .. })
            && (length.pixels < 0.0 || length.percent < 0.0)
        {
            return None;
        }
        if length.percent == 0.0 {
            length.pixels = length.pixels.max(0.0)
        }
        if matches!(number, Numeric::Percentage(_)) {
            length.percent = length.percent.max(0.0)
        }
    }
    if matches!(number, Numeric::Percentage(_)) && length.percent == 0.0 {
        Some(Size::ZeroPercent)
    } else {
        Some(Size::Length(length))
    }
}

pub(super) fn size(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|ident| ident.eq_ignore_ascii_case("auto")) {
        Some(Size::Auto)
    } else {
        length_size(value, units, false)
    }
}

pub(super) fn deferred_size(value: &Component, units: Units) -> Option<Size> {
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if !matches!(name.to_ascii_lowercase().as_str(), "min" | "max" | "clamp") {
        return None;
    }
    let values = arguments
        .split(|part| matches!(part, Component::Token(Token::Comma)))
        .map(|expression| calculation(expression, units)?.length())
        .collect::<Option<Vec<_>>>()?;
    match (name.to_ascii_lowercase().as_str(), values.as_slice()) {
        ("min", [a, b]) => Some(Size::Min(*a, *b)),
        ("max", [a, b]) => Some(Size::Max(*a, *b)),
        ("clamp", [a, b, c]) => Some(Size::Clamp(*a, *b, *c)),
        _ => None,
    }
}

pub(super) fn number(value: &Component) -> Option<f64> {
    if !matches!(
        value,
        Component::Token(Token::Number(_)) | Component::Function { .. }
    ) {
        return None;
    }
    match numeric(value, scalar_units())? {
        Numeric::Scalar(value) => Some(canonical_number(value)),
        _ => None,
    }
}

fn number_or_percentage(value: &Component) -> Option<f64> {
    if !matches!(
        value,
        Component::Token(Token::Number(_) | Token::Percentage(_)) | Component::Function { .. }
    ) {
        return None;
    }
    match numeric(value, scalar_units())? {
        Numeric::Scalar(value) | Numeric::Percentage(value) => Some(canonical_number(value)),
        _ => None,
    }
}
