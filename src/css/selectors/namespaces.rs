//! Namespace bindings are local to a stylesheet. Resolve names while parsing,
//! so matching needs neither the prefix map nor a copy of a URI per selector.
use super::{Component, Token, trim};
use crate::{
    css::{Rule, syntax::stylesheet_url},
    hash::HashMap,
};
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct Namespaces(HashMap<String, Arc<str>>);

pub(crate) fn declaration(prelude: &[Component]) -> Option<(&str, &str)> {
    let (prefix, rest) = match trim(prelude) {
        [Component::Token(Token::Ident(prefix)), rest @ ..] => (prefix.as_str(), rest),
        values => ("", values),
    };
    let (uri, tail) = stylesheet_url(rest)?;
    tail.is_empty().then_some((prefix, uri))
}

impl Namespaces {
    pub(crate) fn for_sheet(rules: &[Rule]) -> Option<Arc<Self>> {
        let mut bindings = None;
        for rule in rules {
            match rule {
                Rule::Imported { .. } => continue,
                Rule::At {
                    name, block: None, ..
                } if name.eq_ignore_ascii_case("charset")
                    || name.eq_ignore_ascii_case("import") =>
                {
                    continue;
                }
                Rule::At {
                    name,
                    prelude,
                    block: None,
                } if name.eq_ignore_ascii_case("namespace") => {
                    if let Some((prefix, uri)) = declaration(prelude) {
                        bindings
                            .get_or_insert_with(Self::default)
                            .0
                            .insert(prefix.into(), uri.into());
                    }
                }
                _ => break,
            }
        }
        bindings.map(Arc::new)
    }

    pub(in crate::css) fn has_default(&self) -> bool {
        self.0.contains_key("")
    }

    pub(in crate::css) fn is_default(&self, prefix: &str) -> bool {
        self.0
            .get(prefix)
            .is_some_and(|uri| Some(uri) == self.0.get(""))
    }

    pub(super) fn resolve(&self, prefix: &str) -> Option<Filter> {
        let uri = self.0.get(prefix)?;
        Some(if uri.is_empty() {
            Filter::None
        } else {
            Filter::Named(Arc::clone(uri))
        })
    }
}

#[derive(Clone, Debug)]
pub(super) enum Filter {
    None,
    Any,
    Named(Arc<str>),
}

impl Filter {
    pub(super) fn matches(&self, uri: Option<&str>) -> bool {
        match self {
            Self::None => uri.is_none(),
            Self::Any => true,
            Self::Named(expected) => uri == Some(expected),
        }
    }
}
