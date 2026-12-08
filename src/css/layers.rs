use std::collections::HashMap;

use super::{Component, Token};

#[derive(Clone, Debug, PartialEq)]
pub enum LayerName {
    Anonymous,
    Named(Vec<String>),
}

pub(crate) fn layer_block(prelude: &[Component]) -> Option<LayerName> {
    let prelude = trim(prelude);
    if prelude.is_empty() {
        Some(LayerName::Anonymous)
    } else {
        layer_path(prelude).map(LayerName::Named)
    }
}

pub(crate) fn layer_statement(prelude: &[Component]) -> Option<Vec<Vec<String>>> {
    prelude
        .split(|item| matches!(item, Component::Token(Token::Comma)))
        .map(|name| layer_path(trim(name)))
        .collect()
}

fn trim(values: &[Component]) -> &[Component] {
    let is_space = |part: &Component| matches!(part, Component::Token(Token::Whitespace));
    let start = values
        .iter()
        .position(|part| !is_space(part))
        .unwrap_or(values.len());
    let end = values
        .iter()
        .rposition(|part| !is_space(part))
        .map_or(start, |index| index + 1);
    &values[start..end]
}

fn layer_path(prelude: &[Component]) -> Option<Vec<String>> {
    let mut values = prelude.iter();
    let mut names = Vec::new();
    loop {
        let Component::Token(Token::Ident(name)) = values.next()? else {
            return None;
        };
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
        ) || names.len() == 64
        {
            return None;
        }
        names.push(name.clone());
        match values.next() {
            None => return Some(names),
            Some(Component::Token(Token::Delim('.'))) => (),
            _ => return None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LayerId(usize);

impl LayerId {
    pub const ROOT: Self = Self(0);
}

#[derive(Debug)]
struct Layer {
    normal: Vec<u32>,
    important: Vec<u32>,
    next_child: u32,
    named: HashMap<String, LayerId>,
}

impl Layer {
    fn new(normal: Vec<u32>) -> Self {
        let important = normal
            .iter()
            .map(|component| u32::MAX - component)
            .collect();
        Self {
            normal,
            important,
            next_child: 0,
            named: HashMap::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Layers {
    items: Vec<Layer>,
}

impl Default for Layers {
    fn default() -> Self {
        Self {
            items: vec![Layer::new(vec![u32::MAX])],
        }
    }
}

impl Layers {
    pub fn declare(&mut self, parent: LayerId, name: &LayerName) -> Option<LayerId> {
        match name {
            LayerName::Anonymous if self.items[parent.0].normal.len() <= 64 => {
                Some(self.child(parent, None))
            }
            LayerName::Anonymous => None,
            LayerName::Named(path) => self.named(parent, path),
        }
    }

    pub fn named(&mut self, mut parent: LayerId, path: &[String]) -> Option<LayerId> {
        if self.items[parent.0].normal.len() + path.len() > 65 {
            return None;
        }
        for name in path {
            parent = self.child(parent, Some(name));
        }
        Some(parent)
    }

    fn child(&mut self, parent: LayerId, name: Option<&str>) -> LayerId {
        let id = LayerId(self.items.len());
        let parent = &mut self.items[parent.0];
        if let Some(name) = name {
            if let Some(&existing) = parent.named.get(name) {
                return existing;
            }
            parent.named.insert(name.into(), id);
        }
        // The implicit final sublayer makes unlayered rules sort after all explicit children.
        let mut order = parent.normal.clone();
        *order.last_mut().unwrap() = parent.next_child;
        order.push(u32::MAX);
        parent.next_child += 1;
        self.items.push(Layer::new(order));
        id
    }

    pub fn priority(&self, layer: LayerId, important: bool) -> &[u32] {
        let layer = &self.items[layer.0];
        if important {
            &layer.important
        } else {
            &layer.normal
        }
    }
}
