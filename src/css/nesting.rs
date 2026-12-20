//! Split a style block into runs of declarations and nested rules. Reading
//! each run in place preserves source order on both sides of a child rule.
use super::{Component, Token};

pub(crate) enum Item<'a> {
    Declarations(&'a [Component]),
    Nested {
        name: Option<&'a str>,
        prelude: &'a [Component],
        block: &'a [Component],
    },
}

pub(crate) struct Items<'a>(pub(crate) &'a [Component]);

impl<'a> Iterator for Items<'a> {
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut start = 0;
        let mut custom = false;
        for (index, part) in self.0.iter().enumerate() {
            if index == start && matches!(part, Component::Token(Token::Whitespace)) {
                start += 1;
                continue;
            }
            if index == start {
                custom = matches!(part, Component::Token(Token::Ident(name)) if name.starts_with("--"))
                    && matches!(
                        self.0[index + 1..]
                            .iter()
                            .find(|c| !matches!(c, Component::Token(Token::Whitespace))),
                        Some(Component::Token(Token::Colon))
                    );
            }
            match part {
                Component::Token(Token::Semicolon) => start = index + 1,
                Component::Block { open: '{', values } if !custom => {
                    if start > 0 {
                        let (declarations, rest) = self.0.split_at(start);
                        self.0 = rest;
                        return Some(Item::Declarations(declarations));
                    }
                    let (name, prelude) = match &self.0[..index] {
                        [Component::Token(Token::AtKeyword(name)), rest @ ..] => {
                            (Some(name.as_str()), rest)
                        }
                        selector => (None, selector),
                    };
                    self.0 = &self.0[index + 1..];
                    return Some(Item::Nested {
                        name,
                        prelude,
                        block: values,
                    });
                }
                _ => {}
            }
        }
        if self.0.is_empty() {
            None
        } else {
            Some(Item::Declarations(std::mem::take(&mut self.0)))
        }
    }
}
