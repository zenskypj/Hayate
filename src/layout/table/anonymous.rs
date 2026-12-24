//! CSS 2.2 §17.2.1. Generate missing table boxes in the layout copy only,
//! after the cascade and pseudo-elements. The DOM, selectors and event
//! targets must not expose anonymous wrappers.
use crate::hash::HashMap;
use std::rc::Rc;

use crate::{
    css::{ComputedStyle, Display, Float, Position, WhiteSpace},
    html::{Document, Namespace, NodeId, NodeKind},
    layout::reuse::{GeneratedIds, Role},
};

type Styles = HashMap<NodeId, Rc<ComputedStyle>>;

fn group(display: Display) -> bool {
    matches!(
        display,
        Display::TableRowGroup | Display::TableRowGroupHeader | Display::TableRowGroupFooter
    )
}

fn internal(display: Display) -> bool {
    group(display)
        || matches!(
            display,
            Display::TableRow
                | Display::TableColumn
                | Display::TableColumnGroup
                | Display::TableCaption
                | Display::TableCell
        )
}

fn tabular(display: Display) -> bool {
    group(display)
        || matches!(
            display,
            Display::Table | Display::InlineTable | Display::TableRow
        )
}

fn wrapper(parent: Display, child: Display) -> Option<Display> {
    use Display::{Inline, InlineTable, Table, TableCell, TableColumn, TableColumnGroup, TableRow};
    match parent {
        Table | InlineTable => (!internal(child) || child == TableCell).then_some(TableRow),
        TableRow => (child != TableCell).then_some(TableCell),
        TableColumn | TableColumnGroup => None,
        _ if group(parent) => (child != TableRow).then_some(TableRow),
        Inline if internal(child) => Some(InlineTable),
        _ => internal(child).then_some(Table),
    }
}

#[derive(Clone, Copy)]
struct Child {
    id: NodeId,
    display: Display,
    space: bool,
}

fn child(doc: &Document, styles: &Styles, id: NodeId) -> Option<Child> {
    let style = styles.get(&id)?;
    if style.display == Display::None {
        return None;
    }
    let (display, space) = match &doc.node(id).kind {
        NodeKind::Text(text) => {
            let space = matches!(style.white_space, WhiteSpace::Normal | WhiteSpace::NoWrap)
                && text.chars().all(crate::layout::inline::css_space);
            (Display::Inline, space)
        }
        NodeKind::Element { .. } => {
            let out_of_flow = style.float != Float::None
                || matches!(style.position, Position::Absolute | Position::Fixed);
            (
                if out_of_flow {
                    Display::Inline
                } else {
                    style.display
                },
                false,
            )
        }
        _ => return None,
    };
    Some(Child { id, display, space })
}

// Valid tables, including the usual indentation between rows and cells,
// don't require a second document or additional layout boxes.
pub(in crate::layout) fn repair(
    original: &Document,
    layout: &mut Option<Document>,
    styles: &mut Styles,
    owners: &mut HashMap<NodeId, NodeId>,
    ids: &mut GeneratedIds,
) {
    let doc = layout.as_ref().unwrap_or(original);
    let mut parents = Vec::new();
    for (&id, style) in styles.iter() {
        let display = style.display;
        if !tabular(display) && !internal(display) {
            continue;
        }
        let node = doc.node(id);
        if node.name().is_none() {
            continue;
        }
        if tabular(display)
            && node.children.iter().any(|&id| {
                child(doc, styles, id)
                    .is_some_and(|item| !item.space && wrapper(display, item.display).is_some())
            })
        {
            parents.push(id);
        }
        if internal(display)
            && let Some(mut parent) = node.parent
        {
            while styles
                .get(&parent)
                .is_some_and(|s| s.display == Display::Contents)
                && let Some(next) = doc.node(parent).parent
            {
                parent = next;
            }
            if parent != Document::ROOT
                && styles
                    .get(&parent)
                    .is_some_and(|s| !tabular(s.display) && wrapper(s.display, display).is_some())
            {
                parents.push(parent);
            }
        }
    }
    parents.sort_unstable();
    parents.dedup();
    for parent in parents {
        let doc = layout.as_ref().unwrap_or(original);
        let display = styles[&parent].display;
        let mut stack = doc
            .node(parent)
            .children
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        let mut children = Vec::new();
        let mut spaces = Vec::new();
        let mut previous = None;
        while let Some(id) = stack.pop() {
            let Some(item) = child(doc, styles, id) else {
                continue;
            };
            if item.display == Display::Contents {
                stack.extend(doc.node(id).children.iter().rev().copied());
            } else if item.space {
                spaces.push(item);
            } else {
                if internal(item.display) && previous.unwrap_or(tabular(display)) {
                    spaces.clear();
                }
                children.append(&mut spaces);
                children.push(item);
                previous = Some(internal(item.display));
            }
        }
        if !tabular(display) || previous == Some(false) {
            children.append(&mut spaces);
        }
        if children
            .iter()
            .all(|c| wrapper(display, c.display).is_none())
        {
            continue;
        }
        let owner = owners.get(&parent).copied().unwrap_or(parent);
        let doc = layout.get_or_insert_with(|| original.clone());
        wrap(doc, styles, owners, ids, owner, parent, &children);
    }
}

// Each step consumes a run of siblings or advances one level through
// table -> row -> cell. Author nesting does not use recursive calls here.
fn wrap(
    doc: &mut Document,
    styles: &mut Styles,
    owners: &mut HashMap<NodeId, NodeId>,
    ids: &mut GeneratedIds,
    owner: NodeId,
    parent: NodeId,
    mut children: &[Child],
) {
    let style = Rc::clone(&styles[&parent]);
    let mut result = Vec::new();
    while let Some(first) = children.first() {
        let Some(display) = wrapper(style.display, first.display) else {
            result.push(first.id);
            children = &children[1..];
            continue;
        };
        let count = children
            .iter()
            .take_while(|item| wrapper(style.display, item.display) == Some(display))
            .count();
        let id = ids.id(first.id, Role::Wrapper(display as u8));
        doc.place_generated(
            id,
            None,
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "span".into(),
                attributes: Vec::new(),
            },
        );
        styles.insert(id, ids.wrapper_style(id, &style, display));
        owners.insert(id, owner);
        wrap(doc, styles, owners, ids, owner, id, &children[..count]);
        result.push(id);
        children = &children[count..];
    }
    doc.set_layout_children(parent, result);
}
