use super::*;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Validity {
    pub value_missing: bool,
    pub type_mismatch: bool,
    pub pattern_mismatch: bool,
    pub too_long: bool,
    pub too_short: bool,
    pub range_underflow: bool,
    pub range_overflow: bool,
    pub step_mismatch: bool,
    pub bad_input: bool,
    pub custom_error: bool,
}

impl Validity {
    pub(crate) fn valid(self) -> bool {
        !self.value_missing
            && !self.type_mismatch
            && !self.pattern_mismatch
            && !self.too_long
            && !self.too_short
            && !self.range_underflow
            && !self.range_overflow
            && !self.step_mismatch
            && !self.bad_input
            && !self.custom_error
    }
    pub(crate) fn flags(self) -> [(&'static str, bool); 11] {
        [
            ("valueMissing", self.value_missing),
            ("typeMismatch", self.type_mismatch),
            ("patternMismatch", self.pattern_mismatch),
            ("tooLong", self.too_long),
            ("tooShort", self.too_short),
            ("rangeUnderflow", self.range_underflow),
            ("rangeOverflow", self.range_overflow),
            ("stepMismatch", self.step_mismatch),
            ("badInput", self.bad_input),
            ("customError", self.custom_error),
            ("valid", self.valid()),
        ]
    }
}

pub(crate) fn will_validate(doc: &Document, id: NodeId) -> bool {
    let node = doc.node(id);
    if disabled(doc, id) || ancestors(doc, id).any(|id| is_html(doc.node(id), "datalist")) {
        return false;
    }
    if node.platform.as_ref().is_some_and(|s| s.form_associated) {
        return node.attribute("readonly").is_none();
    }
    if is_html(node, "select") {
        return true;
    }
    if is_html(node, "textarea") {
        return node.attribute("readonly").is_none();
    }
    if is_html(node, "button") {
        return is_submitter(doc, id);
    }
    if !is_html(node, "input") {
        return false;
    }
    let kind = input_type(node.attribute("type"));
    if matches!(kind, "hidden" | "reset" | "button") {
        return false;
    }
    if node.attribute("readonly").is_some()
        && !matches!(
            kind,
            "checkbox" | "radio" | "file" | "range" | "color" | "submit" | "image"
        )
    {
        return false;
    }
    true
}

fn compile_form_pattern(source: &str) -> Option<fancy_regex::Regex> {
    if source.len() > 8192 {
        return None;
    }
    let mut translated = String::with_capacity(source.len());
    let mut characters = source.chars();
    while let Some(ch) = characters.next() {
        if ch != '\\' {
            translated.push(ch);
            continue;
        }
        match characters.next()? {
            'd' => translated.push_str("[0-9]"),
            'D' => translated.push_str("[^0-9]"),
            'w' => translated.push_str("[a-zA-Z0-9_]"),
            'W' => translated.push_str("[^a-zA-Z0-9_]"),
            escaped => {
                translated.push('\\');
                translated.push(escaped);
            }
        }
    }
    fancy_regex::RegexBuilder::new(&format!(r"\A(?:{translated})\z"))
        .delegate_size_limit(8 * 1024 * 1024)
        .backtrack_limit(10_000)
        .build()
        .ok()
}

pub(super) fn temporal_number(kind: &str, value: &str) -> Option<f64> {
    fn digits(value: &str, width: std::ops::RangeInclusive<usize>) -> Option<u32> {
        (width.contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| value.parse().ok())
            .flatten()
    }

    fn month(value: &str) -> Option<(i32, time::Month)> {
        let (year, month) = value.split_once('-')?;
        let year = i32::try_from(digits(year, 4..=10)?)
            .ok()
            .filter(|year| *year > 0)?;
        let month = time::Month::try_from(digits(month, 2..=2)? as u8).ok()?;
        Some((year, month))
    }

    fn date(value: &str) -> Option<time::Date> {
        let (prefix, day) = value.rsplit_once('-')?;
        let (year, month) = month(prefix)?;
        time::Date::from_calendar_date(year, month, digits(day, 2..=2)? as u8).ok()
    }

    fn seconds(value: &str) -> Option<f64> {
        let (hour, rest) = value.split_once(':')?;
        let hour = digits(hour, 2..=2)?;
        let (minute, second) = match rest.split_once(':') {
            Some((minute, seconds)) => {
                let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
                let whole = digits(whole, 2..=2)?;
                if whole >= 60 || (fraction.is_empty() && seconds.contains('.')) {
                    return None;
                }
                let fraction = if fraction.is_empty() {
                    0.0
                } else {
                    f64::from(digits(fraction, 1..=3)?) / 10f64.powi(fraction.len() as i32)
                };
                (minute, f64::from(whole) + fraction)
            }
            None => (rest, 0.0),
        };
        let minute = digits(minute, 2..=2)?;
        (hour < 24 && minute < 60).then(|| f64::from(hour * 3600 + minute * 60) + second)
    }

    const EPOCH: i32 = 2_440_588;
    match kind {
        "date" => Some(f64::from(date(value)?.to_julian_day() - EPOCH)),
        "month" => {
            let (year, month) = month(value)?;
            Some(f64::from(year - 1970) * 12.0 + f64::from(u8::from(month) - 1))
        }
        "week" => {
            let (year, week) = value.split_once("-W")?;
            let year = i32::try_from(digits(year, 4..=10)?)
                .ok()
                .filter(|year| *year > 0)?;
            let monday = time::Date::from_iso_week_date(
                year,
                digits(week, 2..=2)? as u8,
                time::Weekday::Monday,
            )
            .ok()?;
            Some(f64::from(
                (monday.to_julian_day() - (EPOCH - 3)).div_euclid(7),
            ))
        }
        "time" => seconds(value),
        "datetime-local" => {
            let (day, clock) = value.split_once(['T', ' '])?;
            Some(f64::from(date(day)?.to_julian_day() - EPOCH) * 86_400.0 + seconds(clock)?)
        }
        _ => None,
    }
}

pub(super) fn valid_number(value: &str) -> Option<f64> {
    if value.starts_with('+') || value.split(['e', 'E']).next()?.ends_with('.') {
        return None;
    }
    value.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn valid_range(node: &crate::html::Node, kind: &str, value: &str, state: &mut Validity) {
    let parse = |value: &str| {
        if kind == "number" {
            valid_number(value)
        } else {
            temporal_number(kind, value)
        }
    };
    let Some(number) = parse(value) else {
        state.bad_input = true;
        return;
    };
    let minimum = node.attribute("min").and_then(parse);
    let maximum = node.attribute("max").and_then(parse);
    state.range_underflow = minimum.is_some_and(|min| number < min);
    state.range_overflow = maximum.is_some_and(|max| number > max);
    if kind == "time"
        && minimum.zip(maximum).is_some_and(|(min, max)| min > max)
        && !(state.range_underflow && state.range_overflow)
    {
        state.range_underflow = false;
        state.range_overflow = false;
    }
    if node
        .attribute("step")
        .is_some_and(|step| step.eq_ignore_ascii_case("any"))
    {
        return;
    }
    let step = node
        .attribute("step")
        .and_then(valid_number)
        .filter(|step| *step > 0.0)
        .unwrap_or(if matches!(kind, "time" | "datetime-local") {
            60.0
        } else {
            1.0
        });
    let base = minimum
        .or_else(|| node.attribute("value").and_then(parse))
        .unwrap_or(0.0);
    let units = (number - base) / step;
    let tolerance = (units.abs() * f64::EPSILON * 8.0).clamp(1e-7, 0.01);
    state.step_mismatch = units.is_finite() && (units - units.round()).abs() > tolerance;
}

impl FormState {
    pub(crate) fn in_range(&self, doc: &Document, id: NodeId) -> Option<bool> {
        let node = doc.node(id);
        if !is_html(node, "input") || !will_validate(doc, id) {
            return None;
        }
        let kind = input_type(node.attribute("type"));
        if kind == "range" {
            return Some(true);
        }
        let bounded = ["min", "max"].iter().any(|name| {
            node.attribute(name).is_some_and(|text| {
                if kind == "number" {
                    valid_number(text).is_some()
                } else {
                    temporal_number(kind, text).is_some()
                }
            })
        });
        bounded.then(|| {
            let state = self.validity(doc, id);
            !state.range_underflow && !state.range_overflow
        })
    }

    pub(crate) fn validity(&self, doc: &Document, id: NodeId) -> Validity {
        let node = doc.node(id);
        let mut state = Validity {
            custom_error: self
                .custom_validity
                .get(&id)
                .is_some_and(|value| !value.is_empty()),
            ..Validity::default()
        };
        if let Some(s) = node.platform.as_ref().filter(|s| s.form_associated) {
            state.custom_error = !s.validity.is_empty();
            return state;
        }
        let required = node.attribute("required").is_some();
        if is_html(node, "select") {
            let options = select_options(doc, id);
            let selected = self.selection(doc, id, &options);
            let placeholder =
                is_dropdown(node)
                    .then(|| options.first())
                    .flatten()
                    .filter(|&&option| {
                        doc.node(option).parent == Some(id) && option_value(doc, option).is_empty()
                    });
            state.value_missing = required
                && (selected.is_empty() || selected.len() == 1 && placeholder == selected.first());
            return state;
        }
        let kind = if is_html(node, "textarea") {
            "textarea"
        } else if is_html(node, "input") {
            input_type(node.attribute("type"))
        } else {
            return state;
        };
        let value = self.value(doc, id);
        state.value_missing = match kind {
            "checkbox" => required && !self.checked(doc, id),
            "radio" => {
                let (required, checked) = self.radio_state(doc, id);
                required && !checked
            }
            "file" => required && self.files(id).is_empty(),
            "hidden" | "range" | "color" | "submit" | "reset" | "button" | "image" => false,
            _ => required && value.is_empty(),
        };
        if value.is_empty() {
            return state;
        }
        let textual = matches!(
            kind,
            "text" | "search" | "tel" | "url" | "email" | "password" | "textarea"
        );
        if textual && self.user_edited.contains(&id) {
            let length = value.encode_utf16().count();
            let limit = |name| {
                node.attribute(name)
                    .and_then(|raw| raw.parse::<usize>().ok())
            };
            state.too_short = limit("minlength").is_some_and(|limit| length < limit);
            state.too_long = limit("maxlength").is_some_and(|limit| length > limit);
        }
        let multiple_email = kind == "email" && node.attribute("multiple").is_some();
        if kind == "email" {
            let email = |value: &str| {
                let Some((local, host)) = value.rsplit_once('@') else {
                    return false;
                };
                !local.is_empty()
                    && local.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&byte)
                    })
                    && host.split('.').all(|part| {
                        !part.is_empty()
                            && part.len() <= 63
                            && part.as_bytes()[0].is_ascii_alphanumeric()
                            && part.as_bytes()[part.len() - 1].is_ascii_alphanumeric()
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                    })
            };
            state.type_mismatch = if multiple_email {
                value
                    .split(',')
                    .any(|value| !email(value.trim_matches(|c: char| c.is_ascii_whitespace())))
            } else {
                !email(&value)
            };
        }
        if kind == "url" {
            state.type_mismatch = url::Url::parse(&value).is_err();
        }
        if textual
            && kind != "textarea"
            && let Some(pattern) = node.attribute("pattern")
        {
            // Invalid patterns do not apply a constraint. Bound both source and
            // backtracking so an untrusted form cannot monopolize the UI.
            if let Some(pattern) = compile_form_pattern(pattern) {
                let matches = |text: &str| pattern.is_match(text).unwrap_or(true);
                state.pattern_mismatch = if multiple_email {
                    value.split(',').any(|value| {
                        !matches(value.trim_matches(|c: char| c.is_ascii_whitespace()))
                    })
                } else {
                    !matches(&value)
                };
            }
        }
        if matches!(
            kind,
            "number" | "date" | "month" | "week" | "time" | "datetime-local"
        ) {
            valid_range(node, kind, &value, &mut state);
        }
        state
    }

    pub(crate) fn validation_message(&self, doc: &Document, id: NodeId) -> String {
        if !will_validate(doc, id) {
            return String::new();
        }
        if let Some(state) = doc.node(id).platform.as_ref().filter(|s| s.form_associated) {
            return state.message.clone();
        }
        let state = self.validity(doc, id);
        if state.custom_error {
            return self.custom_validity[&id].clone();
        }
        let message = if state.value_missing {
            crate::ui!(
                "この項目を入力または選択してください。",
                "Fill in this field or select an option."
            )
        } else if state.type_mismatch {
            crate::ui!(
                "指定された形式で入力してください。",
                "Use the requested format."
            )
        } else if state.pattern_mismatch {
            crate::ui!(
                "要求された形式に一致させてください。",
                "Match the requested pattern."
            )
        } else if state.too_short {
            crate::ui!("入力が短すぎます。", "Input too short.")
        } else if state.too_long {
            crate::ui!("入力が長すぎます。", "Input too long.")
        } else if state.range_underflow {
            crate::ui!(
                "最小値以上の値を入力してください。",
                "Enter a value at or above the minimum."
            )
        } else if state.range_overflow {
            crate::ui!(
                "最大値以下の値を入力してください。",
                "Enter a value at or below the maximum."
            )
        } else if state.step_mismatch {
            crate::ui!(
                "指定された刻みに合う値を入力してください。",
                "Enter a value that matches the required step."
            )
        } else if state.bad_input {
            crate::ui!(
                "指定された形式で入力してください。",
                "Use the requested format."
            )
        } else {
            ""
        };
        message.into()
    }

    pub(crate) fn invalid_controls(&self, doc: &Document, form: NodeId) -> Vec<NodeId> {
        doc.walk(super::tree_root(doc, form))
            .filter_map(|(id, _)| {
                (owner(doc, id) == Some(form)
                    && will_validate(doc, id)
                    && !self.validity(doc, id).valid())
                .then_some(id)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_groups_ranges_and_dirty_lengths_follow_control_state() {
        let doc = crate::html::parse(
            "<form id=f><input id=t required minlength=3><input id=n type=number min=2 max=8 step=2><input id=a type=radio name=r required><input id=b type=radio name=r><input id=d required disabled><select id=s required><option value=''>Pick</option><option value=x>X</select></form>",
        );
        let id = |name| doc.element_by_id(name).unwrap();
        let mut forms = FormState::default();
        assert!(forms.validity(&doc, id("t")).value_missing);
        assert!(!will_validate(&doc, id("d")));
        forms.set_value(&doc, id("t"), "a".into());
        assert!(forms.validity(&doc, id("t")).valid());
        forms.user_edited.insert(id("t"));
        assert!(forms.validity(&doc, id("t")).too_short);
        assert!(forms.validity(&doc, id("b")).value_missing);
        forms.set_checked(&doc, id("b"), true);
        assert!(!forms.validity(&doc, id("a")).value_missing);
        forms.set_value(&doc, id("n"), "3".into());
        assert!(forms.validity(&doc, id("n")).step_mismatch);
        forms.set_value(&doc, id("n"), "10".into());
        assert!(forms.validity(&doc, id("n")).range_overflow);
        assert!(forms.validity(&doc, id("s")).value_missing);
    }
}
