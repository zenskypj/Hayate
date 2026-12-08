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
    pub repeat: bool,
}

impl Default for PaintImage {
    fn default() -> Self {
        Self {
            source: None,
            size: PaintSize::Dimensions([Size::Auto; 2]),
            position: [Length::ZERO; 2],
            repeat: true,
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
            .or_else(|| axis(b, false).zip(axis(a, true)))
            .map(|(x, y)| [x, y]),
        _ => None,
    }
}
