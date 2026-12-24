use std::rc::Rc;

use crate::{
    css::{Alignment, ComputedStyle, FlexDirection, FlexWrap, Position, Size, WritingMode},
    html::{NodeId, NodeKind},
};

use super::{
    Content, Edges, ElementBox, Engine, Fragment, Override, Space, TextMeasurer, box_dimension,
    inline, svg,
};

enum Subject {
    Element(NodeId),
    Text(NodeId, String),
}

struct Item {
    subject: Subject,
    style: Rc<ComputedStyle>,
    edges: Edges,
    base: f64,
    hypothetical: f64,
    minimum: f64,
    maximum: f64,
    target: f64,
    frozen: bool,
}

struct Placed {
    element: Option<ElementBox>,
    text: Option<Content>,
    cross: f64,
}

impl Placed {
    /// Distance from the cross-start margin edge to the first baseline. A
    /// box without text is aligned by its bottom border edge.
    fn baseline(&self, margin: f64) -> f64 {
        let text = match (&self.element, &self.text) {
            (Some(element), _) => inline::first_baseline(&element.fragment),
            (_, Some(text)) => text.fragments.iter().find_map(|fragment| {
                inline::first_baseline(fragment).map(|baseline| fragment.rect.y + baseline)
            }),
            _ => None,
        };
        margin + text.unwrap_or(self.cross)
    }
}

struct Line {
    start: usize,
    end: usize,
    cross: f64,
    /// Largest distance from the cross-start edge to an aligned baseline.
    baseline: f64,
}

#[derive(Clone, Copy)]
struct Axis {
    row: bool,
    reverse: bool,
    reverse_cross: bool,
    logical_row: bool,
}

impl Axis {
    fn new(direction: FlexDirection, writing_mode: WritingMode) -> Self {
        let vertical = writing_mode != WritingMode::HorizontalTb;
        let logical_row = matches!(direction, FlexDirection::Row | FlexDirection::RowReverse);
        let reversed_block = writing_mode == WritingMode::VerticalRl;
        Self {
            row: logical_row != vertical,
            reverse: matches!(
                direction,
                FlexDirection::RowReverse | FlexDirection::ColumnReverse
            ) ^ (!logical_row && reversed_block),
            reverse_cross: logical_row && reversed_block,
            logical_row,
        }
    }

    fn low_side(self) -> usize {
        if self.row { 3 } else { 0 }
    }
    fn high_side(self) -> usize {
        if self.row { 1 } else { 2 }
    }
    fn cross_low(self) -> usize {
        if self.row { 0 } else { 3 }
    }
    fn cross_high(self) -> usize {
        if self.row { 2 } else { 1 }
    }

    fn offsets(self, main: f64, cross: f64) -> (f64, f64) {
        if self.row {
            (main, cross)
        } else {
            (cross, main)
        }
    }

    fn main_margins(self, item: &Item) -> f64 {
        item.edges.margin(self.low_side()) + item.edges.margin(self.high_side())
    }

    fn cross_margins(self, item: &Item) -> f64 {
        item.edges.margin(self.cross_low()) + item.edges.margin(self.cross_high())
    }
}

// Column flex layout may need each child's intrinsic height both when
// measuring the parent and when placing it. Keep only this scalar per set
// of constraints. The final layout still produces its own fragments, grid
// tracks and positioned descendants, and no data crosses layout passes.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct HeightRequest {
    node: NodeId,
    width: u64,
    height: Option<u64>,
    depth: usize,
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn flex_base_height(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        space: Space,
        depth: usize,
        frame: f64,
    ) -> f64 {
        // A different available block size only matters if it changes a
        // resolved dimension or supplies the orthogonal fallback size.
        let basis = space.height.filter(|_| {
            style.writing_mode != WritingMode::HorizontalTb
                || [style.height, style.min_height, style.max_height]
                    .iter()
                    .any(|size| size.definite(space.height) != size.definite(None))
        });
        let key = HeightRequest {
            node,
            width: space.width.to_bits(),
            height: basis.map(f64::to_bits),
            depth,
        };
        let independent = self.subgrids.is_empty();
        if independent && let Some(&height) = self.flex_heights.get(&key) {
            return height;
        }
        let previous = self.measuring_height.replace(node);
        let child = self.element(node, space, Override::default(), depth);
        self.measuring_height = previous;
        let Some(child) = child else {
            return frame;
        };
        let height = child.fragment.rect.height;
        if independent && self.budget > 0 {
            self.flex_heights.insert(key, height);
        }
        height
    }

    pub(super) fn orthogonal_flex_size(
        &mut self,
        node: NodeId,
        space: Space,
        fallback_height: f64,
        style: &Rc<ComputedStyle>,
        depth: usize,
    ) -> (f64, Option<f64>) {
        let axis = Axis::new(style.flex_direction, style.writing_mode);
        let main_basis = if axis.row { None } else { space.height };
        let (mut items, _) = self.flex_subjects(node, space, style, axis, main_basis, depth);
        if items.is_empty() {
            return (0.0, None);
        }
        items.sort_by_key(|item| item.style.order);
        let wrap = style.flex_wrap != FlexWrap::NoWrap;
        let main_gap = if axis.logical_row {
            style.column_gap
        } else {
            style.row_gap
        };
        let gap = main_gap.resolve(main_basis.unwrap_or(0.0)).max(0.0);
        let outer_main = |item: &Item| (item.hypothetical + axis.main_margins(item)).max(0.0);
        if axis.row {
            let maximum = items.iter().map(outer_main).sum::<f64>() + gap_count(items.len()) * gap;
            let minimum = if wrap {
                items.iter().map(outer_main).fold(0.0, f64::max)
            } else {
                items
                    .iter()
                    .map(|item| item.minimum + axis.main_margins(item))
                    .sum::<f64>()
                    + gap_count(items.len()) * gap
            };
            return (maximum.min(space.width).max(minimum), None);
        }

        let largest = items.iter().map(outer_main).fold(0.0, f64::max);
        let main = main_basis.unwrap_or(largest);
        let inline = main_basis.is_none().then(|| {
            let maximum = items.iter().map(outer_main).sum::<f64>() + gap_count(items.len()) * gap;
            maximum.min(fallback_height).max(largest)
        });
        let lines = make_lines(&items, main, gap, axis, wrap);
        let cross_gap = style.row_gap.resolve(0.0).max(0.0);
        let mut width = gap_count(lines.len()) * cross_gap;
        for line in lines {
            let mut cross = 0.0_f64;
            for item in &mut items[line.start..line.end] {
                item.target = item.hypothetical;
                let measured = self.layout_flex_subject(item, axis, space, None, depth);
                cross = cross.max(measured.cross + axis.cross_margins(item));
            }
            width += cross;
        }
        (width, inline)
    }

    pub(super) fn flex(
        &mut self,
        node: NodeId,
        space: Space,
        style: &Rc<ComputedStyle>,
        height_limits: (f64, f64),
        width_definite: bool,
        depth: usize,
    ) -> Content {
        let axis = Axis::new(style.flex_direction, style.writing_mode);
        let definite_main = if axis.row {
            Some(space.width)
        } else {
            space.height
        };
        let definite_cross = if axis.row {
            space.height
        } else {
            Some(space.width)
        };
        let width_basis = width_definite.then_some(space.width);
        let (block_size, inline_size) = if style.writing_mode == WritingMode::HorizontalTb {
            (space.height, width_basis)
        } else {
            (width_basis, space.height)
        };
        let row_gap = style.row_gap.resolve(block_size.unwrap_or(0.0)).max(0.0);
        let column_gap = style
            .column_gap
            .resolve(inline_size.unwrap_or(0.0))
            .max(0.0);
        let (gap, cross_gap) = if axis.logical_row {
            (column_gap, row_gap)
        } else {
            (row_gap, column_gap)
        };
        let main_basis = if axis.row { width_basis } else { definite_main };
        let (mut items, positioned) =
            self.flex_subjects(node, space, style, axis, main_basis, depth);
        items.sort_by_key(|item| item.style.order);
        if items.is_empty() {
            return Content {
                fragments: self.place_positioned(
                    positioned,
                    Space {
                        height: Some(space.height.unwrap_or(0.0)),
                        ..space
                    },
                    depth,
                ),
                height: 0.0,
            };
        }
        // The content decides an indefinite main size, within the limits of
        // the container. Its items flex when a limit applies.
        let (mut main, limited) = definite_main.map_or_else(
            || {
                let content = items
                    .iter()
                    .map(|item| item.hypothetical + axis.main_margins(item))
                    .sum::<f64>()
                    + gap_count(items.len()) * gap;
                let main = content.clamp(height_limits.0, height_limits.1);
                (main, (main - content).abs() > super::LAYOUT_EPSILON)
            },
            |main| (main, false),
        );
        // The caller is measuring just the border-box height. In a column
        // the main size is known before placement. Horizontal overflow can
        // add a scrollbar, in which case the actual fragments are required.
        let probing = self.measuring_height == Some(node)
            && !matches!(
                style.overflow_x,
                crate::css::Overflow::Scroll | crate::css::Overflow::Auto
            );
        if probing && !axis.row {
            return Content {
                height: main.max(0.0),
                fragments: Vec::new(),
            };
        }
        let mut lines = make_lines(
            &items,
            main,
            gap,
            axis,
            style.flex_wrap != FlexWrap::NoWrap && (definite_main.is_some() || limited),
        );
        if limited && lines.len() > 1 {
            // Wrapped lines need only the length of the longest one.
            let longest = lines
                .iter()
                .map(|line| {
                    let group = &items[line.start..line.end];
                    group
                        .iter()
                        .map(|item| item.hypothetical + axis.main_margins(item))
                        .sum::<f64>()
                        + gap_count(group.len()) * gap
                })
                .fold(0.0, f64::max);
            main = longest.clamp(height_limits.0, height_limits.1);
        }
        let mut placed = Vec::with_capacity(items.len());
        for line in &mut lines {
            let mut below = 0.0_f64;
            let group = &mut items[line.start..line.end];
            if definite_main.is_some() || limited {
                distribute(group, axis, main, gap);
            } else {
                for item in group.iter_mut() {
                    item.target = item.hypothetical;
                }
            }
            for item in group {
                let align = align_item(style.align_items, item.style.align_self);
                let cross_is_auto = if axis.row {
                    item.style.height == Size::Auto
                } else {
                    item.style.width == Size::Auto
                };
                let force_cross = if style.flex_wrap == FlexWrap::NoWrap
                    && align == Alignment::Stretch
                    && cross_is_auto
                    && item.edges.margin[axis.cross_low()].is_some()
                    && item.edges.margin[axis.cross_high()].is_some()
                {
                    definite_cross.map(|cross| (cross - axis.cross_margins(item)).max(0.0))
                } else {
                    None
                };
                let previous = self.measuring_height;
                let aligned = axis.row
                    && align == Alignment::Baseline
                    && item.edges.margin[0].is_some()
                    && item.edges.margin[2].is_some();
                if aligned {
                    self.measuring_height = None;
                } else if probing && let Subject::Element(child) = item.subject {
                    self.measuring_height = Some(child);
                }
                let placement = self.layout_flex_subject(item, axis, space, force_cross, depth);
                self.measuring_height = previous;
                let outer = placement.cross + axis.cross_margins(item);
                line.cross = line.cross.max(outer);
                if aligned {
                    let baseline = placement.baseline(item.edges.margin(0));
                    line.baseline = line.baseline.max(baseline);
                    below = below.max(outer - baseline);
                    line.cross = line.cross.max(line.baseline + below);
                }
                placed.push(placement);
            }
        }
        if style.flex_wrap == FlexWrap::NoWrap
            && let Some(cross) = definite_cross
        {
            lines[0].cross = cross;
        }
        let intrinsic_cross: f64 =
            lines.iter().map(|line| line.cross).sum::<f64>() + gap_count(lines.len()) * cross_gap;
        let available_cross = definite_cross.unwrap_or_else(|| {
            if axis.row {
                intrinsic_cross.clamp(height_limits.0, height_limits.1)
            } else {
                intrinsic_cross
            }
        });
        if probing {
            return Content {
                height: available_cross.max(0.0),
                fragments: Vec::new(),
            };
        }
        let free_cross = available_cross - intrinsic_cross;
        let align_content = if style.align_content == Alignment::Normal {
            Alignment::Stretch
        } else {
            style.align_content
        };
        let extra_cross = if align_content == Alignment::Stretch {
            free_cross.max(0.0) / lines.len() as f64
        } else {
            0.0
        };
        let (cross_start, extra_cross_gap) = distribute_alignment(
            align_content,
            if style.safe_alignment(0) {
                free_cross.max(0.0)
            } else {
                free_cross
            },
            lines.len(),
        );
        let mut cross_cursor = cross_start;
        let wrap_reverse = (style.flex_wrap == FlexWrap::WrapReverse) ^ axis.reverse_cross;
        let mut fragments = Vec::new();
        for line in lines {
            let cross_size = (line.cross + extra_cross).max(0.0);
            let cross_origin = if wrap_reverse {
                available_cross - cross_cursor - cross_size
            } else {
                cross_cursor
            };
            let group = &items[line.start..line.end];
            let total = group
                .iter()
                .map(|item| item.target + axis.main_margins(item))
                .sum::<f64>()
                + gap_count(group.len()) * gap;
            let free_main = main - total;
            let auto = group
                .iter()
                .map(|item| {
                    usize::from(item.edges.margin[axis.low_side()].is_none())
                        + usize::from(item.edges.margin[axis.high_side()].is_none())
                })
                .sum::<usize>();
            let auto_share = if auto > 0 {
                free_main.max(0.0) / auto as f64
            } else {
                0.0
            };
            let (mut main_cursor, extra_gap) = distribute_alignment(
                style.justify_content,
                if style.safe_alignment(1) && free_main < 0. {
                    0.
                } else if auto > 0 {
                    free_main.min(0.0)
                } else {
                    free_main
                },
                group.len(),
            );
            for (index, item) in (line.start..line.end).zip(group) {
                let placement = &mut placed[index];
                let align = align_item(style.align_items, item.style.align_self);
                let cross_is_auto = if axis.row {
                    item.style.height == Size::Auto
                } else {
                    item.style.width == Size::Auto
                };
                let start = item.edges.margin[axis.cross_low()];
                let end = item.edges.margin[axis.cross_high()];
                if align == Alignment::Stretch
                    && cross_is_auto
                    && start.is_some()
                    && end.is_some()
                    && placement.element.is_some()
                {
                    let wanted = (cross_size - axis.cross_margins(item)).max(0.0);
                    let within_limits = if axis.row {
                        super::constrain(
                            wanted,
                            item.style.min_height,
                            item.style.max_height,
                            space.height,
                            item.edges.vertical(),
                            item.style.box_sizing,
                        )
                    } else {
                        super::constrain(
                            wanted,
                            item.style.min_width,
                            item.style.max_width,
                            Some(space.width),
                            item.edges.horizontal(),
                            item.style.box_sizing,
                        )
                    };
                    // Single-line items with a definite cross size were already
                    // stretched in the first pass, including percentage children.
                    let needs_percent_base = (style.flex_wrap != FlexWrap::NoWrap
                        || definite_cross.is_none())
                        && matches!(item.subject, Subject::Element(node) if self.percent_height_subtree(node));
                    if (within_limits - placement.cross).abs() > 0.001 || needs_percent_base {
                        let stretched =
                            self.layout_flex_subject(item, axis, space, Some(within_limits), depth);
                        if stretched.element.is_some() {
                            *placement = stretched;
                        }
                    }
                }
                let mut cross_free = cross_size - placement.cross - axis.cross_margins(item);
                let mut cross_offset = start.unwrap_or(0.0);
                if (start.is_none() || end.is_none()) && cross_free > 0.0 {
                    if start.is_none() {
                        cross_offset += if end.is_none() {
                            cross_free / 2.0
                        } else {
                            cross_free
                        };
                    }
                } else {
                    let safe = if item.style.align_self == Alignment::Auto {
                        style.safe_alignment(2)
                    } else {
                        item.style.safe_alignment(4)
                    };
                    if align == Alignment::Baseline || (safe && cross_free < 0.) {
                        cross_free = 0.0;
                    }
                    cross_offset += match align {
                        Alignment::Baseline if axis.row => {
                            line.baseline - placement.baseline(item.edges.margin(0))
                        }
                        Alignment::Center => cross_free / 2.0,
                        Alignment::End | Alignment::FlexEnd => {
                            if wrap_reverse {
                                0.0
                            } else {
                                cross_free
                            }
                        }
                        Alignment::FlexStart => {
                            if wrap_reverse {
                                cross_free
                            } else {
                                0.0
                            }
                        }
                        _ => 0.0,
                    };
                }
                let low_margin = item.edges.margin[axis.low_side()].unwrap_or(auto_share);
                let high_margin = item.edges.margin[axis.high_side()].unwrap_or(auto_share);
                let main_offset = if axis.reverse {
                    main - main_cursor - high_margin - item.target
                } else {
                    main_cursor + low_margin
                };
                let (x, y) = axis.offsets(main_offset, cross_origin + cross_offset);
                if let Some(mut child) = placement.element.take() {
                    child.fragment.rect = child.fragment.rect.offset(x, y);
                    fragments.push(child.fragment);
                }
                if let Some(content) = placement.text.take() {
                    fragments.extend(content.fragments.into_iter().map(|mut fragment| {
                        fragment.rect = fragment.rect.offset(x, y);
                        fragment
                    }));
                }
                main_cursor += item.target + low_margin + high_margin + gap + extra_gap;
            }
            cross_cursor += cross_size + cross_gap + extra_cross_gap;
        }
        let height = if axis.row {
            available_cross.max(0.0)
        } else {
            main.max(0.0)
        };
        fragments.extend(self.place_positioned(
            positioned,
            Space {
                height: Some(height),
                ..space
            },
            depth,
        ));
        Content { fragments, height }
    }

    fn flex_subjects(
        &mut self,
        node: NodeId,
        space: Space,
        parent: &Rc<ComputedStyle>,
        axis: Axis,
        definite_main: Option<f64>,
        depth: usize,
    ) -> (Vec<Item>, Vec<NodeId>) {
        let mut subjects = Vec::new();
        let mut positioned = Vec::new();
        let mut text: Option<(NodeId, String)> = None;
        let flush = |subjects: &mut Vec<Subject>, text: &mut Option<(NodeId, String)>| {
            if let Some((node, text)) = text.take()
                && !text.chars().all(inline::css_space)
            {
                subjects.push(Subject::Text(node, text));
            }
        };
        for child in self.children(node) {
            match &self.document.node(child).kind {
                NodeKind::Text(value) => {
                    text.get_or_insert_with(|| (child, String::new()))
                        .1
                        .push_str(self.document.display_text(child, value));
                }
                NodeKind::Element { .. } => {
                    let style = self.style(child);
                    if matches!(style.position, Position::Absolute | Position::Fixed) {
                        positioned.push(child);
                    } else {
                        flush(&mut subjects, &mut text);
                        subjects.push(Subject::Element(child));
                    }
                }
                _ => {}
            }
        }
        flush(&mut subjects, &mut text);
        let mut items = Vec::new();
        for subject in subjects {
            let style = match &subject {
                Subject::Element(child) => self.style(*child),
                Subject::Text(..) => Rc::new(ComputedStyle::anonymous(parent)),
            };
            let edges = Self::edges(&style, space.width);
            let style = edges.resolve_sizes(style, space);
            let frame = if axis.row {
                edges.horizontal()
            } else {
                edges.vertical()
            };
            let (dimension, min, max) = if axis.row {
                (style.width, style.min_width, style.max_width)
            } else {
                (style.height, style.min_height, style.max_height)
            };
            let specified = box_dimension(dimension, definite_main, frame, style.box_sizing);
            let flex_basis =
                edges.resolve_stretch(style.flex_basis, definite_main, axis.row, style.box_sizing);
            let basis = if flex_basis == Size::Auto {
                specified
            } else {
                box_dimension(flex_basis, definite_main, frame, style.box_sizing)
            };
            let explicit_min = box_dimension(min, definite_main, frame, style.box_sizing);
            let overflow = if axis.row {
                style.overflow_x
            } else {
                style.overflow_y
            };
            let needs_auto_min = explicit_min.is_none() && !overflow.scrollable();
            let intrinsic = if axis.row && (basis.is_none() || needs_auto_min) {
                match &subject {
                    Subject::Element(child) => self.intrinsic(*child, depth + 1),
                    Subject::Text(_, value) => self.intrinsic_text(value, &style),
                }
            } else {
                super::Intrinsic::default()
            };
            let auto_base = if basis.is_some() && (axis.row || !needs_auto_min) {
                // With a definite base, only the column's automatic minimum
                // can still use the intrinsic base.
                frame
            } else if axis.row {
                let svg_base = match &subject {
                    Subject::Element(node) if svg::is_root(self.document.node(*node)) => {
                        let natural = self.svg_intrinsic_size(self.document.node(*node), &style);
                        natural
                            .ratio
                            .filter(|_| natural.ratio_only())
                            .and_then(|ratio| {
                                let cross_frame = edges.vertical();
                                box_dimension(
                                    style.height,
                                    space.height,
                                    cross_frame,
                                    style.box_sizing,
                                )
                                .map(|height| {
                                    super::Ratio::new(&style, Some(ratio), edges)
                                        .unwrap()
                                        .width(height)
                                })
                                .or_else(|| {
                                    definite_main.map(|width| {
                                        (width - edges.margin(3) - edges.margin(1)).max(frame)
                                    })
                                })
                            })
                    }
                    _ => None,
                };
                // Only auto consults the preferred main size. Content-based
                // bases use the content before width or min/max clamping.
                let minimum = intrinsic.content_min + frame;
                let maximum = (intrinsic.content_max + frame).max(minimum);
                let fit = |limit: f64| {
                    (limit - edges.margin(1) - edges.margin(3)).clamp(minimum, maximum)
                };
                let content = match flex_basis {
                    Size::MinContent => minimum,
                    Size::MaxContent | Size::Content => maximum,
                    Size::FitContent => fit(space.width),
                    Size::FitContentLimit(limit) => fit(limit.resolve(space.width)),
                    Size::Auto => intrinsic.max + frame,
                    _ => maximum,
                };
                svg_base.unwrap_or(content)
            } else if matches!(subject, Subject::Text(..)) {
                let metrics = self.measure.measure(&style.font, "");
                inline::line_metrics(&style, metrics).1
            } else if let Subject::Element(child) = subject {
                self.flex_base_height(child, &style, space, depth + 1, frame)
            } else {
                frame
            };
            let base = basis.unwrap_or(auto_base);
            let maximum =
                box_dimension(max, definite_main, frame, style.box_sizing).unwrap_or(f64::INFINITY);
            let automatic_min = if needs_auto_min {
                (if axis.row {
                    intrinsic.content_min + frame
                } else {
                    auto_base
                })
                .min(specified.unwrap_or(f64::INFINITY))
                .min(maximum)
            } else {
                frame
            };
            let minimum = explicit_min.unwrap_or(automatic_min);
            let maximum = maximum.max(minimum);
            items.push(Item {
                subject,
                style,
                edges,
                base,
                hypothetical: base.clamp(minimum, maximum),
                minimum,
                maximum,
                target: base,
                frozen: false,
            });
        }
        (items, positioned)
    }

    fn layout_flex_subject(
        &mut self,
        item: &Item,
        axis: Axis,
        space: Space,
        cross: Option<f64>,
        depth: usize,
    ) -> Placed {
        let (width, height) = if axis.row {
            (Some(item.target), cross)
        } else {
            (cross, Some(item.target))
        };
        match &item.subject {
            Subject::Element(node) => {
                let element = self.element(
                    *node,
                    space,
                    Override {
                        width,
                        height,
                        shrink_width: !axis.row && cross.is_none(),
                    },
                    depth + 1,
                );
                let cross = element.as_ref().map_or(0.0, |child| {
                    if axis.row {
                        child.fragment.rect.height
                    } else {
                        child.fragment.rect.width
                    }
                });
                Placed {
                    element,
                    text: None,
                    cross,
                }
            }
            Subject::Text(node, text) => {
                let width = width.unwrap_or(space.width);
                let mut inline = inline::Inline::new(width, Rc::clone(&item.style));
                inline.text(*node, text, Rc::clone(&item.style), self.measure);
                let text = inline.take(self.measure);
                let cross = if axis.row { text.height } else { width };
                Placed {
                    element: None,
                    text: Some(text),
                    cross,
                }
            }
        }
    }

    pub(super) fn place_positioned(
        &mut self,
        positioned: Vec<NodeId>,
        space: Space,
        depth: usize,
    ) -> Vec<Fragment> {
        positioned
            .into_iter()
            .filter_map(|id| self.positioned_fragment(id, space, [0.0; 2], depth))
            .collect()
    }
}

fn gap_count(count: usize) -> f64 {
    count.saturating_sub(1) as f64
}

fn make_lines(items: &[Item], available: f64, gap: f64, axis: Axis, wrap: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut occupied = 0.0;
    let mut start = 0;
    for (index, item) in items.iter().enumerate() {
        let size = item.hypothetical + axis.main_margins(item);
        if wrap && index != start && occupied + gap + size > available + super::LAYOUT_EPSILON {
            lines.push(Line {
                start,
                end: index,
                cross: 0.0,
                baseline: 0.0,
            });
            start = index;
            occupied = size;
        } else {
            occupied += size + if index == start { 0.0 } else { gap };
        }
    }
    lines.push(Line {
        start,
        end: items.len(),
        cross: 0.0,
        baseline: 0.0,
    });
    lines
}

fn distribute(items: &mut [Item], axis: Axis, available: f64, gap: f64) {
    let margins = items
        .iter()
        .map(|item| axis.main_margins(item))
        .sum::<f64>()
        + gap_count(items.len()) * gap;
    let grow = items.iter().map(|item| item.hypothetical).sum::<f64>() + margins < available;
    let factor = |item: &Item| {
        if grow {
            item.style.flex_grow
        } else {
            item.style.flex_shrink
        }
    };
    for item in items.iter_mut() {
        if factor(item) == 0.0
            || (grow && item.base > item.hypothetical)
            || (!grow && item.base < item.hypothetical)
        {
            item.target = item.hypothetical;
            item.frozen = true;
        }
    }
    let free = |items: &[Item]| {
        available
            - margins
            - items
                .iter()
                .map(|item| if item.frozen { item.target } else { item.base })
                .sum::<f64>()
    };
    let initial = free(items);
    for _ in 0..=items.len() {
        let sum = items
            .iter()
            .filter(|item| !item.frozen)
            .map(factor)
            .sum::<f64>();
        if sum == 0.0 {
            break;
        }
        let mut remaining = free(items);
        if sum < 1.0 && (initial * sum).abs() < remaining.abs() {
            remaining = initial * sum;
        }
        let weight = |item: &Item| {
            if grow {
                item.style.flex_grow
            } else {
                let frame = if axis.row {
                    item.edges.horizontal()
                } else {
                    item.edges.vertical()
                };
                item.style.flex_shrink * (item.base - frame).max(0.0)
            }
        };
        let total_weight = items
            .iter()
            .filter(|item| !item.frozen)
            .map(weight)
            .sum::<f64>();
        let mut violation = 0.0;
        let mut signs = Vec::new();
        for item in items.iter_mut().filter(|item| !item.frozen) {
            let raw = if total_weight > 0.0 {
                item.base + remaining * (weight(item) / total_weight)
            } else {
                item.base
            };
            item.target = raw.clamp(item.minimum, item.maximum);
            let error = item.target - raw;
            violation += error;
            signs.push(error);
        }
        for (item, sign) in items.iter_mut().filter(|item| !item.frozen).zip(signs) {
            if violation.abs() < 0.0001
                || (violation > 0.0 && sign > 0.0)
                || (violation < 0.0 && sign < 0.0)
            {
                item.frozen = true;
            }
        }
    }
}

fn align_item(default: Alignment, value: Alignment) -> Alignment {
    match value {
        Alignment::Auto if default == Alignment::Normal => Alignment::Stretch,
        Alignment::Auto => default,
        Alignment::Normal => Alignment::Stretch,
        value => value,
    }
}

pub(super) fn distribute_alignment(
    alignment: Alignment,
    remaining: f64,
    count: usize,
) -> (f64, f64) {
    match alignment {
        Alignment::Center => (remaining / 2.0, 0.0),
        Alignment::End | Alignment::FlexEnd => (remaining, 0.0),
        Alignment::SpaceBetween if count > 1 && remaining > 0.0 => {
            (0.0, remaining / gap_count(count))
        }
        Alignment::SpaceAround if remaining > 0.0 => {
            let gap = remaining / count as f64;
            (gap / 2.0, gap)
        }
        Alignment::SpaceEvenly if remaining > 0.0 => {
            let gap = remaining / (count + 1) as f64;
            (gap, gap)
        }
        Alignment::SpaceAround | Alignment::SpaceEvenly if remaining < 0.0 => {
            (remaining / 2.0, 0.0)
        }
        _ => (0.0, 0.0),
    }
}
