use std::rc::Rc;

use crate::{
    css::{ComputedStyle, MAX_TRACKS, WritingMode},
    html::NodeId,
};

use super::{Content, Engine, Space, TextMeasurer};

pub(super) struct Geometry {
    count: usize,
    width: f64,
    gap: f64,
}

impl Geometry {
    pub(super) fn new(style: &ComputedStyle, available: f64) -> Option<Self> {
        if style.writing_mode != WritingMode::HorizontalTb
            || (style.column_width.is_none() && style.column_count.is_none())
        {
            return None;
        }
        let gap = if style.column_gap_normal {
            style.font.size
        } else {
            style.column_gap.resolve(available)
        };
        let allowed = style.column_width.map_or(MAX_TRACKS, |width| {
            (((available + gap) / (width.pixels.max(1.0) + gap)).floor() as usize).max(1)
        });
        let count = style
            .column_count
            .unwrap_or(allowed)
            .min(allowed)
            .min(MAX_TRACKS);
        let count = if gap > 0.0 {
            count.min((available / gap).ceil().max(1.0) as usize)
        } else {
            count
        };
        Some(Self {
            count,
            width: ((available - gap * count.saturating_sub(1) as f64) / count as f64).max(0.0),
            gap,
        })
    }
}

struct Segment {
    top: f64,
    bottom: f64,
    keep_with_next: bool,
}

impl<M: TextMeasurer> Engine<'_, M> {
    pub(super) fn columns(
        &mut self,
        id: NodeId,
        space: Space,
        style: &Rc<ComputedStyle>,
        geometry: Geometry,
        depth: usize,
    ) -> Content {
        let mut flow = self.flow(
            id,
            Space {
                width: geometry.width,
                ..space
            },
            style,
            depth,
            None,
            [0.0; 4],
        );
        if geometry.count == 1 || flow.fragments.len() < 2 {
            return flow;
        }

        // Keep block fragments intact and group parts of the same line.
        let mut order = (0..flow.fragments.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| {
            flow.fragments[a]
                .rect
                .y
                .total_cmp(&flow.fragments[b].rect.y)
        });
        let mut segments: Vec<Segment> = Vec::new();
        let mut membership = vec![0; order.len()];
        for index in order {
            let fragment = &flow.fragments[index];
            let top = fragment.rect.y;
            let bottom = fragment.rect.bottom();
            let keep_with_next = fragment
                .node
                .is_some_and(|node| self.style(node).keep_with_next_column);
            if let Some(segment) = segments.last_mut()
                && (top < segment.bottom || top == segment.top || segment.keep_with_next)
            {
                segment.bottom = segment.bottom.max(bottom);
                segment.keep_with_next = keep_with_next;
            } else {
                segments.push(Segment {
                    top,
                    bottom,
                    keep_with_next,
                });
            }
            membership[index] = segments.len() - 1;
        }
        if segments.len() < 2 {
            return flow;
        }

        let count = geometry.count.min(segments.len());
        let mut low = 0.0;
        let mut high = flow.height.max(segments.last().unwrap().bottom);
        for _ in 0..24 {
            let candidate = (low + high) / 2.0;
            if column_starts(&segments, candidate).len() <= count {
                high = candidate;
            } else {
                low = candidate;
            }
        }
        let starts = column_starts(&segments, high);
        if starts.len() == 1 {
            return flow;
        }
        let mut height: f64 = 0.0;
        for (fragment, member) in flow.fragments.iter_mut().zip(membership) {
            let column = starts.partition_point(|&start| start <= member) - 1;
            let top = if column == 0 {
                0.0
            } else {
                segments[starts[column]].top
            };
            fragment.rect = fragment
                .rect
                .offset(column as f64 * (geometry.width + geometry.gap), -top);
            height = height.max(fragment.rect.bottom());
        }
        flow.height = height;
        flow
    }
}

fn column_starts(segments: &[Segment], height: f64) -> Vec<usize> {
    let mut starts = vec![0];
    let mut top = 0.0;
    for (index, segment) in segments.iter().enumerate().skip(1) {
        if segment.bottom - top > height {
            starts.push(index);
            top = segment.top;
        }
    }
    starts
}
