use super::{
    Component, ComputedStyle, ContainerType, ContentVisibility, Display, Length, Size, Token,
    Units, WritingMode, ident, non_space, serialized, values,
};

const SIZE: u8 = 1;
const INLINE_SIZE: u8 = 2;
const LAYOUT: u8 = 4;
const STYLE: u8 = 8;
const PAINT: u8 = 16;
// Preserve the single-keyword forms for computed serialization.
const KEYWORD: u8 = 32;
const CONTENT: u8 = KEYWORD | LAYOUT | STYLE | PAINT;
const STRICT: u8 = CONTENT | SIZE;
const NAMES: [(u8, &str); 5] = [
    (SIZE, "size"),
    (INLINE_SIZE, "inline-size"),
    (LAYOUT, "layout"),
    (STYLE, "style"),
    (PAINT, "paint"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Containment(u8);

impl Containment {
    pub(super) fn parse(parts: &[&Component]) -> Option<Self> {
        if let [value] = parts {
            match ident(value)?.to_ascii_lowercase().as_str() {
                "none" => return Some(Self(0)),
                "content" => return Some(Self(CONTENT)),
                "strict" => return Some(Self(STRICT)),
                _ => (),
            }
        }
        let mut result = 0;
        for part in parts {
            let name = ident(part)?;
            let (bit, _) = NAMES
                .into_iter()
                .find(|(_, key)| name.eq_ignore_ascii_case(key))?;
            if result & bit != 0 {
                return None;
            }
            result |= bit;
        }
        (result != 0 && result & (SIZE | INLINE_SIZE) != (SIZE | INLINE_SIZE))
            .then_some(Self(result))
    }

    pub(super) fn css(self) -> String {
        match self.0 {
            0 => "none".into(),
            CONTENT => "content".into(),
            STRICT => "strict".into(),
            bits => NAMES
                .into_iter()
                .filter_map(|(bit, key)| (bits & bit != 0).then_some(key))
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

pub(in crate::css) fn specified(input: &[Component]) -> Option<String> {
    Some(Containment::parse(&non_space(input))?.css())
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct IntrinsicSize {
    remember: bool,
    fallback: Option<Length>,
}

impl IntrinsicSize {
    fn take(values: &mut &[&Component], units: Units) -> Option<Self> {
        let remember = values
            .first()
            .and_then(|v| ident(v))
            .is_some_and(|s| s.eq_ignore_ascii_case("auto"));
        if remember {
            *values = &values[1..];
        }
        let (part, rest) = values.split_first()?;
        *values = rest;
        let fallback = if ident(part).is_some_and(|s| s.eq_ignore_ascii_case("none")) {
            None
        } else {
            let Size::Length(length) = values::length_size(
                part,
                Units {
                    length_percentage: false,
                    ..units
                },
                true,
            )?
            else {
                return None;
            };
            if length.percent != 0.0 {
                return None;
            }
            Some(length)
        };
        Some(Self { remember, fallback })
    }

    pub(super) fn parse(mut values: &[&Component], units: Units) -> Option<Self> {
        let item = Self::take(&mut values, units)?;
        values.is_empty().then_some(item)
    }

    pub(super) fn pair(mut values: &[&Component], units: Units) -> Option<[Self; 2]> {
        let width = Self::take(&mut values, units)?;
        let height = if values.is_empty() {
            width
        } else {
            Self::parse(values, units)?
        };
        Some([width, height])
    }

    pub(super) fn css(self) -> String {
        let value = self
            .fallback
            .map_or_else(|| "none".to_owned(), serialized::length);
        if self.remember {
            format!("auto {value}")
        } else {
            value
        }
    }
}

pub(in crate::css) fn expand(_: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let parts = non_space(input);
    if let [one] = parts.as_slice()
        && ident(one).is_some_and(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "initial" | "inherit" | "unset" | "revert" | "revert-layer"
            )
        })
    {
        return Some(vec![input.to_vec(); 2]);
    }
    let [width, _] = IntrinsicSize::pair(&parts, super::validation_units())?;
    let make = |parts: &[&Component]| match parts {
        [a, b] => vec![
            (*a).clone(),
            Component::Token(Token::Whitespace),
            (*b).clone(),
        ],
        [v] => vec![(*v).clone()],
        _ => unreachable!(),
    };
    let (w, h) = parts.split_at(1 + usize::from(width.remember));
    Some(vec![make(w), make(if h.is_empty() { w } else { h })])
}

impl ComputedStyle {
    pub(super) fn intrinsic_size_css(&self) -> String {
        let [w, h] = self.contain_intrinsic;
        if w == h {
            w.css()
        } else {
            format!("{} {}", w.css(), h.css())
        }
    }

    pub(super) fn intrinsic_logical(&self, block: bool) -> String {
        self.contain_intrinsic
            [usize::from(block != (self.writing_mode != WritingMode::HorizontalTb))]
        .css()
    }

    // Size containment supplies a content box fallback without changing
    // explicit CSS sizing. Inline-size follows the effective writing mode.
    pub(crate) fn contained_size(&self, axis: usize) -> Option<f64> {
        if matches!(
            self.display,
            Display::None
                | Display::Contents
                | Display::Table
                | Display::InlineTable
                | Display::TableRow
                | Display::TableColumn
                | Display::TableCell
                | Display::TableRowGroup
                | Display::TableRowGroupHeader
                | Display::TableRowGroupFooter
                | Display::TableColumnGroup
        ) {
            return None;
        }
        let inline = axis == usize::from(self.writing_mode != WritingMode::HorizontalTb);
        let applies = self.skips_contents()
            || self.contain.0 & SIZE != 0
            || self.container_type == ContainerType::Size
            || inline
                && (self.contain.0 & INLINE_SIZE != 0
                    || self.container_type == ContainerType::InlineSize);
        applies.then(|| {
            self.contain_intrinsic[axis]
                .fallback
                .unwrap_or_default()
                .resolve(0.)
                .max(0.)
        })
    }

    pub(crate) fn has_containment(&self) -> bool {
        self.contain.0 != 0
            || self.container_type != ContainerType::Normal
            || self.content_visibility != ContentVisibility::Visible
    }

    pub(crate) fn contains_paint(&self) -> bool {
        self.content_visibility != ContentVisibility::Visible || self.contain.0 & PAINT != 0
    }

    pub(crate) fn contains_layout(&self) -> bool {
        self.contains_paint() || self.contain.0 & LAYOUT != 0
    }

    pub(crate) fn establishes_containing_block(&self) -> bool {
        self.has_transform() || self.contains_layout()
    }
}
