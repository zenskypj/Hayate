//! Expand grid and grid-template into their actual cascade longhands.
//! Track lists retain the original functions until their lengths resolve.
use super::{Component, Token, ident, is_slash, non_space};
use crate::css::{serialize_components, syntax};

fn keyword(v: &Component, word: &str) -> bool {
    ident(v).is_some_and(|s| s.eq_ignore_ascii_case(word))
}
fn names(v: &Component) -> bool {
    matches!(v, Component::Block { open: '[', .. })
}
fn area(v: &Component) -> bool {
    matches!(v, Component::Token(Token::String(_)))
}
fn repeat(v: &Component) -> bool {
    matches!(v,Component::Function{name,..} if name.eq_ignore_ascii_case("repeat"))
}

fn append(out: &mut Vec<Component>, value: Component) {
    if !out.is_empty() {
        out.push(Component::Token(Token::Whitespace))
    }
    out.push(value);
}
fn tokens(values: &[&Component]) -> Vec<Component> {
    let mut out = Vec::new();
    for value in values {
        append(&mut out, (*value).clone())
    }
    out
}

pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let mut parts = vec![syntax::group("none"); 3];
    if name == "grid" {
        parts.extend(["row", "auto", "auto"].map(syntax::group))
    }
    let values = non_space(input);
    if let [v] = values.as_slice()
        && let Some(s) = ident(v)
    {
        if s.eq_ignore_ascii_case("none") {
            return Some(parts);
        }
        if matches!(
            s.to_ascii_lowercase().as_str(),
            "initial" | "inherit" | "unset" | "revert" | "revert-layer"
        ) {
            return Some(vec![input.to_vec(); parts.len()]);
        }
    }
    if values.iter().any(|v| {
        ["initial", "inherit", "unset", "revert", "revert-layer"]
            .iter()
            .any(|k| keyword(v, k))
    }) {
        return None;
    }
    let mut groups = values.split(is_slash);
    let rows = groups.next()?;
    let columns = groups.next();
    if groups.next().is_some() || rows.is_empty() || columns.is_some_and(|g| g.is_empty()) {
        return None;
    }
    if name == "grid"
        && let Some(cols) = columns
    {
        for (axis, group, opposite) in [(0, rows, cols), (1, cols, rows)] {
            if !group.iter().any(|v| keyword(v, "auto-flow")) {
                continue;
            }
            let mut iter = group.iter().copied().peekable();
            let dense = iter.next_if(|v| keyword(v, "dense")).is_some();
            iter.next_if(|v| keyword(v, "auto-flow"))?;
            let dense = dense || iter.next_if(|v| keyword(v, "dense")).is_some();
            let direction = if axis == 1 { "column" } else { "row" };
            parts[3] = syntax::group(&format!("{direction}{}", if dense { " dense" } else { "" }));
            let auto = iter.collect::<Vec<_>>();
            if !auto.is_empty() {
                parts[4 + axis] = tokens(&auto)
            }
            parts[1 - axis] = tokens(opposite);
            return Some(parts);
        }
    }
    if !rows.iter().any(|v| area(v)) {
        parts[0] = tokens(rows);
        parts[1] = tokens(columns?);
        return Some(parts);
    }
    if let Some(cols) = columns {
        if cols
            .iter()
            .any(|v| repeat(v) || keyword(v, "none") || keyword(v, "subgrid"))
        {
            return None;
        }
        parts[1] = tokens(cols);
    }
    let mut tracks = Vec::new();
    let mut areas = Vec::new();
    let mut it = rows.iter().copied().peekable();
    while it.peek().is_some() {
        let mut labels = Vec::new();
        let mut count = 0;
        while let Some(Component::Block { values, .. }) = it.next_if(|v| names(v)) {
            if !labels.is_empty() && !non_space(values).is_empty() {
                labels.push(Component::Token(Token::Whitespace))
            }
            labels.extend(tokens(&non_space(values)));
            count += 1;
        }
        // Only an internal boundary may have an end and a start name list.
        if count > 2 || count == 2 && (tracks.is_empty() || it.peek().is_none()) {
            return None;
        }
        if !labels.is_empty() {
            append(
                &mut tracks,
                Component::Block {
                    open: '[',
                    values: labels,
                },
            )
        }
        let Some(v) = it.next() else { break };
        if !area(v) {
            return None;
        }
        append(&mut areas, v.clone());
        let track = if let Some(v) = it.next_if(|v| !area(v) && !names(v)) {
            if repeat(v) || keyword(v, "none") || keyword(v, "subgrid") {
                return None;
            }
            v.clone()
        } else {
            Component::Token(Token::Ident("auto".into()))
        };
        append(&mut tracks, track);
    }
    parts[0] = tracks;
    parts[2] = areas;
    Some(parts)
}

pub(in crate::css) fn compose(values: &[String]) -> Option<String> {
    let [rows, cols, areas, auto @ ..] = values else {
        return None;
    };
    if let [flow, auto_rows, auto_cols] = auto
        && (flow != "row" || auto_rows != "auto" || auto_cols != "auto")
    {
        let column = flow.starts_with("column");
        let (implicit, explicit, track, other) = if column {
            (cols, rows, auto_cols, auto_rows)
        } else {
            (rows, cols, auto_rows, auto_cols)
        };
        if implicit != "none" || other != "auto" || areas != "none" {
            return None;
        }
        let mut out = "auto-flow".to_owned();
        if flow.ends_with("dense") {
            out.push_str(" dense")
        }
        if track != "auto" {
            out.push(' ');
            out.push_str(track)
        }
        return Some(if column {
            format!("{explicit} / {out}")
        } else {
            format!("{out} / {explicit}")
        });
    }
    if areas == "none" {
        return Some(if rows == "none" && cols == "none" {
            "none".into()
        } else {
            format!("{rows} / {cols}")
        });
    }
    if syntax::group(cols).iter().any(repeat) || rows == "none" || rows == "subgrid" {
        return None;
    }
    let mut result = Vec::new();
    let strings = syntax::group(areas);
    let mut strings = non_space(&strings).into_iter();
    for v in non_space(&syntax::group(rows)) {
        if repeat(v) {
            return None;
        }
        if !names(v) {
            result.push(serialize_components(std::slice::from_ref(strings.next()?)))
        }
        if !keyword(v, "auto") {
            result.push(serialize_components(std::slice::from_ref(v)))
        }
    }
    if strings.next().is_some() {
        return None;
    }
    if cols != "none" {
        result.push(format!("/ {cols}"))
    }
    Some(result.join(" "))
}
