//! CSS syntax quirks are enabled by the owner document. Keep the tokenizer
//! strict so numbers in e.g. calc(), flex and custom properties stay numbers.
use super::{Component, Declaration, Token, parse_declarations};

pub(super) fn declarations(input: &[Component], quirks: bool) -> Vec<Declaration> {
    let mut parsed = parse_declarations(input);
    if quirks {
        parsed.iter_mut().for_each(adjust);
    }
    parsed
}

pub(super) fn adjust(decl: &mut Declaration) {
    match decl.name.as_str() {
        "background-position"
        | "border-spacing"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width"
        | "border-width"
        | "bottom"
        | "font-size"
        | "height"
        | "left"
        | "letter-spacing"
        | "margin-right"
        | "margin-left"
        | "margin-top"
        | "margin-bottom"
        | "margin"
        | "max-height"
        | "max-width"
        | "min-height"
        | "min-width"
        | "padding-top"
        | "padding-right"
        | "padding-bottom"
        | "padding-left"
        | "padding"
        | "right"
        | "text-indent"
        | "top"
        | "vertical-align"
        | "width"
        | "word-spacing" => {
            unitless_lengths(&mut decl.value);
        }
        "clip" => {
            for item in &mut decl.value {
                if let Component::Function { name, arguments } = item
                    && name.eq_ignore_ascii_case("rect")
                {
                    unitless_lengths(arguments);
                }
            }
        }
        "background-color"
        | "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "color" => {
            for item in &mut decl.value {
                if let Component::Token(token) = item
                    && let Some(value) = hashless_color(token)
                {
                    *token = Token::Hash { value, id: false };
                }
            }
        }
        _ => {}
    }
}

fn unitless_lengths(items: &mut [Component]) {
    for item in items {
        if let Component::Token(Token::Number(number)) = item {
            *item = Component::Token(Token::Dimension(number.clone(), "px".into()));
        }
    }
}

fn hashless_color(token: &Token) -> Option<String> {
    let hex = |text: &str| text.bytes().all(|c| c.is_ascii_hexdigit());
    match token {
        Token::Ident(text) if matches!(text.len(), 3 | 6) && hex(text) => Some(text.clone()),
        Token::Number(n) | Token::Dimension(n, _)
            if n.integer && (0.0..=999999.0).contains(&n.value) =>
        {
            // The numeric value is converted to decimal first. "123" and
            // the identifier "\31 23" are therefore two different colors.
            let mut digits = (n.value as u32).to_string();
            if let Token::Dimension(_, unit) = token {
                if digits.len() + unit.len() > 6 || !hex(unit) {
                    return None;
                }
                digits.push_str(unit);
            }
            Some(format!("{digits:0>6}"))
        }
        _ => None,
    }
}
