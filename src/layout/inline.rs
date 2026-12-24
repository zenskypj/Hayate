use std::rc::Rc;

use crate::{
    css::{Border, Color, ComputedStyle, OverflowWrap, TextAlign, WhiteSpace, WordBreak},
    html::NodeId,
};

use super::{
    BoxPaint, Content, ElementBox, Fragment, FragmentKind, Rect, TextMeasurer, TextMetrics,
    TextPaint,
};

pub(super) fn css_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

pub(super) fn line_metrics(style: &ComputedStyle, measured: TextMetrics) -> (f64, f64) {
    let natural = (measured.ascent + measured.descent).max(0.0);
    let height = style
        .line_height
        .resolve(style.font.size, natural)
        .clamp(0.0, 4096.0);
    (measured.ascent + (height - natural) / 2.0, height)
}

pub(super) fn overflow_wrap(style: &ComputedStyle) -> OverflowWrap {
    if style.break_anywhere()
        || matches!(style.word_break, WordBreak::BreakWord | WordBreak::BreakAll)
    {
        OverflowWrap::Anywhere
    } else {
        style.overflow_wrap
    }
}

pub(super) fn line_breaks<'a>(
    text: &'a str,
    style: &'a ComputedStyle,
) -> impl Iterator<Item = usize> + 'a {
    unicode_linebreak::linebreaks(text)
        .map(|(end, _)| end)
        .filter(move |&end| {
            text[..end]
                .chars()
                .next_back()
                .zip(text[end..].chars().next())
                .is_none_or(|(a, b)| style.allow_break(a, b))
        })
}

struct Line {
    start: usize,
    end: usize,
    offset: f64,
    used: f64,
    bottom: f64,
    width: f64,
    remaining: f64,
    alignment: TextAlign,
}

mod bidi;
pub(super) mod boxes;
mod wrap;
#[derive(Clone)]
struct Piece {
    scope: Option<Rc<bidi::Scope>>,
    fragment: Fragment,
    baseline: f64,
    outer_height: f64,
    align: crate::css::VerticalAlign,
    /// The innermost element around this piece that has a box of its own.
    open: Option<Rc<boxes::Open>>,
    sides: Option<Box<boxes::Sides>>,
    /// Margins of an atomic box to its left and right.
    outside: [f64; 2],
    /// Runs from right to left.
    flipped: bool,
    /// White space that disappears at the end of a line.
    hangs: bool,
}

pub(super) struct StaticPosition {
    pub node: NodeId,
    pub x: f64,
    pub y: f64,
    pub from_right: bool,
    inline: bool,
}

pub(super) struct Inline {
    pub positioned: Vec<StaticPosition>,
    pending_start: usize,
    width: f64,
    wrap_inset: f64,
    paragraph: Option<Box<wrap::Paragraph>>,
    origin: f64,
    pub exclusions: super::floats::Exclusions,
    lines: Vec<Line>,
    parent: Rc<ComputedStyle>,
    line: Vec<Piece>,
    paragraph_rtl: Option<bool>,
    scope: Option<Rc<bidi::Scope>>,
    fragments: Vec<Fragment>,
    collapsed: Option<boxes::Collapsed>,
    open: Option<Rc<boxes::Open>>,
    /// Elements opened since the last piece.
    opening: Vec<Rc<boxes::Open>>,
    /// End edges of the elements around the last child being placed.
    pub(super) tail: f64,
    trailing: Option<char>,
    can_break: bool,
    search_space: bool,
    used: f64,
    indent_line: bool,
    pub(super) omit_strut: bool,
    y: f64,
}

impl Inline {
    pub fn new(width: f64, parent: Rc<ComputedStyle>) -> Self {
        Self {
            width,
            positioned: Vec::new(),
            pending_start: 0,
            wrap_inset: 0.,
            paragraph: wrap::Paragraph::new(&parent, width),
            origin: 0.0,
            exclusions: super::floats::Exclusions::default(),
            lines: Vec::new(),
            parent,
            line: Vec::new(),
            paragraph_rtl: None,
            scope: None,
            fragments: Vec::new(),
            collapsed: None,
            open: None,
            opening: Vec::new(),
            tail: 0.,
            trailing: None,
            can_break: false,
            search_space: false,
            used: 0.0,
            indent_line: true,
            omit_strut: false,
            y: 0.0,
        }
    }

    pub fn set_origin(&mut self, top: f64) {
        self.origin = top;
    }

    pub(super) fn position_y(&self) -> f64 {
        self.origin + self.y
    }

    // Keep the insertion point without adding a piece that could create
    // a line, consume space, or change wrapping. Alignment is known at flush.
    pub(super) fn position(&mut self, node: NodeId, style: &ComputedStyle) {
        let inline = !super::block_level(style.display)
            && style.inset[1] == crate::css::Size::Auto
            && style.inset[3] == crate::css::Size::Auto;
        if inline {
            self.paragraph = None;
        }
        self.positioned.push(StaticPosition {
            node,
            x: if inline { self.occupied() } else { 0. },
            y: self.position_y(),
            from_right: false,
            inline,
        });
    }

    fn align_positions(&mut self, offset: f64, rtl: bool) {
        for pos in &mut self.positioned[self.pending_start..] {
            if pos.inline {
                pos.x = offset + if rtl { self.used - pos.x } else { pos.x };
                pos.from_right = rtl;
            }
        }
        self.pending_start = self.positioned.len();
    }

    pub(super) fn allows_wrapping(&self) -> bool {
        !self.parent.white_space.nowrap()
    }

    pub(super) fn marker(
        &mut self,
        owner: NodeId,
        text: &str,
        style: &ComputedStyle,
        measure: &mut impl TextMeasurer,
    ) {
        self.paragraph = None;
        let text = format!("{text} ");
        // A symbol from a fallback font does not make the line taller.
        let metrics = TextMetrics {
            advance: measure.measure(&style.font, &text).advance,
            ..measure.measure(&style.font, "")
        };
        self.clear_for(metrics.advance);
        self.glyph(owner, &text, style, metrics, false, measure);
    }

    fn bounds(&self) -> (f64, f64) {
        // The height of the line is not known yet. Only shapes need it.
        let size = self.parent.font.size;
        let line = self.parent.line_height.resolve(size, size * 1.2);
        let (mut left, mut right) =
            self.exclusions
                .line_bounds(self.origin + self.y, line, self.width);
        let indent = self.parent.text_indent;
        if self.indent_line != indent.hanging {
            let offset = indent.length.resolve(if self.width.is_finite() {
                self.width
            } else {
                0.0
            });
            if self.parent.right_to_left {
                right -= offset;
            } else {
                left += offset;
            }
        }
        (left, right)
    }

    fn current_width(&self) -> f64 {
        let (left, right) = self.bounds();
        (right - left - self.wrap_inset).max(0.0)
    }

    // A float encountered after inline content can still share its line.
    // Keep the pieces pending so alignment and bidi use the reduced width.
    pub(super) fn place_float(
        &mut self,
        size: Rect,
        style: &ComputedStyle,
        measure: &mut impl TextMeasurer,
    ) -> Rect {
        if !self.line.is_empty() || !self.lines.is_empty() {
            self.paragraph = None;
        }
        let mut top = self.exclusions.clearance(self.position_y(), style.clear);
        if !self.line.is_empty()
            && top <= self.position_y()
            && self.used + size.width > self.current_width() + super::LAYOUT_EPSILON
        {
            self.flush(false, false, measure);
            top = self.position_y();
        }
        let placed = self.exclusions.place(top, self.width, size, style.float);
        let outline = style.float_shape.as_ref().map(|shape| {
            let base = if self.width.is_finite() {
                self.width
            } else {
                0.0
            };
            let resolve = |size: crate::css::Size| match size {
                crate::css::Size::Length(length) => length.resolve(base),
                _ => 0.0,
            };
            let insets = [
                style.margin.map(resolve),
                style.border.map(|border| {
                    if border.style.visible() {
                        border.width.resolve(base)
                    } else {
                        0.0
                    }
                }),
                style.padding.map(resolve),
            ];
            super::floats::Outline {
                polygons: shape.outline(placed, insets, style.radius),
                margin: style.shape_margin.resolve(base),
            }
        });
        self.exclusions.push_shaped(placed, style.float, outline);
        placed
    }

    fn clear_for(&mut self, width: f64) {
        if !self.line.is_empty() || width > self.width + super::LAYOUT_EPSILON {
            return;
        }
        while width > self.current_width() + super::LAYOUT_EPSILON {
            if let Some(bottom) = self.exclusions.next_bottom(self.origin + self.y) {
                if bottom - self.origin <= self.y {
                    break;
                }
                self.y = bottom - self.origin;
            } else {
                break;
            }
        }
    }

    // The inline end decoration belongs to the final word, not to every
    // line of a wrapped link. Its ::after anchor precedes the padding.
    pub(super) fn text_before_padding(
        &mut self,
        owner: NodeId,
        text: &str,
        style: Rc<ComputedStyle>,
        padding: f64,
        measure: &mut impl TextMeasurer,
    ) {
        self.paragraph = None;
        let end = text.trim_end_matches(css_space);
        let mut split = end.rfind(css_space).map_or(0, |i| i + 1);
        if !end[split..].is_ascii() && !style.white_space.nowrap() {
            split += line_breaks(&end[split..], &style)
                .take_while(|&at| split + at < end.len())
                .last()
                .unwrap_or(0);
        }
        if split != 0 {
            self.text(owner, &text[..split], style.clone(), measure);
        }
        self.wrap_inset += padding;
        self.text(owner, &text[split..], style, measure);
        self.wrap_inset -= padding;
    }

    pub fn text(
        &mut self,
        owner: NodeId,
        text: &str,
        style: Rc<ComputedStyle>,
        measure: &mut impl TextMeasurer,
    ) {
        if let Some(paragraph) = &mut self.paragraph {
            paragraph.record(owner, text, &style, &self.scope);
        }
        match style.white_space {
            WhiteSpace::Pre
            | WhiteSpace::PreWrap
            | WhiteSpace::BreakSpaces
            | WhiteSpace::BreakSpacesNoWrap => {
                let mut lines = text.split('\n').peekable();
                while let Some(line) = lines.next() {
                    for (i, run) in line.split('\t').enumerate() {
                        if i != 0 {
                            let mut space = measure.measure(&style.font, " ");
                            let ch = measure.measure(&style.font, "0").advance;
                            let (left, right) = self.bounds();
                            let edge = if self.parent.right_to_left {
                                self.width - right
                            } else {
                                left
                            };
                            space.advance =
                                style.tab_size.advance(edge + self.used, space.advance, ch);
                            if space.advance > 0.0 {
                                self.glyph(owner, "\t", &style, space, true, measure);
                            }
                            self.can_break = !style.white_space.nowrap();
                            self.trailing = Some('\t');
                        }
                        if run.is_empty() {
                            continue;
                        }
                        if style.white_space == WhiteSpace::BreakSpaces {
                            for part in run.split_inclusive(' ') {
                                self.breakable_text(owner, part, &style, measure, true);
                                self.can_break = part.ends_with(' ');
                            }
                        } else if style.white_space.nowrap() {
                            self.push_text(owner, run, &style, measure, false, false);
                        } else {
                            self.breakable_text(owner, run, &style, measure, true);
                        }
                    }
                    if lines.peek().is_some() {
                        self.line_break(measure);
                    }
                }
            }
            WhiteSpace::Normal
            | WhiteSpace::NoWrap
            | WhiteSpace::PreLine
            | WhiteSpace::PreserveBreaksNoWrap => {
                let mut rest = text;
                while !rest.is_empty() {
                    let first = rest.chars().next().unwrap();
                    if css_space(first) {
                        if style.white_space.preserves_breaks_only() && first == '\n' {
                            self.line_break(measure);
                        } else if self.line.last().is_some_and(|piece| !piece.hangs)
                            && self.collapsed.is_none()
                        {
                            self.collapsed = Some(boxes::Collapsed {
                                owner,
                                style: Rc::clone(&style),
                                scope: self.scope.clone(),
                                open: self.open.clone(),
                                opened: std::mem::take(&mut self.opening),
                            });
                        }
                        rest = &rest[first.len_utf8()..];
                        continue;
                    }
                    let end = rest.find(css_space).unwrap_or(rest.len());
                    if style.white_space.nowrap() {
                        self.push_text(owner, &rest[..end], &style, measure, false, false);
                    } else {
                        self.breakable_text(owner, &rest[..end], &style, measure, true);
                    }
                    rest = &rest[end..];
                }
            }
        }
    }

    fn breakable_text(
        &mut self,
        owner: NodeId,
        text: &str,
        style: &ComputedStyle,
        measure: &mut impl TextMeasurer,
        wrap: bool,
    ) {
        let mut breaks = line_breaks(text, style).peekable();
        if breaks.peek().is_some_and(|&end| end < text.len()) {
            let transformed = style.text_transform.transform(text);
            let advance = measure.measure(&style.font, &transformed).advance;
            let space = self
                .collapsed
                .as_ref()
                .map_or(0.0, |space| measure.measure(&space.style.font, " ").advance);
            // Keep the same shaping as intrinsic width measurement when
            // the text fits without taking any of its soft wrap opportunities.
            if self.occupied() + space + advance <= self.current_width() + super::LAYOUT_EPSILON {
                self.push_text(owner, text, style, measure, wrap, false);
                return;
            }
        }
        let mut start = 0;
        for end in breaks {
            if end > start {
                self.push_text(owner, &text[start..end], style, measure, wrap, start != 0);
            }
            start = end;
        }
    }

    fn break_between(&self, text: &str, style: &ComputedStyle) -> bool {
        if let (Some(previous), Some(next)) = (self.trailing, text.chars().next()) {
            if !style.allow_break(previous, next) {
                return false;
            }
            let mut pair = String::with_capacity(8);
            pair.push(previous);
            pair.push(next);
            unicode_linebreak::linebreaks(&pair).any(|(index, _)| index == previous.len_utf8())
        } else {
            false
        }
    }

    fn push_text(
        &mut self,
        owner: NodeId,
        text: &str,
        style: &ComputedStyle,
        measure: &mut impl TextMeasurer,
        wrap: bool,
        break_before: bool,
    ) {
        let text = style.text_transform.transform(text);
        let text = text.as_str();
        let metrics = measure.measure(&style.font, text);
        self.clear_for(metrics.advance);
        let pending = self.collapsed.take();
        let spacing = pending
            .as_ref()
            .map_or(0.0, |space| measure.measure(&space.style.font, " ").advance);
        if wrap
            && style.word_break != WordBreak::BreakAll
            && !style.break_anywhere()
            && !self.line.is_empty()
            && (break_before
                || self.can_break
                || pending.is_some()
                || self.break_between(text, style))
            && self.occupied() + spacing + metrics.advance
                > self.current_width() + super::LAYOUT_EPSILON
        {
            self.search_space = pending.is_some();
            let searched = self.search_space;
            self.drop_space(pending);
            self.flush(false, false, measure);
            self.search_space = searched;
            self.clear_for(metrics.advance);
        } else if let Some(space) = pending {
            self.space(space, measure);
        }
        if wrap
            && overflow_wrap(style) != OverflowWrap::Normal
            && self.occupied() + metrics.advance > self.current_width() + super::LAYOUT_EPSILON
        {
            self.wrap_graphemes(owner, text, style, measure);
        } else {
            self.glyph(owner, text, style, metrics, true, measure);
        }
        self.trailing = text.chars().last();
        self.can_break = false;
    }

    fn wrap_graphemes(
        &mut self,
        owner: NodeId,
        text: &str,
        style: &ComputedStyle,
        measure: &mut impl TextMeasurer,
    ) {
        let ends = crate::raster::grapheme_ends(text);
        let mut first = 0;
        let mut start = 0;
        while first < ends.len() {
            let head = measure.measure(&style.font, &text[start..ends[first]]);
            if !self.line.is_empty()
                && self.occupied() + head.advance > self.current_width() + super::LAYOUT_EPSILON
            {
                self.flush(false, false, measure);
            }
            self.clear_for(head.advance);
            let available = (self.current_width() - self.occupied()).max(0.0);
            let mut last = first;
            let mut metrics = head;
            // Probe short prefixes first to avoid shaping the entire suffix for every line.
            let mut next = first + 1;
            while next < ends.len() {
                let candidate = measure.measure(&style.font, &text[start..ends[next]]);
                if candidate.advance <= available + super::LAYOUT_EPSILON {
                    last = next;
                    metrics = candidate;
                    next = first + 2 * (next - first);
                } else {
                    break;
                }
            }
            let mut upper = next.min(ends.len());
            while last + 1 < upper {
                let mid = last + (upper - last) / 2;
                let candidate = measure.measure(&style.font, &text[start..ends[mid]]);
                if candidate.advance <= available + super::LAYOUT_EPSILON {
                    last = mid;
                    metrics = candidate;
                } else {
                    upper = mid;
                }
            }
            self.glyph(
                owner,
                &text[start..ends[last]],
                style,
                metrics,
                true,
                measure,
            );
            start = ends[last];
            first = last + 1;
            if first < ends.len() {
                self.flush(false, false, measure);
            }
        }
    }

    fn glyph(
        &mut self,
        owner: NodeId,
        text: &str,
        style: &ComputedStyle,
        metrics: TextMetrics,
        searchable: bool,
        measure: &mut impl TextMeasurer,
    ) {
        // A fallback font only makes the line taller when its height is normal.
        let metrics = if style.line_height != crate::css::LineHeight::Normal && !text.is_ascii() {
            TextMetrics {
                advance: metrics.advance,
                ..measure.measure(&style.font, "")
            }
        } else {
            metrics
        };
        let (baseline, height) = line_metrics(style, metrics);
        // An element with a box of its own paints its background there.
        let boxed = self.open.as_ref().is_some_and(|open| open.is(style));
        let piece = Piece {
            scope: self.scope.clone(),
            open: None,
            sides: None,
            outside: [0.; 2],
            flipped: false,
            hangs: false,
            fragment: Fragment {
                node: Some(owner),
                generated: None,
                pointer_events: !style.inert() && style.pointer_events && style.visible,
                cursor: style.cursor,
                rect: Rect {
                    x: self.used,
                    y: 0.0,
                    width: metrics.advance,
                    height,
                },
                kind: FragmentKind::Text(TextPaint {
                    shadows: style.text_shadows.clone(),
                    text: text.to_owned(),
                    rtl: style.right_to_left,
                    override_direction: false,
                    font: style.font.clone(),
                    color: if style.visible {
                        style.color
                    } else {
                        crate::css::Color::TRANSPARENT
                    },
                    gradient: if style.visible && style.color.3 == 0 {
                        style.text_gradient.clone()
                    } else {
                        None
                    },
                    background: if style.visible
                        && !boxed
                        && style.display == crate::css::Display::Inline
                        && !style.background_clip_text
                    {
                        style.background
                    } else {
                        Color::TRANSPARENT
                    },
                    baseline,
                    font_bounds: [metrics.ascent, metrics.descent],
                    underline: style.underline,
                    line_through: style.line_through,
                    decoration: style.decoration,
                    searchable: searchable && style.visible,
                    selectable: !style.inert() && style.user_select != crate::css::UserSelect::None,
                    search_space_before: std::mem::take(&mut self.search_space),
                }),
                children: super::Fragments::new(),
            },
            baseline,
            outer_height: height,
            align: if style.display == crate::css::Display::Inline {
                style.vertical_align
            } else {
                crate::css::VerticalAlign::Baseline
            },
        };
        self.push_piece(piece, metrics.advance);
    }

    pub fn atomic(
        &mut self,
        item: ElementBox,
        align: crate::css::VerticalAlign,
        table_only: bool,
        own_baseline: Option<f64>,
        measure: &mut impl TextMeasurer,
    ) {
        // A block table establishes its own formatting context. Its cell
        // text is not a line box of the enclosing inline-block.
        let baseline = own_baseline
            .or_else(|| {
                (!table_only)
                    .then(|| last_baseline(&item.fragment))
                    .flatten()
            })
            .unwrap_or(item.fragment.rect.height + item.edges.margin(2));
        self.atomic_piece(
            item.fragment,
            item.edges.margin.map(|margin| margin.unwrap_or(0.0)),
            baseline,
            measure,
        );
        if let Some(piece) = self.line.last_mut() {
            piece.align = align;
        }
    }

    pub(super) fn atomic_piece(
        &mut self,
        mut fragment: Fragment,
        [top, right, bottom, left]: [f64; 4],
        baseline: f64,
        measure: &mut impl TextMeasurer,
    ) {
        self.paragraph = None;
        let width = fragment.rect.width + left + right;
        self.clear_for(width);
        let pending = self.collapsed.take();
        let spacing = pending
            .as_ref()
            .map_or(0.0, |space| measure.measure(&space.style.font, " ").advance);
        if self.allows_wrapping()
            && !self.line.is_empty()
            && self.occupied() + width + spacing > self.current_width() + super::LAYOUT_EPSILON
        {
            self.drop_space(pending);
            self.flush(false, false, measure);
            self.clear_for(width);
        } else if let Some(space) = pending {
            self.space(space, measure);
        }
        let outer_height = fragment.rect.height + top + bottom;
        fragment.rect = fragment.rect.offset(self.used + left, top);
        let piece = Piece {
            scope: self.scope.clone(),
            open: None,
            sides: None,
            outside: [left, right],
            flipped: false,
            hangs: false,
            fragment,
            baseline: baseline + top,
            outer_height,
            align: crate::css::VerticalAlign::Baseline,
        };
        self.push_piece(piece, width);
        self.trailing = None;
        self.can_break = true;
    }

    /// Start a new line for unbreakable contents that do not fit.
    pub(super) fn keep_together(&mut self, width: f64, measure: &mut impl TextMeasurer) {
        let space = self
            .collapsed
            .as_ref()
            .map_or(0.0, |space| measure.measure(&space.style.font, " ").advance);
        if !self.line.is_empty()
            && (self.can_break
                || self.collapsed.is_some()
                || self.trailing.is_some_and(|ch| !ch.is_ascii()))
            && self.occupied() + space + width > self.current_width() + super::LAYOUT_EPSILON
        {
            self.flush(false, false, measure);
        }
    }

    pub fn soft_break(&mut self) {
        self.paragraph = None;
        self.can_break = true;
    }

    pub fn anchor(&mut self, node: NodeId) {
        self.paragraph = None;
        let (left, _) = self.bounds();
        self.fragments.push(Fragment {
            node: Some(node),
            generated: None,
            pointer_events: false,
            cursor: crate::css::Cursor::Auto,
            rect: Rect {
                x: left + self.occupied(),
                y: self.y,
                ..Rect::default()
            },
            kind: FragmentKind::Box(BoxPaint::new(
                Color::TRANSPARENT,
                [Border::default(); 4],
                [0.0; 4],
                Color::TRANSPARENT,
                false,
            )),
            children: super::Fragments::new(),
        });
    }

    pub fn line_break(&mut self, measure: &mut impl TextMeasurer) {
        self.flush(true, true, measure);
        self.rewrap(measure, true);
        self.paragraph_rtl = None;
        self.search_space = true;
    }

    fn flush(&mut self, force: bool, last: bool, measure: &mut impl TextMeasurer) {
        let space = self.collapsed.take();
        self.drop_space(space);
        self.trim_end();
        self.can_break = false;
        self.trailing = None;
        if self.line.is_empty() && !force {
            self.pending_start = self.positioned.len();
            return;
        }
        // Quirks and limited quirks omit the parent strut. Text still
        // contributes its own metrics, as does a break on an empty line.
        let metrics = measure.measure(&self.parent.font, "");
        let (strut, natural) = if self.omit_strut && !self.line.is_empty() {
            (0.0, 0.0)
        } else {
            line_metrics(&self.parent, metrics)
        };
        use crate::css::VerticalAlign;
        let em = self.parent.font.size;
        for piece in &mut self.line {
            let height = piece.outer_height;
            piece.baseline = match piece.align {
                VerticalAlign::Middle => height / 2.0 + em / 4.0,
                VerticalAlign::BaselineMiddle => height / 2.0,
                VerticalAlign::TextTop => metrics.ascent,
                VerticalAlign::TextBottom => height - metrics.descent,
                VerticalAlign::Sub => piece.baseline - em * 0.2,
                VerticalAlign::Super => piece.baseline + em / 3.0,
                VerticalAlign::Shift(offset) => piece.baseline + offset.resolve(height),
                _ => piece.baseline,
            };
        }
        let normal =
            |piece: &&Piece| !matches!(piece.align, VerticalAlign::Top | VerticalAlign::Bottom);
        let mut ascent = self
            .line
            .iter()
            .filter(normal)
            .map(|piece| piece.baseline)
            .fold(strut, f64::max);
        let mut descent = self
            .line
            .iter()
            .filter(normal)
            .map(|piece| piece.outer_height - piece.baseline)
            .fold(natural - strut, f64::max);
        for piece in &self.line {
            match piece.align {
                VerticalAlign::Top => descent = descent.max(piece.outer_height - ascent),
                VerticalAlign::Bottom => ascent = ascent.max(piece.outer_height - descent),
                _ => {}
            }
        }
        for piece in &mut self.line {
            match piece.align {
                VerticalAlign::Top => piece.baseline = ascent,
                VerticalAlign::Bottom => piece.baseline = piece.outer_height - descent,
                _ => {}
            }
        }
        let (left, right) = self.bounds();
        let line_width = (right - left).max(0.0);
        if self.parent.text_overflow == crate::css::TextOverflow::Ellipsis
            && self.parent.overflow_x != crate::css::Overflow::Visible
            && self.used > line_width + super::LAYOUT_EPSILON
            && line_width.is_finite()
        {
            let mut around = Vec::with_capacity(self.line.len());
            let mut fragments = self
                .line
                .drain(..)
                .map(|piece| {
                    let mut fragment = piece.fragment;
                    fragment.rect.y = ascent - piece.baseline;
                    around.push((piece.open, piece.sides, piece.outside));
                    fragment
                })
                .collect::<Vec<_>>();
            let marker = self.parent.overflow_marker();
            self.used = ellipsize(
                &mut fragments,
                line_width,
                &self.parent,
                ascent,
                measure,
                marker.as_deref().unwrap_or("…"),
            );
            let kept = fragments.len() - 1;
            around.truncate(kept);
            let around = around
                .into_iter()
                .chain(std::iter::once((None, None, [0.; 2])));
            self.line = fragments
                .into_iter()
                .zip(around)
                .map(|(mut fragment, (open, sides, outside))| {
                    let baseline = ascent - fragment.rect.y;
                    let outer_height = fragment.rect.height;
                    fragment.rect.y = 0.0;
                    Piece {
                        scope: None,
                        open,
                        sides,
                        outside,
                        flipped: false,
                        hangs: false,
                        fragment,
                        baseline,
                        outer_height,
                        align: crate::css::VerticalAlign::Baseline,
                    }
                })
                .collect();
        }
        let available = if right.is_finite() {
            (right - left).max(0.0) - self.used
        } else {
            0.0
        };
        let rtl = self.paragraph_direction();
        let mut alignment = if last {
            self.parent.physical_last_text_alignment(rtl)
        } else {
            self.parent.physical_text_alignment(rtl)
        };
        // Expand collapsible inter-word spaces; the fragments on either side retain
        // their own shaping and styling.
        if alignment == TextAlign::Justify && available > 0.0 {
            let spaces = self
                .line
                .iter()
                .filter(|piece| {
                    matches!(
                        &piece.fragment.kind, FragmentKind::Text(text) if text.text == " "
                    )
                })
                .count();
            if spaces > 0 {
                let extra = available / spaces as f64;
                let mut shift = 0.0;
                let mut positions = self.positioned[self.pending_start..]
                    .iter_mut()
                    .filter(|p| p.inline)
                    .peekable();
                for piece in &mut self.line {
                    while positions
                        .peek()
                        .is_some_and(|p| p.x <= piece.fragment.rect.x)
                    {
                        positions.next().unwrap().x += shift;
                    }
                    piece.fragment.rect.x += shift;
                    if matches!(&piece.fragment.kind, FragmentKind::Text(text) if text.text == " ")
                    {
                        piece.fragment.rect.width += extra;
                        shift += extra;
                    }
                }
                for pos in positions {
                    pos.x += shift;
                }
                self.used += available;
            } else if rtl {
                alignment = TextAlign::Right;
            }
        }
        // An overfull line overflows at the inline end, even when centered.
        // Otherwise the leading part of a clipped image becomes unreachable.
        if available < 0.0 {
            alignment = if rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            };
        }
        let offset = left
            + match alignment {
                TextAlign::Center => available / 2.0,
                TextAlign::End | TextAlign::Right => available,
                _ => 0.0,
            };
        // In an RTL line the first inline box sits at the right edge, so the
        // left-to-right placement is mirrored inside the line box.
        self.align_positions(offset, rtl);
        let content = self.used;
        let right_to_left = !self.position_bidi(measure, rtl) && rtl;
        let start = self.fragments.len();
        for piece in &mut self.line {
            if right_to_left {
                piece.fragment.rect.x = content - piece.fragment.rect.x - piece.fragment.rect.width;
                piece.flipped = true;
            }
            piece.fragment.rect = piece
                .fragment
                .rect
                .offset(offset, self.y + ascent - piece.baseline);
        }
        boxes::spans(&self.line, self.y + ascent, measure, &mut self.fragments);
        for mut piece in self.line.drain(..) {
            boxes::inherit(&mut piece);
            self.fragments.push(piece.fragment);
        }
        self.y += ascent + descent;
        self.lines.push(Line {
            start,
            end: self.fragments.len(),
            offset,
            used: content,
            bottom: self.y,
            width: line_width,
            remaining: available,
            alignment,
        });
        self.used = 0.0;
        self.indent_line = force && self.parent.text_indent.each_line;
    }

    pub fn take(&mut self, measure: &mut impl TextMeasurer) -> Content {
        self.flush(false, true, measure);
        self.rewrap(measure, false);
        self.search_space = false;
        let limit = self.parent.line_clamp.or_else(|| {
            (self.parent.legacy_box && self.parent.legacy_box_vertical)
                .then_some(self.parent.legacy_line_clamp)
                .flatten()
        });
        if let Some(limit) = limit.filter(|limit| self.lines.len() > *limit) {
            let last = &self.lines[limit - 1];
            let mut visible = self
                .fragments
                .drain(last.start..last.end)
                .collect::<Vec<_>>();
            self.fragments.truncate(last.start);
            // The boxes of inline elements follow the text that remains.
            let mut boxes = visible
                .extract_if(.., |fragment| {
                    matches!(&fragment.kind, FragmentKind::Box(paint) if paint.inline_box)
                })
                .collect::<Vec<_>>();
            let top = if limit > 1 {
                self.lines[limit - 2].bottom
            } else {
                0.0
            };
            for fragment in &mut visible {
                fragment.rect.x -= last.offset;
                if self.parent.right_to_left {
                    fragment.rect.x = last.used - fragment.rect.x - fragment.rect.width;
                }
                fragment.rect.y -= top;
            }
            let baseline = visible
                .iter()
                .find_map(|fragment| match &fragment.kind {
                    FragmentKind::Text(text) => Some(fragment.rect.y + text.baseline),
                    _ => None,
                })
                .unwrap_or(self.parent.font.size);
            let used = ellipsize(
                &mut visible,
                last.width,
                &self.parent,
                baseline,
                measure,
                "…",
            );
            let left = last.offset
                - match last.alignment {
                    TextAlign::Center => (last.width - last.used) / 2.0,
                    TextAlign::End | TextAlign::Right => last.width - last.used,
                    _ => 0.0,
                };
            let offset = left
                + match last.alignment {
                    TextAlign::Center => (last.width - used) / 2.0,
                    TextAlign::End | TextAlign::Right => last.width - used,
                    _ => 0.0,
                };
            for fragment in &mut visible {
                if self.parent.right_to_left {
                    fragment.rect.x = used - fragment.rect.x - fragment.rect.width;
                }
                fragment.rect = fragment.rect.offset(offset, top);
            }
            let ends = [offset, offset + used];
            boxes.retain_mut(|item| {
                let left = item.rect.x.max(ends[0]);
                item.rect.width = item.rect.right().min(ends[1]) - left;
                item.rect.x = left;
                item.rect.width > 0.
            });
            self.fragments.append(&mut boxes);
            self.fragments.extend(visible);
            self.y = last.bottom;
        }
        self.lines.clear();
        Content {
            fragments: std::mem::take(&mut self.fragments),
            height: std::mem::take(&mut self.y),
        }
    }
}

/// The first line of text of a box, from its top border edge.
pub(super) fn first_baseline(fragment: &Fragment) -> Option<f64> {
    match &fragment.kind {
        FragmentKind::Text(paint) => Some(paint.baseline),
        FragmentKind::Box(_) => fragment
            .children
            .iter()
            .find_map(|child| first_baseline(child).map(|baseline| child.rect.y + baseline)),
        _ => None,
    }
}

pub(super) fn last_baseline(fragment: &Fragment) -> Option<f64> {
    match &fragment.kind {
        FragmentKind::Text(paint) => Some(paint.baseline),
        FragmentKind::Box(paint) if !paint.clip => fragment
            .children
            .iter()
            .rev()
            .find_map(|child| last_baseline(child).map(|baseline| child.rect.y + baseline)),
        _ => None,
    }
}

/// Truncate a logical line at grapheme boundaries. The marker is a paint-only
/// fragment: it is never included in selection, find-in-page, or hit testing.
fn ellipsize(
    fragments: &mut Vec<Fragment>,
    width: f64,
    style: &ComputedStyle,
    baseline: f64,
    measure: &mut impl TextMeasurer,
    marker: &str,
) -> f64 {
    let metrics = measure.measure(&style.font, marker);
    let available = (width - metrics.advance).max(0.0);
    let mut used: f64 = 0.0;
    let mut count = 0;
    for fragment in fragments.iter_mut() {
        if fragment.rect.right() <= available + super::LAYOUT_EPSILON {
            used = used.max(fragment.rect.right());
            count += 1;
            continue;
        }
        if let FragmentKind::Text(text) = &mut fragment.kind {
            let room = (available - fragment.rect.x).max(0.0);
            let ends = crate::raster::grapheme_ends(&text.text);
            let mut low = 0;
            let mut high = ends.len();
            while low < high {
                let mid = (low + high + 1) / 2;
                if measure
                    .measure(&text.font, &text.text[..ends[mid - 1]])
                    .advance
                    <= room
                {
                    low = mid;
                } else {
                    high = mid - 1;
                }
            }
            if low > 0 {
                text.text.truncate(ends[low - 1]);
                fragment.rect.width = measure.measure(&text.font, &text.text).advance;
                used = used.max(fragment.rect.right());
                count += 1;
            }
        }
        break;
    }
    fragments.truncate(count);
    let marker_width = metrics.advance.min(width.max(0.0));
    let (_, height) = line_metrics(style, metrics);
    fragments.push(Fragment {
        node: None,
        generated: None,
        pointer_events: false,
        cursor: style.cursor,
        rect: Rect {
            x: used,
            y: baseline - metrics.ascent,
            width: marker_width,
            height,
        },
        kind: FragmentKind::Text(TextPaint {
            shadows: style.text_shadows.clone(),
            text: marker.to_owned(),
            rtl: style.right_to_left,
            override_direction: false,
            font: style.font.clone(),
            color: style.color,
            gradient: style.text_gradient.clone(),
            background: Color::TRANSPARENT,
            baseline: metrics.ascent,
            font_bounds: [metrics.ascent, metrics.descent],
            underline: style.underline,
            line_through: style.line_through,
            decoration: style.decoration,
            searchable: false,
            selectable: false,
            search_space_before: false,
        }),
        children: super::Fragments::new(),
    });
    used + marker_width
}
