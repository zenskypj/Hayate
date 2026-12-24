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

#[path = "grid_template.rs"]
pub(in crate::css) mod template;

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
        || all.iter().enumerate().any(|(index, track)| {
            // Intrinsic sizes are allowed inside the automatic repetition only.
            if (start..start + tracks.len()).contains(&index)
                && !matches!(track.max, TrackBreadth::Fraction(_))
            {
                return false;
            }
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
    let mut after_names = false;
    for value in values {
        if let Component::Block { open: '[', values } = value {
            if after_names
                || non_space(values).iter().any(|v| {
                    ident(v).is_none_or(|s| {
                        matches!(
                            s.to_ascii_lowercase().as_str(),
                            "auto"
                                | "span"
                                | "default"
                                | "initial"
                                | "inherit"
                                | "unset"
                                | "revert"
                                | "revert-layer"
                        )
                    })
                })
            {
                return None;
            }
            after_names = true;
            continue;
        }
        after_names = false;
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
        let limit = super::non_negative_length(value, units)?;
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

fn line(values: &[&Component]) -> Option<GridLine> {
    resolve_line(values, super::validation_units())
}
pub(super) fn resolve_line(values: &[&Component], units: Units) -> Option<GridLine> {
    if matches!(values, [v] if ident(v).is_some_and(|s| s.eq_ignore_ascii_case("auto"))) {
        return Some(GridLine::Auto);
    }
    // span is combined with the entire integer/name pair, never inserted between them.
    if values.len() == 3 && ident(values[1]).is_some_and(|s| s.eq_ignore_ascii_case("span")) {
        return None;
    }
    let mut span = false;
    let mut name = None;
    let mut count = None;
    let mut calculated = false;
    for value in values {
        if let Some(word) = ident(value) {
            match word.to_ascii_lowercase().as_str() {
                "span" if !span => span = true,
                "auto" | "default" | "span" | "initial" | "inherit" | "unset" | "revert"
                | "revert-layer" => return None,
                _ if name.is_none() => name = Some(word.to_owned()),
                _ => return None,
            }
        } else {
            if count.is_some() || matches!(value, Component::Token(Token::Number(n)) if !n.integer)
            {
                return None;
            }
            calculated = matches!(value, Component::Function { .. });
            let super::Numeric::Scalar(n) = super::numeric(value, units)? else {
                return None;
            };
            if !n.is_finite() {
                return None;
            }
            count = Some((n + 0.5).floor().clamp(-1_000_000., 1_000_000.) as i32);
        }
    }
    if span && calculated {
        count = count.map(|n| n.max(1));
    }
    match (span, count, name) {
        (_, Some(0), _) => None,
        (true, Some(n), _) if n < 0 => None,
        (true, Some(n), None) => Some(GridLine::Span(n as usize)),
        (true, n, Some(name)) => Some(GridLine::NamedSpan(n.unwrap_or(1) as usize, name)),
        (false, Some(n), Some(name)) => Some(GridLine::NamedIndex(n, name)),
        (false, None, Some(name)) => Some(GridLine::Named(name)),
        (false, Some(n), None) => Some(GridLine::Index(n)),
        _ => None,
    }
}

impl GridLine {
    pub(super) fn css(&self) -> String {
        let escaped = |name: &str| {
            let mut out = String::new();
            super::serialized::identifier(name, &mut out);
            out
        };
        match self {
            Self::Auto => "auto".into(),
            Self::Index(n) => n.to_string(),
            Self::Span(n) => format!("span {n}"),
            Self::Named(s) => escaped(s),
            Self::NamedIndex(n, s) => format!("{n} {}", escaped(s)),
            Self::NamedSpan(1, s) => format!("span {}", escaped(s)),
            Self::NamedSpan(n, s) => format!("span {n} {}", escaped(s)),
        }
    }
}

impl GridAreas {
    pub(super) fn css(&self) -> String {
        if self.rows == 0 {
            return "none".into();
        }
        let mut cells = vec![vec!["."; self.columns]; self.rows];
        for (name, area) in &self.names {
            for row in &mut cells[area.rows.0..area.rows.1] {
                row[area.columns.0..area.columns.1].fill(name);
            }
        }
        cells
            .iter()
            .map(|row| format!("\"{}\"", row.join(" ")))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub(in crate::css) fn specified(name: &str, input: &[Component]) -> Option<String> {
    let values = non_space(input);
    match name {
        "grid-template-columns" | "grid-template-rows" | "grid-auto-columns" | "grid-auto-rows" => {
            Some(tracks_css(input, None))
        }
        "grid-auto-flow" => Some(super::serialized::grid_auto_flow(&auto_flow(&values)?)),
        "grid-template-areas" => Some(areas(&values)?.css()),
        "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" => {
            if let Some(f) = values
                .iter()
                .find(|v| matches!(v, Component::Function { .. }))
            {
                let span = values
                    .iter()
                    .any(|v| ident(v).is_some_and(|s| s.eq_ignore_ascii_case("span")));
                let mut text = if span {
                    String::from("span ")
                } else {
                    String::new()
                };
                text.push_str(&super::math_serialization::math(f));
                for v in values
                    .iter()
                    .filter(|v| ident(v).is_some_and(|s| !s.eq_ignore_ascii_case("span")))
                {
                    text.push(' ');
                    super::serialized::identifier(ident(v)?, &mut text);
                }
                Some(text)
            } else {
                Some(line(&values)?.css())
            }
        }
        _ => None,
    }
}

// An omitted end line copies only a bare custom identifier. For grid-area
// the column end defaults to the column start, not the row end.
pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let len = if name == "grid-area" { 4 } else { 2 };
    let values = non_space(input);
    if matches!(values.as_slice(), [v] if ident(v).is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "initial"|"inherit"|"unset"|"revert"|"revert-layer")))
    {
        return Some(vec![input.to_vec(); len]);
    }
    let mut parts: Vec<_> = input
        .split(|c| matches!(c, Component::Token(Token::Delim('/'))))
        .map(|part| part.to_vec())
        .collect();
    while parts.len() < len {
        let source = &parts[usize::from(parts.len() == 3)];
        parts.push(
            if matches!(line(&non_space(source)), Some(GridLine::Named(_))) {
                source.clone()
            } else {
                vec![Component::Token(Token::Ident("auto".into()))]
            },
        );
    }
    Some(parts)
}

pub(in crate::css) fn compose(values: &[String]) -> String {
    let mut len = values.len();
    while len > 1 {
        let source = &values[usize::from(len == 4)];
        let tokens = crate::css::syntax::group(source);
        let default = if matches!(line(&non_space(&tokens)), Some(GridLine::Named(_))) {
            source.as_str()
        } else {
            "auto"
        };
        if values[len - 1] != default {
            break;
        }
        len -= 1;
    }
    values[..len].join(" / ")
}

pub(super) fn auto_tracks(values: &[&Component], units: Units) -> Option<Vec<Track>> {
    if values.is_empty() || values.len() > MAX_TRACKS {
        return None;
    }
    values.iter().map(|v| track(v, units)).collect()
}

pub(super) fn placement(values: &[&Component], units: Units) -> Option<GridPlacement> {
    let line = |v: &[&Component]| resolve_line(v, units);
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

pub(super) fn area(values: &[&Component], units: Units) -> Option<(GridPlacement, GridPlacement)> {
    let line = |v: &[&Component]| resolve_line(v, units);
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

// Preserve percentage zeroes and explicit minmax() pairs. Layout tracks alone
// cannot distinguish these from zero pixels or an equivalent single breadth.
pub(super) fn tracks_css(input: &[Component], units: Option<Units>) -> String {
    use super::math_serialization::{number, raw};
    let mut parts = Vec::new();
    for v in non_space(input) {
        let value = match v {
            Component::Block { open: '[', values } if non_space(values).is_empty() => continue,
            Component::Function { name, arguments }
                if name.eq_ignore_ascii_case("repeat")
                    || name.eq_ignore_ascii_case("minmax")
                    || name.eq_ignore_ascii_case("fit-content") =>
            {
                let args = arguments
                    .split(|v| matches!(v, Component::Token(Token::Comma)))
                    .enumerate()
                    .map(|(i, arg)| {
                        if i == 0 && name.eq_ignore_ascii_case("repeat") {
                            super::serialized::serialize_components(arg)
                                .trim()
                                .to_owned()
                        } else {
                            tracks_css(arg, units)
                        }
                    })
                    .collect::<Vec<_>>();
                format!("{}({})", name.to_ascii_lowercase(), args.join(", "))
            }
            Component::Token(Token::Percentage(n)) => format!("{}%", number(n.value)),
            Component::Token(Token::Number(n)) if n.value == 0. => "0px".to_owned(),
            Component::Token(Token::Ident(s)) => s.to_ascii_lowercase(),
            _ => units
                .and_then(|u| super::non_negative_length(v, u))
                .map(super::serialized::length)
                .unwrap_or_else(|| raw(v)),
        };
        parts.push(value);
    }
    parts.join(" ")
}
