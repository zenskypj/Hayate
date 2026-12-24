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
    /// Only used for masks.
    pub gradient: Option<Arc<super::LinearGradient>>,
    pub size: PaintSize,
    pub position: [Length; 2],
    pub repeat: [Repeat; 2],
}

impl Default for PaintImage {
    fn default() -> Self {
        Self {
            source: None,
            gradient: None,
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
        Component::Function { name, .. } if name.to_ascii_lowercase().ends_with("image-set") => {
            source(&super::gradient::image_set(value)?)?.map(Some)
        }
        _ if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) => Some(None),
        _ => None,
    }
}

pub(super) type MaskSource = (Option<Arc<str>>, Option<Arc<super::LinearGradient>>);

pub(super) fn mask_source(
    value: &Component,
    current: super::Color,
    units: Units,
) -> Option<MaskSource> {
    if let Some(url) = source(value) {
        return Some((url, None));
    }
    let gradient = match value {
        Component::Function { name, .. } if name.to_ascii_lowercase().ends_with("image-set") => {
            super::gradient::parse(&super::gradient::image_set(value)?, current, units)
        }
        _ => super::gradient::parse(value, current, units),
    }?;
    Some((None, Some(Arc::new(gradient))))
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

// Single-layer icon masks. The slash separates position from size. Both
// the image and repeat keywords may precede or follow that pair.
pub(super) fn mask(
    parts: &[&Component],
    current: super::Color,
    units: Units,
) -> Option<PaintImage> {
    let mut image = PaintImage::default();
    let mut seen = false;
    let mut after_slash = false;
    let mut offsets = Vec::new();
    let mut sizes = Vec::new();
    let mut repeats = Vec::new();
    for &part in parts {
        if let Some(source) = mask_source(part, current, units) {
            if seen {
                return None;
            }
            seen = true;
            (image.source, image.gradient) = source;
        } else if matches!(part, Component::Token(Token::Delim('/'))) {
            if after_slash || offsets.is_empty() {
                return None;
            }
            after_slash = true;
        } else if repeat(&[part]).is_some() {
            repeats.push(part);
        } else if after_slash {
            sizes.push(part);
        } else {
            offsets.push(part);
        }
    }
    if !seen {
        return None;
    }
    if !offsets.is_empty() {
        image.position = position(&offsets, units)?;
    }
    if after_slash {
        image.size = dimensions(&sizes, units)?;
    }
    if !repeats.is_empty() {
        image.repeat = repeat(&repeats)?;
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{Cascade, ComputedStyle, Viewport};
    #[test]
    fn icon_mask_shorthand_handles_centered_sprites() {
        for property in ["mask", "-webkit-mask"] {
            let doc = crate::html::parse(&format!(
                "<div id=i style='{property}:url(icon.svg) center / contain no-repeat'></div>"
            ));
            let style = Cascade::from_document(&doc).computed(
                &doc,
                doc.element_by_id("i").unwrap(),
                &ComputedStyle::default(),
                16.,
                Viewport::default(),
            );
            let image = style.mask_image;
            assert_eq!(image.source.as_deref(), Some("icon.svg"));
            assert_eq!(image.size, PaintSize::Contain);
            assert_eq!(image.repeat, [Repeat::NoRepeat; 2]);
            assert_eq!(image.position[0].resolve(40.), 20.);
        }
    }
}
