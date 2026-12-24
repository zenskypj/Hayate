//! CSS Color 4 absolute colors and Color 5 color-mix(). Conversion matrices,
//! transfer curves and chromatic adaptation follow the Color 4 reference:
//! https://www.w3.org/TR/css-color-4/#color-conversion-code
//! Keep floats (including out-of-gamut channels) through nested interpolation;
//! only the final paint color is gamut mapped and quantized to Hayate's sRGB RGBA.

use super::{
    Color, Component, NAMED, Numeric, Token, Units, angle, canonical_number, ident, non_space,
    number, numeric, scalar_units,
};

#[path = "color_interpolation.rs"]
mod interpolation;
#[path = "color_layers.rs"]
mod layers;
#[path = "color_serialization.rs"]
mod serialization;

use interpolation::mix;
use std::rc::Rc;

type Channels = [f64; 3];
type Matrix = [[f64; 3]; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    DisplayP3Linear,
    A98,
    ProPhoto,
    Rec2020,
    XyzD50,
    XyzD65,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

impl Space {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "srgb" => Self::Srgb,
            "srgb-linear" => Self::SrgbLinear,
            "display-p3" => Self::DisplayP3,
            "display-p3-linear" => Self::DisplayP3Linear,
            "a98-rgb" => Self::A98,
            "prophoto-rgb" => Self::ProPhoto,
            "rec2020" => Self::Rec2020,
            "xyz-d50" => Self::XyzD50,
            "xyz" | "xyz-d65" => Self::XyzD65,
            "lab" => Self::Lab,
            "lch" => Self::Lch,
            "oklab" => Self::Oklab,
            "oklch" => Self::Oklch,
            "hsl" => Self::Hsl,
            "hwb" => Self::Hwb,
            _ => return None,
        })
    }

    fn predefined(self) -> bool {
        !matches!(
            self,
            Self::Lab | Self::Lch | Self::Oklab | Self::Oklch | Self::Hsl | Self::Hwb
        )
    }

    fn hue_index(self) -> Option<usize> {
        match self {
            Self::Lch | Self::Oklch => Some(2),
            Self::Hsl | Self::Hwb => Some(0),
            _ => None,
        }
    }

    fn powerless_hue(self, channels: Channels) -> bool {
        match self {
            Self::Lch => channels[1] <= 0.0015,
            Self::Oklch => channels[1] <= 0.000004,
            Self::Hsl => channels[1] <= 0.00001,
            Self::Hwb => channels[1] + channels[2] >= 0.99999 - f64::EPSILON,
            _ => false,
        }
    }

    fn to_xyz(self, channels: Channels) -> Channels {
        match self {
            Self::Srgb => multiply(SRGB, channels.map(srgb_decode)),
            Self::SrgbLinear => multiply(SRGB, channels),
            Self::DisplayP3 => multiply(P3, channels.map(srgb_decode)),
            Self::DisplayP3Linear => multiply(P3, channels),
            Self::A98 => multiply(A98, channels.map(|v| signed_power(v, 563.0 / 256.0))),
            Self::ProPhoto => multiply(
                D50_TO_D65,
                multiply(PROPHOTO, channels.map(prophoto_decode)),
            ),
            Self::Rec2020 => multiply(REC2020, channels.map(|v| signed_power(v, 2.4))),
            Self::XyzD50 => multiply(D50_TO_D65, channels),
            Self::XyzD65 => channels,
            Self::Lab => multiply(D50_TO_D65, lab_to_xyz(channels)),
            Self::Lch => Self::Lab.to_xyz(polar_to_rectangular(channels)),
            Self::Oklab => multiply(
                LMS_TO_XYZ,
                multiply(OKLAB_TO_LMS, channels).map(|v| v * v * v),
            ),
            Self::Oklch => Self::Oklab.to_xyz(polar_to_rectangular(channels)),
            Self::Hsl => Self::Srgb.to_xyz(hsl_to_rgb(channels)),
            Self::Hwb => Self::Srgb.to_xyz(hwb_to_rgb(channels)),
        }
    }

    fn from_xyz(self, xyz: Channels) -> Channels {
        match self {
            Self::Srgb => multiply(XYZ_TO_SRGB, xyz).map(srgb_encode),
            Self::SrgbLinear => multiply(XYZ_TO_SRGB, xyz),
            Self::DisplayP3 => multiply(XYZ_TO_P3, xyz).map(srgb_encode),
            Self::DisplayP3Linear => multiply(XYZ_TO_P3, xyz),
            Self::A98 => multiply(XYZ_TO_A98, xyz).map(|v| signed_power(v, 256.0 / 563.0)),
            Self::ProPhoto => {
                multiply(XYZ_TO_PROPHOTO, multiply(D65_TO_D50, xyz)).map(prophoto_encode)
            }
            Self::Rec2020 => multiply(XYZ_TO_REC2020, xyz).map(|v| signed_power(v, 1.0 / 2.4)),
            Self::XyzD50 => multiply(D65_TO_D50, xyz),
            Self::XyzD65 => xyz,
            Self::Lab => xyz_to_lab(multiply(D65_TO_D50, xyz)),
            Self::Lch => rectangular_to_polar(Self::Lab.from_xyz(xyz)),
            Self::Oklab => multiply(LMS_TO_OKLAB, multiply(XYZ_TO_LMS, xyz).map(f64::cbrt)),
            Self::Oklch => rectangular_to_polar(Self::Oklab.from_xyz(xyz)),
            Self::Hsl => rgb_to_hsl(Self::Srgb.from_xyz(xyz)),
            Self::Hwb => rgb_to_hwb(Self::Srgb.from_xyz(xyz)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::css::computed) struct FloatColor {
    // Missing components act as zero for painting, but survive serialization
    // and borrow the other color's analogous components in interpolation.
    missing: [bool; 4],
    legacy: bool,
    space: Space,
    channels: Channels,
    alpha: f64,
}

impl FloatColor {
    fn rgba(color: Color) -> Self {
        Self {
            space: Space::Srgb,
            missing: [false; 4],
            legacy: true,
            channels: [color.0, color.1, color.2].map(|c| f64::from(c) / 255.0),
            alpha: f64::from(color.3) / 255.0,
        }
    }

    fn in_space(self, space: Space) -> Channels {
        if self.space == space {
            self.channels
        } else if space == Space::Hsl && self.space == Space::Srgb {
            rgb_to_hsl(self.channels)
        } else if space == Space::Hwb && self.space == Space::Srgb {
            rgb_to_hwb(self.channels)
        } else if space == Space::Srgb && self.space == Space::Hsl {
            hsl_to_rgb(self.channels)
        } else if space == Space::Srgb && self.space == Space::Hwb {
            hwb_to_rgb(self.channels)
        } else {
            space.from_xyz(self.space.to_xyz(self.channels))
        }
    }

    fn paint(self) -> Option<Color> {
        let rgb = gamut_map(self);
        if !rgb.iter().all(|value| value.is_finite()) || !self.alpha.is_finite() {
            return None;
        }
        let byte = |value: f64| (value * 255.0 + 1e-12).round().clamp(0.0, 255.0) as u8;
        Some(Color(
            byte(rgb[0]),
            byte(rgb[1]),
            byte(rgb[2]),
            byte(self.alpha),
        ))
    }
}

pub(super) fn parse(value: &Component, current: Color) -> Option<Color> {
    parse_float(value, FloatColor::rgba(current), 0)?.paint()
}

// Resolve lengths within math functions in the declaring element's context.
// Plain unitless colors need no copy and canvas parsing has no layout context.
fn contextual(value: &Component, units: Units) -> std::borrow::Cow<'_, Component> {
    use std::borrow::Cow;
    fn relative(v: &Component) -> bool {
        match v {
            Component::Token(Token::Dimension(_, unit)) => {
                !matches!(unit.as_str(), "deg" | "grad" | "rad" | "turn" | "px")
            }
            Component::Function { arguments, .. }
            | Component::Block {
                values: arguments, ..
            } => arguments.iter().any(relative),
            _ => false,
        }
    }
    fn resolve(v: &mut Component, units: Units) {
        match v {
            Component::Token(Token::Dimension(..)) => {
                if let Some(Numeric::Measure(length)) = numeric(v, units) {
                    let value = length.pixels;
                    *v = Component::Token(Token::Dimension(
                        crate::css::Number {
                            value,
                            spelling: value.to_string(),
                            integer: value.fract() == 0.0,
                        },
                        "px".into(),
                    ));
                }
            }
            Component::Function { arguments, .. }
            | Component::Block {
                values: arguments, ..
            } => arguments.iter_mut().for_each(|v| resolve(v, units)),
            _ => {}
        }
    }
    if relative(value) {
        let mut value = value.clone();
        resolve(&mut value, units);
        Cow::Owned(value)
    } else {
        Cow::Borrowed(value)
    }
}

pub(in crate::css::computed) fn resolve(
    value: &Component,
    current: Color,
    precise: Option<&FloatColor>,
    units: Units,
) -> Option<(Color, Option<Rc<FloatColor>>)> {
    let current = precise
        .copied()
        .unwrap_or_else(|| FloatColor::rgba(current));
    let result = parse_float(&contextual(value, units), current, 0)?;
    let paint = result.paint()?;
    let keep = !result.legacy
        || result.missing.iter().any(|v| *v)
        || result.space != Space::Srgb
        || result.channels != FloatColor::rgba(paint).channels
        || result.alpha != FloatColor::rgba(paint).alpha;
    Some((paint, keep.then(|| Rc::new(result))))
}

/// Computed serialization that keeps the authored color space.
pub(in crate::css::computed) fn precise_css(color: &FloatColor) -> String {
    color.css()
}

/// Samples for gradients that do not interpolate in sRGB, and the
/// interpolation method to serialize. Unspecified methods use Oklab once a
/// color without a legacy syntax takes part.
pub(in crate::css::computed) fn gradient_ramps(
    colors: &[&Component],
    current: Color,
    precise: Option<&FloatColor>,
    units: Units,
    method: &[&Component],
) -> Option<(Vec<Vec<Color>>, String)> {
    let current = precise
        .copied()
        .unwrap_or_else(|| FloatColor::rgba(current));
    let values = colors
        .iter()
        .map(|value| parse_float(&contextual(value, units), current, 0))
        .collect::<Option<Vec<_>>>()?;
    let legacy = values.iter().all(|color| color.legacy);
    let default = if legacy { Space::Srgb } else { Space::Oklab };
    let (space, hue) = if method.is_empty() {
        (default, "shorter")
    } else {
        interpolation::parse_method(method)?
    };
    let text = if space == default {
        String::new()
    } else if hue == "shorter" {
        format!("in {}", space.name())
    } else {
        format!("in {} {hue} hue", space.name())
    };
    if space == Space::Srgb {
        return Some((Vec::new(), text));
    }
    const SAMPLES: usize = 16;
    let ramps = values
        .windows(2)
        .map(|pair| {
            let [a, b] = [pair[0].converted(space), pair[1].converted(space)];
            (0..=SAMPLES)
                .map(|i| a.interpolate(b, i as f64 / SAMPLES as f64, hue).paint())
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    Some((ramps, text))
}

pub(in crate::css::computed) fn palette(value: &Component, units: Option<Units>) -> Option<String> {
    match units {
        Some(units) => serialization::palette(&contextual(value, units), 0, true),
        None => serialization::palette(value, 0, false),
    }
}

pub(in crate::css::computed) fn specified(value: &Component) -> Option<String> {
    serialization::specified(value, 0)
}

fn parse_float(value: &Component, current: FloatColor, depth: usize) -> Option<FloatColor> {
    if depth > 32 {
        return None;
    }
    match value {
        Component::Token(Token::Hash { value, .. }) => hex(value).map(FloatColor::rgba),
        Component::Token(Token::Ident(word)) => match word.to_ascii_lowercase().as_str() {
            "currentcolor" => Some(current),
            "transparent" => Some(FloatColor::rgba(Color::TRANSPARENT)),
            word if super::super::system_color(word).is_some() => {
                hex(super::super::system_color(word)?.0).map(FloatColor::rgba)
            }
            word => NAMED
                .binary_search_by_key(&word, |(name, _)| *name)
                .ok()
                .map(|index| {
                    let (r, g, b) = NAMED[index].1;
                    FloatColor::rgba(Color(r, g, b, 255))
                }),
        },
        Component::Function { name, arguments }
            if arguments
                .iter()
                .find(|v| !matches!(v, Component::Token(Token::Whitespace)))
                .and_then(ident)
                .is_some_and(|id| id.eq_ignore_ascii_case("from")) =>
        {
            relative(&name.to_ascii_lowercase(), arguments, current, depth + 1)
        }
        Component::Function { name, arguments } => match name.to_ascii_lowercase().as_str() {
            "rgb" | "rgba" => rgb(arguments, false),
            "hsl" | "hsla" => hue_color(arguments, Space::Hsl, false),
            "hwb" => hue_color(arguments, Space::Hwb, false),
            "lab" => lab_color(arguments, Space::Lab),
            "lch" => lab_color(arguments, Space::Lch),
            "oklab" => lab_color(arguments, Space::Oklab),
            "oklch" => lab_color(arguments, Space::Oklch),
            "color" => predefined_color(arguments),
            "contrast-color" => {
                let values = non_space(arguments);
                let [arg] = values.as_slice() else {
                    return None;
                };
                let color = parse_float(arg, current, depth + 1)?.paint()?;
                let [r, g, b] = FloatColor::rgba(color).channels.map(srgb_decode);
                let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let black = (luminance + 0.05) / 0.05;
                let white = 1.05 / (luminance + 0.05);
                Some(FloatColor::rgba(if black > white {
                    Color::BLACK
                } else {
                    Color::WHITE
                }))
            }
            "color-layers" => layers::composite(arguments, current, depth + 1),
            "color-mix" => mix(arguments, current, depth + 1),
            "light-dark" => {
                let values = non_space(arguments);
                let [light, Component::Token(Token::Comma), dark] = values.as_slice() else {
                    return None;
                };
                let light = parse_float(light, current, depth + 1)?;
                parse_float(dark, current, depth + 1)?;
                // Element styles already substitute the used color scheme.
                Some(light)
            }
            _ => None,
        },
        _ => None,
    }
}

// Channel keywords are numbers in the destination space, including inside calc().
// Substitute in a private copy so specified CSSOM retains the origin and alpha.
fn substitute_channels(
    values: &mut [Component],
    bindings: &[(&str, f64)],
    depth: usize,
) -> Option<()> {
    if depth > 32 {
        return None;
    }
    for value in values {
        match value {
            Component::Token(Token::Ident(name)) => {
                if let Some((_, n)) = bindings
                    .iter()
                    .find(|(key, _)| name.eq_ignore_ascii_case(key))
                {
                    *value = Component::Token(Token::Number(crate::css::Number {
                        value: *n,
                        integer: n.fract() == 0.0,
                        spelling: n.to_string(),
                    }));
                }
            }
            Component::Function { arguments, .. }
            | Component::Block {
                values: arguments, ..
            } => substitute_channels(arguments, bindings, depth + 1)?,
            _ => {}
        }
    }
    Some(())
}

fn relative(
    name: &str,
    input: &[Component],
    current: FloatColor,
    depth: usize,
) -> Option<FloatColor> {
    let values = non_space(input);
    let [_, origin, rest @ ..] = values.as_slice() else {
        return None;
    };
    let mut rest = rest;
    let origin = parse_float(origin, current, depth)?;
    if name == "alpha" {
        let [Component::Token(Token::Delim('/')), alpha] = rest else {
            return None;
        };
        let mut value = (*alpha).clone();
        substitute_channels(
            std::slice::from_mut(&mut value),
            &[("alpha", origin.alpha)],
            0,
        )?;
        let mut result = origin;
        result.legacy = false;
        result.missing[3] = none(alpha)
            || (ident(alpha).is_some_and(|v| v.eq_ignore_ascii_case("alpha")) && origin.missing[3]);
        result.alpha = channel(&value, 1.0, 1.0)?.clamp(0.0, 1.0);
        return Some(result);
    }
    let space = match name {
        "rgb" | "rgba" => Space::Srgb,
        "hsla" => Space::Hsl,
        "color" => {
            let (id, tail) = rest.split_first()?;
            rest = tail;
            let space = Space::parse(ident(id)?)?;
            if !space.predefined() {
                return None;
            }
            space
        }
        "hsl" | "hwb" | "lab" | "lch" | "oklab" | "oklch" => Space::parse(name)?,
        _ => return None,
    };
    if !matches!(
        rest,
        [_, _, _] | [_, _, _, Component::Token(Token::Delim('/')), _]
    ) {
        return None;
    }
    let origin = origin.converted(space);
    let mut channels = origin.channels;
    let keys = match space {
        Space::Hsl | Space::Hwb => {
            channels[1] *= 100.0;
            channels[2] *= 100.0;
            if space == Space::Hsl {
                ["h", "s", "l"]
            } else {
                ["h", "w", "b"]
            }
        }
        Space::Lab | Space::Oklab => ["l", "a", "b"],
        Space::Lch | Space::Oklch => ["l", "c", "h"],
        Space::XyzD50 | Space::XyzD65 => ["x", "y", "z"],
        _ => {
            if name != "color" {
                channels = channels.map(|c| c * 255.0)
            }
            ["r", "g", "b"]
        }
    };
    let mut resolved: Vec<_> = rest.iter().copied().cloned().collect();
    for token in &mut resolved {
        if let Some(keyword) = ident(token) {
            let mut bindings = [keys[0], keys[1], keys[2], "alpha"].into_iter().enumerate();
            if bindings.any(|(i, key)| origin.missing[i] && keyword.eq_ignore_ascii_case(key)) {
                *token = Component::Token(Token::Ident("none".into()));
            }
        }
    }
    substitute_channels(
        &mut resolved,
        &[
            (keys[0], channels[0]),
            (keys[1], channels[1]),
            (keys[2], channels[2]),
            ("alpha", origin.alpha),
        ],
        0,
    )?;
    let mut result = match space {
        Space::Hsl | Space::Hwb => hue_color(&resolved, space, true)?,
        Space::Lab | Space::Lch | Space::Oklab | Space::Oklch => lab_color(&resolved, space)?,
        _ if name == "color" => {
            resolved.insert(0, values[2].clone());
            predefined_color(&resolved)?
        }
        _ => rgb(&resolved, true)?,
    };
    result.legacy = false;
    if rest.len() == 3 {
        result.missing[3] = origin.missing[3];
        result.alpha = origin.alpha
    }
    Some(result)
}

fn hex(value: &str) -> Option<Color> {
    let values = value
        .chars()
        .map(|ch| ch.to_digit(16).map(|v| v as u8))
        .collect::<Option<Vec<_>>>()?;
    Some(match values.as_slice() {
        [r, g, b] => Color(r * 17, g * 17, b * 17, 255),
        [r, g, b, a] => Color(r * 17, g * 17, b * 17, a * 17),
        [r1, r2, g1, g2, b1, b2] => Color(r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, 255),
        [r1, r2, g1, g2, b1, b2, a1, a2] => {
            Color(r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, a1 * 16 + a2)
        }
        _ => return None,
    })
}

fn none(value: &Component) -> bool {
    ident(value).is_some_and(|v| v.eq_ignore_ascii_case("none"))
}

fn component(value: &Component) -> Option<Numeric> {
    if !matches!(
        value,
        Component::Token(Token::Number(_) | Token::Percentage(_)) | Component::Function { .. }
    ) {
        return None;
    }
    match numeric(value, scalar_units())? {
        Numeric::Scalar(value) => Some(Numeric::Scalar(canonical_number(value))),
        Numeric::Percentage(value) => Some(Numeric::Percentage(canonical_number(value))),
        _ => None,
    }
}

fn channel(value: &Component, number_scale: f64, percent_scale: f64) -> Option<f64> {
    if none(value) {
        return Some(0.0);
    }
    match component(value)? {
        Numeric::Scalar(value) => Some(value * number_scale),
        Numeric::Percentage(value) => Some(value * percent_scale),
        _ => None,
    }
}

fn percentage(value: &Component) -> Option<f64> {
    match component(value)? {
        Numeric::Percentage(value) => Some(value),
        _ => None,
    }
}

fn hue(value: &Component) -> Option<f64> {
    if none(value) {
        return Some(0.0);
    }
    angle(value)
        .or_else(|| number(value))
        .map(|value| value.rem_euclid(360.0))
}

struct Arguments<'a> {
    channels: [&'a Component; 3],
    alpha: f64,
    missing: [bool; 4],
    legacy: bool,
}

fn arguments<'a>(values: &[&'a Component], legacy: bool) -> Option<Arguments<'a>> {
    let (channels, alpha, commas) = match values {
        [a, b, c] => ([*a, *b, *c], None, false),
        [a, b, c, Component::Token(Token::Delim('/')), alpha] => {
            ([*a, *b, *c], Some(*alpha), false)
        }
        [
            a,
            Component::Token(Token::Comma),
            b,
            Component::Token(Token::Comma),
            c,
        ] if legacy => ([*a, *b, *c], None, true),
        [
            a,
            Component::Token(Token::Comma),
            b,
            Component::Token(Token::Comma),
            c,
            Component::Token(Token::Comma),
            alpha,
        ] if legacy => ([*a, *b, *c], Some(*alpha), true),
        _ => return None,
    };
    let missing = [
        none(channels[0]),
        none(channels[1]),
        none(channels[2]),
        alpha.is_some_and(none),
    ];
    if commas && missing.iter().any(|v| *v) {
        return None;
    }
    let alpha = match alpha {
        Some(value) => channel(value, 1.0, 1.0)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    Some(Arguments {
        channels,
        alpha,
        missing,
        legacy: commas,
    })
}

fn rgb(values: &[Component], relative: bool) -> Option<FloatColor> {
    let values = non_space(values);
    let Arguments {
        channels,
        alpha,
        legacy,
        missing,
    } = arguments(&values, true)?;
    if legacy {
        let percentages =
            channels.map(|value| matches!(component(value), Some(Numeric::Percentage(_))));
        if percentages.iter().any(|value| *value != percentages[0]) {
            return None;
        }
    }
    let rgb = |v| {
        let value = channel(v, 1.0 / 255.0, 1.0)?;
        Some(if relative {
            value
        } else {
            value.clamp(0.0, 1.0)
        })
    };
    Some(FloatColor {
        missing,
        legacy: !relative,
        space: Space::Srgb,
        channels: [rgb(channels[0])?, rgb(channels[1])?, rgb(channels[2])?],
        alpha,
    })
}

fn hue_color(values: &[Component], space: Space, relative: bool) -> Option<FloatColor> {
    let values = non_space(values);
    let Arguments {
        channels,
        alpha,
        legacy,
        missing,
    } = arguments(&values, space == Space::Hsl)?;
    let second = if legacy {
        percentage(channels[1])?
    } else {
        channel(channels[1], 0.01, 1.0)?
    };
    let third = if legacy {
        percentage(channels[2])?
    } else {
        channel(channels[2], 0.01, 1.0)?
    };
    Some(FloatColor {
        missing,
        legacy: !relative,
        space,
        channels: [
            hue(channels[0])?,
            // HWB values above 100% participate in white/(white+black).
            // Clamping them individually changes the resulting gray.
            if relative || missing.contains(&true) {
                second
            } else if space == Space::Hwb {
                second.max(0.0)
            } else {
                second.clamp(0.0, 1.0)
            },
            if relative || missing.contains(&true) {
                third
            } else if space == Space::Hwb {
                third.max(0.0)
            } else {
                third.clamp(0.0, 1.0)
            },
        ],
        alpha,
    })
}

fn lab_color(values: &[Component], space: Space) -> Option<FloatColor> {
    let values = non_space(values);
    let Arguments {
        channels,
        alpha,
        missing,
        ..
    } = arguments(&values, false)?;
    let ok = matches!(space, Space::Oklab | Space::Oklch);
    let polar = space.hue_index().is_some();
    let lightness_scale = if ok { 1.0 } else { 100.0 };
    let chroma_scale = if ok {
        0.4
    } else if polar {
        150.0
    } else {
        125.0
    };
    let second = channel(channels[1], 1.0, chroma_scale)?;
    Some(FloatColor {
        missing,
        legacy: false,
        space,
        channels: [
            channel(channels[0], 1.0, lightness_scale)?.clamp(0.0, lightness_scale),
            if polar { second.max(0.0) } else { second },
            if polar {
                hue(channels[2])?
            } else {
                channel(channels[2], 1.0, chroma_scale)?
            },
        ],
        alpha,
    })
}

fn predefined_color(values: &[Component]) -> Option<FloatColor> {
    let values = non_space(values);
    let (name, rest) = values.split_first()?;
    let space = Space::parse(ident(name)?)?;
    if !space.predefined() {
        return None;
    }
    let Arguments {
        channels,
        alpha,
        missing,
        ..
    } = arguments(rest, false)?;
    Some(FloatColor {
        missing,
        legacy: false,
        space,
        channels: [
            channel(channels[0], 1.0, 1.0)?,
            channel(channels[1], 1.0, 1.0)?,
            channel(channels[2], 1.0, 1.0)?,
        ],
        alpha,
    })
}

fn fix_hues(a: f64, b: f64, method: &str) -> (f64, f64) {
    let (mut a, mut b) = (a.rem_euclid(360.0), b.rem_euclid(360.0));
    let difference = b - a;
    match method {
        "shorter" => {
            if difference > 180.0 {
                a += 360.0
            } else if difference < -180.0 {
                b += 360.0
            }
        }
        "longer" => {
            if difference > 0.0 && difference < 180.0 {
                a += 360.0
            } else if difference <= 0.0 && difference > -180.0 {
                b += 360.0
            }
        }
        "increasing" if b < a => b += 360.0,
        "decreasing" if a < b => a += 360.0,
        _ => {}
    }
    (a, b)
}

// CSS Color 4 local-MINDE gamut mapping, with the sRGB output destination.
// https://www.w3.org/TR/css-color-4/#binsearch
fn gamut_map(color: FloatColor) -> Channels {
    let rgb = color.in_space(Space::Srgb);
    let in_gamut = |rgb: Channels| rgb.iter().all(|c| (-0.0000001..=1.0000001).contains(c));
    let clip = |rgb: Channels| rgb.map(|c| c.clamp(0.0, 1.0));
    if in_gamut(rgb) {
        return clip(rgb);
    }
    let origin = color.in_space(Space::Oklch);
    if origin[0] >= 1.0 {
        return [1.0; 3];
    }
    if origin[0] <= 0.0 {
        return [0.0; 3];
    }
    let mut minimum = 0.0;
    let mut maximum = origin[1];
    let mut minimum_in_gamut = true;
    let mut clipped = clip(rgb);
    // The iteration bound also limits work for unusually large finite chroma.
    for _ in 0..96 {
        if maximum - minimum <= 0.0001 {
            break;
        }
        let chroma = (minimum + maximum) / 2.0;
        let current = [origin[0], chroma, origin[2]];
        let rgb = Space::Srgb.from_xyz(Space::Oklch.to_xyz(current));
        if minimum_in_gamut && in_gamut(rgb) {
            minimum = chroma;
            continue;
        }
        clipped = clip(rgb);
        let clipped_lab = Space::Oklab.from_xyz(Space::Srgb.to_xyz(clipped));
        let lab = polar_to_rectangular(current);
        let difference = (lab[0] - clipped_lab[0])
            .hypot(lab[1] - clipped_lab[1])
            .hypot(lab[2] - clipped_lab[2]);
        if difference < 0.02 {
            if 0.02 - difference < 0.0001 {
                return clipped;
            }
            minimum_in_gamut = false;
            minimum = chroma;
        } else {
            maximum = chroma
        }
    }
    clipped
}

fn signed_power(value: f64, exponent: f64) -> f64 {
    value.abs().powf(exponent).copysign(value)
}
fn srgb_decode(value: f64) -> f64 {
    if value.abs() <= 0.04045 {
        value / 12.92
    } else {
        signed_power((value.abs() + 0.055) / 1.055, 2.4).copysign(value)
    }
}
fn srgb_encode(value: f64) -> f64 {
    if value.abs() <= 0.0031308 {
        12.92 * value
    } else {
        (1.055 * value.abs().powf(1.0 / 2.4) - 0.055).copysign(value)
    }
}
fn prophoto_decode(value: f64) -> f64 {
    if value.abs() <= 16.0 / 512.0 {
        value / 16.0
    } else {
        signed_power(value, 1.8)
    }
}
fn prophoto_encode(value: f64) -> f64 {
    if value.abs() <= 1.0 / 512.0 {
        value * 16.0
    } else {
        signed_power(value, 1.0 / 1.8)
    }
}

fn multiply(matrix: Matrix, channels: Channels) -> Channels {
    matrix.map(|row| row[0] * channels[0] + row[1] * channels[1] + row[2] * channels[2])
}

const fn inverse(m: Matrix) -> Matrix {
    let a = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let b = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let determinant = m[0][0] * a + m[0][1] * b + m[0][2] * c;
    [
        [
            a / determinant,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) / determinant,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) / determinant,
        ],
        [
            b / determinant,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) / determinant,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) / determinant,
        ],
        [
            c / determinant,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) / determinant,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / determinant,
        ],
    ]
}

fn hsl_to_rgb([hue, saturation, lightness]: Channels) -> Channels {
    let chroma = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|offset| {
        let k = (offset + hue / 30.0).rem_euclid(12.0);
        lightness - chroma * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

fn rgb_to_hwb(rgb: Channels) -> Channels {
    // Unlike HSL, HWB does not rotate the hue for a negative saturation.
    let [h, _, l] = rgb_to_hsl(rgb);
    [
        if !(0.0..=1.0).contains(&l) {
            (h + 180.0).rem_euclid(360.0)
        } else {
            h
        },
        rgb.into_iter().fold(f64::INFINITY, f64::min),
        1.0 - rgb.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ]
}

fn rgb_to_hsl([r, g, b]: Channels) -> Channels {
    let maximum = r.max(g).max(b);
    let minimum = r.min(g).min(b);
    let lightness = (maximum + minimum) / 2.0;
    let delta = maximum - minimum;
    if delta.abs() < 1e-12 {
        return [0.0, 0.0, lightness];
    }
    let mut hue = if maximum == r {
        (g - b) / delta
    } else if maximum == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    } * 60.0;
    let mut saturation = if lightness == 0.0 || lightness == 1.0 {
        0.0
    } else {
        delta / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    if saturation < 0.0 {
        saturation = -saturation;
        hue += 180.0
    }
    [hue.rem_euclid(360.0), saturation, lightness]
}

fn hwb_to_rgb([hue, white, black]: Channels) -> Channels {
    if white + black >= 1.0 {
        return [white / (white + black); 3];
    }
    hsl_to_rgb([hue, 1.0, 0.5]).map(|value| value * (1.0 - white - black) + white)
}

fn rectangular_to_polar([lightness, a, b]: Channels) -> Channels {
    [
        lightness,
        a.hypot(b),
        b.atan2(a).to_degrees().rem_euclid(360.0),
    ]
}

fn polar_to_rectangular([lightness, chroma, hue]: Channels) -> Channels {
    [
        lightness,
        chroma * hue.to_radians().cos(),
        chroma * hue.to_radians().sin(),
    ]
}

const D50: Channels = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
const EPSILON: f64 = 216.0 / 24389.0;
const KAPPA: f64 = 24389.0 / 27.0;

fn lab_to_xyz([lightness, a, b]: Channels) -> Channels {
    let y = (lightness + 16.0) / 116.0;
    let f = [y + a / 500.0, y, y - b / 200.0];
    std::array::from_fn(|i| {
        let cube = f[i].powi(3);
        D50[i]
            * if cube > EPSILON {
                cube
            } else {
                (116.0 * f[i] - 16.0) / KAPPA
            }
    })
}

fn xyz_to_lab(xyz: Channels) -> Channels {
    let f: Channels = std::array::from_fn(|i| {
        let value = xyz[i] / D50[i];
        if value > EPSILON {
            value.cbrt()
        } else {
            (KAPPA * value + 16.0) / 116.0
        }
    });
    [
        116.0 * f[1] - 16.0,
        500.0 * (f[0] - f[1]),
        200.0 * (f[1] - f[2]),
    ]
}

const SRGB: Matrix = [
    [506752.0 / 1228815.0, 87881.0 / 245763.0, 12673.0 / 70218.0],
    [87098.0 / 409605.0, 175762.0 / 245763.0, 12673.0 / 175545.0],
    [7918.0 / 409605.0, 87881.0 / 737289.0, 1001167.0 / 1053270.0],
];
const P3: Matrix = [
    [
        608311.0 / 1250200.0,
        189793.0 / 714400.0,
        198249.0 / 1000160.0,
    ],
    [
        35783.0 / 156275.0,
        247089.0 / 357200.0,
        198249.0 / 2500400.0,
    ],
    [0.0, 32229.0 / 714400.0, 5220557.0 / 5000800.0],
];
const A98: Matrix = [
    [
        573536.0 / 994567.0,
        263643.0 / 1420810.0,
        187206.0 / 994567.0,
    ],
    [
        591459.0 / 1989134.0,
        6239551.0 / 9945670.0,
        374412.0 / 4972835.0,
    ],
    [
        53769.0 / 1989134.0,
        351524.0 / 4972835.0,
        4929758.0 / 4972835.0,
    ],
];
const PROPHOTO: Matrix = [
    [0.7977666449006423, 0.13518129740053308, 0.0313477341283922],
    [0.2880748288194013, 0.711835234241873, 0.00008993693872564],
    [0.0, 0.0, 0.8251046025104602],
];
const REC2020: Matrix = [
    [
        63426534.0 / 99577255.0,
        20160776.0 / 139408157.0,
        47086771.0 / 278816314.0,
    ],
    [
        26158966.0 / 99577255.0,
        472592308.0 / 697040785.0,
        8267143.0 / 139408157.0,
    ],
    [0.0, 19567812.0 / 697040785.0, 295819943.0 / 278816314.0],
];
const D65_TO_D50: Matrix = [
    [
        1.0479297925449969,
        0.022946870601609652,
        -0.05019226628920524,
    ],
    [
        0.02962780877005599,
        0.9904344267538799,
        -0.017073799063418826,
    ],
    [
        -0.009243040646204504,
        0.015055191490298152,
        0.7518742814281371,
    ],
];
const D50_TO_D65: Matrix = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [
        -0.0283697093338637,
        1.0099953980813041,
        0.021041441191917323,
    ],
    [
        0.012314014864481998,
        -0.020507649298898964,
        1.330365926242124,
    ],
];
const XYZ_TO_LMS: Matrix = [
    [0.819022437996703, 0.3619062600528904, -0.1288737815209879],
    [0.0329836539323885, 0.9292868615863434, 0.0361446663506424],
    [0.0481771893596242, 0.2642395317527308, 0.6335478284694309],
];
const LMS_TO_OKLAB: Matrix = [
    [0.210454268309314, 0.7936177747023054, -0.0040720430116193],
    [1.9779985324311684, -2.42859224204858, 0.450593709617411],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const LMS_TO_XYZ: Matrix = inverse(XYZ_TO_LMS);
const OKLAB_TO_LMS: Matrix = inverse(LMS_TO_OKLAB);
const XYZ_TO_SRGB: Matrix = inverse(SRGB);
const XYZ_TO_P3: Matrix = inverse(P3);
const XYZ_TO_A98: Matrix = inverse(A98);
const XYZ_TO_PROPHOTO: Matrix = inverse(PROPHOTO);
const XYZ_TO_REC2020: Matrix = inverse(REC2020);
