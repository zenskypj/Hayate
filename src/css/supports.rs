use super::{
    Component, Token, Tokenizer,
    computed::supports_declaration,
    selectors::supports_selector,
    syntax::{group_with_balance, parse_declaration},
};

pub(crate) fn matches(values: &[Component], quirks: bool) -> bool {
    condition(values, 0, quirks) == Some(true)
}

pub(crate) fn matches_with_declaration(values: &[Component]) -> bool {
    matches(values, false) || declaration(values, false) == Some(true)
}

pub(crate) fn supports_text(text: &str) -> bool {
    let (values, balanced) = group_with_balance(text);
    balanced && matches_with_declaration(&values)
}

pub(crate) fn supports_property(name: &str, value: &str) -> bool {
    let mut name_tokens = Tokenizer::new(name);
    if !matches!(name_tokens.next(), Some(Token::Ident(ref parsed)) if parsed == name)
        || name_tokens.next().is_some()
    {
        return false;
    }
    let (value, balanced) = group_with_balance(value);
    let mut input = vec![
        Component::Token(Token::Ident(name.into())),
        Component::Token(Token::Colon),
    ];
    input.extend(value);
    balanced
        && parse_declaration(&input).is_some_and(|declaration| {
            !declaration.important
                && !contains_semicolon(&declaration.value)
                && supports_declaration(&declaration.name, &declaration.value)
        })
}

fn condition(values: &[Component], depth: u8, quirks: bool) -> Option<bool> {
    if depth >= 64 {
        return None;
    }
    let mut values = values
        .iter()
        .filter(|part| !matches!(part, Component::Token(Token::Whitespace)));
    let first = values.next()?;
    if keyword(first, "not") {
        let answer = operand(values.next()?, depth, quirks)?;
        return values.next().is_none().then_some(!answer);
    }
    let mut answer = operand(first, depth, quirks)?;
    let Some(operator) = values.next() else {
        return Some(answer);
    };
    let conjunction = if keyword(operator, "and") {
        true
    } else if keyword(operator, "or") {
        false
    } else {
        return None;
    };
    loop {
        let other = operand(values.next()?, depth, quirks)?;
        answer = if conjunction {
            answer && other
        } else {
            answer || other
        };
        let Some(join) = values.next() else {
            return Some(answer);
        };
        if !keyword(join, if conjunction { "and" } else { "or" }) {
            return None;
        }
    }
}

fn operand(value: &Component, depth: u8, quirks: bool) -> Option<bool> {
    match value {
        Component::Block { open: '(', values } => condition(values, depth + 1, quirks)
            .or_else(|| declaration(values, quirks))
            .or_else(|| valid_components(values).then_some(false)),
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("selector") => {
            valid_components(arguments).then(|| supports_selector(arguments))
        }
        Component::Function { arguments, .. } if valid_components(arguments) => Some(false),
        _ => None,
    }
}

fn keyword(component: &Component, word: &str) -> bool {
    matches!(component, Component::Token(Token::Ident(text)) if text.eq_ignore_ascii_case(word))
}

fn declaration(values: &[Component], quirks: bool) -> Option<bool> {
    if contains_semicolon(values) || !valid_components(values) {
        return None;
    }
    let mut declaration = parse_declaration(values)?;
    if quirks {
        super::quirks::adjust(&mut declaration);
    }
    Some(supports_declaration(&declaration.name, &declaration.value))
}

fn contains_semicolon(values: &[Component]) -> bool {
    values
        .iter()
        .any(|value| matches!(value, Component::Token(Token::Semicolon)))
}

fn valid_components(values: &[Component]) -> bool {
    values.iter().all(|value| match value {
        Component::Token(Token::BadString | Token::BadUrl | Token::Close(_)) => false,
        Component::Block { values, .. }
        | Component::Function {
            arguments: values, ..
        } => valid_components(values),
        _ => true,
    })
}
