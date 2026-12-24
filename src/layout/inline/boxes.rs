//! CSS 2.2 § 9.4.2 and § 10.6.1. The boxes of inline elements: one fragment
//! per line, with the start and end edges only on the first and last one.
use super::{
    super::{BoxPaint, CssImagePaint, Edges, Fragments, LAYOUT_EPSILON},
    ComputedStyle, Fragment, FragmentKind, Inline, NodeId, Piece, Rc, Rect, TextMeasurer, bidi,
};
use crate::css::{Color, Position, Size};

/// An inline element whose own box matters: it is painted, takes up space,
/// moves its contents, or is measured around atomic contents.
pub(in crate::layout) struct Open {
    parent: Option<Rc<Open>>,
    node: NodeId,
    style: Rc<ComputedStyle>,
    margin: [f64; 4],
    border: [f64; 4],
    padding: [f64; 4],
    shift: [f64; 2],
    opacity: f64,
}

/// Collapsible white space that is only placed when more content follows.
pub(super) struct Collapsed {
    pub owner: NodeId,
    pub style: Rc<ComputedStyle>,
    pub scope: Option<Rc<bidi::Scope>>,
    pub open: Option<Rc<Open>>,
    /// Elements that start with this space.
    pub opened: Vec<Rc<Open>>,
}

/// Element edges next to a piece of a line, in logical order.
#[derive(Clone, Default)]
pub(super) struct Sides {
    pub opened: Vec<Rc<Open>>,
    pub closed: Vec<Rc<Open>>,
}

impl Sides {
    fn lead(&self) -> f64 {
        self.opened.iter().map(|open| open.start()).sum()
    }

    fn trail(&self) -> f64 {
        self.closed.iter().map(|open| open.end()).sum()
    }
}

impl Open {
    fn start(&self) -> f64 {
        let side = if self.style.right_to_left { 1 } else { 3 };
        self.margin[side] + self.frame(side)
    }

    fn end(&self) -> f64 {
        let side = if self.style.right_to_left { 3 } else { 1 };
        self.margin[side] + self.frame(side)
    }

    fn frame(&self, side: usize) -> f64 {
        self.border[side] + self.padding[side]
    }

    /// Whether the element makes a line even without contents.
    fn edged(&self) -> bool {
        self.margin[1] != 0. || self.margin[3] != 0. || (0..4).any(|side| self.frame(side) != 0.)
    }

    /// Whether text with this style belongs directly to the element.
    pub(super) fn is(&self, style: &ComputedStyle) -> bool {
        std::ptr::eq(Rc::as_ptr(&self.style), style)
    }

    fn chain(self: &Rc<Self>) -> impl Iterator<Item = &Rc<Self>> {
        std::iter::successors(Some(self), |open| open.parent.as_ref())
    }
}

/// Whether an inline element needs a box of its own, apart from its contents.
pub(in crate::layout) fn decorated(style: &ComputedStyle, edges: &Edges) -> bool {
    edges.margin(1) != 0.
        || edges.margin(3) != 0.
        || (0..4).any(|side| edges.frame(side) != 0.)
        || style.background.3 != 0 && !style.background_clip_text
        || style.background_image.is_some()
        || style.paint_layers().next().is_some()
        || !style.box_shadows.is_empty()
        || style.outline().is_some()
        || style.opacity != 1.
        || style.position == Position::Relative
}

pub(in crate::layout) fn background_layers(
    style: &ComputedStyle,
    viewport: Option<(f64, f64)>,
) -> Vec<CssImagePaint> {
    style
        .paint_layers()
        .map(|layer| CssImagePaint {
            style: layer.image,
            gradient: layer.gradient,
            origin: layer.origin,
            clip: layer.clip,
            fixed: viewport.filter(|_| layer.fixed),
            bitmap: None,
        })
        .collect()
}

/// The part of one element on one line.
struct Span {
    open: Rc<Open>,
    left: f64,
    right: f64,
    start: bool,
    end: bool,
    flipped: bool,
    baseline: Option<f64>,
}

impl Span {
    fn fragment(&self, baseline: f64, measure: &mut impl TextMeasurer) -> Fragment {
        let open = &self.open;
        let style = &open.style;
        let metrics = measure.measure(&style.font, "");
        let baseline = self.baseline.unwrap_or(baseline);
        // Physical sides that continue on another line stay open.
        let (left, right) = if self.flipped {
            (self.end, self.start)
        } else {
            (self.start, self.end)
        };
        let present = [true, right, true, left];
        let keep = |widths: [f64; 4]| -> [f64; 4] {
            std::array::from_fn(|side| if present[side] { widths[side] } else { 0. })
        };
        let mut borders = style.border;
        if !style.visible {
            for border in &mut borders {
                border.color = Some(Color::TRANSPARENT);
            }
        }
        let fill = if style.visible && !style.background_clip_text {
            style.background
        } else {
            Color::TRANSPARENT
        };
        let mut paint = BoxPaint::new(fill, borders, keep(open.border), style.color, false);
        paint.inline_box = true;
        paint.padding = keep(open.padding);
        paint.radius = style.radius;
        for (corner, side) in [(0, left), (1, right), (2, right), (3, left)] {
            if !side {
                paint.radius[corner] = [crate::css::Length::ZERO; 2];
            }
        }
        paint.opacity = open.opacity;
        paint.background_clip = style.background_color_clip();
        if style.visible {
            paint.gradient = style
                .background_image
                .clone()
                .filter(|_| !style.background_clip_text);
            paint.background_layers = background_layers(style, None);
            paint.shadows.clone_from(&style.box_shadows);
            paint.outline = style.outline();
        }
        let above = metrics.ascent + open.frame(0);
        Fragment {
            node: Some(open.node),
            generated: None,
            pointer_events: !style.inert() && style.pointer_events && style.visible,
            cursor: style.cursor,
            rect: Rect {
                x: self.left,
                y: baseline - above,
                width: (self.right - self.left).max(0.),
                height: above + metrics.descent + open.frame(2),
            },
            kind: FragmentKind::Box(paint),
            children: Fragments::new(),
        }
    }
}

/// The fragments of the elements on a line, outer ones first. `baseline` is
/// that of the line, for elements without text of their own.
pub(super) fn spans(
    line: &[Piece],
    baseline: f64,
    measure: &mut impl TextMeasurer,
    output: &mut Vec<Fragment>,
) {
    let mut spans: Vec<Span> = Vec::new();
    let none = Sides::default();
    for piece in line {
        let Some(open) = &piece.open else { continue };
        let sides = piece.sides.as_deref().unwrap_or(&none);
        let (lead, trail) = (sides.lead(), sides.trail());
        let rect = piece.fragment.rect;
        let mut chain = open.chain().collect::<Vec<_>>();
        chain.reverse();
        for (level, open) in chain.iter().enumerate() {
            let opened = sides.opened.iter().position(|side| Rc::ptr_eq(side, open));
            let closed = sides.closed.iter().position(|side| Rc::ptr_eq(side, open));
            let near = opened.map_or(lead, |index| {
                let inner: f64 = sides.opened[index..].iter().map(|side| side.start()).sum();
                inner - open.margin[if open.style.right_to_left { 1 } else { 3 }]
            });
            let far = closed.map_or(trail, |index| {
                let inner: f64 = sides.closed[..=index].iter().map(|side| side.end()).sum();
                inner - open.margin[if open.style.right_to_left { 3 } else { 1 }]
            });
            let (before, after) = if piece.flipped {
                (far, near)
            } else {
                (near, far)
            };
            let left = rect.x - piece.outside[0] - before;
            let right = rect.right() + piece.outside[1] + after;
            let own = match &piece.fragment.kind {
                FragmentKind::Text(text) if level + 1 == chain.len() => {
                    Some(rect.y + text.baseline)
                }
                _ => None,
            };
            if let Some(span) = spans.iter_mut().find(|span| Rc::ptr_eq(&span.open, open)) {
                span.left = span.left.min(left);
                span.right = span.right.max(right);
                span.start |= opened.is_some();
                span.end |= closed.is_some();
                span.baseline = span.baseline.or(own);
            } else {
                spans.push(Span {
                    open: Rc::clone(open),
                    left,
                    right,
                    start: opened.is_some(),
                    end: closed.is_some(),
                    flipped: piece.flipped,
                    baseline: own,
                });
            }
        }
    }
    output.extend(spans.iter().map(|span| {
        let mut fragment = span.fragment(baseline, measure);
        let [x, y] = span.open.shift;
        fragment.rect = fragment.rect.offset(x, y);
        fragment
    }));
}

/// Move and fade the contents of relatively positioned or translucent
/// elements, which are not nested in the fragments of those elements.
pub(super) fn inherit(piece: &mut Piece) {
    let Some(open) = &piece.open else { return };
    let [x, y] = open.shift;
    piece.fragment.rect = piece.fragment.rect.offset(x, y);
    if open.opacity == 1. {
        return;
    }
    match &mut piece.fragment.kind {
        FragmentKind::Text(text) => {
            text.color.3 = (f64::from(text.color.3) * open.opacity).round() as u8;
        }
        FragmentKind::Box(paint) => paint.opacity *= open.opacity,
        _ => {}
    }
}

impl Piece {
    pub(super) fn sides(&mut self) -> &mut Sides {
        self.sides.get_or_insert_default()
    }

    /// Space that element edges take up to the left and right of the piece.
    pub(super) fn around(&self) -> [f64; 2] {
        let [lead, trail] = self
            .sides
            .as_ref()
            .map_or([0.; 2], |sides| [sides.lead(), sides.trail()]);
        if self.flipped {
            [trail, lead]
        } else {
            [lead, trail]
        }
    }
}

impl Inline {
    pub(in crate::layout) fn open(
        &mut self,
        node: NodeId,
        style: &Rc<ComputedStyle>,
        edges: &Edges,
        width: f64,
    ) {
        let parent = self.open.clone();
        let mut shift = parent.as_ref().map_or([0.; 2], |open| open.shift);
        if style.position == Position::Relative {
            let resolve = |size: Size| match size {
                Size::Length(length) => Some(length.resolve(width)),
                _ => None,
            };
            let [top, right, bottom, left] = style.inset;
            let pick = |start: Size, end: Size| {
                resolve(start)
                    .or_else(|| resolve(end).map(|end| -end))
                    .unwrap_or(0.)
            };
            shift[0] += if style.right_to_left && right != Size::Auto {
                -pick(right, left)
            } else {
                pick(left, right)
            };
            shift[1] += pick(top, bottom);
        }
        let opacity = parent.as_ref().map_or(1., |open| open.opacity) * style.opacity;
        let open = Rc::new(Open {
            parent,
            node,
            style: Rc::clone(style),
            margin: std::array::from_fn(|side| edges.margin(side)),
            border: edges.border,
            padding: edges.padding,
            shift,
            opacity,
        });
        self.paragraph = None;
        self.opening.push(Rc::clone(&open));
        self.open = Some(open);
    }

    pub(in crate::layout) fn close(&mut self, measure: &mut impl TextMeasurer) {
        let Some(open) = self.open.clone() else {
            return;
        };
        self.paragraph = None;
        let edged = open.edged();
        if edged {
            // White space before an end edge stays inside the element, unless
            // it turns out to be the end of the line.
            let inside = self.collapsed.take_if(|space| {
                space
                    .open
                    .as_ref()
                    .is_some_and(|inner| inner.chain().any(|outer| Rc::ptr_eq(outer, &open)))
            });
            if let Some(space) = inside {
                self.can_break = !space.style.white_space.nowrap();
                self.space(space, measure);
                self.line.last_mut().unwrap().hangs = true;
                self.trailing = Some(' ');
            }
        }
        if let Some(index) = self
            .opening
            .iter()
            .position(|other| Rc::ptr_eq(other, &open))
        {
            if edged {
                self.empty_box(&open, measure);
            } else {
                self.opening.remove(index);
            }
        }
        if edged && let Some(piece) = self.line.last_mut() {
            piece.sides().closed.push(Rc::clone(&open));
            self.used += open.end();
        }
        self.open = open.parent.clone();
    }

    // An element without contents still shows its edges and takes a line.
    fn empty_box(&mut self, open: &Rc<Open>, measure: &mut impl TextMeasurer) {
        let space = self.collapsed.take();
        let advance = space
            .as_ref()
            .map_or(0., |space| measure.measure(&space.style.font, " ").advance);
        if self.allows_wrapping()
            && !self.line.is_empty()
            && (space.is_some() || self.can_break)
            && self.occupied() + advance + open.end() > self.current_width() + LAYOUT_EPSILON
        {
            self.collapsed = space;
            self.flush(false, false, measure);
        } else if let Some(space) = space {
            self.space(space, measure);
        }
        let metrics = measure.measure(&open.style.font, "");
        self.glyph(open.node, "", &open.style, metrics, false, measure);
        self.line.last_mut().unwrap().fragment.node = None;
    }

    /// Place collapsed white space with the elements it belongs to.
    pub(super) fn space(&mut self, space: Collapsed, measure: &mut impl TextMeasurer) {
        let metrics = measure.measure(&space.style.font, " ");
        let opening = std::mem::replace(&mut self.opening, space.opened);
        let open = std::mem::replace(&mut self.open, space.open);
        self.glyph(space.owner, " ", &space.style, metrics, true, measure);
        self.open = open;
        self.opening = opening;
        self.line.last_mut().unwrap().scope = space.scope;
    }

    /// Dropped white space leaves its element edges to the next content.
    pub(super) fn drop_space(&mut self, space: Option<Collapsed>) {
        if let Some(space) = space
            && !space.opened.is_empty()
        {
            self.opening.splice(0..0, space.opened);
        }
    }

    /// Width of the line so far, with the edges that the next piece adds.
    pub(super) fn occupied(&self) -> f64 {
        self.used + self.opening.iter().map(|open| open.start()).sum::<f64>()
    }

    pub(super) fn push_piece(&mut self, mut piece: Piece, width: f64) {
        if !self.opening.is_empty() {
            let edges = self.occupied() - self.used;
            piece.sides().opened = std::mem::take(&mut self.opening);
            piece.fragment.rect.x += edges;
            self.used += edges;
        }
        piece.open.clone_from(&self.open);
        self.line.push(piece);
        self.used += width;
    }

    // White space at the end of a line is removed even inside an element.
    pub(super) fn trim_end(&mut self) {
        let [.., before, last] = self.line.as_mut_slice() else {
            return;
        };
        if !last.hangs
            || last
                .sides
                .as_ref()
                .is_some_and(|sides| !sides.opened.is_empty())
        {
            return;
        }
        self.used -= last.fragment.rect.width;
        if let Some(sides) = last.sides.take() {
            before.sides().closed.extend(sides.closed);
        }
        self.line.pop();
    }
}
