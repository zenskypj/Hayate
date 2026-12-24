use std::rc::Rc;

use crate::{
    css::Length,
    css::{
        Alignment, ComputedStyle, GridLine, GridPlacement, GridRepeat, MAX_TRACKS, Position, Size,
        Track, TrackBreadth, WritingMode,
    },
    html::{NodeId, NodeKind},
};

use super::{
    Content, Edges, ElementBox, Engine, Intrinsic, Override, Space, TextMeasurer, constrain,
    flex::distribute_alignment, inline,
};

enum Subject {
    Element(NodeId),
    Text(NodeId, String),
}

struct Item {
    subject: Subject,
    style: Rc<ComputedStyle>,
    column: Span,
    row: Span,
    position: Option<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct Span {
    leading: usize,
    start: Option<usize>,
    count: usize,
}

#[derive(Clone)]
struct TrackSize {
    min: f64,
    size: f64,
    limit: f64,
    caps_growth: bool,
    grows: bool,
    min_content: bool,
    stretch: bool,
    fraction: Option<f64>,
    fit_content_limit: Option<f64>,
    collapsed: bool,
    intrinsic_min: bool,
    auto_min: bool,
    max_content_min: bool,
    item_limit: Option<f64>,
}

struct Slot {
    element: Option<ElementBox>,
    text: Option<Content>,
    edges: Edges,
    height: f64,
    width: f64,
}

#[derive(Clone)]
pub(super) struct InheritedGrid {
    columns: Option<(Vec<Track>, f64)>,
    rows: Option<(Vec<Track>, f64)>,
}

/// Resolved track list, including implicit tracks and expanded repeat line names.
#[derive(Clone, Debug, Default)]
pub(crate) struct UsedGridAxis {
    pub leading: usize,
    pub sizes: Vec<f64>,
    pub names: Vec<Vec<String>>,
}

#[derive(Clone)]
struct GridTracks {
    leading: usize,
    sizes: Vec<TrackSize>,
    offsets: Vec<f64>,
    spacing: f64,
    content: f64,
}

impl GridTracks {
    fn area(&self, start: usize, count: usize) -> (f64, f64) {
        let end = start + count - 1;
        (
            self.offsets[start],
            self.offsets[end] + self.sizes[end].size - self.offsets[start],
        )
    }

    fn new(
        explicit: &[Track],
        implicit: &[Track],
        range: TrackRange,
        available: Option<f64>,
    ) -> Self {
        let default = Track::default();
        let sizes = (0..range.count)
            .map(|index| {
                let offset = index as isize - range.leading as isize;
                let track = explicit
                    .get(offset as usize)
                    .or_else(|| {
                        if implicit.is_empty() {
                            return None;
                        }
                        // Before line 1 the implicit pattern runs backwards from its last size.
                        let implicit_offset = if offset < 0 {
                            offset
                        } else {
                            offset - explicit.len() as isize
                        };
                        implicit.get(implicit_offset.rem_euclid(implicit.len() as isize) as usize)
                    })
                    .unwrap_or(&default);
                let fixed_min = definite(track.min, available);
                let min = fixed_min.unwrap_or(0.0);
                let fixed_max = definite(track.max, available);
                TrackSize {
                    min,
                    size: min,
                    limit: fixed_max.map_or(f64::INFINITY, |value| value.max(min)),
                    caps_growth: fixed_max.is_some(),
                    grows: if matches!(track.max, TrackBreadth::Fraction(_)) {
                        available.is_none() || fixed_min.is_none()
                    } else {
                        fixed_max.is_none()
                            || fixed_min.is_none()
                            || available.is_none() && fixed_max.is_some_and(|max| min < max)
                    },
                    min_content: track.max == TrackBreadth::MinContent,
                    stretch: track.max == TrackBreadth::Auto,
                    fraction: match track.max {
                        TrackBreadth::Fraction(fraction) => Some(fraction),
                        _ => None,
                    },
                    fit_content_limit: match track.max {
                        TrackBreadth::FitContent(limit) => available
                            .or((limit.percent == 0.0).then_some(0.0))
                            .map(|space| limit.resolve(space).max(0.0)),
                        _ => None,
                    },
                    collapsed: false,
                    intrinsic_min: fixed_min.is_none(),
                    auto_min: track.min == TrackBreadth::Auto,
                    max_content_min: track.min == TrackBreadth::MaxContent,
                    item_limit: None,
                }
            })
            .collect();
        Self {
            leading: range.leading,
            sizes,
            offsets: Vec::new(),
            spacing: 0.0,
            content: 0.0,
        }
    }

    fn inherit(&self, start: usize, count: usize) -> (Vec<Track>, f64) {
        let tracks = self.sizes[start..start + count]
            .iter()
            .map(|track| {
                let breadth = TrackBreadth::Length(Length::px(track.size));
                Track {
                    min: breadth,
                    max: breadth,
                }
            })
            .collect();
        (tracks, self.spacing)
    }

    fn contribute(
        &mut self,
        start: usize,
        span: usize,
        intrinsic: Intrinsic,
        gap: f64,
        use_max: bool,
    ) {
        let tracks = &mut self.sizes[start..start + span];
        let mut occupied = tracks.iter().map(|track| track.size).sum::<f64>()
            + gap * span.saturating_sub(1) as f64;
        if span > 1 && tracks.iter().any(|track| track.fraction.is_some()) {
            return;
        }
        let uncapped = |track: &TrackSize| track.limit;
        if span > 1 {
            Self::grow_tracks(
                tracks,
                intrinsic.min - occupied,
                |track| track.intrinsic_min && track.item_limit.is_none(),
                uncapped,
            );
            occupied = tracks.iter().map(|track| track.size).sum::<f64>()
                + gap * span.saturating_sub(1) as f64;
            Self::grow_tracks(
                tracks,
                intrinsic.min - occupied,
                |track| track.intrinsic_min,
                uncapped,
            );
            occupied = tracks.iter().map(|track| track.size).sum::<f64>()
                + gap * span.saturating_sub(1) as f64;
            Self::grow_tracks(
                tracks,
                intrinsic.max - occupied,
                |track| track.max_content_min,
                uncapped,
            );
            occupied = tracks.iter().map(|track| track.size).sum::<f64>()
                + gap * span.saturating_sub(1) as f64;
        }
        let prefers_max = tracks
            .iter()
            .filter(|track| track.grows)
            .any(|track| track.fraction.is_none() && !track.min_content);
        if use_max && prefers_max && tracks.iter().any(|track| track.fit_content_limit.is_some()) {
            Self::grow_tracks(
                tracks,
                intrinsic.min - occupied,
                |track| track.intrinsic_min,
                uncapped,
            );
        }
        let required = if use_max && prefers_max {
            let deferred_fixed_growth = if span > 1 {
                tracks
                    .iter()
                    .filter(|track| track.caps_growth && !track.intrinsic_min)
                    .map(|track| track.limit - track.size)
                    .sum()
            } else {
                0.0
            };
            (intrinsic.max - deferred_fixed_growth).max(intrinsic.min)
        } else {
            intrinsic.min
        };
        let occupied = tracks.iter().map(|track| track.size).sum::<f64>()
            + gap * span.saturating_sub(1) as f64;
        let eligible = |track: &TrackSize| !use_max || !track.min_content || span == 1;
        let ceiling = |track: &TrackSize| {
            if use_max {
                track
                    .fit_content_limit
                    .map_or(track.limit, |limit| limit.min(track.limit))
            } else {
                track.limit
            }
        };
        if span > 1 && use_max {
            Self::grow_tracks(
                tracks,
                required - occupied,
                |track| eligible(track) && track.item_limit.is_none(),
                ceiling,
            );
        }
        let occupied = tracks.iter().map(|track| track.size).sum::<f64>()
            + gap * span.saturating_sub(1) as f64;
        Self::grow_tracks(tracks, required - occupied, eligible, ceiling);
        if span == 1 && use_max && tracks[0].fit_content_limit.is_some() {
            tracks[0].item_limit = Some(tracks[0].size);
        }
    }

    fn grow_tracks(
        tracks: &mut [TrackSize],
        mut remaining: f64,
        allowed: impl Fn(&TrackSize) -> bool,
        ceiling: impl Fn(&TrackSize) -> f64,
    ) {
        for _ in 0..tracks.len() {
            let eligible = tracks
                .iter()
                .filter(|track| track.grows && allowed(track) && track.size < ceiling(track))
                .count();
            if eligible == 0 || remaining < 0.0001 {
                break;
            }
            let part = remaining / eligible as f64;
            let mut used = 0.0;
            for track in tracks
                .iter_mut()
                .filter(|track| track.grows && allowed(track) && track.size < ceiling(track))
            {
                let increase = part.min(ceiling(track) - track.size);
                track.size += increase;
                if track.fraction.is_some() {
                    track.min = track.min.max(track.size);
                }
                used += increase;
            }
            remaining -= used;
        }
    }

    // When max-content tracks do not fit, grow each from its minimum
    // towards its preferred size, freezing tracks as they reach their cap.
    fn fit_to_space(&mut self, mut minimum: Self, available: f64, gap: f64) {
        let active = self.sizes.iter().filter(|track| !track.collapsed).count();
        let available = available - gap * active.saturating_sub(1) as f64;
        if self.sizes.iter().map(|track| track.size).sum::<f64>() > available {
            for (min, max) in minimum.sizes.iter_mut().zip(&self.sizes) {
                if min.fraction.is_none() && !min.caps_growth {
                    min.limit = max.size.max(min.size);
                    min.caps_growth = true;
                }
            }
            let mut free = available - minimum.sizes.iter().map(|track| track.size).sum::<f64>();
            for _ in 0..self.sizes.len() {
                let eligible = minimum
                    .sizes
                    .iter_mut()
                    .zip(&self.sizes)
                    .filter(|(min, max)| !max.caps_growth && min.size < min.limit)
                    .collect::<Vec<_>>();
                if free <= 0.0 || eligible.is_empty() {
                    break;
                }
                let share = free / eligible.len() as f64;
                for (track, _) in eligible {
                    let amount = share.min(track.limit - track.size);
                    track.size += amount;
                    free -= amount;
                }
            }
            for (min, max) in minimum.sizes.iter().zip(&mut self.sizes) {
                max.size = min.size;
                max.min = min.min;
            }
        }
    }

    fn finish(&mut self, available: Option<f64>, gap: f64, alignment: Alignment, safe: bool) {
        let active = self.sizes.iter().filter(|track| !track.collapsed).count();
        let gaps = gap * active.saturating_sub(1) as f64;
        if let Some(available) = available {
            let mut free =
                available - gaps - self.sizes.iter().map(|track| track.size).sum::<f64>();
            while free > 0.0001 {
                let eligible = self
                    .sizes
                    .iter_mut()
                    .filter(|track| track.caps_growth && track.size < track.limit)
                    .collect::<Vec<_>>();
                if eligible.is_empty() {
                    break;
                }
                let share = free / eligible.len() as f64;
                for track in eligible {
                    let growth = share.min(track.limit - track.size);
                    track.size += growth;
                    free -= growth;
                }
            }
        }
        let fixed = self
            .sizes
            .iter()
            .filter(|track| track.fraction.is_none())
            .map(|track| track.size)
            .sum::<f64>();
        let fraction_indices = self
            .sizes
            .iter()
            .enumerate()
            .filter_map(|(index, track)| track.fraction.map(|_| index))
            .collect::<Vec<_>>();
        if !fraction_indices.is_empty() {
            if let Some(available) = available {
                let mut indices = fraction_indices;
                let mut free = available - fixed - gaps;
                while !indices.is_empty() {
                    let weights = indices
                        .iter()
                        .map(|&index| self.sizes[index].fraction.unwrap())
                        .sum::<f64>();
                    let unit = free.max(0.0) / weights.max(1.0);
                    let mut unfrozen = Vec::new();
                    for &index in &indices {
                        let track = &mut self.sizes[index];
                        let ideal = track.fraction.unwrap() * unit;
                        if ideal < track.min {
                            track.size = track.min;
                            free -= track.min;
                        } else {
                            track.size = ideal;
                            unfrozen.push(index);
                        }
                    }
                    if indices.len() == unfrozen.len() {
                        break;
                    }
                    indices = unfrozen;
                }
            } else {
                let unit = fraction_indices
                    .iter()
                    .map(|&index| {
                        let track = &self.sizes[index];
                        track.size / track.fraction.unwrap().max(1.0)
                    })
                    .fold(0.0, f64::max);
                for index in fraction_indices {
                    let track = &mut self.sizes[index];
                    track.size = track.size.max(track.fraction.unwrap() * unit);
                }
            }
        }
        let mut natural = self.sizes.iter().map(|track| track.size).sum::<f64>() + gaps;
        let mut free = available.map_or(0.0, |available| available - natural);
        if free > 0.0 && matches!(alignment, Alignment::Normal | Alignment::Stretch) {
            let eligible = self
                .sizes
                .iter()
                .filter(|track| track.stretch && !track.caps_growth)
                .count();
            if eligible > 0 {
                let per_track = free / eligible as f64;
                for track in self
                    .sizes
                    .iter_mut()
                    .filter(|track| track.stretch && !track.caps_growth)
                {
                    track.size += per_track;
                }
                natural += free;
                free = 0.0;
            }
        }
        let (shift, extra_gap) =
            distribute_alignment(alignment, if safe { free.max(0.0) } else { free }, active);
        self.spacing = gap + extra_gap;
        self.content = natural;
        let mut offset = shift;
        let mut seen_active = false;
        self.offsets = self
            .sizes
            .iter()
            .map(|track| {
                if !track.collapsed && seen_active {
                    offset += self.spacing;
                }
                let start = offset;
                offset += track.size;
                seen_active |= !track.collapsed;
                start
            })
            .collect();
    }
}

fn definite(breadth: TrackBreadth, available: Option<f64>) -> Option<f64> {
    let size = match breadth {
        TrackBreadth::Length(length) => Size::Length(length),
        TrackBreadth::Math(size) => size,
        _ => return None,
    };
    size.definite(available).map(|length| length.max(0.0))
}

fn expand_repeat(
    tracks: &mut Vec<Track>,
    names: &mut Vec<Vec<String>>,
    repeat: &mut GridRepeat,
    available: Option<f64>,
    gap: Length,
) {
    let Some(available) = available else { return };
    let gap = gap.resolve(available).max(0.0);
    // Retain the initial repetition if its size needs an intrinsic measurement.
    if repeat.tracks.iter().any(|track| {
        definite(track.min, Some(available)).is_none()
            && definite(track.max, Some(available)).is_none()
    }) {
        return;
    }
    let breadth = |track: &Track| {
        let min = definite(track.min, Some(available));
        let max = definite(track.max, Some(available));
        min.unwrap_or(0.0).max(max.unwrap_or(0.0)).max(1.0) + gap
    };
    let first = tracks.iter().map(breadth).sum::<f64>() - gap;
    let repeated = repeat.tracks.iter().map(breadth).sum::<f64>();
    let extra = ((available - first) / repeated).floor().max(0.0) as usize;
    let count = extra.min((MAX_TRACKS - tracks.len()) / repeat.tracks.len());
    let end = repeat.start + repeat.tracks.len();
    if count > 0 {
        tracks.splice(
            end..end,
            (0..count).flat_map(|_| repeat.tracks.iter().copied()),
        );
        let mut boundary = repeat.lines.last().cloned().unwrap_or_default();
        boundary.extend(repeat.lines[0].iter().cloned());
        let extra_names = (0..count)
            .flat_map(|_| {
                std::iter::once(boundary.clone())
                    .chain(repeat.lines[1..repeat.tracks.len()].iter().cloned())
            })
            .collect::<Vec<_>>();
        names.splice(end..end, extra_names);
        repeat.tracks = tracks[repeat.start..end + count * repeat.tracks.len()].to_vec();
    }
}

fn collapse_empty_tracks(
    tracks: &mut GridTracks,
    repeat: Option<&GridRepeat>,
    items: &[Item],
    row: bool,
) {
    let Some(repeat) = repeat.filter(|repeat| repeat.collapse_empty) else {
        return;
    };
    let start = repeat.start + tracks.leading;
    for index in start..start + repeat.tracks.len() {
        let occupied = items.iter().any(|item| {
            item.position.is_some_and(|(column, line)| {
                let (start, count) = if row {
                    (line, item.row.count)
                } else {
                    (column, item.column.count)
                };
                (start..start + count).contains(&index)
            })
        });
        if !occupied {
            let track = &mut tracks.sizes[index];
            track.min = 0.0;
            track.size = 0.0;
            track.limit = 0.0;
            track.fraction = None;
            track.stretch = false;
            track.collapsed = true;
        }
    }
}

fn physical_grid(style: &ComputedStyle) -> Option<ComputedStyle> {
    if style.writing_mode == WritingMode::HorizontalTb {
        return None;
    }
    let mut style = style.clone();
    std::mem::swap(&mut style.grid_columns, &mut style.grid_rows);
    std::mem::swap(&mut style.auto_columns, &mut style.auto_rows);
    std::mem::swap(&mut style.grid_column_lines, &mut style.grid_row_lines);
    std::mem::swap(&mut style.grid_column_repeat, &mut style.grid_row_repeat);
    std::mem::swap(&mut style.subgrid_columns, &mut style.subgrid_rows);
    std::mem::swap(&mut style.column_gap, &mut style.row_gap);
    std::mem::swap(&mut style.column_gap_normal, &mut style.row_gap_normal);
    std::mem::swap(&mut style.justify_content, &mut style.align_content);
    std::mem::swap(&mut style.justify_items, &mut style.align_items);
    std::mem::swap(&mut style.grid_areas.columns, &mut style.grid_areas.rows);
    for area in style.grid_areas.names.values_mut() {
        std::mem::swap(&mut area.columns, &mut area.rows);
    }
    style.grid_auto_flow.column = !style.grid_auto_flow.column;
    Some(style)
}

fn physical_area<'a>(
    style: &'a ComputedStyle,
    parent: &ComputedStyle,
) -> (&'a GridPlacement, &'a GridPlacement) {
    if parent.writing_mode == WritingMode::HorizontalTb {
        (&style.grid_column, &style.grid_row)
    } else {
        (&style.grid_row, &style.grid_column)
    }
}

fn mirror_area(start: f64, size: f64, extent: f64, reversed: bool) -> f64 {
    if reversed {
        extent - start - size
    } else {
        start
    }
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn grid_items(&self, node: NodeId, parent: &ComputedStyle) -> (Vec<Item>, Vec<NodeId>) {
        let mut items = Vec::new();
        let mut positioned = Vec::new();
        let mut pending_text: Option<(NodeId, String)> = None;
        let flush = |items: &mut Vec<Item>, pending: &mut Option<(NodeId, String)>| {
            if let Some((id, text)) = pending.take()
                && !text.chars().all(inline::css_space)
            {
                items.push(Item {
                    subject: Subject::Text(id, text),
                    style: Rc::new(ComputedStyle::anonymous(parent)),
                    column: Span {
                        leading: 0,
                        start: None,
                        count: 1,
                    },
                    row: Span {
                        leading: 0,
                        start: None,
                        count: 1,
                    },
                    position: None,
                });
            }
        };
        for child in self.children(node) {
            match &self.document.node(child).kind {
                NodeKind::Text(text) => pending_text
                    .get_or_insert((child, String::new()))
                    .1
                    .push_str(self.document.display_text(child, text)),
                NodeKind::Element { .. } => {
                    let style = self.style(child);
                    if matches!(style.position, Position::Absolute | Position::Fixed) {
                        positioned.push(child);
                        continue;
                    }
                    flush(&mut items, &mut pending_text);
                    let (column, row) = physical_area(&style, parent);
                    items.push(Item {
                        subject: Subject::Element(child),
                        column: span(
                            column,
                            parent.grid_columns.len().max(parent.grid_areas.columns),
                            &parent.grid_column_lines,
                            |name| parent.grid_areas.names.get(name).map(|area| area.columns),
                        ),
                        row: span(
                            row,
                            parent.grid_rows.len().max(parent.grid_areas.rows),
                            &parent.grid_row_lines,
                            |name| parent.grid_areas.names.get(name).map(|area| area.rows),
                        ),
                        style,
                        position: None,
                    });
                }
                _ => {}
            }
        }
        flush(&mut items, &mut pending_text);
        items.sort_by_key(|item| item.style.order);
        (items, positioned)
    }

    pub(super) fn grid_intrinsic_width(
        &mut self,
        node: NodeId,
        parent: &ComputedStyle,
        depth: usize,
    ) -> Intrinsic {
        let adjusted = physical_grid(parent);
        let parent = adjusted.as_ref().unwrap_or(parent);
        let (mut items, _) = self.grid_items(node, parent);
        let (columns, _) = position(&mut items, parent);
        let minimum = self.size_grid_columns(&items, parent, columns, None, false, depth);
        let maximum = self.size_grid_columns(&items, parent, columns, None, true, depth);
        Intrinsic::new(minimum.content, maximum.content)
    }

    fn size_grid_columns(
        &mut self,
        items: &[Item],
        parent: &ComputedStyle,
        count: TrackRange,
        available: Option<f64>,
        preferred: bool,
        depth: usize,
    ) -> GridTracks {
        let gap = parent.column_gap.resolve(available.unwrap_or(0.0)).max(0.0);
        let mut columns =
            GridTracks::new(&parent.grid_columns, &parent.auto_columns, count, available);
        collapse_empty_tracks(
            &mut columns,
            parent.grid_column_repeat.as_ref(),
            items,
            false,
        );
        let mut minimum = (preferred && available.is_some()).then(|| columns.clone());
        let mut column_order = (0..items.len()).collect::<Vec<_>>();
        column_order.sort_by_key(|&index| items[index].column.count);
        let mut contributions = crate::hash::IndexMap::<(usize, usize), Intrinsic>::default();
        for index in column_order {
            let item = &items[index];
            let Some((column, _)) = item.position else {
                continue;
            };
            let edges = Self::edges(&item.style, available.unwrap_or(0.0));
            let margins = edges.margin(3) + edges.margin(1);
            let measured = match &item.subject {
                Subject::Element(id) => self.intrinsic(*id, depth + 1),
                Subject::Text(_, text) => self.intrinsic_text(text, &item.style),
            };
            let frame = edges.horizontal();
            let explicit =
                super::box_dimension(item.style.width, None, frame, item.style.box_sizing);
            let tracks = &columns.sizes[column..column + item.column.count];
            // Only an auto track minimum uses the automatic minimum of the
            // item. In particular a clipped illustration in an implicit auto
            // column may shrink while its max-content contribution is intact.
            let min = if explicit.is_none() && tracks.iter().any(|track| track.auto_min) {
                super::box_dimension(
                    item.style.min_width,
                    // Cyclic percentages in a minimum size contribute zero.
                    // The actual percentage resolves against the final area.
                    Some(0.0),
                    frame,
                    item.style.box_sizing,
                )
                .or_else(|| {
                    (item.style.min_width == Size::Auto && item.style.overflow_x.scrollable())
                        .then_some(frame)
                })
                .unwrap_or(measured.min + frame)
            } else {
                measured.min + frame
            };
            let max = (measured.max + frame).max(min);
            let contribution = Intrinsic::new(min + margins, max + margins);
            contributions
                .entry((column, item.column.count))
                .and_modify(|combined| {
                    combined.min = combined.min.max(contribution.min);
                    combined.max = combined.max.max(contribution.max);
                })
                .or_insert(contribution);
        }
        for ((column, span), contribution) in contributions {
            if let Some(minimum) = &mut minimum {
                minimum.contribute(column, span, contribution, gap, false);
            }
            columns.contribute(column, span, contribution, gap, preferred);
        }
        if let Some(available) = available
            && let Some(minimum) = minimum
        {
            columns.fit_to_space(minimum, available, gap);
        } else if preferred {
            for track in &mut columns.sizes {
                if track.caps_growth {
                    track.size = track.limit;
                }
            }
        }
        columns.finish(
            available,
            gap,
            parent.justify_content,
            parent.safe_alignment(1),
        );
        columns
    }

    pub(super) fn grid(
        &mut self,
        node: NodeId,
        space: Space,
        parent: &Rc<ComputedStyle>,
        constrained_auto_height: bool,
        depth: usize,
    ) -> Content {
        let vertical = parent.writing_mode != WritingMode::HorizontalTb;
        let reverse_x =
            parent.writing_mode == WritingMode::VerticalRl || !vertical && parent.right_to_left;
        let reverse_y = vertical && parent.right_to_left;
        let inherited = self.subgrids.get(&node);
        let adjusted = (vertical
            || inherited.is_some()
            || parent.grid_column_repeat.is_some()
            || parent.grid_row_repeat.is_some())
        .then(|| {
            let mut style = physical_grid(parent).unwrap_or_else(|| (**parent).clone());
            if let Some(repeat) = &mut style.grid_column_repeat {
                expand_repeat(
                    &mut style.grid_columns,
                    &mut style.grid_column_lines,
                    repeat,
                    Some(space.width),
                    style.column_gap,
                );
            }
            if let Some(repeat) = &mut style.grid_row_repeat {
                expand_repeat(
                    &mut style.grid_rows,
                    &mut style.grid_row_lines,
                    repeat,
                    space.height,
                    style.row_gap,
                );
            }
            if let Some((columns, gap)) = inherited.and_then(|axes| axes.columns.as_ref()) {
                let explicit_gap =
                    (!style.column_gap_normal).then(|| style.column_gap.resolve(space.width));
                style.grid_columns = subgrid_tracks(columns, *gap, explicit_gap);
                if style.column_gap_normal {
                    style.column_gap = Length::px(*gap);
                }
                style.justify_content = Alignment::Start;
            }
            if let Some((rows, gap)) = inherited.and_then(|axes| axes.rows.as_ref()) {
                let explicit_gap = (!style.row_gap_normal)
                    .then(|| style.row_gap.resolve(space.height.unwrap_or(0.0)));
                style.grid_rows = subgrid_tracks(rows, *gap, explicit_gap);
                if style.row_gap_normal {
                    style.row_gap = Length::px(*gap);
                }
                style.align_content = Alignment::Start;
            }
            Rc::new(style)
        });
        let parent = adjusted.as_ref().unwrap_or(parent);
        let (mut items, positioned) = self.grid_items(node, parent);
        let (columns, rows) = position(&mut items, parent);
        let row_gap = parent.row_gap.resolve(space.height.unwrap_or(0.0)).max(0.0);
        let columns =
            self.size_grid_columns(&items, parent, columns, Some(space.width), true, depth);
        let mut rows = GridTracks::new(&parent.grid_rows, &parent.auto_rows, rows, space.height);
        collapse_empty_tracks(&mut rows, parent.grid_row_repeat.as_ref(), &items, true);

        let mut slots = Vec::with_capacity(items.len());
        for item in &items {
            let Some((column, row)) = item.position else {
                slots.push(None);
                continue;
            };
            let (_, width) = columns.area(column, item.column.count);
            let tentative_height = rows.sizes[row..row + item.row.count]
                .iter()
                .map(|track| track.caps_growth.then_some(track.limit))
                .try_fold(0.0, |sum, length| Some(sum + length?))
                .map(|length| length + row_gap * item.row.count.saturating_sub(1) as f64);
            let subgrid = if let Subject::Element(node) = item.subject
                && item.style.subgrid_columns
            {
                self.subgrids.insert(
                    node,
                    InheritedGrid {
                        columns: Some(columns.inherit(column, item.column.count)),
                        rows: None,
                    },
                );
                Some(node)
            } else {
                None
            };
            let slot = self.grid_slot(item, Space::new(width, tentative_height), parent, depth);
            if let Some(node) = subgrid {
                self.subgrids.remove(&node);
            }
            slots.push(Some(slot));
        }
        let mut minimum_rows = space.height.map(|_| rows.clone());
        let mut row_order = (0..items.len()).collect::<Vec<_>>();
        row_order.sort_by_key(|&index| items[index].row.count);
        for index in row_order {
            let item = &items[index];
            let (Some((_, row)), Some(slot)) = (item.position, slots[index].as_ref()) else {
                continue;
            };
            let margins = slot.edges.margin(0) + slot.edges.margin(2);
            let required = slot.height + margins;
            let mut contribution = Intrinsic::new(required, required);
            if let Some(minimum) = &mut minimum_rows {
                if item.style.height == Size::Auto
                    && rows.sizes[row..row + item.row.count]
                        .iter()
                        // A max-height on an auto-height grid constrains the
                        // container and flexible tracks. Its intrinsic auto
                        // rows can still overflow the clamped container.
                        .any(|track| {
                            track.auto_min && (!constrained_auto_height || track.fraction.is_some())
                        })
                {
                    let frame = slot.edges.vertical();
                    let min = super::box_dimension(
                        item.style.min_height,
                        Some(0.0),
                        frame,
                        item.style.box_sizing,
                    )
                    .or_else(|| {
                        (item.style.min_height == Size::Auto && item.style.overflow_y.scrollable())
                            .then_some(frame)
                    });
                    if let Some(min) = min {
                        contribution.min = min + margins;
                    }
                }
                minimum.contribute(row, item.row.count, contribution, row_gap, false);
            }
            rows.contribute(row, item.row.count, contribution, row_gap, true);
        }
        if let Some(height) = space.height
            && let Some(minimum) = minimum_rows
        {
            rows.fit_to_space(minimum, height, row_gap);
        }
        rows.finish(
            space.height,
            row_gap,
            parent.align_content,
            parent.safe_alignment(0),
        );
        if space.height.is_none() && parent.row_gap.percent != 0.0 {
            let actual_gap = parent.row_gap.resolve(rows.content).max(0.0);
            for (index, offset) in rows.offsets.iter_mut().enumerate() {
                *offset += index as f64 * (actual_gap - row_gap);
            }
            rows.spacing = actual_gap;
        }
        let height = space.height.unwrap_or(rows.content).max(0.0);
        let used_axis = |tracks: &GridTracks, names: &[Vec<String>], explicit: usize| {
            if items.is_empty() && explicit == 0 {
                return UsedGridAxis::default();
            }
            UsedGridAxis {
                leading: tracks.leading,
                sizes: tracks.sizes.iter().map(|track| track.size).collect(),
                names: names.to_vec(),
            }
        };
        let mut used_tracks = [
            used_axis(
                &columns,
                &parent.grid_column_lines,
                parent.grid_columns.len().max(parent.grid_areas.columns),
            ),
            used_axis(
                &rows,
                &parent.grid_row_lines,
                parent.grid_rows.len().max(parent.grid_areas.rows),
            ),
        ];
        if vertical {
            used_tracks.swap(0, 1);
        }
        self.apply(super::reuse::Effect::Tracks(node, Rc::new(used_tracks)));
        let mut fragments = Vec::new();
        for (item, slot) in items.into_iter().zip(slots) {
            let (Some((column, row)), Some(mut slot)) = (item.position, slot) else {
                continue;
            };
            let (x, width) = columns.area(column, item.column.count);
            let (y, item_height) = rows.area(row, item.row.count);
            let x = mirror_area(x, width, space.width, reverse_x);
            let y = mirror_area(y, item_height, height, reverse_y);
            let height = item_height;
            let vertical_flow = vertical;
            let (horizontal, vertical) = if vertical {
                (item.style.align_self, item.style.justify_self)
            } else {
                (item.style.justify_self, item.style.align_self)
            };
            let justify = item_alignment(parent.justify_items, horizontal);
            let align = item_alignment(parent.align_items, vertical);
            let x = x + item_offset(
                width,
                slot.width,
                slot.edges.margin[3],
                slot.edges.margin[1],
                justify,
                if horizontal == Alignment::Auto {
                    parent.safe_alignment(3)
                } else {
                    item.style.safe_alignment(if vertical_flow { 4 } else { 5 })
                },
            );
            let subgrid = if let Subject::Element(node) = item.subject
                && (item.style.subgrid_columns || item.style.subgrid_rows)
            {
                self.subgrids.insert(
                    node,
                    InheritedGrid {
                        columns: item
                            .style
                            .subgrid_columns
                            .then(|| columns.inherit(column, item.column.count)),
                        rows: item
                            .style
                            .subgrid_rows
                            .then(|| rows.inherit(row, item.row.count)),
                    },
                );
                Some(node)
            } else {
                None
            };
            if slot.element.is_some() {
                let height_basis = height.max(0.0);
                let desired = if item.style.height != Size::Auto {
                    super::box_dimension(
                        item.style.height,
                        Some(height_basis),
                        slot.edges.vertical(),
                        item.style.box_sizing,
                    )
                } else if align == Alignment::Stretch
                    && slot.edges.margin[0].is_some()
                    && slot.edges.margin[2].is_some()
                {
                    Some(height_basis - slot.edges.margin(0) - slot.edges.margin(2))
                } else {
                    None
                };
                if let Some(desired) = desired.or_else(|| subgrid.map(|_| slot.height)) {
                    let desired = constrain(
                        desired,
                        item.style.min_height,
                        item.style.max_height,
                        Some(height_basis),
                        slot.edges.vertical(),
                        item.style.box_sizing,
                    );
                    if let Subject::Element(node) = &item.subject
                        && (subgrid.is_some() || (desired - slot.height).abs() > 0.001)
                    {
                        // The first pass measures the item's intrinsic height. Its
                        // final grid area supplies the percentage basis for children.
                        if let Some(child) = self.element(
                            *node,
                            Space::new(width, Some(height_basis)),
                            Override {
                                width: Some(slot.width),
                                height: Some(desired),
                                ..Override::default()
                            },
                            depth + 1,
                        ) {
                            slot.height = child.fragment.rect.height;
                            slot.element = Some(child);
                        }
                    }
                }
            }
            if let Some(node) = subgrid {
                self.subgrids.remove(&node);
            }
            let y = y + item_offset(
                height,
                slot.height,
                slot.edges.margin[0],
                slot.edges.margin[2],
                align,
                if vertical == Alignment::Auto {
                    parent.safe_alignment(2)
                } else {
                    item.style.safe_alignment(if vertical_flow { 5 } else { 4 })
                },
            );
            if let Some(mut child) = slot.element {
                child.fragment.rect = child.fragment.rect.offset(x, y);
                fragments.push(child.fragment);
            }
            if let Some(text) = slot.text {
                fragments.extend(text.fragments.into_iter().map(|mut fragment| {
                    fragment.rect = fragment.rect.offset(x, y);
                    fragment
                }));
            }
        }
        for id in positioned {
            let style = self.style(id);
            let grid_area = |placement: &GridPlacement,
                             tracks: &GridTracks,
                             names: &[Vec<String>],
                             areas: &dyn Fn(&str) -> Option<(usize, usize)>,
                             extent: f64| {
                let count = tracks.sizes.len();
                let coordinate = |line: &GridLine, end: bool| {
                    let line = match line {
                        GridLine::Index(line) if *line > 0 => tracks.leading + *line as usize - 1,
                        GridLine::Index(line) => (count as i32 + 1 + line).try_into().ok()?,
                        GridLine::Named(name) => {
                            tracks.leading
                                + areas(name)
                                    .map(|(start, finish)| if end { finish } else { start })
                                    .or_else(|| {
                                        names.iter().position(|words| words.contains(name))
                                    })?
                        }
                        _ => return None,
                    };
                    if end && line != 0 {
                        Some(tracks.offsets.get(line - 1)? + tracks.sizes.get(line - 1)?.size)
                    } else if !end && line == count {
                        Some(tracks.offsets.last()? + tracks.sizes.last()?.size)
                    } else {
                        tracks.offsets.get(line).copied()
                    }
                };
                let start = coordinate(&placement.start, false).unwrap_or(0.0);
                let end = coordinate(&placement.end, true).unwrap_or(extent);
                (start, (end - start).max(0.0))
            };
            let (x, width, y, height) = if style.position == Position::Fixed {
                (0.0, space.width, 0.0, height)
            } else {
                let (column, row) = physical_area(&style, parent);
                let (x, width) = grid_area(
                    column,
                    &columns,
                    &parent.grid_column_lines,
                    &|name| parent.grid_areas.names.get(name).map(|area| area.columns),
                    space.width,
                );
                let (y, height) = grid_area(
                    row,
                    &rows,
                    &parent.grid_row_lines,
                    &|name| parent.grid_areas.names.get(name).map(|area| area.rows),
                    height,
                );
                (
                    mirror_area(x, width, space.width, reverse_x),
                    width,
                    mirror_area(y, height, space.height.unwrap_or(rows.content), reverse_y),
                    height,
                )
            };
            if let Some(mut fragment) =
                self.positioned_fragment(id, Space::new(width, Some(height)), [0.0; 2], depth)
            {
                fragment.rect = fragment.rect.offset(x, y);
                fragments.push(fragment);
            }
        }
        Content { fragments, height }
    }

    fn grid_slot(
        &mut self,
        item: &Item,
        area: Space,
        parent: &ComputedStyle,
        depth: usize,
    ) -> Slot {
        let edges = Self::edges(&item.style, area.width);
        match &item.subject {
            Subject::Element(node) => {
                let alignment = item_alignment(
                    parent.justify_items,
                    if parent.writing_mode == WritingMode::HorizontalTb {
                        item.style.justify_self
                    } else {
                        item.style.align_self
                    },
                );
                let width = if alignment == Alignment::Stretch
                    && item.style.width == Size::Auto
                    && edges.margin[1].is_some()
                    && edges.margin[3].is_some()
                {
                    Some(constrain(
                        area.width - edges.margin(1) - edges.margin(3),
                        item.style.min_width,
                        item.style.max_width,
                        Some(area.width),
                        edges.horizontal(),
                        item.style.box_sizing,
                    ))
                } else {
                    None
                };
                let element = self.element(
                    *node,
                    area,
                    Override {
                        width,
                        height: None,
                        shrink_width: width.is_none(),
                    },
                    depth + 1,
                );
                let (width, height) = element.as_ref().map_or((0.0, 0.0), |child| {
                    (child.fragment.rect.width, child.fragment.rect.height)
                });
                Slot {
                    element,
                    text: None,
                    edges,
                    height,
                    width,
                }
            }
            Subject::Text(node, value) => {
                let mut line = inline::Inline::new(area.width, Rc::clone(&item.style));
                line.text(*node, value, Rc::clone(&item.style), self.measure);
                let text = line.take(self.measure);
                Slot {
                    element: None,
                    height: text.height,
                    text: Some(text),
                    edges,
                    width: area.width,
                }
            }
        }
    }
}

fn subgrid_tracks(tracks: &[Track], inherited_gap: f64, gap: Option<f64>) -> Vec<Track> {
    let Some(gap) = gap else {
        return tracks.to_vec();
    };
    let delta = (inherited_gap - gap) / 2.0;
    tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            let TrackBreadth::Length(value) = track.min else {
                return *track;
            };
            let borders = usize::from(index > 0) + usize::from(index + 1 < tracks.len());
            let breadth =
                TrackBreadth::Length(Length::px((value.pixels + delta * borders as f64).max(0.0)));
            Track {
                min: breadth,
                max: breadth,
            }
        })
        .collect()
}

fn item_alignment(parent: Alignment, value: Alignment) -> Alignment {
    match if value == Alignment::Auto {
        parent
    } else {
        value
    } {
        Alignment::Normal | Alignment::Auto => Alignment::Stretch,
        value => value,
    }
}

fn item_offset(
    area: f64,
    size: f64,
    before: Option<f64>,
    after: Option<f64>,
    alignment: Alignment,
    safe: bool,
) -> f64 {
    let free = area - size - before.unwrap_or(0.0) - after.unwrap_or(0.0);
    let free = if safe { free.max(0.0) } else { free };
    if before.is_none() || after.is_none() {
        before.unwrap_or(if after.is_none() {
            free.max(0.0) / 2.0
        } else {
            free.max(0.0)
        })
    } else {
        before.unwrap_or(0.0)
            + match alignment {
                Alignment::End | Alignment::FlexEnd => free,
                Alignment::Center => free / 2.0,
                _ => 0.0,
            }
    }
}

fn span(
    value: &GridPlacement,
    count: usize,
    names: &[Vec<String>],
    area: impl Fn(&str) -> Option<(usize, usize)>,
) -> Span {
    let nth_named = |name: &str, index: i32| {
        let matches = names
            .iter()
            .enumerate()
            .filter_map(|(line, words)| words.iter().any(|word| word == name).then_some(line))
            .collect::<Vec<_>>();
        let occurrence = index.unsigned_abs() as usize;
        if index > 0 {
            matches
                .get(occurrence.saturating_sub(1))
                .copied()
                .unwrap_or_else(|| {
                    (count + occurrence.saturating_sub(matches.len())).min(MAX_TRACKS)
                })
        } else {
            matches
                .len()
                .checked_sub(occurrence)
                .map_or(0, |index| matches[index])
        }
    };
    let absolute = |line: &GridLine, end: bool| match line {
        GridLine::Index(value) if *value > 0 => Some((*value as usize - 1).min(MAX_TRACKS)),
        GridLine::Index(value) if *value < 0 => {
            Some(((count as i32 + 1) + value).clamp(0, MAX_TRACKS as i32) as usize)
        }
        GridLine::Named(name) => area(name)
            .map(|(start, finish)| if end { finish } else { start })
            .or_else(|| {
                if let Some(name) = name.strip_suffix("-start") {
                    area(name).map(|(start, _)| start)
                } else if let Some(name) = name.strip_suffix("-end") {
                    area(name).map(|(_, finish)| finish)
                } else {
                    None
                }
            })
            .or_else(|| {
                let implicit = if end {
                    format!("{name}-end")
                } else {
                    format!("{name}-start")
                };
                let line = nth_named(&implicit, 1);
                Some(if line > count {
                    nth_named(name, 1)
                } else {
                    line
                })
            }),
        GridLine::NamedIndex(index, name) => Some(nth_named(name, *index)),
        _ => None,
    };
    let span_start = if let GridLine::Span(count) = value.start {
        count.min(MAX_TRACKS)
    } else {
        1
    };
    let span_end = if let GridLine::Span(count) = value.end {
        count.min(MAX_TRACKS)
    } else {
        1
    };
    let named_span = |start: usize, count: usize, name: &str, forward: bool| {
        let found = |index: usize| {
            index > names.len().saturating_sub(1)
                || names
                    .get(index)
                    .is_some_and(|line| line.iter().any(|word| word == name))
        };
        if forward {
            (start + 1..MAX_TRACKS)
                .filter(|&index| found(index))
                .nth(count - 1)
                .unwrap_or(MAX_TRACKS)
                .saturating_sub(start)
        } else {
            start
                .saturating_sub(
                    (0..start)
                        .rev()
                        .filter(|&index| found(index))
                        .nth(count - 1)
                        .unwrap_or(0),
                )
                .max(1)
        }
    };
    let mut leading = 0;
    let (start, count) = match (absolute(&value.start, false), absolute(&value.end, true)) {
        (Some(a), Some(b)) => (Some(a.min(b)), a.abs_diff(b).max(1)),
        (Some(start), None) => {
            let count = if let GridLine::NamedSpan(count, name) = &value.end {
                named_span(start, *count, name, true)
            } else {
                span_end
            };
            (Some(start), count)
        }
        (None, Some(end)) => {
            let count = if let GridLine::NamedSpan(count, name) = &value.start {
                named_span(end, *count, name, false)
            } else {
                span_start
            };
            leading = count.saturating_sub(end);
            (Some(end.saturating_sub(count)), count)
        }
        (None, None) => (None, span_start.max(span_end)),
    };
    let start = start.map(|start| start.min(MAX_TRACKS - 1));
    let count = count.min(MAX_TRACKS - start.unwrap_or(0));
    Span {
        start,
        count,
        leading,
    }
}

#[derive(Clone, Copy)]
struct TrackRange {
    leading: usize,
    count: usize,
}

fn position(items: &mut [Item], style: &ComputedStyle) -> (TrackRange, TrackRange) {
    let column_flow = style.grid_auto_flow.column;
    let axes = |item: &Item| {
        if column_flow {
            (item.column, item.row)
        } else {
            (item.row, item.column)
        }
    };
    let rows = style.grid_rows.len().max(style.grid_areas.rows);
    let columns = style.grid_columns.len().max(style.grid_areas.columns);
    // Resolve all items against the same explicit origin before auto-placement.
    let left = items
        .iter()
        .map(|item| item.column.leading)
        .max()
        .unwrap_or(0)
        .min(MAX_TRACKS.saturating_sub(columns));
    let top = items
        .iter()
        .map(|item| item.row.leading)
        .max()
        .unwrap_or(0)
        .min(MAX_TRACKS.saturating_sub(rows));
    for item in items.iter_mut() {
        for (span, origin) in [(&mut item.column, left), (&mut item.row, top)] {
            if let Some(start) = &mut span.start {
                *start = (*start + origin)
                    .saturating_sub(span.leading)
                    .min(MAX_TRACKS - 1);
                span.count = span.count.min(MAX_TRACKS - *start);
            }
        }
    }
    let columns = columns + left;
    let rows = rows + top;
    let mut minor_count = if column_flow { rows } else { columns }.max(1);
    let mut major_count = if column_flow { columns } else { rows }.max(1);
    let mut occupied = vec![false; MAX_TRACKS * MAX_TRACKS];
    let vacant = |occupied: &[bool], major: usize, minor: usize, a: Span, b: Span| {
        (major..major + a.count)
            .all(|row| (minor..minor + b.count).all(|column| !occupied[row * MAX_TRACKS + column]))
    };
    let mut reserve = |item: &mut Item, target: (usize, usize), occupied: &mut [bool]| {
        let (major, minor) = target;
        let (a, b) = axes(item);
        for row in major..major + a.count {
            for column in minor..minor + b.count {
                occupied[row * MAX_TRACKS + column] = true;
            }
        }
        item.position = Some(if column_flow {
            (major, minor)
        } else {
            (minor, major)
        });
        major_count = major_count.max(major + a.count);
    };
    for item in items.iter_mut() {
        let (a, b) = axes(item);
        minor_count = minor_count.max(b.start.unwrap_or(0) + b.count);
        if let (Some(major), Some(minor)) = (a.start, b.start) {
            reserve(item, (major, minor), &mut occupied);
        }
    }
    for item in items.iter_mut().filter(|item| item.position.is_none()) {
        let (a, b) = axes(item);
        if let Some(major) = a.start
            && let Some(minor) =
                (0..=MAX_TRACKS - b.count).find(|&minor| vacant(&occupied, major, minor, a, b))
        {
            minor_count = minor_count.max(minor + b.count);
            reserve(item, (major, minor), &mut occupied);
        }
    }
    let mut cursor = (0, 0);
    for item in items.iter_mut().filter(|item| item.position.is_none()) {
        let (a, b) = axes(item);
        if a.start.is_some() {
            continue;
        }
        if style.grid_auto_flow.dense {
            cursor = (0, 0);
        }
        let (start_major, start_minor) = cursor;
        let found = if let Some(minor) = b.start {
            let major = start_major + usize::from(minor < start_minor);
            (major..=MAX_TRACKS - a.count)
                .find(|&major| vacant(&occupied, major, minor, a, b))
                .map(|major| (major, minor))
        } else {
            (start_major..=MAX_TRACKS - a.count).find_map(|major| {
                let start = if major == start_major { start_minor } else { 0 };
                (start..=minor_count - b.count)
                    .find(|&minor| vacant(&occupied, major, minor, a, b))
                    .map(|minor| (major, minor))
            })
        };
        if let Some(target) = found {
            cursor = target;
            reserve(item, target, &mut occupied);
        }
    }
    let (columns, rows) = if column_flow {
        (major_count, minor_count)
    } else {
        (minor_count, major_count)
    };
    (
        TrackRange {
            leading: left,
            count: columns,
        },
        TrackRange {
            leading: top,
            count: rows,
        },
    )
}
