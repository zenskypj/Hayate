//! Conversion between HTML input values and the numeric units used by the DOM.
use super::validation::{temporal_number, valid_number};
use super::{Node, input_type};
use std::borrow::Cow;

const DAY: f64 = 86_400_000.0;
const EPOCH: i32 = 2_440_588;

pub(crate) fn numeric_value(kind: &str, text: &str) -> Option<f64> {
    match kind {
        "number" | "range" => valid_number(text),
        "date" => Some(temporal_number(kind, text)? * DAY),
        "month" => temporal_number(kind, text),
        "week" => Some((temporal_number(kind, text)? * 7.0 - 3.0) * DAY),
        "time" | "datetime-local" => Some((temporal_number(kind, text)? * 1000.0).round()),
        _ => None,
    }
}

fn clock(ms: i64) -> String {
    let mut out = format!("{:02}:{:02}", ms / 3600000, ms / 60000 % 60);
    if ms % 60000 != 0 {
        out.push_str(&format!(":{:02}", ms / 1000 % 60));
        if ms % 1000 != 0 {
            out.push_str(format!(".{:03}", ms % 1000).trim_end_matches('0'));
        }
    }
    out
}

pub(crate) fn temporal_string(kind: &str, number: f64) -> Option<String> {
    let n = number.round() as i64;
    if kind == "month" {
        let year = n.div_euclid(12) + 1970;
        return (1..=275760)
            .contains(&year)
            .then(|| format!("{year:04}-{:02}", n.rem_euclid(12) + 1));
    }
    if kind == "time" {
        return Some(clock((number as i64).rem_euclid(DAY as i64)));
    }
    let day = i32::try_from(n.div_euclid(DAY as i64))
        .ok()?
        .checked_add(EPOCH)?;
    let date = time::Date::from_julian_day(day).ok()?;
    if date.year() <= 0 {
        return None;
    }
    if kind == "week" {
        let (year, week, _) = date.to_iso_week_date();
        return Some(format!("{year:04}-W{week:02}"));
    }
    let mut out = format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        date.month() as u8,
        date.day()
    );
    if kind == "datetime-local" {
        out.push('T');
        out.push_str(&clock(n.rem_euclid(DAY as i64)));
    }
    Some(out)
}

fn range_value(node: &Node, text: &str) -> String {
    let attr = |name| node.attribute(name).and_then(valid_number);
    let min = attr("min").unwrap_or(0.);
    let max = attr("max").unwrap_or(100.).max(min);
    let value = valid_number(text)
        .unwrap_or(min * 0.5 + max * 0.5)
        .clamp(min, max);
    let step = attr("step").filter(|v| *v > 0.).unwrap_or(1.);
    let base = attr("min").or_else(|| attr("value")).unwrap_or(0.);
    if !node
        .attribute("step")
        .is_some_and(|s| s.eq_ignore_ascii_case("any"))
    {
        let units = (value - base) / step;
        let low = ((min - base) / step).ceil();
        let high = ((max - base) / step).floor();
        if units.is_finite() && low <= high {
            let nearest = (units + 0.5).floor().clamp(low, high);
            let snapped = base + nearest * step;
            if snapped.is_finite() {
                // Drop floating point noise from decimal steps such as 0.1.
                return format!("{:.14e}", snapped)
                    .parse::<f64>()
                    .unwrap_or(snapped)
                    .clamp(min, max)
                    .to_string();
            }
        }
    }
    value.to_string()
}

pub(super) fn sanitize<'a>(node: &Node, value: &'a str) -> Cow<'a, str> {
    let kind = input_type(node.attribute("type"));
    match kind {
        "text" | "search" | "tel" | "password" | "url" | "email" => {
            let stripped = if value.contains(['\r', '\n']) {
                Cow::Owned(value.replace(['\r', '\n'], ""))
            } else {
                Cow::Borrowed(value)
            };
            if kind == "email" && node.attribute("multiple").is_some() {
                return Cow::Owned(
                    stripped
                        .split(',')
                        .map(str::trim_ascii)
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            if matches!(kind, "url" | "email") && stripped.trim_ascii().len() != stripped.len() {
                return Cow::Owned(stripped.trim_ascii().to_owned());
            }
            stripped
        }
        "color" => {
            if value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                Cow::Owned(value.to_ascii_lowercase())
            } else {
                Cow::Borrowed("#000000")
            }
        }
        "range" => Cow::Owned(range_value(node, value)),
        "number" | "date" | "month" | "week" | "time" | "datetime-local" => {
            if numeric_value(kind, value).is_none() {
                return Cow::Borrowed("");
            }
            if kind == "datetime-local"
                && let Some((date, time)) = value.split_once(['T', ' '])
            {
                let ms = numeric_value("time", time).unwrap() as i64;
                return Cow::Owned(format!("{date}T{}", clock(ms)));
            }
            Cow::Borrowed(value)
        }
        _ => Cow::Borrowed(value),
    }
}

// Work in the same units as valueAsNumber. A value between two steps
// consumes the first step by aligning in the requested direction.
pub(crate) fn stepped_value(node: &Node, current: &str, delta: f64) -> Result<Option<f64>, ()> {
    let kind = input_type(node.attribute("type"));
    let scale = match kind {
        "number" | "range" | "month" => 1.,
        "time" | "datetime-local" => 1000.,
        "date" => DAY,
        "week" => 7. * DAY,
        _ => return Err(()),
    };
    let raw = node.attribute("step");
    if raw.is_some_and(|s| s.eq_ignore_ascii_case("any")) {
        return Err(());
    }
    let default = if scale == 1000. { 60. } else { 1. };
    let step = raw
        .and_then(valid_number)
        .filter(|s| *s > 0.)
        .unwrap_or(default)
        * scale;
    let attr = |name| node.attribute(name).and_then(|s| numeric_value(kind, s));
    let base = attr("min")
        .or_else(|| attr("value"))
        .unwrap_or(if kind == "week" { -3. * DAY } else { 0. });
    let min = attr("min").unwrap_or(match kind {
        "time" | "range" => 0.,
        _ => f64::NEG_INFINITY,
    });
    let max = attr("max").unwrap_or(match kind {
        "time" => DAY - 1.,
        "range" => 100.,
        _ => f64::INFINITY,
    });
    if min > max || !step.is_finite() {
        return Ok(None);
    }
    let previous = numeric_value(kind, current);
    let value = previous.unwrap_or(0.);
    let units = (value - base) / step;
    let aligned = |x: f64| {
        if (x - x.round()).abs() < 1e-9 {
            x.round()
        } else {
            x
        }
    };
    let first = aligned((min - base) / step).ceil();
    let last = aligned((max - base) / step).floor();
    if first > last {
        return Ok(None);
    }
    if delta == 0. && (min..=max).contains(&value) {
        return Ok(Some(value));
    }
    let count = if delta > 0. {
        aligned(units).floor() + delta
    } else if delta < 0. {
        aligned(units).ceil() + delta
    } else {
        units
    };
    let result = base + count.clamp(first, last) * step;
    // Alignment consumes one step. Reject movement against the requested
    // direction only when there are still steps left after alignment.
    let remaining = if delta != 0. && aligned(units).fract() != 0. {
        delta - delta.signum()
    } else {
        delta
    };
    if !result.is_finite()
        || previous.is_some()
            && ((remaining > 0. && result < value) || (remaining < 0. && result > value))
    {
        return Ok(None);
    }
    Ok(Some(format!("{result:.14e}").parse().unwrap_or(result)))
}
