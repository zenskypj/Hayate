//! CSSOM serialization for selectors. A declaration value serializer alone
//! would join adjacent identifiers across comments (e.g. [a=x/**/i]).
use super::Namespaces;
use std::fmt::Write;

use super::super::{
    Component, Token,
    computed::serialized::{components, identifier, quoted},
    selectors::{parse_nth_formula, trim},
};

fn contains_parent(items: &[Component]) -> bool {
    items.iter().any(|v| match v {
        Component::Token(Token::Delim('&')) => true,
        Component::Function { arguments, .. } => contains_parent(arguments),
        _ => false,
    })
}

pub(crate) fn selector_text(
    parts: &[Component],
    nested: bool,
    namespaces: Option<&Namespaces>,
) -> String {
    let mut output = String::new();
    list(parts, nested, namespaces, &mut output);
    output
}

pub(crate) fn namespace_text(prefix: &str, uri: &str) -> String {
    let mut result = String::from("@namespace ");
    if !prefix.is_empty() {
        identifier(prefix, &mut result);
        result.push(' ');
    }
    result.push_str("url(");
    quoted(uri, &mut result);
    result.push_str(");");
    result
}

fn type_selector<'a>(items: &'a [Component], namespaces: Option<&Namespaces>) -> &'a [Component] {
    let items = match items {
        [
            Component::Token(Token::Delim('*')),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] if !namespaces.is_some_and(Namespaces::has_default) => rest,
        [
            Component::Token(Token::Ident(prefix)),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] if namespaces.is_some_and(|ns| ns.is_default(prefix)) => rest,
        _ => items,
    };
    match items {
        [Component::Token(Token::Delim('*')), rest @ ..]
            if rest.first().is_some_and(|c| {
                !matches!(
                    c,
                    Component::Token(Token::Whitespace | Token::Delim('>' | '~' | '+' | '|'))
                )
            }) =>
        {
            rest
        }
        _ => items,
    }
}

fn list(parts: &[Component], nested: bool, namespaces: Option<&Namespaces>, output: &mut String) {
    for (index, item) in parts
        .split(|v| matches!(v, Component::Token(Token::Comma)))
        .enumerate()
    {
        if index > 0 {
            output.push_str(", ");
        }
        let items = type_selector(trim(item), namespaces);
        if nested
            && (matches!(
                items.first(),
                Some(Component::Token(Token::Delim('>' | '+' | '~')))
            ) || !contains_parent(items))
        {
            output.push_str("& ");
        }
        let combinator =
            |part: &Component| matches!(part, Component::Token(Token::Delim('>' | '+' | '~')));
        for (i, part) in items.iter().enumerate() {
            match part {
                _ if combinator(part) => {
                    if i > 0 {
                        output.push(' ');
                    }
                    components(std::slice::from_ref(part), output);
                    if i + 1 < items.len() {
                        output.push(' ');
                    }
                }
                Component::Token(Token::Whitespace)
                    if i > 0
                        && (combinator(&items[i - 1])
                            || items.get(i + 1).is_some_and(combinator)) => {}
                Component::Block { open: '[', values } => attribute(values, output),
                Component::Function { name, arguments } => {
                    let name = name.to_ascii_lowercase();
                    identifier(&name, output);
                    output.push('(');
                    match name.as_str() {
                        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                            nth(arguments, namespaces, output)
                        }
                        // Forgiving lists retain invalid alternatives, including
                        // their combinator spacing, instead of reparsing them.
                        "is" | "where" => {
                            for (i, branch) in arguments
                                .split(|v| matches!(v, Component::Token(Token::Comma)))
                                .enumerate()
                            {
                                if i > 0 {
                                    output.push_str(", ");
                                }
                                components(trim(branch), output);
                            }
                        }
                        "not" | "has" | "host" | "host-context" | "slotted" | "has-slotted"
                        | "heading" | "lang" => list(arguments, false, namespaces, output),
                        _ => components(trim(arguments), output),
                    }
                    output.push(')');
                }
                Component::Token(Token::Whitespace)
                    if i > 0 && matches!(items[i - 1], Component::Token(Token::Whitespace)) => {}
                _ => components(std::slice::from_ref(part), output),
            }
        }
    }
}

fn nth(args: &[Component], namespaces: Option<&Namespaces>, output: &mut String) {
    let of = args.iter().position(
        |p| matches!(p, Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("of")),
    );
    let Some((a, b)) = parse_nth_formula(&args[..of.unwrap_or(args.len())]) else {
        // An invalid branch of a forgiving selector list is still serialized.
        return components(trim(args), output);
    };
    match a {
        0 => {
            let _ = write!(output, "{b}");
        }
        1 => output.push('n'),
        -1 => output.push_str("-n"),
        _ => {
            let _ = write!(output, "{a}n");
        }
    }
    if a != 0 && b != 0 {
        let _ = write!(output, "{b:+}");
    }
    if let Some(i) = of {
        output.push_str(" of ");
        list(&args[i + 1..], false, namespaces, output);
    }
}

fn attribute(values: &[Component], output: &mut String) {
    output.push('[');
    let mut comparison = false;
    let mut modifier = false;
    let values = match trim(values) {
        [Component::Token(Token::Delim('|')), rest @ ..] => rest,
        values => values,
    };
    for part in values {
        match part {
            Component::Token(Token::Whitespace) => {}
            Component::Token(Token::Delim('=')) => {
                output.push('=');
                comparison = true;
            }
            Component::Token(Token::Ident(flag)) if modifier => {
                output.push(' ');
                identifier(&flag.to_ascii_lowercase(), output);
            }
            Component::Token(Token::Ident(value) | Token::String(value)) if comparison => {
                quoted(value, output);
                modifier = true;
            }
            _ => components(std::slice::from_ref(part), output),
        }
    }
    output.push(']');
}
