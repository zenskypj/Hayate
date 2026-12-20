use std::rc::Rc;

use crate::{
    css::{CaptionSide, Color, ComputedStyle, Display, MAX_TRACKS, Position, Size},
    html::NodeId,
};

use super::{
    Content, ElementBox, Engine, Fragment, FragmentKind, Override, Rect, Space, TextMeasurer,
    box_dimension,
};

struct Row {
    node: Option<NodeId>,
    children: Vec<NodeId>,
}

struct Cell {
    id: NodeId,
    row: usize,
    column: usize,
    columns: usize,
    rows: usize,
}

#[derive(Default)]
struct Column {
    min: f64,
    preferred: f64,
    explicit: bool,
}

impl<M: TextMeasurer> Engine<'_, M> {
    pub(super) fn table(
        &mut self,
        id: NodeId,
        space: Space,
        style: &Rc<ComputedStyle>,
        depth: usize,
    ) -> Content {
        let mut rows = Vec::new();
        let mut top_captions = Vec::new();
        let mut bottom_captions = Vec::new();
        let mut anonymous_cell = Vec::new();
        let mut heads = Vec::new();
        let mut feet = Vec::new();
        for child in self.children(id) {
            match self.style(child).display {
                Display::TableCaption if self.style(child).caption_side == CaptionSide::Bottom => {
                    bottom_captions.push(child)
                }
                Display::TableCaption => top_captions.push(child),
                Display::TableColumn | Display::TableColumnGroup => {}
                Display::TableRow => rows.push(child),
                Display::TableRowGroup => rows.extend(self.children(child)),
                Display::TableRowGroupHeader => heads.extend(self.children(child)),
                Display::TableRowGroupFooter => feet.extend(self.children(child)),
                _ => anonymous_cell.push(child),
            }
        }
        heads.extend(rows);
        heads.extend(feet);
        heads.retain(|&row| self.style(row).display == Display::TableRow);
        heads.truncate(MAX_TRACKS);
        let mut rows = heads
            .into_iter()
            .map(|id| Row {
                node: Some(id),
                children: self.children(id),
            })
            .collect::<Vec<_>>();
        // Direct cells need an anonymous row inside the table so they share
        // its column widths and any remaining height.
        if rows.is_empty() {
            let mut cells = Vec::new();
            anonymous_cell.retain(|&id| {
                if self.style(id).display == Display::TableCell {
                    cells.push(id);
                    false
                } else {
                    true
                }
            });
            if !cells.is_empty() {
                rows.push(Row {
                    node: None,
                    children: cells,
                });
            }
        }
        let mut table = Vec::new();
        let mut cursor = 0.0;
        self.table_captions(top_captions, space, &mut table, &mut cursor, depth);
        if !anonymous_cell.is_empty() {
            let body = self.flow_children(
                id,
                anonymous_cell,
                Space {
                    height: None,
                    ..space
                },
                style,
                depth + 1,
                None,
                [0.0; 4],
            );
            super::append_fragments(&mut table, body.fragments, cursor);
            cursor += body.height;
        }
        let hints = self.column_width_hints(id);
        let rows = self.table_rows(
            &rows,
            &hints,
            Space {
                height: space.height.map(|height| (height - cursor).max(0.0)),
                ..space
            },
            style,
            depth,
        );
        super::append_fragments(&mut table, rows.fragments, cursor);
        cursor += rows.height;
        self.table_captions(bottom_captions, space, &mut table, &mut cursor, depth);
        Content {
            fragments: table,
            height: cursor,
        }
    }

    pub(super) fn anonymous_table_row(
        &mut self,
        children: Vec<NodeId>,
        space: Space,
        style: &Rc<ComputedStyle>,
        depth: usize,
    ) -> Content {
        self.table_rows(
            &[Row {
                node: None,
                children,
            }],
            &[],
            Space {
                height: None,
                ..space
            },
            style,
            depth,
        )
    }

    pub(super) fn table_intrinsic(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        depth: usize,
    ) -> super::Intrinsic {
        let mut rows = self
            .children(id)
            .into_iter()
            .flat_map(|child| match self.style(child).display {
                Display::TableRow => vec![child],
                Display::TableRowGroup
                | Display::TableRowGroupHeader
                | Display::TableRowGroupFooter => self.children(child),
                _ => Vec::new(),
            })
            .filter(|&row| self.style(row).display == Display::TableRow)
            .take(MAX_TRACKS)
            .map(|row| Row {
                node: Some(row),
                children: self.children(row),
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            let cells = self
                .children(id)
                .into_iter()
                .filter(|&id| self.style(id).display == Display::TableCell)
                .collect::<Vec<_>>();
            if !cells.is_empty() {
                rows.push(Row {
                    node: None,
                    children: cells,
                });
            }
        }
        let (cells, columns) = self.table_cells(&rows);
        let hints = self.column_width_hints(id);
        let columns = columns.max(hints.len());
        let spacing = if style.border_collapse {
            0.0
        } else {
            style.border_spacing[0].resolve(0.0).max(0.0)
        };
        let tracks = self.table_columns(
            &cells,
            columns,
            &hints,
            None,
            spacing,
            depth,
            style.fixed_table_layout(),
        );
        let gaps = if columns == 0 {
            0.0
        } else {
            spacing * (columns + 1) as f64
        };
        let mut minimum = gaps + tracks.iter().map(|column| column.min).sum::<f64>();
        let mut maximum = gaps + tracks.iter().map(|column| column.preferred).sum::<f64>();
        for child in self.children(id) {
            let child_style = self.style(child);
            if matches!(
                child_style.display,
                Display::None
                    | Display::TableRow
                    | Display::TableRowGroup
                    | Display::TableRowGroupHeader
                    | Display::TableRowGroupFooter
                    | Display::TableColumn
                    | Display::TableColumnGroup
            ) {
                continue;
            }
            let measured = self.intrinsic(child, depth + 1);
            let frame = Self::edges(&child_style, 0.0).horizontal();
            minimum = minimum.max(measured.min + frame);
            if child_style.display != Display::TableCaption {
                maximum = maximum.max(measured.max + frame);
            }
        }
        super::Intrinsic::new(minimum, maximum.max(minimum))
    }

    fn column_width_hints(&self, table: NodeId) -> Vec<Size> {
        let mut widths = Vec::new();
        let mut push = |node, width| {
            let span = self
                .document
                .node(node)
                .attribute("span")
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(1)
                .max(1);
            widths.extend(std::iter::repeat_n(
                width,
                span.min(MAX_TRACKS - widths.len()),
            ));
        };
        for child in self.children(table) {
            let style = self.style(child);
            if style.display == Display::TableColumn {
                push(child, style.width);
            } else if style.display == Display::TableColumnGroup {
                let columns = self.children(child);
                let mut has_column = false;
                for column in columns {
                    let column_style = self.style(column);
                    if column_style.display == Display::TableColumn {
                        has_column = true;
                        let width = if column_style.width == Size::Auto {
                            style.width
                        } else {
                            column_style.width
                        };
                        push(column, width);
                    }
                }
                if !has_column && self.document.dom_children(child).is_empty() {
                    push(child, style.width);
                }
            }
        }
        widths
    }

    fn table_cells(&self, rows: &[Row]) -> (Vec<Cell>, usize) {
        let mut occupied = vec![[false; MAX_TRACKS]; rows.len()];
        let mut cells = Vec::new();
        let mut columns = 0;
        for (row, entry) in rows.iter().enumerate() {
            let mut next = 0;
            for &child in &entry.children {
                if self.style(child).display != Display::TableCell {
                    continue;
                }
                let span = |name| {
                    self.document
                        .node(child)
                        .attribute(name)
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, MAX_TRACKS)
                };
                let rows_spanned = span("rowspan").min(rows.len() - row);
                let columns_spanned = span("colspan");
                while next + columns_spanned <= MAX_TRACKS
                    && occupied[row][next..next + columns_spanned]
                        .iter()
                        .any(|used| *used)
                {
                    next += 1;
                }
                if next + columns_spanned > MAX_TRACKS {
                    break;
                }
                cells.push(Cell {
                    id: child,
                    row,
                    column: next,
                    columns: columns_spanned,
                    rows: rows_spanned,
                });
                for slots in &mut occupied[row..row + rows_spanned] {
                    slots[next..next + columns_spanned].fill(true);
                }
                next += columns_spanned;
                columns = columns.max(next);
            }
        }
        (cells, columns)
    }

    fn table_columns(
        &mut self,
        cells: &[Cell],
        columns: usize,
        hints: &[Size],
        basis: Option<f64>,
        horizontal: f64,
        depth: usize,
        fixed: bool,
    ) -> Vec<Column> {
        let mut tracks = (0..columns).map(|_| Column::default()).collect::<Vec<_>>();
        for (track, hint) in tracks.iter_mut().zip(hints) {
            // Table columns accept a length or a percentage. A calculation
            // that combines the two leaves the column's width automatic.
            if !matches!(hint, Size::Length(length) if length.pixels == 0.0 || length.percent == 0.0)
                && *hint != Size::ZeroPercent
            {
                continue;
            }
            if let Some(width) = hint.definite(basis) {
                track.preferred = width.max(0.0);
                track.min = hint.definite(None).unwrap_or(0.0).max(0.0);
                track.explicit = true;
            }
        }
        if fixed {
            // Column declarations win. Only first-row cell widths can establish
            // the remaining tracks. Later content must wrap or overflow.
            for cell in cells.iter().filter(|cell| cell.row == 0) {
                let computed = self.style(cell.id);
                let frame = Self::edges(&computed, basis.unwrap_or_default()).horizontal();
                let Some(width) = box_dimension(computed.width, basis, frame, computed.box_sizing)
                else {
                    continue;
                };
                let span = &mut tracks[cell.column..cell.column + cell.columns];
                let auto = span.iter().filter(|t| !t.explicit).count();
                if auto == 0 {
                    continue;
                }
                let reserved = span.iter().map(|t| t.preferred).sum::<f64>()
                    + horizontal * cell.columns.saturating_sub(1) as f64;
                let share = (width - reserved).max(0.0) / auto as f64;
                for track in span.iter_mut().filter(|t| !t.explicit) {
                    track.explicit = true;
                    track.preferred = share;
                    track.min = share;
                }
            }
            return tracks;
        }
        let mut contributors = cells.iter().collect::<Vec<_>>();
        contributors.sort_by_key(|cell| cell.columns);
        for cell in contributors {
            let computed = self.style(cell.id);
            let edges = Self::edges(&computed, basis.unwrap_or(0.0));
            let measured = self.intrinsic(cell.id, depth + 1);
            let frame = edges.horizontal();
            let width = box_dimension(computed.width, basis, frame, computed.box_sizing);
            let percent = matches!(computed.width, Size::Length(length) if length.percent != 0.0);
            let low = measured.content_min.max(measured.min) + frame;
            let low = if percent {
                low
            } else {
                low.max(width.unwrap_or(0.0))
            };
            let high = width.unwrap_or(measured.max + frame).max(low);
            let gaps = horizontal * cell.columns.saturating_sub(1) as f64;
            let tracks = &mut tracks[cell.column..cell.column + cell.columns];
            if let [track] = tracks {
                track.min = track.min.max(low);
                track.preferred = track.preferred.max(high);
                track.explicit |= width.is_some();
            } else {
                distribute_span(tracks, low - gaps, high - gaps);
            }
        }
        tracks
    }

    fn table_rows(
        &mut self,
        rows: &[Row],
        hints: &[Size],
        space: Space,
        style: &Rc<ComputedStyle>,
        depth: usize,
    ) -> Content {
        let [horizontal, vertical] = if style.border_collapse {
            [0.0; 2]
        } else {
            style
                .border_spacing
                .map(|length| length.resolve(space.width).max(0.0))
        };

        let (cells, columns) = self.table_cells(rows);
        let columns = columns.max(hints.len());
        let tracks = self.table_columns(
            &cells,
            columns,
            hints,
            Some(space.width),
            horizontal,
            depth,
            style.fixed_table_layout(),
        );
        let widths = table_widths(
            &tracks,
            (space.width - horizontal * (columns + 1) as f64).max(0.0),
        );
        let xs = offsets(&widths, horizontal);
        let mut table = Vec::new();
        let mut row_heights = vec![0.0_f64; rows.len()];
        let mut fixed_rows = vec![false; rows.len()];
        for (index, row) in rows.iter().enumerate() {
            if let Some(height) = row
                .node
                .and_then(|id| self.style(id).height.definite(space.height))
            {
                row_heights[index] = height.max(0.0);
                fixed_rows[index] = true;
            }
        }
        let mut contents: Vec<(f64, Option<ElementBox>)> = Vec::new();
        for cell in &cells {
            let width = widths[cell.column..cell.column + cell.columns]
                .iter()
                .sum::<f64>()
                + horizontal * cell.columns.saturating_sub(1) as f64;
            let computed = self.style(cell.id);
            let result = self.element(
                cell.id,
                Space {
                    width,
                    height: None,
                },
                Override {
                    width: Some(width),
                    ..Override::default()
                },
                depth + 1,
            );
            if cell.rows == 1 {
                if let Some(element) = &result {
                    row_heights[cell.row] = row_heights[cell.row].max(element.fragment.rect.height);
                }
                fixed_rows[cell.row] |= computed.height.definite(None).is_some();
            }
            contents.push((width, result));
        }
        for (cell, (_, content)) in cells
            .iter()
            .zip(&contents)
            .filter(|(cell, _)| cell.rows > 1)
        {
            let required = content
                .as_ref()
                .map_or(0.0, |content| content.fragment.rect.height);
            let heights = &mut row_heights[cell.row..cell.row + cell.rows];
            let existing =
                heights.iter().sum::<f64>() + vertical * cell.rows.saturating_sub(1) as f64;
            let increase = (required - existing).max(0.0) / cell.rows as f64;
            for height in heights {
                *height += increase;
            }
        }
        let spacing = if rows.is_empty() {
            0.0
        } else {
            vertical * (rows.len() + 1) as f64
        };
        if !rows.is_empty()
            && let Some(height) = space.height
        {
            let extra = (height - spacing - row_heights.iter().sum::<f64>()).max(0.0);
            let eligible = fixed_rows.iter().filter(|&&fixed| !fixed).count();
            for (height, &fixed) in row_heights.iter_mut().zip(&fixed_rows) {
                if !fixed || eligible == 0 {
                    *height +=
                        extra / eligible.max(if eligible == 0 { rows.len() } else { 1 }) as f64;
                }
            }
        }
        let ys = offsets(&row_heights, vertical);
        let row_width = widths.iter().sum::<f64>() + horizontal * columns.saturating_sub(1) as f64;
        let mut groups: Vec<(NodeId, Rect)> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let Some(id) = row.node else { continue };
            let rect = Rect {
                x: horizontal,
                y: ys[index],
                width: row_width,
                height: row_heights[index],
            };
            if let Some(parent) = self.document.node(id).parent
                && matches!(
                    self.style(parent).display,
                    Display::TableRowGroup
                        | Display::TableRowGroupHeader
                        | Display::TableRowGroupFooter
                )
            {
                if let Some((last, bounds)) = groups.last_mut()
                    && *last == parent
                {
                    *bounds = bounds.union(rect);
                } else {
                    groups.push((parent, rect));
                }
            }
            let computed = self.style(id);
            let mut paint = super::BoxPaint::new(
                computed.background,
                computed.border,
                [0.0; 4],
                Color::BLACK,
                false,
            );
            if !computed.visible {
                paint.background = Color::TRANSPARENT;
            }
            table.push(Fragment {
                node: Some(id),
                pointer_events: computed.pointer_events,
                cursor: computed.cursor,
                rect,
                kind: FragmentKind::Box(paint),
                children: Vec::new(),
            });
        }
        table.splice(
            0..0,
            groups.into_iter().map(|(id, rect)| {
                let style = self.style(id);
                let background = if style.visible {
                    style.background
                } else {
                    Color::TRANSPARENT
                };
                Fragment {
                    node: Some(id),
                    pointer_events: style.pointer_events && style.visible,
                    cursor: style.cursor,
                    rect,
                    kind: FragmentKind::Box(super::BoxPaint::new(
                        background,
                        [crate::css::Border::default(); 4],
                        [0.0; 4],
                        Color::BLACK,
                        false,
                    )),
                    children: Vec::new(),
                }
            }),
        );
        for (cell, (width, result)) in cells.into_iter().zip(contents) {
            if let Some(mut child) = result {
                let total = row_heights[cell.row..cell.row + cell.rows]
                    .iter()
                    .sum::<f64>()
                    + vertical * cell.rows.saturating_sub(1) as f64;
                // Positioned cells can establish a containing block for their
                // descendants. The row allocation determines its final height.
                let computed = self.style(cell.id);
                let layout_height = box_dimension(
                    computed.height,
                    None,
                    child.edges.vertical(),
                    computed.box_sizing,
                )
                .unwrap_or(child.fragment.rect.height);
                if computed.position != Position::Static
                    && ((total - layout_height).abs() > super::LAYOUT_EPSILON
                        || (total - child.fragment.rect.height).abs() > super::LAYOUT_EPSILON)
                {
                    if let Some(final_cell) = self.element(
                        cell.id,
                        Space {
                            width,
                            height: None,
                        },
                        Override {
                            width: Some(width),
                            height: Some(total),
                            ..Override::default()
                        },
                        depth + 1,
                    ) {
                        child = final_cell;
                    }
                }
                let extra = (total - child.fragment.rect.height).max(0.0);
                let shift = match computed.vertical_align {
                    crate::css::VerticalAlign::Middle => extra / 2.0,
                    crate::css::VerticalAlign::Bottom => extra,
                    _ => 0.0,
                };
                if shift > 0.0 {
                    for fragment in &mut child.fragment.children {
                        fragment.rect.y += shift;
                    }
                }
                child.fragment.rect.height = total;
                child.fragment.rect = child.fragment.rect.offset(xs[cell.column], ys[cell.row]);
                table.push(child.fragment);
            }
        }
        Content {
            fragments: table,
            height: spacing + row_heights.iter().sum::<f64>(),
        }
    }

    fn table_captions(
        &mut self,
        captions: Vec<NodeId>,
        space: Space,
        table: &mut Vec<Fragment>,
        cursor: &mut f64,
        depth: usize,
    ) {
        for caption in captions {
            if let Some(mut element) = self.element(
                caption,
                space,
                Override {
                    width: Some(space.width),
                    ..Override::default()
                },
                depth + 1,
            ) {
                element.fragment.rect.y += *cursor;
                *cursor += element.fragment.rect.height;
                table.push(element.fragment);
            }
        }
    }
}

fn distribute_span(tracks: &mut [Column], minimum: f64, preferred: f64) {
    let min_total = tracks.iter().map(|track| track.min).sum::<f64>();
    let preferred_total = tracks.iter().map(|track| track.preferred).sum::<f64>();
    let all_explicit = tracks.iter().all(|track| track.explicit);
    let can_grow = |track: &Column| all_explicit || !track.explicit;
    let mut count = 0;
    let mut growth = 0.0;
    let mut share_total = 0.0;
    for track in tracks.iter().filter(|track| can_grow(track)) {
        count += 1;
        growth += track.preferred - track.min;
        share_total += track.preferred;
    }
    let toward_preferred = if growth > 0.0 {
        ((minimum - min_total) / growth).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let extra_min = (minimum - min_total - growth).max(0.0);
    let extra_preferred = (preferred - preferred_total).max(0.0);
    let equal_share = 1.0 / f64::from(count);
    for track in tracks.iter_mut().filter(|track| can_grow(track)) {
        let share = if share_total > 0.0 {
            track.preferred / share_total
        } else {
            equal_share
        };
        track.min += (track.preferred - track.min) * toward_preferred + extra_min * share;
        track.preferred = (track.preferred + extra_preferred * share).max(track.min);
    }
}

fn offsets(widths: &[f64], gap: f64) -> Vec<f64> {
    let mut cursor = gap;
    widths
        .iter()
        .map(|width| {
            let value = cursor;
            cursor += width + gap;
            value
        })
        .collect()
}

fn table_widths(columns: &[Column], target: f64) -> Vec<f64> {
    if columns.is_empty() {
        return Vec::new();
    }
    let min = columns.iter().map(|column| column.min).sum::<f64>();
    let preferred = columns.iter().map(|column| column.preferred).sum::<f64>();
    if target <= min {
        return columns.iter().map(|column| column.min).collect();
    }
    if target < preferred {
        let fraction = (target - min) / (preferred - min);
        return columns
            .iter()
            .map(|column| column.min + fraction * (column.preferred - column.min))
            .collect();
    }
    let automatic = columns.iter().filter(|column| !column.explicit).count();
    let count = if automatic == 0 {
        columns.len()
    } else {
        automatic
    };
    columns
        .iter()
        .map(|column| {
            column.preferred
                + if !column.explicit || automatic == 0 {
                    (target - preferred) / count as f64
                } else {
                    0.0
                }
        })
        .collect()
}
