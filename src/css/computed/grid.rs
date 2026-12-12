use std::collections::HashMap;

use crate::css::{Component, Token};

use super::values::{Length, Size, Units, deferred_size, ident, length, non_space, number};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackBreadth {
    Auto,
    MinContent,
    MaxContent,
    FitContent(Length),
    Length(Length),
    Math(Size),
    Fraction(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub min: TrackBreadth,
    pub max: TrackBreadth,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            min: TrackBreadth::Auto,
            max: TrackBreadth::Auto,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GridLine {
    #[default]
    Auto,
    Index(i32),
    Span(usize),
    Named(String),
    NamedIndex(i32, String),
    NamedSpan(usize, String),
}

#[derive(Clone, Debug)]
pub struct GridRepeat {
    pub start: usize,
    pub tracks: Vec<Track>,
    pub lines: Vec<Vec<String>>,
    pub collapse_empty: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridPlacement {
    pub start: GridLine,
    pub end: GridLine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridAutoFlow {
    pub column: bool,
    pub dense: bool,
}

pub(crate) const MAX_TRACKS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridArea {
    pub columns: (usize, usize),
    pub rows: (usize, usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridAreas {
    pub columns: usize,
    pub rows: usize,
    pub names: HashMap<String, GridArea>,
}

pub(super) fn areas(values: &[&Component]) -> Option<GridAreas> {
    if matches!(values, [value] if ident(value).is_some_and(|name| name.eq_ignore_ascii_case("none")))
    {
        return Some(GridAreas::default());
    }
    let mut grid = GridAreas::default();
    let mut counts = HashMap::<&str, usize>::new();
    for value in values {
        let Component::Token(Token::String(value)) = value else {
            return None;
        };
        if grid.rows == MAX_TRACKS {
            return None;
        }
        let mut columns = 0;
        let mut cells = value.trim_matches(grid_space);
        while !cells.is_empty() {
            let first = cells.chars().next()?;
            let empty = first == '.';
            let end = cells
                .find(|c| if empty { c != '.' } else { !grid_name_char(c) })
                .unwrap_or(cells.len());
            if end == 0 || columns == MAX_TRACKS {
                return None;
            }
            if !empty {
                let name = &cells[..end];
                *counts.entry(name).or_default() += 1;
                let area = grid.names.entry(name.to_owned()).or_insert(GridArea {
                    columns: (columns, columns + 1),
                    rows: (grid.rows, grid.rows + 1),
                });
                area.columns.0 = area.columns.0.min(columns);
                area.columns.1 = area.columns.1.max(columns + 1);
                area.rows.1 = grid.rows + 1;
            }
            columns += 1;
            cells = cells[end..].trim_start_matches(grid_space);
        }
        if columns == 0 || (grid.rows > 0 && grid.columns != columns) {
            return None;
        }
        grid.columns = columns;
        grid.rows += 1;
    }
    (grid.rows > 0
        && grid.names.iter().all(|(name, area)| {
            let (left, right) = area.columns;
            let (top, bottom) = area.rows;
            counts[name.as_str()] == (right - left) * (bottom - top)
        }))
    .then_some(grid)
}

fn grid_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{c}')
}

fn grid_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

pub(super) fn template(
    values: &[&Component],
    units: Units,
) -> Option<(Vec<Track>, Vec<Track>, GridAreas)> {
    if matches!(values, [value] if ident(value).is_some_and(|name| name.eq_ignore_ascii_case("none")))
    {
        return Some((Vec::new(), Vec::new(), GridAreas::default()));
    }
    let mut parts = values.split(is_slash);
    let row_values = parts.next()?;
    let column_values = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let is_string = |value: &&Component| matches!(value, Component::Token(Token::String(_)));
    if !row_values.iter().any(is_string) {
        return Some((
            tracks(row_values, units)?,
            tracks(column_values?, units)?,
            GridAreas::default(),
        ));
    }
    let mut rows = Vec::new();
    let mut strings = Vec::new();
    let mut row_values = row_values.iter().copied().peekable();
    while let Some(value) = row_values.next() {
        if matches!(value, Component::Block { open: '[', .. }) {
            continue;
        }
        if !matches!(value, Component::Token(Token::String(_))) {
            return None;
        }
        strings.push(value);
        let row = match row_values.peek() {
            Some(value)
                if !is_string(value) && !matches!(value, Component::Block { open: '[', .. }) =>
            {
                track(row_values.next()?, units)?
            }
            _ => Track::default(),
        };
        rows.push(row);
    }
    let areas = areas(&strings)?;
    let columns = match column_values {
        Some(values) => {
            let columns = tracks(values, units)?;
            if columns.len() != areas.columns
                || values.iter().any(|value| matches!(value, Component::Function { name, .. } if name.eq_ignore_ascii_case("repeat")))
            {
                return None;
            }
            columns
        }
        None => Vec::new(),
    };
    Some((rows, columns, areas))
}

fn is_slash(value: &&Component) -> bool {
    matches!(value, Component::Token(Token::Delim('/')))
}

pub(super) fn tracks(values: &[&Component], units: Units) -> Option<Vec<Track>> {
    if let [value] = values
        && ident(value).is_some_and(|name| name.eq_ignore_ascii_case("none"))
    {
        return Some(Vec::new());
    }
    let mut tracks = Vec::new();
    push_tracks(values, units, &mut tracks, false)?;
    (!tracks.is_empty()).then_some(tracks)
}

pub(super) fn line_names(values: &[&Component]) -> Vec<Vec<String>> {
    fn collect(values: &[&Component], lines: &mut Vec<Vec<String>>) {
        for value in values {
            match value {
                Component::Block {
                    open: '[', values, ..
                } => {
                    lines
                        .last_mut()
                        .unwrap()
                        .extend(values.iter().filter_map(ident).map(str::to_owned));
                }
                Component::Function { name, arguments } if name.eq_ignore_ascii_case("repeat") => {
                    let args = non_space(arguments);
                    if let [count, _, inner @ ..] = args.as_slice() {
                        let count = integer(count).unwrap_or(1).clamp(1, MAX_TRACKS as i32);
                        for _ in 0..count {
                            collect(inner, lines);
                        }
                    }
                }
                _ => lines.push(Vec::new()),
            }
        }
    }
    let mut lines = vec![Vec::new()];
    collect(values, &mut lines);
    lines
}

pub(super) fn track_list(
    values: &[&Component],
    units: Units,
) -> Option<(Vec<Track>, Option<GridRepeat>)> {
    let auto = values.iter().enumerate().find_map(|(index, value)| {
        let Component::Function { name, arguments } = value else {
            return None;
        };
        if !name.eq_ignore_ascii_case("repeat") {
            return None;
        }
        let args = non_space(arguments);
        let [count, Component::Token(Token::Comma), inner @ ..] = args.as_slice() else {
            return None;
        };
        let name = ident(count)?;
        ["auto-fill", "auto-fit"]
            .iter()
            .any(|keyword| name.eq_ignore_ascii_case(keyword))
            .then(|| (index, name.eq_ignore_ascii_case("auto-fit"), inner.to_vec()))
    });
    let Some((index, collapse_empty, inner)) = auto else {
        return tracks(values, units).map(|tracks| (tracks, None));
    };
    let mut all = Vec::new();
    push_tracks(&values[..index], units, &mut all, false)?;
    let start = all.len();
    push_tracks(&inner, units, &mut all, true)?;
    let tracks = all[start..].to_vec();
    push_tracks(&values[index + 1..], units, &mut all, false)?;
    if tracks.is_empty()
        || all.iter().any(|track| {
            !matches!(track.min, TrackBreadth::Length(_) | TrackBreadth::Math(_))
                && !matches!(track.max, TrackBreadth::Length(_) | TrackBreadth::Math(_))
        })
    {
        return None;
    }
    Some((
        all,
        Some(GridRepeat {
            start,
            tracks,
            lines: line_names(&inner),
            collapse_empty,
        }),
    ))
}

fn push_tracks(
    values: &[&Component],
    units: Units,
    tracks: &mut Vec<Track>,
    nested: bool,
) -> Option<()> {
    for value in values {
        if matches!(value, Component::Block { open: '[', .. }) {
            // The track list stays usable when line names are present.
            continue;
        }
        if let Component::Function { name, arguments } = value
            && name.eq_ignore_ascii_case("repeat")
        {
            if nested {
                return None;
            }
            let args = non_space(arguments);
            let [count, Component::Token(Token::Comma), inner @ ..] = args.as_slice() else {
                return None;
            };
            let count =
                integer(count).filter(|count| *count > 0 && *count <= MAX_TRACKS as i32)? as usize;
            let mut repeated = Vec::new();
            push_tracks(inner, units, &mut repeated, true)?;
            if repeated.is_empty()
                || count
                    .saturating_mul(repeated.len())
                    .saturating_add(tracks.len())
                    > MAX_TRACKS
            {
                return None;
            }
            for _ in 0..count {
                tracks.extend_from_slice(&repeated);
            }
        } else {
            if tracks.len() >= MAX_TRACKS {
                return None;
            }
            tracks.push(track(value, units)?);
        }
    }
    Some(())
}

fn track(value: &Component, units: Units) -> Option<Track> {
    if let Component::Function { name, arguments } = value
        && name.eq_ignore_ascii_case("fit-content")
    {
        let args = non_space(arguments);
        let [value] = args.as_slice() else {
            return None;
        };
        let limit = length(value, units)?;
        return (limit.pixels >= 0.0 && limit.percent >= 0.0).then_some(Track {
            min: TrackBreadth::Auto,
            max: TrackBreadth::FitContent(limit),
        });
    }
    if let Component::Function { name, arguments } = value
        && name.eq_ignore_ascii_case("minmax")
    {
        let args = non_space(arguments);
        let [min, Component::Token(Token::Comma), max] = args.as_slice() else {
            return None;
        };
        let min = breadth(min, units)?;
        if matches!(min, TrackBreadth::Fraction(_)) {
            return None;
        }
        return Some(Track {
            min,
            max: breadth(max, units)?,
        });
    }
    let max = breadth(value, units)?;
    Some(Track {
        min: if matches!(max, TrackBreadth::Fraction(_)) {
            TrackBreadth::Auto
        } else {
            max
        },
        max,
    })
}

fn breadth(value: &Component, units: Units) -> Option<TrackBreadth> {
    if let Component::Token(Token::Dimension(number, unit)) = value
        && unit.eq_ignore_ascii_case("fr")
    {
        return (number.value.is_finite() && number.value >= 0.0)
            .then_some(TrackBreadth::Fraction(number.value));
    }
    if let Some(word) = ident(value) {
        return match word.to_ascii_lowercase().as_str() {
            "auto" => Some(TrackBreadth::Auto),
            "min-content" => Some(TrackBreadth::MinContent),
            "max-content" => Some(TrackBreadth::MaxContent),
            _ => None,
        };
    }
    length(value, units)
        .filter(|length| {
            // A calculated length-percentage can combine offsets with either
            // sign. Track sizing clamps its resolved value to zero.
            matches!(value, Component::Function { .. })
                || length.pixels >= 0.0 && length.percent >= 0.0
        })
        .map(TrackBreadth::Length)
        .or_else(|| deferred_size(value, units).map(TrackBreadth::Math))
}

fn integer(value: &Component) -> Option<i32> {
    let value = number(value)?;
    (value.fract() == 0.0 && value.abs() <= 1_000_000.0).then_some(value as i32)
}

pub(super) fn line(values: &[&Component]) -> Option<GridLine> {
    match values {
        [value] if ident(value).is_some_and(|name| name.eq_ignore_ascii_case("auto")) => {
            Some(GridLine::Auto)
        }
        [value] => integer(value)
            .filter(|count| *count != 0)
            .map(GridLine::Index)
            .or_else(|| {
                ident(value)
                    .filter(|name| {
                        !["span", "default"]
                            .iter()
                            .any(|word| name.eq_ignore_ascii_case(word))
                    })
                    .map(|name| GridLine::Named(name.to_owned()))
            }),
        [word, value] => {
            if let Some(count) = integer(value)
                && count > 0
                && ident(word).is_some_and(|name| name.eq_ignore_ascii_case("span"))
            {
                Some(GridLine::Span(count as usize))
            } else if let Some(count) = integer(word)
                && count > 0
                && ident(value).is_some_and(|name| name.eq_ignore_ascii_case("span"))
            {
                Some(GridLine::Span(count as usize))
            } else {
                let (count, name) = if let Some(count) = integer(word) {
                    (count, ident(value)?)
                } else if let Some(count) = integer(value) {
                    (count, ident(word)?)
                } else if ident(word)?.eq_ignore_ascii_case("span") {
                    return Some(GridLine::NamedSpan(1, ident(value)?.to_owned()));
                } else {
                    return None;
                };
                (count != 0 && !name.eq_ignore_ascii_case("auto"))
                    .then(|| GridLine::NamedIndex(count, name.to_owned()))
            }
        }
        [a, b, c] => {
            let values = [*a, *b, *c];
            let count = values
                .iter()
                .find_map(|value| integer(value))
                .filter(|&count| count > 0)?;
            let mut words = values.iter().filter_map(|value| ident(value));
            let first = words.next()?;
            let second = words.next()?;
            let name = if first.eq_ignore_ascii_case("span") {
                second
            } else if second.eq_ignore_ascii_case("span") {
                first
            } else {
                return None;
            };
            Some(GridLine::NamedSpan(count as usize, name.to_owned()))
        }
        _ => None,
    }
}

pub(super) fn placement(values: &[&Component]) -> Option<GridPlacement> {
    let mut parts = values.split(is_slash);
    let start = line(parts.next()?)?;
    let end = parts
        .next()
        .map_or_else(|| Some(default_end(&start)), line)?;
    parts
        .next()
        .is_none()
        .then_some(GridPlacement { start, end })
}

fn default_end(start: &GridLine) -> GridLine {
    match start {
        GridLine::Named(_) => start.clone(),
        _ => GridLine::Auto,
    }
}

pub(super) fn area(values: &[&Component]) -> Option<(GridPlacement, GridPlacement)> {
    let mut parts = values.split(is_slash);
    let row_start = line(parts.next()?)?;
    let column_start = parts
        .next()
        .map_or_else(|| Some(default_end(&row_start)), line)?;
    let row_end = parts
        .next()
        .map_or_else(|| Some(default_end(&row_start)), line)?;
    let column_end = parts
        .next()
        .map_or_else(|| Some(default_end(&column_start)), line)?;
    parts.next().is_none().then_some((
        GridPlacement {
            start: row_start,
            end: row_end,
        },
        GridPlacement {
            start: column_start,
            end: column_end,
        },
    ))
}

pub(super) fn auto_flow(values: &[&Component]) -> Option<GridAutoFlow> {
    let mut result = GridAutoFlow::default();
    let mut axis = None;
    for value in values {
        match ident(value)?.to_ascii_lowercase().as_str() {
            "row" if axis.is_none() => axis = Some(false),
            "column" if axis.is_none() => axis = Some(true),
            "dense" if !result.dense => result.dense = true,
            _ => return None,
        }
    }
    result.column = axis.unwrap_or(false);
    (!values.is_empty()).then_some(result)
}
