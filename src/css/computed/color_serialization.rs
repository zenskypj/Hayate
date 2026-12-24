//! Keep specified color expressions distinct from computed color coordinates.
//! Gamut mapping and 8-bit quantization apply only to legacy RGB serialization.
use super::{
    Color, Component, FloatColor, Space, Token, ident, interpolation::parse_mix, non_space,
    parse_float,
};
use crate::css::computed::{
    math_serialization::{math, number, raw},
    serialized::color,
};

impl Space {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::SrgbLinear => "srgb-linear",
            Self::DisplayP3 => "display-p3",
            Self::DisplayP3Linear => "display-p3-linear",
            Self::A98 => "a98-rgb",
            Self::ProPhoto => "prophoto-rgb",
            Self::Rec2020 => "rec2020",
            Self::XyzD50 => "xyz-d50",
            Self::XyzD65 => "xyz-d65",
            Self::Lab => "lab",
            Self::Lch => "lch",
            Self::Oklab => "oklab",
            Self::Oklch => "oklch",
            Self::Hsl => "hsl",
            Self::Hwb => "hwb",
        }
    }
}

fn function(name: &str, parts: &[String; 3], alpha: Option<String>) -> String {
    let mut result = format!("{name}{}", parts.join(" "));
    if let Some(a) = alpha {
        result.push_str(" / ");
        result.push_str(&a);
    }
    result.push(')');
    result
}

impl FloatColor {
    pub(in crate::css::computed) fn css(self) -> String {
        let missing = self.missing.contains(&true);
        if self.legacy && !missing {
            return color(self.paint().unwrap_or(Color::TRANSPARENT));
        }
        if matches!(self.space, Space::Hsl | Space::Hwb) && !missing {
            return self.converted(Space::Srgb).css();
        }
        self.coordinates(&[], false)
    }

    fn coordinates(self, input: &[&Component], rgb: bool) -> String {
        let space = self.space;
        let start = if rgb {
            "rgb(".into()
        } else if space.predefined() {
            format!("color({} ", space.name())
        } else {
            format!("{}(", space.name())
        };
        let parts = std::array::from_fn(|i| {
            if let Some(value @ Component::Function { .. }) = input.get(i) {
                return math(value);
            }
            if self.missing[i] {
                return "none".into();
            }
            if matches!(space, Space::Hsl | Space::Hwb) && i != 0 {
                let unit = if self.missing.contains(&true) {
                    "%"
                } else {
                    ""
                };
                // A deferred HSL function retains the authored lightness until
                // the computed value can be converted to RGB.
                let channel = if space == Space::Hsl && i == 2 {
                    input
                        .get(i)
                        .and_then(|v| super::channel(v, 0.01, 1.0))
                        .unwrap_or(self.channels[i])
                } else {
                    self.channels[i]
                };
                return format!("{}{unit}", number(channel * 100.0));
            }
            if self.channels[i].abs() == f64::from(f32::MAX) {
                return if self.channels[i].is_sign_negative() {
                    "calc(-infinity)"
                } else {
                    "calc(infinity)"
                }
                .into();
            }
            if space.hue_index() == Some(i) && self.channels[i] != 0.0 {
                let shift = 10.0_f64.powf(5.0 - self.channels[i].abs().log10().floor());
                return number((self.channels[i] * shift).round() / shift);
            }
            number(self.channels[i] * if rgb { 255.0 } else { 1.0 })
        });
        let alpha = if let Some(value @ Component::Function { .. }) = input.get(3) {
            Some(math(value))
        } else if self.missing[3] {
            Some("none".into())
        } else if self.alpha != 1.0 {
            Some(number(self.alpha))
        } else {
            None
        };
        function(&start, &parts, alpha)
    }
}

pub(super) fn palette(value: &Component, depth: usize, computed: bool) -> Option<String> {
    if depth > 32 {
        return None;
    }
    if let Some(word) = ident(value) {
        if word.starts_with("--") {
            return Some(raw(value));
        }
        let key = word.to_ascii_lowercase();
        return matches!(key.as_str(), "normal" | "light" | "dark").then_some(key);
    }
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if !name.eq_ignore_ascii_case("palette-mix") {
        return None;
    }
    mix(arguments, depth, Some(computed))
}

// palette-mix and color-mix share the stop grammar. Palette weights keep
// explicitly authored equal percentages if they do not total 100%.
fn mix(arguments: &[Component], depth: usize, palette_mode: Option<bool>) -> Option<String> {
    let mix = parse_mix(arguments)?;
    let mut result = Vec::new();
    if mix.space != Space::Oklab {
        let method = if mix.method == "shorter" {
            String::new()
        } else {
            format!(" {} hue", mix.method)
        };
        result.push(format!("in {}{method}", mix.space.name()));
    }
    let mut sum = 0.0;
    let mut automatic = 0;
    let mut has_math = false;
    let mut weights = Vec::new();
    for (_, weight) in &mix.stops {
        weights.push(match weight {
            None => {
                automatic += 1;
                None
            }
            Some(Component::Token(Token::Percentage(n))) => {
                sum += n.value;
                Some(n.value)
            }
            Some(v) if palette_mode == Some(true) => {
                let percent = 100.0 * super::percentage(v)?.clamp(0.0, 1.0);
                sum += percent;
                Some(percent)
            }
            _ => {
                has_math = true;
                None
            }
        });
    }
    let share = if automatic > 0 {
        (100.0_f64 - sum).max(0.0) / f64::from(automatic)
    } else {
        0.0
    };
    let uniform = !has_math
        && (automatic > 0 || sum == 100.0 || (sum > 100.0 && palette_mode.is_none()))
        && weights
            .iter()
            .all(|w| w.unwrap_or(share) == weights[0].unwrap_or(share));
    for ((stop, weight), n) in mix.stops.into_iter().zip(weights) {
        let mut value = match palette_mode {
            Some(computed) => palette(stop, depth + 1, computed)?,
            None => specified(stop, depth + 1)?,
        };
        if !uniform {
            if let Some(v @ Component::Function { .. }) = weight
                && palette_mode != Some(true)
            {
                value.push(' ');
                value.push_str(&math(v));
            } else if n.is_some() || !has_math {
                value.push_str(&format!(" {}%", number(n.unwrap_or(share))));
            }
        }
        result.push(value);
    }
    let name = if palette_mode.is_some() {
        "palette-mix"
    } else {
        "color-mix"
    };
    Some(format!("{name}({})", result.join(", ")))
}

pub(super) fn specified(value: &Component, depth: usize) -> Option<String> {
    if depth > 32 {
        return None;
    }
    let Component::Function { name, arguments } = value else {
        return match value {
            Component::Token(Token::Ident(key)) => Some(key.to_ascii_lowercase()),
            Component::Token(Token::Hash { .. }) => Some(color(super::parse(value, Color::BLACK)?)),
            _ => None,
        };
    };
    let args = non_space(arguments);
    let lower = name.to_ascii_lowercase();
    let name = match lower.as_str() {
        "rgba" => "rgb",
        "hsla" => "hsl",
        other => other,
    };
    if args
        .first()
        .and_then(|v| ident(v))
        .is_some_and(|v| v.eq_ignore_ascii_case("from"))
    {
        let [_, origin, rest @ ..] = args.as_slice() else {
            return None;
        };
        let origin = specified(origin, depth + 1)?;
        let mut parts = Vec::new();
        for (i, value) in rest.iter().enumerate() {
            parts.push(match value {
                Component::Token(Token::Ident(id)) if name == "color" && i == 0 => {
                    Space::parse(id)?.name().into()
                }
                Component::Token(Token::Ident(id)) => id.to_ascii_lowercase(),
                Component::Function { .. } => math(value),
                _ => raw(value),
            });
        }
        return Some(format!("{name}(from {origin} {})", parts.join(" ")));
    }
    match name {
        "color-layers" => {
            let (mode, inputs) = super::layers::layers(arguments)?;
            let mut parts = Vec::new();
            if mode != "normal" {
                parts.push(mode);
            }
            for input in inputs {
                parts.push(specified(input, depth + 1)?);
            }
            return Some(format!("color-layers({})", parts.join(", ")));
        }
        "color-mix" => return mix(arguments, depth, None),
        "contrast-color" => {
            return Some(format!(
                "contrast-color({})",
                specified(args.first()?, depth + 1)?
            ));
        }
        "light-dark" => {
            let [a, Component::Token(Token::Comma), b] = args.as_slice() else {
                return None;
            };
            return Some(format!(
                "light-dark({}, {})",
                specified(a, depth + 1)?,
                specified(b, depth + 1)?
            ));
        }
        _ => {}
    }
    let args = args
        .into_iter()
        .skip(usize::from(name == "color"))
        .filter(|v| !matches!(v, Component::Token(Token::Comma | Token::Delim('/'))))
        .collect::<Vec<_>>();
    let current = FloatColor::rgba(Color::BLACK);
    let parsed = parse_float(value, current, depth);
    let deferred = parsed.is_none();
    let parsed = parsed.or_else(|| {
        parse_float(
            &super::contextual(
                value,
                super::Units {
                    zoom: 1.0,
                    length_percentage: false,
                    font: 16.0,
                    root: 16.0,
                    container: None,
                    viewport: crate::css::Viewport::default(),
                },
            ),
            current,
            depth,
        )
    })?;
    if parsed.legacy && !deferred && !parsed.missing.contains(&true) {
        return Some(parsed.css());
    }
    Some(parsed.coordinates(&args, deferred && name == "rgb"))
}
