use super::{Component, ComputedStyle, Font, Length, Units, WhiteSpace, ident, length, number};

impl ComputedStyle {
    pub(super) fn set_font(&mut self, mut font: Font) {
        // Spacing participates in text shaping but is independent of the font shorthand.
        font.letter_spacing = self.font.letter_spacing;
        font.word_spacing = self.font.word_spacing;
        self.font = font;
    }
}

pub(super) fn spacing(value: &Component, units: Units) -> Option<f64> {
    if ident(value).is_some_and(|s| s.eq_ignore_ascii_case("normal")) {
        return Some(0.0);
    }
    absolute(value, units)
}

fn absolute(value: &Component, units: Units) -> Option<f64> {
    let length = length(value, units)?;
    (length.percent == 0.0).then(|| length.resolve(0.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabSize {
    Spaces(f64),
    Length(f64),
}

impl TabSize {
    pub(super) fn parse(value: &Component, units: Units) -> Option<Self> {
        if let Some(n) = number(value) {
            return (n >= 0.0).then_some(Self::Spaces(n));
        }
        absolute(value, units)
            .filter(|px| *px >= 0.0)
            .map(Self::Length)
    }

    pub(crate) fn advance(self, offset: f64, space: f64, ch: f64) -> f64 {
        let size = match self {
            Self::Spaces(n) => (n * space).min(1_000_000.0),
            Self::Length(px) => px,
        };
        if size <= 0.0 {
            return 0.0;
        }
        let advance = size - offset.rem_euclid(size);
        if advance < ch * 0.5 {
            advance + size
        } else {
            advance
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TextIndent {
    pub length: Length,
    pub hanging: bool,
    pub each_line: bool,
}

impl TextIndent {
    pub(super) fn parse(values: &[&Component], units: Units) -> Option<Self> {
        let (mut hanging, mut each_line, mut distance) = (false, false, None);
        for value in values {
            match ident(value).map(str::to_ascii_lowercase).as_deref() {
                Some("hanging") if !hanging => hanging = true,
                Some("each-line") if !each_line => each_line = true,
                None if distance.is_none() => distance = Some(length(value, units)?),
                _ => return None,
            }
        }
        Some(Self {
            length: distance?,
            hanging,
            each_line,
        })
    }
}

pub(super) fn nowrap(value: &Component) -> Option<bool> {
    match ident(value)?.to_ascii_lowercase().as_str() {
        "wrap" => Some(false),
        "nowrap" => Some(true),
        _ => None,
    }
}

pub(super) fn collapse(value: &Component) -> Option<WhiteSpace> {
    match ident(value)?.to_ascii_lowercase().as_str() {
        "collapse" => Some(WhiteSpace::Normal),
        "preserve" => Some(WhiteSpace::PreWrap),
        "preserve-breaks" => Some(WhiteSpace::PreLine),
        "break-spaces" => Some(WhiteSpace::BreakSpaces),
        _ => None,
    }
}

impl WhiteSpace {
    pub(super) fn shorthand(values: &[&Component]) -> Option<Self> {
        match values {
            [value] => Self::parse(value)
                .or_else(|| collapse(value))
                .or_else(|| nowrap(value).map(|nowrap| Self::Normal.with_wrap(nowrap))),
            [a, b] => {
                if let Some(space) = collapse(a) {
                    Some(space.with_wrap(nowrap(b)?))
                } else {
                    Some(collapse(b)?.with_wrap(nowrap(a)?))
                }
            }
            _ => None,
        }
    }

    pub(super) fn with_wrap(self, nowrap: bool) -> Self {
        match self {
            Self::Normal | Self::NoWrap => {
                if nowrap {
                    Self::NoWrap
                } else {
                    Self::Normal
                }
            }
            Self::Pre | Self::PreWrap => {
                if nowrap {
                    Self::Pre
                } else {
                    Self::PreWrap
                }
            }
            Self::PreLine | Self::PreserveBreaksNoWrap => {
                if nowrap {
                    Self::PreserveBreaksNoWrap
                } else {
                    Self::PreLine
                }
            }
            Self::BreakSpaces | Self::BreakSpacesNoWrap => {
                if nowrap {
                    Self::BreakSpacesNoWrap
                } else {
                    Self::BreakSpaces
                }
            }
        }
    }

    pub(crate) fn nowrap(self) -> bool {
        matches!(
            self,
            Self::Pre | Self::NoWrap | Self::BreakSpacesNoWrap | Self::PreserveBreaksNoWrap
        )
    }

    pub(super) fn collapse(self) -> &'static str {
        match self {
            Self::Normal | Self::NoWrap => "collapse",
            Self::Pre | Self::PreWrap => "preserve",
            Self::PreLine | Self::PreserveBreaksNoWrap => "preserve-breaks",
            Self::BreakSpaces | Self::BreakSpacesNoWrap => "break-spaces",
        }
    }

    pub(crate) fn preserves_spaces(self) -> bool {
        matches!(
            self,
            Self::Pre | Self::PreWrap | Self::BreakSpaces | Self::BreakSpacesNoWrap
        )
    }

    pub(crate) fn preserves_breaks_only(self) -> bool {
        matches!(self, Self::PreLine | Self::PreserveBreaksNoWrap)
    }
}
