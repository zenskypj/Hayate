//! Resolve the visual order of shaped runs without changing DOM/search order.
use super::{ComputedStyle, FragmentKind, Inline, Rc, TextMeasurer};
use crate::css::UnicodeBidi;
use unicode_bidi::{BidiInfo, Level, ParagraphBidiInfo};

pub(in crate::layout) struct Scope {
    parent: Option<Rc<Scope>>,
    mode: UnicodeBidi,
    rtl: bool,
}

fn controls(mode: UnicodeBidi, rtl: bool) -> (&'static str, &'static str) {
    match mode {
        UnicodeBidi::Normal => ("", ""),
        UnicodeBidi::Embed => (if rtl { "\u{202b}" } else { "\u{202a}" }, "\u{202c}"),
        UnicodeBidi::Isolate => (if rtl { "\u{2067}" } else { "\u{2066}" }, "\u{2069}"),
        UnicodeBidi::Override => (if rtl { "\u{202e}" } else { "\u{202d}" }, "\u{202c}"),
        UnicodeBidi::IsolateOverride => (
            if rtl {
                "\u{2067}\u{202e}"
            } else {
                "\u{2066}\u{202d}"
            },
            "\u{202c}\u{2069}",
        ),
        UnicodeBidi::Plaintext => ("\u{2068}", "\u{2069}"),
    }
}

// Explicit Unicode overrides can begin in an earlier fragment. Preserve
// their effect when the shaper receives only this part of the line.
fn needs_override(text: &str, rtl: bool) -> bool {
    use unicode_bidi::BidiClass::*;
    text.chars().any(|ch| match unicode_bidi::bidi_class(ch) {
        R | AL => !rtl,
        L | EN | AN => rtl,
        _ => false,
    })
}

impl Inline {
    pub(in crate::layout) fn enter_bidi(&mut self, style: &ComputedStyle) -> Option<Rc<Scope>> {
        let previous = self.scope.clone();
        if style.unicode_bidi != UnicodeBidi::Normal {
            self.scope = Some(Rc::new(Scope {
                parent: previous.clone(),
                mode: style.unicode_bidi,
                rtl: style.right_to_left,
            }));
        }
        previous
    }

    pub(in crate::layout) fn leave_bidi(&mut self, previous: Option<Rc<Scope>>) {
        self.scope = previous;
    }

    // Soft wraps share a base direction. A forced break starts a new paragraph.
    pub(super) fn paragraph_direction(&mut self) -> bool {
        if self.parent.unicode_bidi != UnicodeBidi::Plaintext {
            return self.parent.right_to_left;
        }
        if let Some(rtl) = self.paragraph_rtl {
            return rtl;
        }
        for piece in &self.line {
            let FragmentKind::Text(t) = &piece.fragment.kind else {
                continue;
            };
            let mut scope = piece.scope.as_deref();
            while let Some(s) = scope {
                if matches!(
                    s.mode,
                    UnicodeBidi::Isolate | UnicodeBidi::IsolateOverride | UnicodeBidi::Plaintext
                ) {
                    break;
                }
                scope = s.parent.as_deref();
            }
            if scope.is_some() {
                continue;
            }
            match unicode_bidi::get_base_direction(t.text.as_str()) {
                unicode_bidi::Direction::Mixed => continue,
                dir => {
                    let rtl = dir == unicode_bidi::Direction::Rtl;
                    self.paragraph_rtl = Some(rtl);
                    return rtl;
                }
            }
        }
        false
    }

    /// Atomic inline boxes retain their margin-aware placement. For text,
    /// reconstruct embedding boundaries before applying UAX #9 at line level.
    pub(super) fn position_bidi(&mut self, measure: &mut impl TextMeasurer, rtl: bool) -> bool {
        let mode = self.parent.unicode_bidi;
        let override_line = matches!(mode, UnicodeBidi::Override | UnicodeBidi::IsolateOverride);
        let mut needed = rtl || self.parent.right_to_left || override_line;
        for piece in &self.line {
            let FragmentKind::Text(t) = &piece.fragment.kind else {
                return false;
            };
            needed |= piece.scope.is_some()
                || (!t.text.is_ascii()
                    && t.text.chars().any(|ch| {
                        matches!(
                            unicode_bidi::bidi_class(ch),
                            unicode_bidi::BidiClass::R
                                | unicode_bidi::BidiClass::AL
                                | unicode_bidi::BidiClass::AN
                                | unicode_bidi::BidiClass::RLE
                                | unicode_bidi::BidiClass::RLO
                                | unicode_bidi::BidiClass::RLI
                                | unicode_bidi::BidiClass::FSI
                        )
                    }));
        }
        if !needed {
            return false;
        }
        let mut input = String::new();
        let mut ranges = Vec::with_capacity(self.line.len());
        let mut active: Vec<&Scope> = Vec::new();
        let mut path = Vec::new();
        if override_line {
            input.push_str(controls(mode, rtl).0);
        }
        for piece in &self.line {
            let FragmentKind::Text(t) = &piece.fragment.kind else {
                unreachable!()
            };
            path.clear();
            let mut scope = piece.scope.as_deref();
            while let Some(s) = scope {
                path.push(s);
                scope = s.parent.as_deref();
            }
            path.reverse();
            let shared = active
                .iter()
                .zip(&path)
                .take_while(|(a, b)| std::ptr::eq(**a, **b))
                .count();
            for s in active.drain(shared..).rev() {
                input.push_str(controls(s.mode, s.rtl).1);
            }
            for &s in &path[shared..] {
                input.push_str(controls(s.mode, s.rtl).0);
                active.push(s);
            }
            let start = input.len();
            input.push_str(&t.text);
            ranges.push(start..input.len());
        }
        for s in active.iter().rev() {
            input.push_str(controls(s.mode, s.rtl).1);
        }
        if override_line {
            input.push_str(controls(mode, rtl).1);
        }
        let base = if rtl {
            Some(Level::rtl())
        } else {
            Some(Level::ltr())
        };
        let bidi = ParagraphBidiInfo::new(&input, base);
        let levels = bidi.reordered_levels(0..input.len());
        // Bound fragment amplification for pathological unbroken text.
        if levels
            .windows(2)
            .filter(|pair| pair[0] != pair[1])
            .nth(16384)
            .is_some()
        {
            return false;
        }
        let mut runs = Vec::new();
        let mut pieces = Vec::with_capacity(self.line.len());
        for (mut piece, range) in self.line.drain(..).zip(ranges) {
            // Common case: no split. For mixed runs, avoid cloning a long
            // source string once per run; input already owns its bytes.
            let FragmentKind::Text(t) = &mut piece.fragment.kind else {
                unreachable!()
            };
            t.override_direction = piece.scope.as_ref().map_or(override_line, |s| {
                matches!(s.mode, UnicodeBidi::Override | UnicodeBidi::IsolateOverride)
            });
            if range.is_empty()
                || levels[range.clone()]
                    .iter()
                    .all(|&l| l == levels[range.start])
            {
                let level = levels
                    .get(range.start)
                    .copied()
                    .unwrap_or(bidi.paragraph_level);
                t.rtl = level.is_rtl();
                t.override_direction |= needs_override(&t.text, t.rtl);
                piece.flipped = level.is_rtl();
                pieces.push(piece);
                runs.push(level);
                continue;
            }
            t.text = String::new();
            let mut remaining = piece.fragment.rect.width;
            let mut start = range.start;
            while start < range.end {
                let level = levels[start];
                let end = start
                    + levels[start..range.end]
                        .iter()
                        .take_while(|&&l| l == level)
                        .count();
                let mut part = piece.clone();
                let FragmentKind::Text(t) = &mut part.fragment.kind else {
                    unreachable!()
                };
                t.rtl = level.is_rtl();
                t.text = input[start..end].to_owned();
                t.override_direction |= needs_override(&t.text, t.rtl);
                t.search_space_before &= start == range.start;
                let width = if end == range.end {
                    remaining
                } else {
                    measure.measure(&t.font, &t.text).advance.min(remaining)
                };
                part.fragment.rect.width = width;
                part.flipped = level.is_rtl();
                if let Some(sides) = &mut part.sides {
                    if start != range.start {
                        sides.opened.clear();
                    }
                    if end != range.end {
                        sides.closed.clear();
                    }
                }
                remaining -= width;
                pieces.push(part);
                runs.push(level);
                start = end;
            }
        }
        let mut x = 0.0;
        for i in BidiInfo::reorder_visual(&runs) {
            let [before, after] = pieces[i].around();
            pieces[i].fragment.rect.x = x + before;
            x += before + pieces[i].fragment.rect.width + after;
        }
        self.line = pieces;
        true
    }
}
