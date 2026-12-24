use std::sync::Arc;

use super::{LayerName, Token, Tokenizer, layers::layer_block};

#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Component {
    Token(Token),
    Function {
        name: String,
        arguments: Vec<Component>,
    },
    Block {
        open: char,
        values: Vec<Component>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    Qualified {
        prelude: Vec<Component>,
        block: Vec<Component>,
    },
    At {
        name: String,
        prelude: Vec<Component>,
        block: Option<Vec<Component>>,
    },
    Imported {
        layer: Option<LayerName>,
        media: Vec<Component>,
        sheet: Arc<Stylesheet>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: Vec<Component>,
    pub important: bool,
}

#[derive(Default, Debug, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

pub fn parse_stylesheet(input: &str) -> Stylesheet {
    stylesheet_from_tokens(Tokenizer::new(input))
}

pub(super) fn stylesheet_from_tokens(tokens: impl IntoIterator<Item = Token>) -> Stylesheet {
    rules_from_components(group_tokens(tokens).0)
}

pub(crate) struct Import<'a> {
    pub path: &'a str,
    pub layer: Option<LayerName>,
    pub media: &'a [Component],
    pub enabled: bool,
}

pub(crate) fn import_prelude(prelude: &[Component]) -> Option<Import<'_>> {
    let (url, tail) = stylesheet_url(prelude)?;
    let mut media = tail;
    let layer = match media.split_first() {
        Some((Component::Token(Token::Ident(name)), rest))
            if name.eq_ignore_ascii_case("layer") =>
        {
            media = trim_start(rest);
            Some(LayerName::Anonymous)
        }
        Some((Component::Function { name, arguments }, rest))
            if name.eq_ignore_ascii_case("layer") =>
        {
            media = trim_start(rest);
            Some(layer_block(arguments)?)
        }
        _ => None,
    };
    let mut enabled = true;
    if let Some((Component::Function { name, arguments }, rest)) = media.split_first()
        && name.eq_ignore_ascii_case("supports")
    {
        enabled = super::supports::matches_with_declaration(arguments);
        media = trim_start(rest);
    }
    if media.first().is_some_and(|first| match first {
        Component::Function { name, .. } => {
            name.eq_ignore_ascii_case("supports") || name.eq_ignore_ascii_case("layer")
        }
        Component::Token(Token::Ident(name)) => name.eq_ignore_ascii_case("layer"),
        _ => false,
    }) {
        return None;
    }
    Some(Import {
        path: url,
        layer,
        media,
        enabled,
    })
}

pub(crate) fn stylesheet_url(prelude: &[Component]) -> Option<(&str, &[Component])> {
    let (url, tail) = trim_start(prelude).split_first()?;
    let url = match url {
        Component::Token(Token::String(url) | Token::Url(url)) => url,
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("url") => {
            let [Component::Token(Token::String(url))] = trim_end(trim_start(arguments)) else {
                return None;
            };
            url
        }
        _ => return None,
    };
    Some((url, trim_end(trim_start(tail))))
}

pub(super) fn rules_from_components(values: Vec<Component>) -> Stylesheet {
    let mut items = values.into_iter();
    let mut rules = Vec::new();
    while let Some(first) = items.next() {
        match first {
            Component::Token(Token::Whitespace | Token::Cdo | Token::Cdc) => {}
            Component::Token(Token::AtKeyword(name)) => {
                let mut prelude = Vec::new();
                let mut block = None;
                for item in items.by_ref() {
                    match item {
                        Component::Token(Token::Semicolon) => break,
                        Component::Block { open: '{', values } => {
                            block = Some(values);
                            break;
                        }
                        item => prelude.push(item),
                    }
                }
                prelude.shrink_to_fit();
                rules.push(Rule::At {
                    name,
                    prelude,
                    block,
                });
            }
            first => {
                let mut prelude = Vec::new();
                for item in std::iter::once(first).chain(items.by_ref()) {
                    match item {
                        Component::Block { open: '{', values } => {
                            prelude.shrink_to_fit();
                            rules.push(Rule::Qualified {
                                prelude,
                                block: values,
                            });
                            break;
                        }
                        item => prelude.push(item),
                    }
                }
            }
        }
    }
    Stylesheet { rules }
}

pub fn parse_declarations(block: &[Component]) -> Vec<Declaration> {
    block
        .split(|value| *value == Component::Token(Token::Semicolon))
        .filter_map(parse_declaration)
        .collect()
}

pub(super) fn parse_declaration(input: &[Component]) -> Option<Declaration> {
    let (first, tail) = trim_start(input).split_first()?;
    let Component::Token(Token::Ident(name)) = first else {
        return None;
    };
    let (colon, value) = trim_start(tail).split_first()?;
    if *colon != Component::Token(Token::Colon) {
        return None;
    }
    let mut value = trim_end(trim_start(value));
    let mut important = false;
    if let Some((Component::Token(Token::Ident(keyword)), preceding)) = value.split_last()
        && keyword.eq_ignore_ascii_case("important")
        && let Some((Component::Token(Token::Delim('!')), preceding)) =
            trim_end(preceding).split_last()
    {
        value = trim_end(preceding);
        important = true;
    }
    let custom = name.starts_with("--");
    if !custom && value.is_empty() {
        return None;
    }
    if value.iter().any(|component| {
        matches!(
            component,
            Component::Token(
                Token::BadString | Token::BadUrl | Token::Close(_) | Token::Delim('!')
            )
        )
    }) {
        return None;
    }
    Some(Declaration {
        name: if custom {
            name.clone()
        } else {
            let name = name.to_ascii_lowercase();
            if name.starts_with("-webkit-") {
                super::cssom::flex_alias(&name).to_owned()
            } else {
                name
            }
        },
        value: value.to_vec(),
        important,
    })
}

fn whitespace(value: &Component) -> bool {
    *value == Component::Token(Token::Whitespace)
}

fn trim_start(values: &[Component]) -> &[Component] {
    let start = values
        .iter()
        .position(|value| !whitespace(value))
        .unwrap_or(values.len());
    &values[start..]
}

fn trim_end(values: &[Component]) -> &[Component] {
    let end = values
        .iter()
        .rposition(|value| !whitespace(value))
        .map_or(0, |end| end + 1);
    &values[..end]
}

enum Frame {
    Root,
    Function(String),
    Block(char),
}

impl Frame {
    fn ends(&self, close: char) -> bool {
        matches!(
            (self, close),
            (Self::Function(_) | Self::Block('('), ')')
                | (Self::Block('['), ']')
                | (Self::Block('{'), '}')
        )
    }

    fn complete(self, values: Vec<Component>) -> Component {
        match self {
            Self::Function(name) => Component::Function {
                name,
                arguments: values,
            },
            Self::Block(open) => Component::Block { open, values },
            Self::Root => unreachable!(),
        }
    }
}

pub(super) fn group(input: &str) -> Vec<Component> {
    group_with_balance(input).0
}

pub(super) fn group_with_balance(input: &str) -> (Vec<Component>, bool) {
    group_tokens(Tokenizer::new(input))
}

fn group_tokens(tokens: impl IntoIterator<Item = Token>) -> (Vec<Component>, bool) {
    let mut stack = vec![(Frame::Root, Vec::new())];
    let mut overflow = Vec::new();
    let mut balanced = true;
    for token in tokens {
        if !overflow.is_empty() {
            match token {
                Token::Function(_) => overflow.push(Frame::Block('(')),
                Token::Open(open) => overflow.push(Frame::Block(open)),
                Token::Close(close) if overflow.last().unwrap().ends(close) => {
                    overflow.pop();
                }
                _ => {}
            }
            continue;
        }
        match token {
            Token::Function(name) if stack.len() < 256 => {
                stack.push((Frame::Function(name), Vec::new()))
            }
            Token::Open(open) if stack.len() < 256 => stack.push((Frame::Block(open), Vec::new())),
            Token::Function(_) | Token::Open(_) => {
                let open = match token {
                    Token::Open(open) => open,
                    _ => '(',
                };
                overflow.push(Frame::Block(open));
            }
            Token::Close(close) if stack.last().unwrap().0.ends(close) => complete(&mut stack),
            token => {
                balanced &= !matches!(token, Token::Close(_));
                stack.last_mut().unwrap().1.push(Component::Token(token));
            }
        }
    }
    balanced &= stack.len() == 1 && overflow.is_empty();
    while stack.len() > 1 {
        complete(&mut stack);
    }
    (stack.pop().unwrap().1, balanced)
}

fn complete(stack: &mut Vec<(Frame, Vec<Component>)>) {
    let (frame, mut values) = stack.pop().unwrap();
    values.shrink_to_fit();
    stack.last_mut().unwrap().1.push(frame.complete(values));
}
