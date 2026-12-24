use crate::{
    css::{ComputedStyle, Display, ListStyleType},
    html::{NodeId, forms},
};

use super::{Engine, TextMeasurer};

impl<M: TextMeasurer> Engine<'_, M> {
    pub(super) fn marker_text(&mut self, id: NodeId, style: &ComputedStyle) -> Option<String> {
        if style.display != Display::ListItem || !style.visible {
            return None;
        }
        if let Some(marker) = self.marker_styles.get(&id) {
            if marker.display == Display::None || !marker.visible {
                return None;
            }
            if let Some(content) = marker.content.as_ref() {
                return (!content.is_empty()).then(|| content.clone());
            }
        }
        let kind = style.list_style_type;
        match kind {
            ListStyleType::None => None,
            ListStyleType::Disc => Some("•".into()),
            ListStyleType::Circle => Some("◦".into()),
            ListStyleType::Square => Some("▪".into()),
            ListStyleType::DisclosureOpen => Some("▾".into()),
            ListStyleType::DisclosureClosed => Some("▸".into()),
            _ => {
                let n = self.list_number(id);
                Some(style.custom_marker(n).unwrap_or_else(|| ordinal(kind, n)))
            }
        }
    }

    pub(super) fn list_number(&mut self, id: NodeId) -> i64 {
        if let Some(&number) = self.list_numbers.get(&id) {
            return number;
        }
        let Some(parent) = self.document.node(id).parent else {
            return 1;
        };
        let list = self.document.node(parent);
        let ordered = forms::is_html(list, "ol");
        let reversed = ordered && list.attribute("reversed").is_some();
        let items = list.children.iter().copied().filter(|child| {
            self.styles
                .get(child)
                .is_some_and(|style| style.display == Display::ListItem)
        });
        let mut number = if ordered {
            integer(list.attribute("start")).unwrap_or_else(|| {
                if reversed {
                    items.clone().count() as i64
                } else {
                    1
                }
            })
        } else {
            1
        };
        for item in items {
            let node = self.document.node(item);
            if forms::is_html(node, "li")
                && let Some(value) = integer(node.attribute("value"))
            {
                number = value;
            }
            self.list_numbers.insert(item, number);
            number = number.saturating_add(if reversed { -1 } else { 1 });
        }
        self.list_numbers.get(&id).copied().unwrap_or(1)
    }
}

fn integer(value: Option<&str>) -> Option<i64> {
    let text = value?.trim_start_matches(super::inline::css_space);
    let digits = text.trim_start_matches(['+', '-']);
    let digit_count = digits.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count == 0 {
        return None;
    }
    text.get(..text.len() - digits.len() + digit_count)?
        .parse()
        .ok()
}

fn ordinal(kind: ListStyleType, number: i64) -> String {
    use ListStyleType::*;
    let text = match kind {
        DecimalLeadingZero => format!("{number:0width$}", width = if number < 0 { 3 } else { 2 }),
        LowerAlpha | LowerLatin if number > 0 => alphabetic(number, b'a'),
        UpperAlpha | UpperLatin if number > 0 => alphabetic(number, b'A'),
        LowerRoman if (1..=3999).contains(&number) => roman(number).to_ascii_lowercase(),
        UpperRoman if (1..=3999).contains(&number) => roman(number),
        _ => number.to_string(),
    };
    format!("{text}.")
}

fn alphabetic(mut number: i64, first: u8) -> String {
    let mut letters = Vec::new();
    while number > 0 {
        number -= 1;
        letters.push(char::from(first + (number % 26) as u8));
        number /= 26;
    }
    letters.into_iter().rev().collect()
}

fn roman(mut number: i64) -> String {
    let mut result = String::new();
    for (value, digits) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while number >= value {
            result.push_str(digits);
            number -= value;
        }
    }
    result
}
