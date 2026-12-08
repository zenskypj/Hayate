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
        let rows = heads
            .into_iter()
            .map(|id| Row {
                node: Some(id),
                children: self.children(id),
            })
            .collect::<Vec<_>>();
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
        let rows = self.table_rows(
            &rows,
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
            Space {
                height: None,
                ..space
            },
            style,
            depth,
        )
    }

    fn table_rows(
        &mut self,
        rows: &[Row],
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
        let mut tracks = (0..columns).map(|_| Column::default()).collect::<Vec<_>>();
        let mut contributors = cells.iter().collect::<Vec<_>>();
        contributors.sort_by_key(|cell| cell.columns);
        for cell in contributors {
            let computed = self.style(cell.id);
            let edges = Self::edges(&computed, space.width);
            let measured = self.intrinsic(cell.id, depth + 1);
            let frame = edges.horizontal();
            let width = box_dimension(
                computed.width,
                Some(space.width),
                frame,
                computed.box_sizing,
            );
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
            let flexible = tracks.iter().filter(|track| !track.explicit).count();
            let count = if flexible == 0 {
                tracks.len()
            } else {
                flexible
            };
            let minimum = (low - gaps - tracks.iter().map(|track| track.min).sum::<f64>()).max(0.0)
                / count as f64;
            let preferred = (high - gaps - tracks.iter().map(|track| track.preferred).sum::<f64>())
                .max(0.0)
                / count as f64;
            for track in tracks {
                if flexible == 0 || !track.explicit {
                    track.min += minimum;
                    track.preferred = (track.preferred + preferred).max(track.min);
                }
                track.explicit |= width.is_some() && cell.columns == 1;
            }
        }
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
        for (index, row) in rows.iter().enumerate() {
            let Some(id) = row.node else { continue };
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
                rect: Rect {
                    x: horizontal,
                    y: ys[index],
                    width: widths.iter().sum::<f64>()
                        + horizontal * columns.saturating_sub(1) as f64,
                    height: row_heights[index],
                },
                kind: FragmentKind::Box(paint),
                children: Vec::new(),
            });
        }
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
