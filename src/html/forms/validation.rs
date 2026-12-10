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

impl FormState {
    pub(crate) fn validity(&self, doc: &Document, id: NodeId) -> Validity {
        let node = doc.node(id);
        let mut state = Validity {
            custom_error: self
                .custom_validity
                .get(&id)
                .is_some_and(|value| !value.is_empty()),
            ..Validity::default()
        };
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
                let name = node.attribute("name").filter(|name| !name.is_empty());
                let root = ancestors(doc, id).last().unwrap_or(id);
                let group = doc.walk(root).filter(|(other, node)| {
                    input(node) == Some(Input::Radio)
                        && owner(doc, *other) == owner(doc, id)
                        && if let Some(name) = name {
                            node.attribute("name") == Some(name)
                        } else {
                            *other == id
                        }
                });
                let (mut required, mut checked) = (false, false);
                for (other, node) in group {
                    required |= node.attribute("required").is_some();
                    checked |= self.checked(doc, other);
                }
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
        if kind == "number" {
            let number = value.parse::<f64>().ok().filter(|value| value.is_finite());
            state.bad_input = number.is_none();
            if let Some(number) = number {
                let numeric = |name| {
                    node.attribute(name)
                        .and_then(|v| v.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                };
                let minimum = numeric("min");
                state.range_underflow = minimum.is_some_and(|minimum| number < minimum);
                state.range_overflow = numeric("max").is_some_and(|maximum| number > maximum);
                if node.attribute("step") != Some("any") {
                    let step = numeric("step").filter(|step| *step > 0.0).unwrap_or(1.0);
                    let base = minimum.or_else(|| numeric("value")).unwrap_or(0.0);
                    let units = (number - base) / step;
                    state.step_mismatch =
                        (units - units.round()).abs() > 1e-7 * units.abs().max(1.0);
                }
            }
        }
        state
    }

    pub(crate) fn validation_message(&self, doc: &Document, id: NodeId) -> String {
        if !will_validate(doc, id) {
            return String::new();
        }
        let state = self.validity(doc, id);
        if state.custom_error {
            return self.custom_validity[&id].clone();
        }
        let message = if state.value_missing {
            "この項目を入力または選択してください。"
        } else if state.type_mismatch {
            "指定された形式で入力してください。"
        } else if state.pattern_mismatch {
            "要求された形式に一致させてください。"
        } else if state.too_short {
            "入力が短すぎます。"
        } else if state.too_long {
            "入力が長すぎます。"
        } else if state.range_underflow {
            "最小値以上の値を入力してください。"
        } else if state.range_overflow {
            "最大値以下の値を入力してください。"
        } else if state.step_mismatch {
            "指定された刻みに合う値を入力してください。"
        } else if state.bad_input {
            "数値を入力してください。"
        } else {
            ""
        };
        message.into()
    }

    pub(crate) fn invalid_controls(&self, doc: &Document, form: NodeId) -> Vec<NodeId> {
        doc.walk(Document::ROOT)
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
