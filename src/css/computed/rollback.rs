use crate::hash::HashMap;
use std::collections::BTreeSet;

use super::{Component, ComputedStyle, Rollback, Token, Units, ident, non_space};

pub(super) struct Resolved<'a> {
    pub index: usize,
    pub name: &'a str,
    pub value: std::borrow::Cow<'a, [Component]>,
    pub rollback: Option<Rollback>,
    pub inline: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Pass {
    ColorScheme,
    FontAndColor,
    Remainder,
}

impl Pass {
    fn accepts(self, entry: &Resolved<'_>) -> bool {
        if matches!(self, Self::ColorScheme) {
            return matches!(entry.name, "all" | "color-scheme");
        }
        if entry.name == "color-scheme" {
            return false;
        }
        entry.name == "all"
            || entry.name == "font"
            || match self {
                Self::ColorScheme => false,
                Self::FontAndColor => matches!(
                    entry.name,
                    "font-family" | "font-size" | "color" | "writing-mode" | "direction"
                ),
                Self::Remainder => !matches!(
                    entry.name,
                    "font-size" | "color" | "writing-mode" | "direction"
                ),
            }
    }

    fn assign(
        self,
        target: &mut ComputedStyle,
        name: &str,
        value: &[Component],
        parent: &ComputedStyle,
        initial: &ComputedStyle,
        units: Units,
    ) {
        if name == "all"
            && !matches!(non_space(value).as_slice(), [word] if ident(word).is_some_and(|word| {
                ["inherit", "initial", "unset"].iter().any(|allowed| word.eq_ignore_ascii_case(allowed))
            }))
        {
            return;
        }
        match (self, name) {
            (Self::ColorScheme, "all") => {
                target.apply("color-scheme", value, parent, initial, units);
            }
            (Self::FontAndColor, "all") => {
                target.apply("font-size", value, parent, initial, units);
                target.apply("font-family", value, parent, initial, units);
                target.apply("color", value, parent, initial, units);
                target.apply("writing-mode", value, parent, initial, units);
            }
            (Self::Remainder, "all") => {
                let size_basis = target.font_size_basis;
                let (font_size, color, precise_color, writing_mode, color_scheme) = (
                    target.font.size,
                    target.color,
                    target.precise_color.clone(),
                    target.writing_mode,
                    target.color_scheme,
                );
                target.apply(name, value, parent, initial, units);
                target.font.size = font_size;
                target.font_size_basis = size_basis;
                target.color = color;
                target.precise_color = precise_color;
                target.writing_mode = writing_mode;
                target.color_scheme = color_scheme;
            }
            (Self::FontAndColor, "font") => {
                target.apply_font(value, parent, initial, units, true);
            }
            (Self::Remainder, "font") => {
                target.apply_font(value, parent, initial, units, false);
            }
            _ => {
                target.apply(name, value, parent, initial, units);
            }
        }
    }
}

pub(super) fn apply(
    result: &mut ComputedStyle,
    resolved: &[Resolved<'_>],
    parent: &ComputedStyle,
    initial: &ComputedStyle,
    units: Units,
    pass: Pass,
) {
    let mut checkpoints = BTreeSet::new();
    let mut inline_cutoff = None;
    for entry in resolved.iter().filter(|entry| pass.accepts(entry)) {
        if let Some(rollback) = entry.rollback {
            if rollback.without_inline {
                inline_cutoff = Some(rollback.before);
            } else {
                checkpoints.insert(rollback.before);
            }
        }
    }

    let mut snapshots = HashMap::default();
    let mut checkpoints = checkpoints.into_iter().peekable();
    let mut non_inline = inline_cutoff.map(|_| result.clone());
    let mut inline_snapshot = None;
    let restore = [Component::Token(Token::Ident("inherit".to_owned()))];
    for entry in resolved.iter().filter(|entry| pass.accepts(entry)) {
        while checkpoints
            .peek()
            .is_some_and(|index| *index <= entry.index)
        {
            snapshots.insert(checkpoints.next().unwrap(), result.clone());
        }
        if inline_snapshot.is_none() && inline_cutoff.is_some_and(|index| index <= entry.index) {
            inline_snapshot = non_inline.take();
        }

        let previous = entry.rollback.and_then(|rollback| {
            if rollback.without_inline {
                inline_snapshot.as_ref()
            } else {
                snapshots.get(&rollback.before)
            }
        });
        // Inheriting from the snapshot copies just the affected longhands of a shorthand.
        let (value, inherited) = previous.map_or((entry.value.as_ref(), parent), |style| {
            (restore.as_slice(), style)
        });
        pass.assign(result, entry.name, value, inherited, initial, units);
        if !entry.inline
            && let Some(non_inline) = &mut non_inline
        {
            pass.assign(non_inline, entry.name, value, inherited, initial, units);
        }
    }
}
