use std::sync::Arc;

use super::{Component, Length, Size, Units, ident, length, size};
use crate::css::Token;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PaintSize {
    Dimensions([Size; 2]),
    Contain,
    Cover,
}

#[derive(Clone, Debug)]
pub(crate) struct PaintImage {
    pub source: Option<Arc<str>>,
    pub size: PaintSize,
    pub position: [Length; 2],
    pub repeat: [Repeat; 2],
}

impl Default for PaintImage {
    fn default() -> Self {
        Self {
            source: None,
            size: PaintSize::Dimensions([Size::Auto; 2]),
            position: [Length::ZERO; 2],
            repeat: [Repeat::Repeat; 2],
        }
    }
}

pub(super) fn source(value: &Component) -> Option<Option<Arc<str>>> {
    match value {
        Component::Token(Token::Url(url)) => Some(Some(Arc::from(url.as_str()))),
        Component::Function { name, .. } if name.eq_ignore_ascii_case("url") => {
            let (url, _) = crate::css::stylesheet_url(std::slice::from_ref(value))?;
            Some(Some(Arc::from(url)))
        }
        _ if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) => Some(None),
        _ => None,
    }
}

pub(super) fn dimensions(values: &[&Component], units: Units) -> Option<PaintSize> {
    let (width, height) = match values {
        [value] => {
            match ident(value).map(str::to_ascii_lowercase).as_deref() {
                Some("cover") => return Some(PaintSize::Cover),
                Some("contain") => return Some(PaintSize::Contain),
                _ => {}
            }
            (size(value, units)?, Size::Auto)
        }
        [x, y] => (size(x, units)?, size(y, units)?),
        _ => return None,
    };
    if [width, height].into_iter().any(|size| {
        matches!(size, Size::Length(value) if value.pixels < 0.0 && value.percent <= 0.0
            || value.pixels <= 0.0 && value.percent < 0.0)
    }) {
        return None;
    }
    Some(PaintSize::Dimensions([width, height]))
}

pub(super) fn position(values: &[&Component], units: Units) -> Option<[Length; 2]> {
    let axis = |value: &Component, vertical| {
        let point = match ident(value).map(str::to_ascii_lowercase).as_deref() {
            Some("top") if vertical => 0.0,
            Some("bottom") if vertical => 1.0,
            Some("left") if !vertical => 0.0,
            Some("right") if !vertical => 1.0,
            Some("center") => 0.5,
            _ => return length(value, units),
        };
        Some(Length::percent(point))
    };
    let center = Length::percent(0.5);
    match values {
        [one] => axis(one, false)
            .map(|x| [x, center])
            .or_else(|| axis(one, true).map(|y| [center, y])),
        [a, b] => axis(a, false)
            .zip(axis(b, true))
            .or_else(|| {
                ident(a)?;
                ident(b)?;
                axis(b, false).zip(axis(a, true))
            })
            .map(|(x, y)| [x, y]),
        [_, _, _] | [_, _, _, _] => edge_position(values, units),
        _ => None,
    }
}

fn edge_position(values: &[&Component], units: Units) -> Option<[Length; 2]> {
    let mut position = [None; 2];
    let mut center = false;
    let mut tokens = values.iter().copied().peekable();
    for _ in 0..2 {
        let keyword = ident(tokens.next()?)?.to_ascii_lowercase();
        let axis = match keyword.as_str() {
            "left" | "right" => 0,
            "top" | "bottom" => 1,
            "center" if !center => {
                center = true;
                continue;
            }
            _ => return None,
        };
        if position[axis].is_some() {
            return None;
        }
        let mut offset = Length::ZERO;
        if let Some(value) = tokens.peek().and_then(|token| length(token, units)) {
            offset = value;
            tokens.next();
        }
        if matches!(keyword.as_str(), "right" | "bottom") {
            offset = Length {
                percent: 1.0 - offset.percent,
                pixels: -offset.pixels,
            };
        }
        position[axis] = Some(offset);
    }
    tokens
        .next()
        .is_none()
        .then(|| position.map(|v| v.unwrap_or(Length::percent(0.5))))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Repeat {
    Repeat,
    NoRepeat,
    Round,
    Space,
}

impl Repeat {
    fn parse(value: &Component) -> Option<Self> {
        Some(match ident(value)?.to_ascii_lowercase().as_str() {
            "repeat" => Self::Repeat,
            "no-repeat" => Self::NoRepeat,
            "space" => Self::Space,
            "round" => Self::Round,
            _ => return None,
        })
    }

    pub(super) fn as_css(self) -> &'static str {
        match self {
            Self::Repeat => "repeat",
            Self::NoRepeat => "no-repeat",
            Self::Space => "space",
            Self::Round => "round",
        }
    }
}

pub(super) fn repeat(parts: &[&Component]) -> Option<[Repeat; 2]> {
    use self::Repeat::{NoRepeat, Repeat};
    match parts {
        [one] => Some(match ident(one)?.to_ascii_lowercase().as_str() {
            "repeat-x" => [Repeat, NoRepeat],
            "repeat-y" => [NoRepeat, Repeat],
            _ => [self::Repeat::parse(one)?; 2],
        }),
        [x, y] => Some([self::Repeat::parse(x)?, self::Repeat::parse(y)?]),
        _ => None,
    }
}
