//! CSS Box Alignment. Parsing depends on the axis and on whether the
//! property distributes content or places individual items.
use super::{Alignment, Component, ComputedStyle, ident, non_space};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modifier {
    None,
    Safe,
    Unsafe,
    Last,
    Legacy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Value(Alignment, Modifier);

const LONGHANDS: [&str; 6] = [
    "align-content",
    "justify-content",
    "align-items",
    "justify-items",
    "align-self",
    "justify-self",
];

const NORMAL: Value = Value(Alignment::Normal, Modifier::None);
const AUTO: Value = Value(Alignment::Auto, Modifier::None);
const START: Value = Value(Alignment::Start, Modifier::None);

pub(super) const INITIAL: [Value; 6] = [NORMAL, NORMAL, NORMAL, NORMAL, AUTO, AUTO];

impl Value {
    fn parse(index: usize, parts: &[&Component]) -> Option<Self> {
        let content = index < 2;
        let justify = index % 2 == 1;
        let mut modifier = Modifier::None;
        let keyword = match parts {
            [word] => Alignment::parse(word)?,
            [first, second] => {
                let prefix = ident(first)?.to_ascii_lowercase();
                let suffix = ident(second)?.to_ascii_lowercase();
                match (prefix.as_str(), suffix.as_str()) {
                    ("first" | "last", "baseline") if index != 1 => {
                        return Some(Value(
                            Alignment::Baseline,
                            if prefix == "last" {
                                Modifier::Last
                            } else {
                                Modifier::None
                            },
                        ));
                    }
                    ("legacy", "left" | "right" | "center") if index == 3 => {
                        return Some(Value(Alignment::parse(second)?, Modifier::Legacy));
                    }
                    ("left" | "right" | "center", "legacy") if index == 3 => {
                        return Some(Value(Alignment::parse(first)?, Modifier::Legacy));
                    }
                    ("safe", _) => modifier = Modifier::Safe,
                    ("unsafe", _) => modifier = Modifier::Unsafe,
                    _ => return None,
                }
                Alignment::parse(second)?
            }
            _ => return None,
        };
        let plain = modifier == Modifier::None;
        let valid = match keyword {
            Alignment::Auto => index >= 4 && plain,
            Alignment::Baseline => index != 1 && plain,
            Alignment::Normal => !content || plain,
            Alignment::Stretch => plain,
            Alignment::Left | Alignment::Right => justify,
            Alignment::Legacy => index == 3 && plain,
            Alignment::SpaceAround | Alignment::SpaceBetween | Alignment::SpaceEvenly => {
                content && plain
            }
            Alignment::SelfStart | Alignment::SelfEnd => !content,
            _ => true,
        };
        valid.then_some(Value(keyword, modifier))
    }

    fn css(self) -> String {
        let prefix = match self.1 {
            Modifier::None => "",
            Modifier::Safe => "safe ",
            Modifier::Unsafe => "unsafe ",
            Modifier::Last => "last ",
            Modifier::Legacy => "legacy ",
        };
        format!("{prefix}{}", self.0.as_css())
    }

    fn used(self, rtl: bool) -> Alignment {
        match self.0 {
            Alignment::SelfStart | Alignment::FlowStart => Alignment::Start,
            Alignment::SelfEnd | Alignment::FlowEnd => Alignment::End,
            Alignment::Left if rtl => Alignment::End,
            Alignment::Right if !rtl => Alignment::End,
            Alignment::Left | Alignment::Right => Alignment::Start,
            other => other,
        }
    }
}

fn pair_start(name: &str) -> Option<usize> {
    match name {
        "place-content" => Some(0),
        "place-items" => Some(2),
        "place-self" => Some(4),
        _ => None,
    }
}

fn pair(start: usize, values: &[&Component]) -> Option<[Value; 2]> {
    for count in (1..=values.len().min(2)).rev() {
        let Some(align) = Value::parse(start, &values[..count]) else {
            continue;
        };
        if values.len() == count {
            let justify = if start == 0 && align.0 == Alignment::Baseline {
                START
            } else {
                align
            };
            return Some([align, justify]);
        }
        if let Some(justify) = Value::parse(start + 1, &values[count..]) {
            return Some([align, justify]);
        }
    }
    None
}

fn pair_css([first, second]: [Value; 2]) -> String {
    if first == second {
        first.css()
    } else {
        format!("{} {}", first.css(), second.css())
    }
}

pub(in crate::css) fn specified(name: &str, input: &[Component]) -> Option<String> {
    if let Some(start) = pair_start(name) {
        return pair(start, &non_space(input)).map(pair_css);
    }
    let index = LONGHANDS.iter().position(|&key| key == name)?;
    Value::parse(index, &non_space(input)).map(Value::css)
}

impl ComputedStyle {
    pub(super) fn apply_alignment(
        &mut self,
        name: &str,
        values: &[&Component],
        wide: Option<&Self>,
        parent: &Self,
    ) -> bool {
        let mut set = |index: usize, mut value: Value| {
            if value.0 == Alignment::Legacy {
                let inherited = parent.alignment[index];
                value = if inherited.1 == Modifier::Legacy {
                    inherited
                } else {
                    NORMAL
                };
            }
            self.alignment[index] = value;
            let used = value.used(self.right_to_left);
            match index {
                0 => self.align_content = used,
                1 => self.justify_content = used,
                2 => self.align_items = used,
                3 => self.justify_items = used,
                4 => self.align_self = used,
                _ => self.justify_self = used,
            }
        };
        if let Some(start) = pair_start(name) {
            let Some([a, b]) = wide
                .map(|s| [s.alignment[start], s.alignment[start + 1]])
                .or_else(|| pair(start, values))
            else {
                return false;
            };
            set(start, a);
            set(start + 1, b);
            return true;
        }
        let Some(i) = LONGHANDS.iter().position(|&key| key == name) else {
            return false;
        };
        let Some(value) = wide
            .map(|s| s.alignment[i])
            .or_else(|| Value::parse(i, values))
        else {
            return false;
        };
        set(i, value);
        true
    }

    pub(super) fn alignment_css(&self, index: usize) -> String {
        self.alignment[index].css()
    }
    pub(super) fn place_css(&self, start: usize) -> String {
        pair_css([self.alignment[start], self.alignment[start + 1]])
    }

    pub(crate) fn safe_alignment(&self, index: usize) -> bool {
        self.alignment[index].1 == Modifier::Safe
    }
}
