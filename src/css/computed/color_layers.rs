//! CSS color-layers(). The first listed color is on top. Composite each
//! source over the accumulated backdrop using the selected blend operation.
use super::{Channels, Component, FloatColor, Space, Token, ident, non_space, parse_float};

pub(super) fn layers(values: &[Component]) -> Option<(String, Vec<&Component>)> {
    let values = non_space(values);
    let mut inputs = values
        .split(|v| matches!(v, Component::Token(Token::Comma)))
        .map(|part| match part {
            [color] => Some(*color),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let mut mode = "normal".to_owned();
    if let Some(first) = inputs.first().and_then(|v| ident(v))
        && crate::css::computed::keywords::BLEND
            .split_ascii_whitespace()
            .any(|keyword| first.eq_ignore_ascii_case(keyword))
    {
        mode = first.to_ascii_lowercase();
        inputs.remove(0);
    }
    (!inputs.is_empty()).then_some((mode, inputs))
}

pub(super) fn composite(
    values: &[Component],
    current: FloatColor,
    depth: usize,
) -> Option<FloatColor> {
    let (mode, inputs) = layers(values)?;
    let mut backdrop = FloatColor {
        space: Space::Srgb,
        channels: [0.0; 3],
        missing: [false; 4],
        legacy: false,
        alpha: 0.0,
    };
    for value in inputs.into_iter().rev() {
        let source = parse_float(value, current, depth)?;
        let a = source.alpha;
        let b = backdrop.alpha;
        let alpha = a + b * (1.0 - a);
        if alpha == 0.0 {
            continue;
        }
        // As with stacked background layers, composite in the output
        // gamut. Do not let negative channels darken the backdrop.
        let front = super::gamut_map(source);
        let back = backdrop.channels;
        let blended = blend(&mode, back, front);
        backdrop.channels = std::array::from_fn(|i| {
            (a * ((1.0 - b) * front[i] + b * blended[i]) + (1.0 - a) * b * back[i]) / alpha
        });
        backdrop.alpha = alpha;
    }
    Some(backdrop)
}

fn lum([r, g, b]: Channels) -> f64 {
    0.3 * r + 0.59 * g + 0.11 * b
}
fn extrema(c: Channels) -> (f64, f64) {
    (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]))
}
fn set_lum(c: Channels, l: f64) -> Channels {
    let delta = l - lum(c);
    let color = c.map(|v| v + delta);
    let (min, max) = extrema(color);
    let scale = if min < 0.0 && min < l {
        l / (l - min)
    } else if max > 1.0 && max > l {
        (1.0 - l) / (max - l)
    } else {
        1.0
    };
    color.map(|v| l + (v - l) * scale)
}
fn sat(c: Channels) -> f64 {
    let (min, max) = extrema(c);
    max - min
}
fn set_sat(c: Channels, s: f64) -> Channels {
    let (min, max) = extrema(c);
    if min == max {
        return [0.0; 3];
    }
    c.map(|v| (v - min) * s / (max - min))
}
fn hard_light(b: f64, s: f64) -> f64 {
    if s <= 0.5 {
        2.0 * b * s
    } else {
        1.0 - 2.0 * (1.0 - s) * (1.0 - b)
    }
}
fn blend(mode: &str, b: Channels, s: Channels) -> Channels {
    match mode {
        "hue" => set_lum(set_sat(s, sat(b)), lum(b)),
        "saturation" => set_lum(set_sat(b, sat(s)), lum(b)),
        "color" => set_lum(s, lum(b)),
        "luminosity" => set_lum(b, lum(s)),
        _ => std::array::from_fn(|i| {
            let (b, s) = (b[i], s[i]);
            match mode {
                "multiply" => b * s,
                "screen" => b + s - b * s,
                "overlay" => hard_light(s, b),
                "darken" => b.min(s),
                "lighten" => b.max(s),
                "color-dodge" if b <= 0.0 => 0.0,
                "color-dodge" if s >= 1.0 => 1.0,
                "color-dodge" => (b / (1.0 - s)).min(1.0),
                "color-burn" if b >= 1.0 => 1.0,
                "color-burn" if s <= 0.0 => 0.0,
                "color-burn" => 1.0 - ((1.0 - b) / s).min(1.0),
                "hard-light" => hard_light(b, s),
                "soft-light" if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
                "soft-light" => {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
                "difference" => (b - s).abs(),
                "exclusion" => b + s - 2.0 * b * s,
                _ => s,
            }
        }),
    }
}
