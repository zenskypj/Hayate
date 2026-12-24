use std::{ops::Range, rc::Rc};

use crate::{
    css::{ComputedStyle, Display, Float, MAX_TRACKS, Position, Size, WritingMode},
    html::NodeId,
};

use super::{Content, Engine, Fragment, FragmentKind, Space, TextMeasurer};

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

struct Breaks {
    leaves: Range<usize>,
    children: Vec<Breaks>,
}

struct Column {
    index: usize,
    top: f64,
    bottom: f64,
    x: f64,
}

impl Breaks {
    fn slice(
        &self,
        fragment: &Fragment,
        column: &Column,
        membership: &[usize],
        original_parent_y: f64,
        parent_y: f64,
    ) -> Option<Fragment> {
        if !membership[self.leaves.clone()].contains(&column.index) {
            return None;
        }
        let original_y = original_parent_y + fragment.rect.y;
        if self.children.is_empty() {
            let mut result = fragment.clone();
            result.rect.y = original_y - parent_y;
            return Some(result);
        }
        let y = original_y.max(column.top);
        let bottom = (original_y + fragment.rect.height).min(column.bottom);
        let children = self
            .children
            .iter()
            .zip(&fragment.children)
            .filter_map(|(part, child)| part.slice(child, column, membership, original_y, y))
            .collect::<Vec<_>>();
        let mut kind = fragment.kind.clone();
        if let FragmentKind::Box(paint) = &mut kind {
            if y > original_y {
                paint.border_width[0] = 0.0;
                paint.padding[0] = 0.0;
            }
            if bottom < original_y + fragment.rect.height {
                paint.border_width[2] = 0.0;
                paint.padding[2] = 0.0;
            }
        }
        let mut rect = fragment.rect;
        rect.y = y - parent_y;
        rect.height = (bottom - y).max(0.0);
        Some(Fragment {
            node: fragment.node,
            generated: fragment.generated,
            pointer_events: fragment.pointer_events,
            cursor: fragment.cursor,
            rect,
            kind,
            children: children.into(),
        })
    }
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
        if geometry.count == 1 {
            return flow;
        }
        let mut pieces = Vec::new();
        let breaks = flow
            .fragments
            .iter()
            .map(|fragment| self.column_breaks(fragment, 0.0, &mut pieces))
            .collect::<Vec<_>>();
        let mut order = (0..pieces.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| pieces[a].top.total_cmp(&pieces[b].top));
        let mut segments: Vec<Segment> = Vec::new();
        let mut membership = vec![0; pieces.len()];
        for index in order {
            let Segment {
                top,
                bottom,
                keep_with_next,
            } = pieces[index];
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
        for member in &mut membership {
            *member = starts.partition_point(|&start| start <= *member) - 1;
        }
        let bands = starts.iter().enumerate().map(|(index, &start)| Column {
            index,
            top: if index == 0 { 0.0 } else { segments[start].top },
            bottom: starts
                .get(index + 1)
                .map_or(flow.height, |&next| segments[next].top),
            x: index as f64 * (geometry.width + geometry.gap),
        });
        let mut fragments = Vec::new();
        for column in bands {
            for (part, fragment) in breaks.iter().zip(&flow.fragments) {
                if let Some(mut piece) = part.slice(fragment, &column, &membership, 0.0, column.top)
                {
                    piece.rect.x += column.x;
                    fragments.push(piece);
                }
            }
        }
        flow.height = fragments
            .iter()
            .map(|fragment| fragment.rect.bottom())
            .fold(0.0, f64::max);
        flow.fragments = fragments;
        flow
    }

    fn column_breaks(&self, fragment: &Fragment, offset: f64, pieces: &mut Vec<Segment>) -> Breaks {
        let top = offset + fragment.rect.y;
        let bottom = top + fragment.rect.height;
        let first = pieces.len();
        let style = fragment.source().map(|node| self.style(node));
        // Flow boxes can continue in another column. Keep atomic or
        // positioned boxes together, including list items with their markers.
        let splittable = !fragment.children.is_empty()
            && matches!(&fragment.kind, FragmentKind::Box(paint)
                if !paint.clip && paint.clip_rect.is_none() && paint.transform.is_empty()
                    && paint.filters.is_empty() && paint.shadows.is_empty() && paint.mask_image.is_none()
                    && paint.opacity == 1.0 && paint.background_layers.is_empty()
                    && paint.radius.iter().flatten().all(|radius| radius.pixels == 0.0 && radius.percent == 0.0))
            && style.as_ref().is_some_and(|style| {
                matches!(style.display, Display::Block | Display::FlowRoot)
                    && style.position == Position::Static
                    && style.float == Float::None
                    && style.height == Size::Auto
                    && style.min_height == Size::Auto
                    && style.column_count.is_none()
                    && style.column_width.is_none()
            });
        let children = if splittable {
            let children = fragment
                .children
                .iter()
                .map(|child| self.column_breaks(child, top, pieces))
                .collect::<Vec<_>>();
            pieces[first].top = pieces[first].top.min(top);
            if let Some(last) = pieces.last_mut() {
                last.bottom = last.bottom.max(bottom);
                last.keep_with_next |= style
                    .as_ref()
                    .is_some_and(|style| style.keep_with_next_column);
            }
            children
        } else {
            pieces.push(Segment {
                top,
                bottom,
                keep_with_next: style.is_some_and(|style| style.keep_with_next_column),
            });
            Vec::new()
        };
        Breaks {
            leaves: first..pieces.len(),
            children,
        }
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
