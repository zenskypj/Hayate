//! Conversion of missing color components and premultiplied CSS color interpolation.
use super::{
    Component, FloatColor, Space, Token, fix_hues, ident, non_space, parse_float, percentage,
};

impl Space {
    // Equal letters denote analogous components (CSS Color 4). The non-
    // analogous components are treated as a set, e.g. a/b versus C/H.
    fn analogous(self) -> [u8; 3] {
        match self {
            Self::Hsl => *b"HCL",
            Self::Hwb => *b"HWK",
            Self::Lch | Self::Oklch => *b"LCH",
            Self::Lab | Self::Oklab => *b"Lab",
            _ => *b"RGB",
        }
    }
}

impl FloatColor {
    // At the color space's precision threshold treat the source as
    // achromatic before conversion. Otherwise a tiny residual chroma
    // can be amplified by a relative color expression in the new space.
    fn remove_powerless_hue(&mut self) {
        if !self.space.powerless_hue(self.channels) {
            return;
        }
        if let Some(i) = self.space.hue_index() {
            self.missing[i] = true;
            self.channels[i] = 0.0;
            if self.space == Space::Hwb {
                let sum = self.channels[1] + self.channels[2];
                if sum < 1.0 {
                    self.channels[2] = 1.0 - self.channels[1];
                }
            } else {
                self.channels[1] = 0.0;
            }
        }
    }

    pub(super) fn converted(mut self, space: Space) -> Self {
        if self.space == space {
            return self;
        }
        self.remove_powerless_hue();
        let from = self.space.analogous();
        let to = space.analogous();
        let remaining_missing = from
            .iter()
            .enumerate()
            .all(|(i, key)| to.contains(key) || self.missing[i]);
        let mut result = Self {
            space,
            legacy: false,
            channels: self.in_space(space),
            ..self
        };
        for (i, key) in to.iter().enumerate() {
            result.missing[i] = from
                .iter()
                .position(|k| k == key)
                .map_or(remaining_missing, |j| self.missing[j]);
        }
        // An explicitly authored powerless hue survives if no conversion was
        // needed. A hue produced from an achromatic color is missing.
        result.remove_powerless_hue();
        for i in 0..3 {
            if result.missing[i] {
                result.channels[i] = 0.0;
            }
        }
        result
    }

    pub(super) fn interpolate(mut self, mut other: Self, q: f64, method: &str) -> Self {
        let p = 1.0 - q;
        let missing = std::array::from_fn(|i| self.missing[i] && other.missing[i]);
        for i in 0..3 {
            if self.missing[i] {
                self.channels[i] = other.channels[i];
            }
            if other.missing[i] {
                other.channels[i] = self.channels[i];
            }
        }
        if self.missing[3] {
            self.alpha = other.alpha;
        }
        if other.missing[3] {
            other.alpha = self.alpha;
        }
        let alpha = self.alpha * p + other.alpha * q;
        let channels = std::array::from_fn(|i| {
            let (a, b) = (self.channels[i], other.channels[i]);
            if missing[i] {
                0.0
            } else if self.space.hue_index() == Some(i) {
                let (a, b) = fix_hues(a, b, method);
                (a * p + b * q).rem_euclid(360.0)
            } else if missing[3] {
                a * p + b * q
            } else if alpha == 0.0 {
                0.0
            } else {
                (a * self.alpha * p + b * other.alpha * q) / alpha
            }
        });
        Self {
            space: self.space,
            channels,
            alpha,
            missing,
            legacy: false,
        }
    }
}

/// `in <space>`, optionally followed by a hue interpolation method.
pub(super) fn parse_method(values: &[&Component]) -> Option<(Space, &'static str)> {
    let [_, key, tail @ ..] = values else {
        return None;
    };
    let space = Space::parse(ident(key)?)?;
    let method = match tail {
        [] => "shorter",
        [m, hue] if space.hue_index().is_some() && ident(hue)?.eq_ignore_ascii_case("hue") => {
            match ident(m)?.to_ascii_lowercase().as_str() {
                "shorter" => "shorter",
                "longer" => "longer",
                "increasing" => "increasing",
                "decreasing" => "decreasing",
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((space, method))
}

pub(super) struct Mix<'a> {
    pub space: Space,
    pub method: &'static str,
    pub stops: Vec<(&'a Component, Option<&'a Component>)>,
}

pub(super) fn parse_mix(values: &[Component]) -> Option<Mix<'_>> {
    let values = non_space(values);
    let mut parts = values
        .split(|v| matches!(v, Component::Token(Token::Comma)))
        .peekable();
    let mut space = Space::Oklab;
    let mut method = "shorter";
    if parts
        .peek()?
        .first()
        .and_then(|v| ident(v))
        .is_some_and(|v| v.eq_ignore_ascii_case("in"))
    {
        (space, method) = parse_method(parts.next()?)?;
    }
    let mut stops = Vec::new();
    for part in parts {
        let (color, weight) = match part {
            [color] => (*color, None),
            [color, percent] if percentage(percent).is_some() => (*color, Some(*percent)),
            [percent, color] if percentage(percent).is_some() => (*color, Some(*percent)),
            _ => return None,
        };
        if let Some(Component::Token(Token::Percentage(n))) = weight
            && !(0.0..=100.0).contains(&n.value)
        {
            return None;
        }
        stops.push((color, weight));
    }
    (!stops.is_empty()).then_some(Mix {
        space,
        method,
        stops,
    })
}

pub(super) fn mix(values: &[Component], current: FloatColor, depth: usize) -> Option<FloatColor> {
    let Mix {
        space,
        method,
        stops,
    } = parse_mix(values)?;
    let mut total = 0.0;
    let mut automatic = 0;
    for (_, weight) in &stops {
        if let Some(v) = weight {
            total += percentage(v)?.clamp(0.0, 1.0)
        } else {
            automatic += 1;
        }
    }
    let share = if automatic > 0 {
        (1.0 - total).max(0.0) / f64::from(automatic)
    } else {
        0.0
    };
    let mut result: Option<FloatColor> = None;
    let mut sum = 0.0;
    for (value, weight) in stops {
        let mut next = parse_float(value, current, depth)?.converted(space);
        next.legacy = false;
        let weight = match weight {
            Some(v) => percentage(v)?.clamp(0.0, 1.0),
            None => share,
        };
        sum += weight;
        result = Some(match result {
            None => next,
            Some(prev) => {
                // A zero-sum pair produces its midpoint with zero opacity.
                let q = if sum == 0.0 { 0.5 } else { weight / sum };
                prev.interpolate(next, q, method)
            }
        });
    }
    let mut result = result?;
    result.alpha *= sum.min(1.0);
    Some(result)
}
