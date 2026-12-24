//! CSS Images 3 and 4 gradients. Parsing keeps lengths unresolved, because
//! percentages refer to the gradient box, which is known only to the painter.
use super::{
    Color, Component, Length, Token, Units,
    color_space::{self, FloatColor},
    ident, length, non_space,
    paint_image::position,
    serialized,
    values::{angle, signed_angle},
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RadialSize {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    Fixed(Length, Length),
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum GradientShape {
    /// Uses `LinearGradient::angle`.
    Linear,
    /// Signs of a corner; negative is left or top.
    Corner(f64, f64),
    Radial {
        circle: bool,
        size: RadialSize,
        center: [Length; 2],
    },
    Conic {
        from: f64,
        center: [Length; 2],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GradientStop {
    pub position: Option<Length>,
    /// `None` marks an interpolation hint.
    pub color: Option<Color>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinearGradient {
    /// Degrees, matching CSS: 0 points up, 90 points right.
    pub angle: f64,
    /// Offsets between 0 and 1, for painters that only draw simple gradients.
    pub stops: Vec<(f64, Color)>,
    pub shape: GradientShape,
    pub repeating: bool,
    pub exact: Vec<GradientStop>,
    /// Evenly spaced samples between neighboring colors, if they are not
    /// interpolated in sRGB.
    pub(crate) ramps: Vec<Vec<Color>>,
    pub(crate) css: String,
}

/// A painted offset along the gradient line, with straight alpha.
pub(crate) type PaintStop = (f64, [f64; 4]);

fn channels(color: Color) -> [f64; 4] {
    [color.0, color.1, color.2, color.3].map(|v| f64::from(v) / 255.0)
}

/// Interpolates premultiplied colors.
pub(crate) fn mix(a: [f64; 4], b: [f64; 4], at: f64) -> [f64; 4] {
    let alpha = a[3] + (b[3] - a[3]) * at;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let channel = |i: usize| (a[i] * a[3] * (1.0 - at) + b[i] * b[3] * at) / alpha;
    [channel(0), channel(1), channel(2), alpha]
}

impl LinearGradient {
    /// The stops for a gradient line of the given length, in ascending order.
    /// Offsets outside of 0 to 1 are kept.
    pub(crate) fn resolved(&self, line: f64) -> Vec<PaintStop> {
        let mut offsets: Vec<Option<f64>> = self
            .exact
            .iter()
            .map(|stop| {
                stop.position.map(|at| {
                    at.percent
                        + if line > 0.0 {
                            at.pixels / line
                        } else {
                            at.pixels.signum() * f64::from(at.pixels != 0.0) * 1e6
                        }
                })
            })
            .collect();
        if offsets.is_empty() {
            return Vec::new();
        }
        let last = offsets.len() - 1;
        offsets[0].get_or_insert(0.0);
        offsets[last].get_or_insert(1.0);
        let mut previous = f64::NEG_INFINITY;
        for offset in offsets.iter_mut().flatten() {
            *offset = offset.max(previous);
            previous = *offset;
        }
        let mut index = 0;
        while index < last {
            let next = (index + 1..=last)
                .find(|&i| offsets[i].is_some())
                .unwrap_or(last);
            let (a, b) = (offsets[index].unwrap_or(0.0), offsets[next].unwrap_or(1.0));
            for (step, i) in (index + 1..next).enumerate() {
                offsets[i] = Some(a + (b - a) * (step + 1) as f64 / (next - index) as f64);
            }
            index = next;
        }
        let mut result: Vec<PaintStop> = Vec::with_capacity(offsets.len());
        let mut hint = None;
        let mut pair = 0;
        for (stop, offset) in self.exact.iter().zip(offsets) {
            let offset = offset.unwrap_or(0.0);
            let Some(color) = stop.color else {
                hint = Some(offset);
                continue;
            };
            let color = channels(color);
            if let Some(&(start, from)) = result.last() {
                let ramp = self.ramps.get(pair).filter(|ramp| ramp.len() > 1);
                pair += 1;
                let hint = hint.take();
                let width = offset - start;
                let uneven = from[3] != color[3] && from[..3] != color[..3];
                if width > 0.0 && (ramp.is_some() || hint.is_some() || uneven) {
                    const STEPS: usize = 16;
                    for step in 0..=STEPS {
                        let at = step as f64 / STEPS as f64;
                        let progress = match hint.map(|hint| (hint - start) / width) {
                            None => at,
                            Some(middle) if middle <= 0.0 => f64::from(at > 0.0),
                            Some(middle) if middle >= 1.0 => f64::from(at >= 1.0),
                            Some(middle) => at.powf(0.5f64.ln() / middle.ln()),
                        };
                        let sample = if let Some(ramp) = ramp {
                            let place = progress * (ramp.len() - 1) as f64;
                            let low = (place as usize).min(ramp.len() - 2);
                            mix(
                                channels(ramp[low]),
                                channels(ramp[low + 1]),
                                place - low as f64,
                            )
                        } else {
                            mix(from, color, progress)
                        };
                        // Straight alpha painters must not tint a fade.
                        let sample = if sample[3] == 0.0 {
                            let rgb = if step == 0 { color } else { from };
                            [rgb[0], rgb[1], rgb[2], 0.0]
                        } else {
                            sample
                        };
                        result.push((start + width * at, sample));
                    }
                }
            }
            result.push((offset, color));
        }
        result
    }
}

fn corner(values: &[&Component]) -> Option<(Option<f64>, GradientShape)> {
    if let [value] = values {
        return Some((Some(signed_angle(value)?), GradientShape::Linear));
    }
    let [to, sides @ ..] = values else {
        return None;
    };
    if !ident(to)?.eq_ignore_ascii_case("to") || !(1..=2).contains(&sides.len()) {
        return None;
    }
    let (mut x, mut y) = (None, None);
    for side in sides {
        let slot = match ident(side)?.to_ascii_lowercase().as_str() {
            "left" => x.replace(-1.0),
            "right" => x.replace(1.0),
            "top" => y.replace(-1.0),
            "bottom" => y.replace(1.0),
            _ => return None,
        };
        if slot.is_some() {
            return None;
        }
    }
    Some(match (x, y) {
        (Some(x), Some(y)) => {
            // The exact direction depends on the shape of the box.
            let angle = f64::atan2(x, -y).to_degrees().rem_euclid(360.0);
            (Some(angle), GradientShape::Corner(x, y))
        }
        (Some(x), None) => (
            Some(if x > 0.0 { 90.0 } else { 270.0 }),
            GradientShape::Linear,
        ),
        (None, y) => (
            Some(if y == Some(-1.0) { 0.0 } else { 180.0 }),
            GradientShape::Linear,
        ),
    })
}

fn at_position<'a, 'b>(
    values: &'a [&'b Component],
    units: Units,
) -> Option<(&'a [&'b Component], Option<[Length; 2]>)> {
    let Some(index) = values
        .iter()
        .position(|v| ident(v).is_some_and(|s| s.eq_ignore_ascii_case("at")))
    else {
        return Some((values, None));
    };
    Some((
        &values[..index],
        Some(position(&values[index + 1..], units)?),
    ))
}

fn radial(values: &[&Component], units: Units) -> Option<(GradientShape, String)> {
    let (values, center) = at_position(values, units)?;
    let mut circle = None;
    let mut keyword = None;
    let mut lengths = Vec::new();
    for value in values {
        match ident(value).map(str::to_ascii_lowercase).as_deref() {
            Some(word @ ("circle" | "ellipse")) => {
                if circle.replace(word == "circle").is_some() {
                    return None;
                }
            }
            Some(word) => {
                let size = match word {
                    "closest-side" => RadialSize::ClosestSide,
                    "closest-corner" => RadialSize::ClosestCorner,
                    "farthest-side" => RadialSize::FarthestSide,
                    "farthest-corner" => RadialSize::FarthestCorner,
                    _ => return None,
                };
                if !lengths.is_empty() || keyword.replace((size, word.to_owned())).is_some() {
                    return None;
                }
            }
            None => {
                let size = length(value, units)?;
                if keyword.is_some() || size.pixels < 0.0 || size.percent < 0.0 {
                    return None;
                }
                lengths.push(size);
            }
        }
    }
    let mut text = Vec::new();
    let (circle, size) = match lengths.as_slice() {
        [] => {
            let (size, word) = keyword.unwrap_or((RadialSize::FarthestCorner, String::new()));
            if circle == Some(true) {
                text.push("circle".to_owned());
            }
            if !word.is_empty() && size != RadialSize::FarthestCorner {
                text.push(word);
            }
            (circle.unwrap_or(false), size)
        }
        [radius] if circle != Some(false) && radius.percent == 0.0 => {
            text.push(serialized::length(*radius));
            (true, RadialSize::Fixed(*radius, *radius))
        }
        [x, y] if circle != Some(true) => {
            text.push(format!(
                "{} {}",
                serialized::length(*x),
                serialized::length(*y)
            ));
            (false, RadialSize::Fixed(*x, *y))
        }
        _ => return None,
    };
    push_center(&mut text, center);
    Some((
        GradientShape::Radial {
            circle,
            size,
            center: center.unwrap_or([Length::percent(0.5); 2]),
        },
        text.join(" "),
    ))
}

fn push_center(text: &mut Vec<String>, center: Option<[Length; 2]>) {
    if let Some([x, y]) = center.filter(|at| *at != [Length::percent(0.5); 2]) {
        text.push(format!(
            "at {} {}",
            serialized::length(x),
            serialized::length(y)
        ));
    }
}

fn conic(values: &[&Component], units: Units) -> Option<(GradientShape, String)> {
    let (values, center) = at_position(values, units)?;
    let mut text = Vec::new();
    let from = match values {
        [] => 0.0,
        [word, value] if ident(word)?.eq_ignore_ascii_case("from") => {
            let from = signed_angle(value)?;
            if from != 0.0 {
                text.push(format!("from {}deg", serialized::number(from)));
            }
            from
        }
        _ => return None,
    };
    push_center(&mut text, center);
    Some((
        GradientShape::Conic {
            from,
            center: center.unwrap_or([Length::percent(0.5); 2]),
        },
        text.join(" "),
    ))
}

pub(super) fn parse(value: &Component, current: Color, units: Units) -> Option<LinearGradient> {
    parse_precise(value, current, None, units)
}

pub(super) fn parse_precise(
    value: &Component,
    current: Color,
    precise: Option<&FloatColor>,
    units: Units,
) -> Option<LinearGradient> {
    let Component::Function { name, arguments } = value else {
        return None;
    };
    let name = name.to_ascii_lowercase();
    let (repeating, kind) = match name.strip_prefix("repeating-") {
        Some(kind) => (true, kind),
        None => (false, name.as_str()),
    };
    let kind = match kind {
        "linear-gradient" => 0,
        "radial-gradient" => 1,
        "conic-gradient" => 2,
        _ => return None,
    };
    let units = Units {
        length_percentage: true,
        ..units
    };
    let parts = arguments
        .split(|token| matches!(token, Component::Token(Token::Comma)))
        .map(non_space)
        .collect::<Vec<_>>();
    // The first argument may combine a shape with an interpolation method.
    let mut geometry = parts.first()?.clone();
    let mut method = Vec::new();
    if let Some(start) = geometry
        .iter()
        .position(|v| ident(v).is_some_and(|s| s.eq_ignore_ascii_case("in")))
    {
        let count = if geometry
            .get(start + 3)
            .and_then(|v| ident(v))
            .is_some_and(|s| s.eq_ignore_ascii_case("hue"))
        {
            4
        } else {
            2
        };
        let end = (start + count).min(geometry.len());
        method = geometry.splice(start..end, []).collect();
    }
    let mut angle_value = 180.0;
    let shape = if geometry.is_empty() {
        None
    } else {
        match kind {
            0 => corner(&geometry).map(|(angle, shape)| {
                angle_value = angle.unwrap_or(180.0);
                let text = match shape {
                    GradientShape::Corner(x, y) => format!(
                        "to {} {}",
                        if y < 0.0 { "top" } else { "bottom" },
                        if x < 0.0 { "left" } else { "right" }
                    ),
                    _ if geometry.len() == 2 => match angle_value {
                        0.0 => "to top".into(),
                        90.0 => "to right".into(),
                        270.0 => "to left".into(),
                        _ => String::new(),
                    },
                    _ if angle_value == 180.0 => String::new(),
                    _ => format!("{}deg", serialized::number(angle_value)),
                };
                (shape, text)
            }),
            1 => radial(&geometry, units),
            _ => conic(&geometry, units),
        }
    };
    let first = usize::from(shape.is_some() || (geometry.is_empty() && !method.is_empty()));
    if first == 0 && !method.is_empty() {
        return None;
    }
    let (shape, prefix) = match shape {
        Some(shape) => shape,
        None => match kind {
            0 => (GradientShape::Linear, String::new()),
            1 => radial(&[], units)?,
            _ => conic(&[], units)?,
        },
    };
    let offset = |value: &Component| {
        if kind == 2 {
            if let Some(turn) = angle_offset(value) {
                return Some(Length::percent(turn));
            }
            // Only zero may omit its unit; a pixel length has no meaning here.
            return length(value, units).filter(|at| at.pixels == 0.0);
        }
        length(value, units)
    };
    let mut exact = Vec::new();
    let mut colors = Vec::new();
    let mut hint = true;
    for part in &parts[first..] {
        if let [value] = part.as_slice()
            && let Some(at) = offset(value)
        {
            // A hint must sit between two colors.
            if hint {
                return None;
            }
            hint = true;
            exact.push(GradientStop {
                position: Some(at),
                color: None,
            });
            continue;
        }
        hint = false;
        let places;
        let color = match part.as_slice() {
            [color, rest @ ..] if rest.len() <= 2 && rest.iter().all(|v| offset(v).is_some()) => {
                places = rest;
                *color
            }
            [rest @ .., color] if rest.len() <= 2 && rest.iter().all(|v| offset(v).is_some()) => {
                places = rest;
                *color
            }
            _ => return None,
        };
        let paint = color_space::resolve(color, current, precise, units)?.0;
        let mut push = |position| {
            exact.push(GradientStop {
                position,
                color: Some(paint),
            });
            colors.push(color);
        };
        if places.is_empty() {
            push(None);
        }
        for place in places {
            push(offset(place));
        }
    }
    if hint || colors.is_empty() || exact.len() > 1024 {
        return None;
    }
    if colors.len() == 1 && exact.len() == 1 {
        return None;
    }
    let (ramps, method) = color_space::gradient_ramps(&colors, current, precise, units, &method)?;
    let mut css = Vec::new();
    let head = [prefix, method]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !head.is_empty() {
        css.push(head);
    }
    let mut names = colors.iter();
    for stop in &exact {
        let at = stop.position.map(|at| {
            if kind == 2 && at.percent == 0.0 {
                "0%".into()
            } else {
                serialized::length(at)
            }
        });
        css.push(match (stop.color, at) {
            (Some(_), at) => {
                let color = color_space::resolve(names.next()?, current, precise, units)?;
                let color = color
                    .1
                    .as_deref()
                    .map_or_else(|| serialized::color(color.0), color_space::precise_css);
                at.map_or_else(|| color.clone(), |at| format!("{color} {at}"))
            }
            (None, at) => at?,
        });
    }
    let mut result = LinearGradient {
        angle: angle_value,
        stops: Vec::new(),
        shape,
        repeating,
        exact,
        ramps,
        css: format!("{name}({})", css.join(", ")),
    };
    result.stops = result
        .resolved(100.0)
        .into_iter()
        .map(|(at, c)| {
            let [r, g, b, a] = c.map(|v| (v * 255.0).round() as u8);
            (at.clamp(0.0, 1.0), Color(r, g, b, a))
        })
        .collect();
    Some(result)
}

fn angle_offset(value: &Component) -> Option<f64> {
    // Percentages and plain numbers are not angles.
    angle(value)?;
    Some(signed_angle(value)? / 360.0)
}

/// Picks the candidate of `image-set()` closest to one device pixel.
pub(super) fn image_set(value: &Component) -> Option<Component> {
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "image-set" | "-webkit-image-set"
    ) {
        return None;
    }
    let mut best: Option<(f64, &Component)> = None;
    for part in arguments.split(|v| matches!(v, Component::Token(Token::Comma))) {
        let values = non_space(part);
        let (image, rest) = values.split_first()?;
        let mut density = None;
        let mut supported = true;
        for value in rest {
            match value {
                Component::Token(Token::Dimension(n, unit)) if density.is_none() => {
                    let scale = match unit.to_ascii_lowercase().as_str() {
                        "x" | "dppx" => 1.0,
                        "dpi" => 1.0 / 96.0,
                        "dpcm" => 2.54 / 96.0,
                        _ => return None,
                    };
                    if n.value <= 0.0 {
                        return None;
                    }
                    density = Some(n.value * scale);
                }
                Component::Function { name, arguments } if name.eq_ignore_ascii_case("type") => {
                    let [Component::Token(Token::String(kind))] = non_space(arguments).as_slice()
                    else {
                        return None;
                    };
                    supported &= matches!(
                        kind.as_str(),
                        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"
                    );
                }
                _ => return None,
            }
        }
        let score = (density.unwrap_or(1.0) - 1.0).abs();
        if supported && best.is_none_or(|(old, _)| score < old) {
            best = Some((score, image));
        }
    }
    best.map(|(_, image)| match image {
        Component::Token(Token::String(url)) => Component::Token(Token::Url(url.clone())),
        image => image.clone(),
    })
}
