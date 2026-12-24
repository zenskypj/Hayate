//! Shared table borders. Resolve conflicts before measuring cells so a border
//! contributed by a neighbouring cell (or by a row) affects both content boxes.
//! Work on intervals along grid lines, without expanding a rowspan × colspan
//! into individual slots.
use crate::hash::HashMap;
use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};

use crate::{
    css::{Border, BorderStyle, Color, ComputedStyle, Display, Length, Position, Size},
    html::NodeId,
    layout::{BoxPaint, Engine, Fragment, FragmentKind, Rect, TextMeasurer},
};

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Origin {
    Table,
    ColumnGroup,
    Column,
    RowGroup,
    Row,
    Cell,
}

#[derive(Clone, Copy)]
struct Candidate {
    start: usize,
    end: usize,
    node: NodeId,
    side: usize,
    origin: Origin,
    trailing: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Stroke {
    width: f64,
    style: BorderStyle,
    color: Color,
}

impl Stroke {
    fn from(style: &ComputedStyle, side: usize) -> Self {
        let edge = style.border[side];
        Self {
            width: if edge.style.visible() {
                edge.width.resolve(0.0).max(0.0)
            } else {
                0.0
            },
            style: edge.style,
            color: if style.visible {
                edge.color.unwrap_or(style.color)
            } else {
                Color::TRANSPARENT
            },
        }
    }

    // CSS 2.2 §17.6.2.1: hidden suppresses every other edge, including
    // wider ones. Width and border style win before the box of origin.
    fn cmp(self, other: Self) -> Ordering {
        let rank = |style| match style {
            BorderStyle::None => 0,
            BorderStyle::Inset => 1,
            BorderStyle::Groove => 2,
            BorderStyle::Outset => 3,
            BorderStyle::Ridge => 4,
            BorderStyle::Dotted => 5,
            BorderStyle::Dashed => 6,
            BorderStyle::Solid => 7,
            BorderStyle::Double => 8,
            BorderStyle::Hidden => 9,
        };
        (self.style == BorderStyle::Hidden)
            .cmp(&(other.style == BorderStyle::Hidden))
            .then_with(|| self.width.total_cmp(&other.width))
            .then_with(|| rank(self.style).cmp(&rank(other.style)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Line {
    vertical: bool,
    index: usize,
}

struct Segment {
    line: Line,
    start: usize,
    end: usize,
    stroke: Stroke,
    extend: [f64; 2],
}

#[derive(Default)]
pub(in crate::layout) struct Collapsed {
    segments: Vec<Segment>,
}

struct Grid {
    lines: BTreeMap<Line, Vec<Candidate>>,
    rtl: bool,
}

impl Grid {
    fn sides(&self) -> [usize; 4] {
        if self.rtl { [0, 3, 2, 1] } else { [0, 1, 2, 3] }
    }

    fn add(&mut self, node: NodeId, origin: Origin, [x, y, right, bottom]: [usize; 4]) {
        let sides = self.sides();
        for (i, (index, start, end)) in [
            (y, x, right),
            (right, y, bottom),
            (bottom, x, right),
            (x, y, bottom),
        ]
        .into_iter()
        .enumerate()
        {
            let line = Line {
                vertical: i % 2 == 1,
                index,
            };
            self.lines.entry(line).or_default().push(Candidate {
                start,
                end,
                node,
                side: sides[i],
                origin,
                trailing: i == 1 || i == 2,
            });
        }
    }

    fn resolve(
        self,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
    ) -> (Collapsed, HashMap<NodeId, [f64; 4]>) {
        let mut result = Collapsed::default();
        let mut used = HashMap::default();
        // The active set contains at most two neighbours of each box type.
        // A line with no cell edge inside the grid crosses a spanning cell.
        let mut active: Vec<(Candidate, Stroke)> = Vec::new();
        for (line, mut candidates) in self.lines {
            candidates.sort_unstable_by_key(|c| c.start);
            let mut pending = candidates.into_iter().peekable();
            let mut start = 0;
            loop {
                active.retain(|(c, _)| c.end > start);
                while let Some(c) = pending.next_if(|c| c.start == start) {
                    active.push((c, Stroke::from(&styles[&c.node], c.side)));
                }
                let Some(end) = active
                    .iter()
                    .map(|(c, _)| c.end)
                    .chain(pending.peek().map(|c| c.start))
                    .min()
                else {
                    break;
                };
                if active
                    .iter()
                    .any(|(c, _)| matches!(c.origin, Origin::Cell | Origin::Table))
                    && let Some(&(_, stroke)) = active.iter().max_by(|(a, first), (b, second)| {
                        first
                            .cmp(*second)
                            .then_with(|| a.origin.cmp(&b.origin))
                            .then_with(|| a.trailing.cmp(&b.trailing))
                    })
                    && stroke.width > 0.0
                {
                    for (c, _) in &active {
                        if matches!(c.origin, Origin::Cell | Origin::Table) {
                            let widths = used.entry(c.node).or_insert([0.0_f64; 4]);
                            widths[c.side] = widths[c.side].max(stroke.width * 0.5);
                        }
                    }
                    if stroke.color.3 != 0 {
                        if let Some(last) = result.segments.last_mut()
                            && last.line == line
                            && last.end == start
                            && last.stroke == stroke
                        {
                            last.end = end;
                        } else {
                            result.segments.push(Segment {
                                line,
                                start,
                                end,
                                stroke,
                                extend: [0.0; 2],
                            });
                        }
                    }
                }
                start = end;
            }
        }
        // A perpendicular rule can continue through the middle of a
        // merged run. Join it all the way to the far edge, even at a T.
        // Segments are still ordered by line and start, and never overlap.
        for index in 0..result.segments.len() {
            let s = &result.segments[index];
            let extend = [s.start, s.end].map(|at| {
                let line = Line {
                    vertical: !s.line.vertical,
                    index: at,
                };
                let fixed = s.line.index;
                let pos = result
                    .segments
                    .partition_point(|other| (other.line, other.end) < (line, fixed));
                result.segments[pos..]
                    .iter()
                    .take_while(|other| other.line == line && other.start <= fixed)
                    .map(|other| other.stroke.width * 0.5)
                    .fold(0.0, f64::max)
            });
            result.segments[index].extend = extend;
        }
        // At intersections the stronger rule covers the weaker one.
        result.segments.sort_by(|a, b| a.stroke.cmp(b.stroke));
        (result, used)
    }
}

impl<M: TextMeasurer> Engine<'_, M> {
    pub(in crate::layout) fn prepare_collapsed_tables(&mut self) {
        let tables: Vec<_> = self
            .styles
            .iter()
            .filter_map(|(&id, style)| {
                (style.border_collapse
                    && matches!(style.display, Display::Table | Display::InlineTable)
                    && self.document.node(id).name().is_some())
                .then_some(id)
            })
            .collect();
        for id in tables {
            let rows = self.table_parts(id).rows;
            let (cells, columns) = self.table_cells(&rows);
            let hints = self.column_width_hints(id, columns);
            let nx = columns.max(hints.len());
            let ny = rows.len();
            if nx == 0 || ny == 0 {
                let style = Rc::make_mut(self.styles.get_mut(&id).unwrap());
                style.padding = [Size::Length(Length::ZERO); 4];
                continue;
            }
            let mut grid = Grid {
                lines: BTreeMap::new(),
                rtl: self.styles[&id].right_to_left,
            };
            grid.add(id, Origin::Table, [0, 0, nx, ny]);
            let mut group_start = 0;
            for (x, hint) in hints.iter().enumerate() {
                if self.styles[&hint.node].display == Display::TableColumn {
                    grid.add(hint.node, Origin::Column, [x, 0, x + 1, ny]);
                }
                let group = |h: &super::ColumnHint| h.group.unwrap_or(h.node);
                let node = group(hint);
                if hints.get(x + 1).is_none_or(|next| group(next) != node) {
                    if self.styles[&node].display == Display::TableColumnGroup {
                        grid.add(node, Origin::ColumnGroup, [group_start, 0, x + 1, ny]);
                    }
                    group_start = x + 1;
                }
            }
            let parent = |row: &super::Row| row.node.and_then(|n| self.document.node(n).parent);
            group_start = 0;
            for (y, row) in rows.iter().enumerate() {
                if let Some(node) = row.node {
                    grid.add(node, Origin::Row, [0, y, nx, y + 1]);
                }
                if rows
                    .get(y + 1)
                    .is_none_or(|next| parent(next) != parent(row))
                {
                    if let Some(node) = parent(row)
                        && matches!(
                            self.styles[&node].display,
                            Display::TableRowGroup
                                | Display::TableRowGroupHeader
                                | Display::TableRowGroupFooter
                        )
                    {
                        grid.add(node, Origin::RowGroup, [0, group_start, nx, y + 1]);
                    }
                    group_start = y + 1;
                }
            }
            for c in &cells {
                grid.add(
                    c.id,
                    Origin::Cell,
                    [c.column, c.row, c.column + c.columns, c.row + c.rows],
                );
            }
            let (collapsed, used) = grid.resolve(&self.styles);
            // Layout owns these copies. The cascade and getComputedStyle keep
            // the specified borders, while client boxes use the resolved halves.
            let mut cache = HashMap::default();
            for node in std::iter::once(id).chain(cells.iter().map(|c| c.id)) {
                let widths = used.get(&node).copied().unwrap_or_default();
                let style = self.styles.get_mut(&node).unwrap();
                if node != id
                    && widths == [0.0; 4]
                    && style.border.iter().all(|b| !b.style.visible())
                    && style.radius == [[Length::ZERO; 2]; 4]
                {
                    continue;
                }
                let key = (Rc::as_ptr(style), widths.map(f64::to_bits));
                *style = Rc::clone(cache.entry(key).or_insert_with(|| {
                    let mut layout = (**style).clone();
                    if node == id {
                        layout.padding = [Size::Length(Length::ZERO); 4];
                    }
                    layout.radius = [[Length::ZERO; 2]; 4];
                    layout.border = widths.map(|width| Border {
                        width: Length::px(width),
                        style: BorderStyle::Solid,
                        color: Some(Color::TRANSPARENT),
                    });
                    Rc::new(layout)
                }));
            }
            self.collapsed_tables.insert(id, collapsed);
        }
    }
}

// CSS painting order puts collapsed borders above ordinary block
// backgrounds but below inline content and positioned boxes. Preserve
// clipping, transforms and isolated groups as indivisible paint operations.
fn lift_foreground(
    parent: &mut Fragment,
    origin: [f64; 2],
    styles: &HashMap<NodeId, Rc<ComputedStyle>>,
    foreground: &mut Vec<Fragment>,
) {
    let FragmentKind::Box(paint) = &parent.kind else {
        return;
    };
    if parent.children.is_empty()
        || paint.clip
        || paint.clip_rect.is_some()
        || !paint.transform.is_empty()
        || paint.isolate
        || paint.opacity < 1.0
        || paint.mask_image.is_some()
        || !paint.filters.is_empty()
        || paint.stack_level.is_some()
        || paint.sticky.is_some()
    {
        return;
    }
    let x = origin[0] + parent.rect.x;
    let y = origin[1] + parent.rect.y;
    let mut blocks = Vec::new();
    for mut child in parent.children.drain(..) {
        let above = matches!(child.kind, FragmentKind::Text(_) | FragmentKind::Image(_))
            || child
                .source()
                .and_then(|id| styles.get(&id))
                .is_some_and(|style| {
                    style.position != Position::Static
                        || matches!(
                            style.display,
                            Display::Inline
                                | Display::InlineBlock
                                | Display::InlineTable
                                | Display::InlineFlex
                                | Display::InlineGrid
                        )
                });
        if above {
            child.rect = child.rect.offset(x, y);
            foreground.push(child);
        } else {
            lift_foreground(&mut child, [x, y], styles, foreground);
            blocks.push(child);
        }
    }
    parent.children = blocks.into();
}

impl Collapsed {
    pub(super) fn paint(
        &self,
        output: &mut Vec<Fragment>,
        style: &ComputedStyle,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
        xs: &[f64],
        ys: &[f64],
    ) {
        if self.segments.is_empty() {
            return;
        }
        let mut foreground = Vec::new();
        for cell in output.iter_mut().filter(|f| {
            f.source()
                .and_then(|id| styles.get(&id))
                .is_some_and(|s| s.display == Display::TableCell && s.position == Position::Static)
        }) {
            lift_foreground(cell, [0., 0.], styles, &mut foreground);
        }
        let x = |i| {
            if style.right_to_left {
                xs[xs.len() - 1] - xs[i]
            } else {
                xs[i]
            }
        };
        for s in &self.segments {
            let vertical = s.line.vertical;
            let fixed = s.line.index;
            let width = s.stroke.width;
            // Layout can run out of budget part-way through a very long table.
            let (rect, side) = if vertical {
                if fixed >= xs.len() || s.end >= ys.len() {
                    continue;
                }
                let start = ys[s.start] - s.extend[0];
                let end = ys[s.end] + s.extend[1];
                (
                    Rect {
                        x: x(fixed) - width * 0.5,
                        y: start,
                        width,
                        height: end - start,
                    },
                    3,
                )
            } else {
                if fixed >= ys.len() || s.end >= xs.len() {
                    continue;
                }
                let (start, end) = if style.right_to_left {
                    (x(s.end) - s.extend[1], x(s.start) + s.extend[0])
                } else {
                    (x(s.start) - s.extend[0], x(s.end) + s.extend[1])
                };
                (
                    Rect {
                        x: start,
                        y: ys[fixed] - width * 0.5,
                        width: end - start,
                        height: width,
                    },
                    0,
                )
            };
            let mut widths = [0.0; 4];
            widths[side] = width;
            let mut borders = [Border::default(); 4];
            borders[side] = Border {
                width: Length::px(width),
                style: match s.stroke.style {
                    BorderStyle::Inset => BorderStyle::Ridge,
                    BorderStyle::Outset => BorderStyle::Groove,
                    rule => rule,
                },
                color: Some(s.stroke.color),
            };
            output.push(Fragment {
                node: None,
                generated: None,
                rect,
                cursor: style.cursor,
                pointer_events: false,
                kind: FragmentKind::Box(BoxPaint::new(
                    Color::TRANSPARENT,
                    borders,
                    widths,
                    style.color,
                    false,
                )),
                children: super::super::Fragments::new(),
            });
        }
        output.extend(foreground);
    }
}
