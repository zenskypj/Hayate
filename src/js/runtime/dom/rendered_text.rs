use std::borrow::Cow;

use super::{Document, NodeId, NodeKind, Realm, RuntimeResult};
use crate::css::{ComputedStyle, Display, Float, Position, TextTransform, WhiteSpace};

#[derive(Clone, Copy)]
struct TextStyle {
    visible: bool,
    white_space: WhiteSpace,
    transform: TextTransform,
}

impl From<&ComputedStyle> for TextStyle {
    fn from(style: &ComputedStyle) -> Self {
        Self {
            visible: style.visible,
            white_space: style.white_space,
            transform: style.text_transform,
        }
    }
}

enum Visit {
    Node(NodeId, TextStyle),
    EndBlock(usize),
}

#[derive(Default)]
struct RenderedText {
    text: String,
    breaks: usize,
    space: bool,
}

impl RenderedText {
    fn block_boundary(&mut self, breaks: usize) {
        self.breaks = self.breaks.max(breaks);
        self.space = false;
    }

    fn flush_breaks(&mut self) {
        if !self.text.is_empty() {
            self.text.extend(std::iter::repeat_n('\n', self.breaks));
        }
        self.breaks = 0;
    }

    fn line_break(&mut self) {
        self.flush_breaks();
        self.space = false;
        self.text.push('\n');
    }

    fn append(&mut self, value: &str, style: TextStyle) {
        let value = if style.transform == TextTransform::None {
            Cow::Borrowed(value)
        } else {
            Cow::Owned(style.transform.transform(value))
        };
        if matches!(style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap) {
            if !value.is_empty() {
                self.flush_space();
                self.text.push_str(&value);
            }
            return;
        }
        for ch in value.chars() {
            match ch {
                '\n' | '\r' if style.white_space == WhiteSpace::PreLine => self.line_break(),
                ' ' | '\t' | '\n' | '\r' | '\x0c' => self.space = true,
                _ => {
                    self.flush_space();
                    self.text.push(ch);
                }
            }
        }
    }

    fn flush_space(&mut self) {
        self.flush_breaks();
        if self.space && !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push(' ');
        }
        self.space = false;
    }
}

fn block_breaks(name: &str, style: &ComputedStyle) -> usize {
    if style.display == Display::Contents || !style.visible {
        0
    } else if name == "p" {
        2
    } else {
        usize::from(
            matches!(
                style.display,
                Display::Block
                    | Display::FlowRoot
                    | Display::Flex
                    | Display::Grid
                    | Display::ListItem
                    | Display::Table
                    | Display::TableCaption
                    | Display::TableRow
            ) || matches!(style.position, Position::Absolute | Position::Fixed)
                || style.float != Float::None,
        )
    }
}

impl Realm {
    pub(super) fn rendered_text(&mut self, node: NodeId) -> RuntimeResult<String> {
        let dom = self.dom.as_ref().unwrap();
        self.charge(1 + dom.document.node_count() / 32)?;
        let dom = self.dom.as_ref().unwrap();
        if dom.tree_root(node, true) != Document::ROOT {
            return Ok(dom.document.text_content(node));
        }
        let ancestors = std::iter::successors(Some(node), |&id| {
            self.dom.as_ref().unwrap().tree_parent(id, true)
        })
        .filter(|&id| {
            self.dom
                .as_ref()
                .unwrap()
                .document
                .node(id)
                .name()
                .is_some()
        })
        .collect::<Vec<_>>();
        let Some(style) = self.computed_css(Some((node, None)))? else {
            return Ok(String::new());
        };
        let mut hidden = matches!(style.display, Display::None | Display::Contents);
        for id in ancestors.into_iter().skip(1) {
            if hidden {
                break;
            }
            hidden = self
                .computed_css(Some((id, None)))?
                .is_some_and(|style| style.display == Display::None);
        }
        let document = &self.dom.as_ref().unwrap().document;
        if hidden {
            return Ok(document.text_content(node));
        }
        if matches!(
            document.node(node).name(),
            Some("textarea" | "canvas" | "video" | "audio")
        ) {
            return Ok(String::new());
        }
        let mut text = RenderedText::default();
        let mut pending = Vec::new();
        pending.extend(
            document
                .dom_children(node)
                .iter()
                .rev()
                .map(|&child| Visit::Node(child, TextStyle::from(&style))),
        );
        while let Some(visit) = pending.pop() {
            self.charge(1)?;
            let (id, inherited) = match visit {
                Visit::Node(id, inherited) => (id, inherited),
                Visit::EndBlock(breaks) => {
                    text.block_boundary(breaks);
                    continue;
                }
            };
            let document = &self.dom.as_ref().unwrap().document;
            match &document.node(id).kind {
                NodeKind::Text(value) if inherited.visible => text.append(value, inherited),
                NodeKind::Element { .. } => {
                    let Some(style) = self.computed_css(Some((id, None)))? else {
                        continue;
                    };
                    if style.display == Display::None {
                        continue;
                    }
                    let document = &self.dom.as_ref().unwrap().document;
                    let name = document.node(id).name().unwrap_or_default();
                    if name == "br" && style.visible {
                        text.line_break();
                    }
                    if matches!(name, "textarea" | "canvas" | "video" | "audio") {
                        continue;
                    }
                    let breaks = block_breaks(name, &style);
                    if breaks != 0 {
                        text.block_boundary(breaks);
                        pending.push(Visit::EndBlock(breaks));
                    }
                    let style = TextStyle::from(&style);
                    pending.extend(
                        document
                            .dom_children(id)
                            .iter()
                            .rev()
                            .map(|&child| Visit::Node(child, style)),
                    );
                }
                _ => {}
            }
        }
        Ok(text.text)
    }
}
