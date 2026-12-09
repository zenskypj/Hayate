include!("colors.rs");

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

    fn scale(self, factor: f64) -> Self {
        Self {
            pixels: self.pixels * factor,
            percent: self.percent * factor,
        }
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
            Self::Auto | Self::MinContent | Self::MaxContent | Self::FitContent => None,
            Self::Length(value) => resolve(value),
            Self::ZeroPercent => base.map(|_| 0.0),
            Self::Min(a, b) => Some(resolve(a)?.min(resolve(b)?)),
            Self::Max(a, b) => Some(resolve(a)?.max(resolve(b)?)),
            Self::Clamp(a, b, c) => Some(resolve(b)?.min(resolve(c)?).max(resolve(a)?)),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Units {
    pub font: f64,
    pub root: f64,
    pub viewport: Viewport,
    pub container: Option<[f64; 4]>,
}

#[derive(Clone, Copy)]
enum Numeric {
    Scalar(f64),
    Measure(Length),
}

fn numeric(value: &Component, units: Units) -> Option<Numeric> {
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
            Some(Numeric::Measure(Length {
                pixels: 0.0,
                percent: number.value / 100.0,
            }))
        }
        Component::Token(Token::Dimension(number, unit)) if number.value.is_finite() => {
            let factor = match unit.to_ascii_lowercase().as_str() {
                "px" => 1.0,
                "pt" => 96.0 / 72.0,
                "pc" => 16.0,
                "in" => 96.0,
                "cm" => 96.0 / 2.54,
                "mm" => 96.0 / 25.4,
                "q" => 96.0 / 101.6,
                "em" => units.font,
                "rem" => units.root,
                "vw" | "dvw" | "svw" | "lvw" => units.viewport.width / 100.0,
                "vh" | "dvh" | "svh" | "lvh" => units.viewport.height / 100.0,
                "vmin" => units.viewport.width.min(units.viewport.height) / 100.0,
                "vmax" => units.viewport.width.max(units.viewport.height) / 100.0,
                "cqw" | "cqh" | "cqi" | "cqb" | "cqmin" | "cqmax" => {
                    let [width, height, inline, block] = units.container.unwrap_or([
                        units.viewport.width,
                        units.viewport.height,
                        units.viewport.width,
                        units.viewport.height,
                    ]);
                    (match unit.to_ascii_lowercase().as_str() {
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
            Some(Numeric::Measure(Length::px(number.value * factor)))
        }
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("calc") => {
            calculation(arguments, units)
        }
        Component::Function { name, arguments }
            if ["min", "max", "clamp"]
                .iter()
                .any(|word| name.eq_ignore_ascii_case(word)) =>
        {
            comparison(name, arguments, units)
        }
        Component::Block { open: '(', values } => calculation(values, units),
        _ => None,
    }
}

fn comparison(name: &str, arguments: &[Component], units: Units) -> Option<Numeric> {
    // Values with different percentage bases cannot be ordered until layout.
    let mut values = arguments.split(|value| matches!(value, Component::Token(Token::Comma)));
    let first = calculation(values.next()?, units)?;
    let (value, percent) = match first {
        Numeric::Scalar(value) => (value, None),
        Numeric::Measure(value) => (value.pixels, Some(value.percent)),
    };
    let mut values = values.map(|argument| match calculation(argument, units)? {
        Numeric::Scalar(value) if percent.is_none() => Some(value),
        Numeric::Measure(value) if percent == Some(value.percent) => Some(value.pixels),
        _ => None,
    });
    let value = if name.eq_ignore_ascii_case("clamp") {
        let preferred = values.next()??;
        let maximum = values.next()??;
        if values.next().is_some() {
            return None;
        }
        preferred.min(maximum).max(value)
    } else {
        let compare = if name.eq_ignore_ascii_case("min") {
            f64::min
        } else {
            f64::max
        };
        values.try_fold(value, |a, b| Some(compare(a, b?)))?
    };
    Some(match percent {
        Some(percent) => Numeric::Measure(Length {
            pixels: value,
            percent,
        }),
        None => Numeric::Scalar(value),
    })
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
            ('+', Numeric::Scalar(a), Numeric::Scalar(b)) => Numeric::Scalar(a + b),
            ('-', Numeric::Scalar(a), Numeric::Scalar(b)) => Numeric::Scalar(a - b),
            ('+', Numeric::Measure(a), Numeric::Measure(b)) => Numeric::Measure(a.add(b)),
            ('-', Numeric::Measure(a), Numeric::Measure(b)) => {
                Numeric::Measure(a.add(b.scale(-1.0)))
            }
            ('*', Numeric::Scalar(a), Numeric::Scalar(b)) => Numeric::Scalar(a * b),
            ('*', Numeric::Measure(a), Numeric::Scalar(b))
            | ('*', Numeric::Scalar(b), Numeric::Measure(a)) => Numeric::Measure(a.scale(b)),
            ('/', Numeric::Scalar(a), Numeric::Scalar(b)) if b != 0.0 => Numeric::Scalar(a / b),
            ('/', Numeric::Measure(a), Numeric::Scalar(b)) if b != 0.0 => {
                Numeric::Measure(a.scale(1.0 / b))
            }
            _ => return None,
        };
    }
    Some(left)
}

pub(super) fn length(value: &Component, units: Units) -> Option<Length> {
    match numeric(value, units)? {
        Numeric::Scalar(0.0) => Some(Length::ZERO),
        Numeric::Measure(value) if value.pixels.is_finite() && value.percent.is_finite() => {
            Some(value)
        }
        _ => None,
    }
}

pub(super) fn size(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|ident| ident.eq_ignore_ascii_case("auto")) {
        Some(Size::Auto)
    } else if matches!(value, Component::Token(Token::Percentage(number)) if number.value == 0.0) {
        Some(Size::ZeroPercent)
    } else {
        length(value, units).map(Size::Length)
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
        .map(|expression| match calculation(expression, units)? {
            Numeric::Measure(length) => Some(length),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    match (name.to_ascii_lowercase().as_str(), values.as_slice()) {
        ("min", [a, b]) => Some(Size::Min(*a, *b)),
        ("max", [a, b]) => Some(Size::Max(*a, *b)),
        ("clamp", [a, b, c]) => Some(Size::Clamp(*a, *b, *c)),
        _ => None,
    }
}

pub(super) fn number(value: &Component) -> Option<f64> {
    match value {
        Component::Token(Token::Number(value)) if value.value.is_finite() => Some(value.value),
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("calc") => {
            let scalar_units = Units {
                font: 0.0,
                root: 0.0,
                container: None,
                viewport: Viewport {
                    width: 0.0,
                    height: 0.0,
                },
            };
            let Numeric::Scalar(value) = calculation(arguments, scalar_units)? else {
                return None;
            };
            Some(if value.is_nan() {
                0.0
            } else {
                value.clamp(-f64::from(f32::MAX), f64::from(f32::MAX))
            })
        }
        _ => None,
    }
}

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

pub(super) fn color(value: &Component, current: Color) -> Option<Color> {
    color_at_depth(value, current, 0)
}

fn color_at_depth(value: &Component, current: Color, depth: usize) -> Option<Color> {
    if depth > 32 {
        return None;
    }
    match value {
        Component::Token(Token::Hash { value, .. }) => hex_color(value),
        Component::Token(Token::Ident(word)) => match word.to_ascii_lowercase().as_str() {
            "currentcolor" => Some(current),
            "transparent" => Some(Color::TRANSPARENT),
            word => NAMED
                .binary_search_by_key(&word, |(name, _)| *name)
                .ok()
                .map(|index| {
                    let (r, g, b) = NAMED[index].1;
                    Color(r, g, b, 255)
                }),
        },
        Component::Function { name, arguments }
            if name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba") =>
        {
            rgb_color(arguments)
        }
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("color-mix") => {
            mix_color(arguments, current, depth + 1)
        }
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("light-dark") => {
            let values = non_space(arguments);
            let [light, Component::Token(Token::Comma), dark] = values.as_slice() else {
                return None;
            };
            let light = color_at_depth(light, current, depth + 1)?;
            color_at_depth(dark, current, depth + 1)?;
            // Element styles resolve the used color scheme before color parsing.
            // Canvas / CSS.supports have no element color scheme, so use light.
            Some(light)
        }
        _ => None,
    }
}

/// CSS Color 5: sRGB interpolation uses premultiplied alpha, normalized
/// percentages, and a separate alpha multiplier when their sum is below 100%.
fn mix_color(arguments: &[Component], current: Color, depth: usize) -> Option<Color> {
    let values = non_space(arguments);
    let parts = values
        .split(|part| matches!(part, Component::Token(Token::Comma)))
        .collect::<Vec<_>>();
    let [method, first, second] = parts.as_slice() else {
        return None;
    };
    if !matches!(*method, [a, b] if ident(a).is_some_and(|v| v.eq_ignore_ascii_case("in"))
        && ident(b).is_some_and(|v| v.eq_ignore_ascii_case("srgb")))
    {
        return None;
    }
    let percentage = |value: &Component| match value {
        Component::Token(Token::Percentage(value))
            if value.value.is_finite() && (0.0..=100.0).contains(&value.value) =>
        {
            Some(value.value / 100.0)
        }
        _ => None,
    };
    let stop = |values: &[&Component]| -> Option<(Color, Option<f64>)> {
        match values {
            [value] => Some((color_at_depth(value, current, depth)?, None)),
            [value, weight] if percentage(weight).is_some() => {
                Some((color_at_depth(value, current, depth)?, percentage(weight)))
            }
            [weight, value] => Some((
                color_at_depth(value, current, depth)?,
                Some(percentage(weight)?),
            )),
            _ => None,
        }
    };
    let (first, p) = stop(first)?;
    let (second, q) = stop(second)?;
    let (p, q) = match (p, q) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(q)) => (1.0 - q, q),
        (Some(p), Some(q)) => (p, q),
    };
    let sum = p + q;
    if sum <= 0.0 {
        return None;
    }
    let p = p / sum;
    let q = q / sum;
    let alpha = first.3 as f64 / 255.0 * p + second.3 as f64 / 255.0 * q;
    if alpha == 0.0 {
        return Some(Color::TRANSPARENT);
    }
    let channel = |a: u8, b: u8| {
        ((a as f64 * first.3 as f64 / 255.0 * p + b as f64 * second.3 as f64 / 255.0 * q) / alpha)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Some(Color(
        channel(first.0, second.0),
        channel(first.1, second.1),
        channel(first.2, second.2),
        (alpha * sum.min(1.0) * 255.0).round().clamp(0.0, 255.0) as u8,
    ))
}

fn hex_color(value: &str) -> Option<Color> {
    let nibbles = value
        .chars()
        .map(|ch| ch.to_digit(16).map(|n| n as u8))
        .collect::<Option<Vec<_>>>()?;
    Some(match nibbles.as_slice() {
        [r, g, b] => Color(r * 17, g * 17, b * 17, 255),
        [r, g, b, a] => Color(r * 17, g * 17, b * 17, a * 17),
        [r1, r2, g1, g2, b1, b2] => Color(r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, 255),
        [r1, r2, g1, g2, b1, b2, a1, a2] => {
            Color(r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, a1 * 16 + a2)
        }
        _ => return None,
    })
}

fn rgb_color(arguments: &[Component]) -> Option<Color> {
    let args = non_space(arguments);
    let (r, g, b, a) = match args.as_slice() {
        [
            r,
            Component::Token(Token::Comma),
            g,
            Component::Token(Token::Comma),
            b,
        ] => (*r, *g, *b, None),
        [
            r,
            Component::Token(Token::Comma),
            g,
            Component::Token(Token::Comma),
            b,
            Component::Token(Token::Comma),
            a,
        ] => (*r, *g, *b, Some(*a)),
        [r, g, b] => (*r, *g, *b, None),
        [r, g, b, Component::Token(Token::Delim('/')), a] => (*r, *g, *b, Some(*a)),
        _ => return None,
    };
    let channel = |value: &Component, scale| {
        let value = match value {
            Component::Token(Token::Number(number)) => number.value * scale,
            Component::Token(Token::Percentage(number)) => number.value * 255.0 / 100.0,
            _ => return None,
        };
        value
            .is_finite()
            .then_some(value.round().clamp(0.0, 255.0) as u8)
    };
    Some(Color(
        channel(r, 1.0)?,
        channel(g, 1.0)?,
        channel(b, 1.0)?,
        if let Some(a) = a {
            channel(a, 255.0)?
        } else {
            255
        },
    ))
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

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinearGradient {
    /// Degrees, matching CSS: 0 points up, 90 points right.
    pub angle: f64,
    pub stops: Vec<(f64, Color)>,
}

pub(super) fn opacity(value: &Component) -> Option<f64> {
    let value = match value {
        Component::Token(Token::Number(number)) => number.value,
        Component::Token(Token::Percentage(number)) => number.value / 100.0,
        _ => return None,
    };
    value.is_finite().then(|| value.clamp(0.0, 1.0))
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

pub(super) fn linear_gradient(value: &Component, current: Color) -> Option<LinearGradient> {
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if !name.eq_ignore_ascii_case("linear-gradient") {
        return None;
    }
    let parts = arguments
        .split(|token| matches!(token, Component::Token(Token::Comma)))
        .collect::<Vec<_>>();
    if parts.len() < 2 {
        return None;
    }
    let first = non_space(parts[0]);
    let (angle, start) = match gradient_direction(&first) {
        Some(angle) => (angle, 1),
        None => (180.0, 0),
    };
    let mut stops = Vec::new();
    for part in &parts[start..] {
        let atoms = non_space(part);
        let (color_value, position) = match atoms.as_slice() {
            [value] => (color(value, current)?, None),
            [value, position] => (color(value, current)?, gradient_offset(position)),
            _ => return None,
        };
        stops.push((position, color_value));
    }
    if stops.len() < 2 {
        return None;
    }
    let mut positions = stops
        .iter()
        .map(|(position, _)| *position)
        .collect::<Vec<_>>();
    if positions[0].is_none() {
        positions[0] = Some(0.0);
    }
    let last = positions.len() - 1;
    if positions[last].is_none() {
        positions[last] = Some(1.0);
    }
    let mut index = 0;
    while index < positions.len() {
        if positions[index].is_some() {
            index += 1;
            continue;
        }
        let start = index - 1;
        let mut end = index;
        while positions[end].is_none() {
            end += 1;
        }
        let origin = positions[start].unwrap_or(0.0);
        let target = positions[end].unwrap_or(1.0);
        let step = (target - origin) / (end - start) as f64;
        for offset in start + 1..end {
            positions[offset] = Some(positions[offset - 1].unwrap_or(origin) + step);
        }
        index = end;
    }
    let mut previous = 0.0;
    let stops = positions
        .into_iter()
        .zip(stops)
        .map(|(position, (_, color_value))| {
            let position = position.unwrap_or(previous).clamp(0.0, 1.0).max(previous);
            previous = position;
            (position, color_value)
        })
        .collect();
    Some(LinearGradient { angle, stops })
}

fn gradient_direction(values: &[&Component]) -> Option<f64> {
    match values {
        [Component::Token(Token::Dimension(number, unit))] if number.value.is_finite() => {
            let degrees = match unit.to_ascii_lowercase().as_str() {
                "deg" => number.value,
                "grad" => number.value * 0.9,
                "rad" => number.value.to_degrees(),
                "turn" => number.value * 360.0,
                _ => return None,
            };
            Some(degrees.rem_euclid(360.0))
        }
        [Component::Token(Token::Ident(to)), side] if to.eq_ignore_ascii_case("to") => {
            let side = ident(side)?.to_ascii_lowercase();
            match side.as_str() {
                "top" => Some(0.0),
                "right" => Some(90.0),
                "bottom" => Some(180.0),
                "left" => Some(270.0),
                _ => None,
            }
        }
        [Component::Token(Token::Ident(to)), first, second] if to.eq_ignore_ascii_case("to") => {
            let first = ident(first)?.to_ascii_lowercase();
            let second = ident(second)?.to_ascii_lowercase();
            let pair = (first.as_str(), second.as_str());
            match pair {
                ("top", "right") | ("right", "top") => Some(45.0),
                ("bottom", "right") | ("right", "bottom") => Some(135.0),
                ("bottom", "left") | ("left", "bottom") => Some(225.0),
                ("top", "left") | ("left", "top") => Some(315.0),
                _ => None,
            }
        }
        _ => None,
    }
}

fn gradient_offset(value: &Component) -> Option<f64> {
    match value {
        Component::Token(Token::Percentage(number)) if number.value.is_finite() => {
            Some((number.value / 100.0).clamp(0.0, 1.0))
        }
        Component::Token(Token::Number(number)) if number.value == 0.0 => Some(0.0),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TransformOp {
    Translate(Length, Length),
    Scale(f64, f64),
    Rotate(f64),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BoxShadow {
    pub offset: [Length; 2],
    pub blur: f64,
    pub spread: f64,
    pub color: Color,
}

pub(super) fn transform_ops(values: &[&Component], units: Units) -> Option<Vec<TransformOp>> {
    let mut ops = Vec::new();
    for value in values {
        let Component::Function { name, arguments } = value else {
            return None;
        };
        let args = non_space(arguments)
            .into_iter()
            .filter(|value| !matches!(value, Component::Token(Token::Comma)))
            .collect::<Vec<_>>();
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
            "rotate" => match args.as_slice() {
                [value] => TransformOp::Rotate(angle(value)?),
                _ => return None,
            },
            _ => return None,
        };
        ops.push(op);
    }
    (!ops.is_empty()).then_some(ops)
}

fn scale_factor(value: &Component) -> Option<f64> {
    match value {
        Component::Token(Token::Number(number)) if number.value.is_finite() => Some(number.value),
        Component::Token(Token::Percentage(number)) if number.value.is_finite() => {
            Some(number.value / 100.0)
        }
        _ => None,
    }
}

pub(super) fn angle(value: &Component) -> Option<f64> {
    let Component::Token(Token::Dimension(number, unit)) = value else {
        return None;
    };
    if !number.value.is_finite() {
        return None;
    }
    let degrees = match unit.to_ascii_lowercase().as_str() {
        "deg" => number.value,
        "grad" => number.value * 0.9,
        "rad" => number.value.to_degrees(),
        "turn" => number.value * 360.0,
        _ => return None,
    };
    Some(degrees.rem_euclid(360.0))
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
    for value in values {
        if let Some(color_value) = color(value, current) {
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
    })
}

pub(super) fn aspect_ratio_value(values: &[&Component]) -> Option<f64> {
    let values = values
        .iter()
        .copied()
        .filter(|value| !matches!(value, Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("auto")))
        .collect::<Vec<_>>();
    match values.as_slice() {
        [Component::Token(Token::Number(number))] if number.value > 0.0 => Some(number.value),
        [
            Component::Token(Token::Number(numerator)),
            Component::Token(Token::Delim('/')),
            Component::Token(Token::Number(denominator)),
        ] if numerator.value > 0.0 && denominator.value > 0.0 => {
            Some(numerator.value / denominator.value)
        }
        _ => None,
    }
}
