//! Read the renderer's current document without invoking page JavaScript.
use crate::{
    css::compile_selectors,
    html::{Document, NodeKind},
    layout::{FragmentKind, LayoutPage},
};
use std::{collections::HashMap, fmt::Write};

const MAX_ELEMENTS: usize = 500;
const MAX_BYTES: usize = 256 * 1024;

fn preview(value: &str) -> String {
    let end = value.floor_char_boundary(180.min(value.len()));
    let mut text = value[..end].replace(char::is_control, " ");
    if end < value.len() {
        text.push('…');
    }
    text
}

pub(in crate::desktop) fn inspect(
    doc: &Document,
    layout: Option<&LayoutPage>,
    query: &str,
) -> String {
    let query = query.trim();
    let Some(selectors) = compile_selectors(if query.is_empty() { "*" } else { query }) else {
        return crate::ui!("CSS セレクターが無効です。", "Invalid CSS selector.").into();
    };
    let mut elements = Vec::new();
    let mut indices = HashMap::new();
    let mut size = 0;
    let mut truncated = false;
    for (id, node) in doc.walk(Document::ROOT) {
        let NodeKind::Element {
            name, attributes, ..
        } = &node.kind
        else {
            continue;
        };
        if !selectors.iter().any(|s| s.matches(doc, id)) {
            continue;
        }
        if elements.len() >= MAX_ELEMENTS || size >= MAX_BYTES {
            truncated = true;
            break;
        }
        let mut ancestors = std::iter::successors(node.parent, |&p| doc.node(p).parent)
            .take(25)
            .filter_map(|p| doc.node(p).name())
            .collect::<Vec<_>>();
        ancestors.reverse();
        let mut row = if query.is_empty() {
            "  ".repeat(ancestors.len())
        } else {
            let mut path = String::new();
            for name in ancestors {
                let _ = write!(path, "{} › ", preview(name));
            }
            path
        };
        let _ = write!(row, "<{}", preview(name));
        for attr in attributes.iter().take(24) {
            let value = if matches!(attr.name.as_str(), "value" | "nonce" | "srcdoc")
                || attr.name.starts_with("on")
            {
                "•••".into()
            } else {
                preview(&attr.value)
            };
            let _ = write!(row, " {}={value:?}", preview(&attr.name));
        }
        if attributes.len() > 24 {
            row.push_str(" …");
        }
        row.push('>');
        if !matches!(name.as_str(), "script" | "style" | "textarea" | "input")
            && let Some(text) =
                node.children
                    .iter()
                    .take(8)
                    .find_map(|&child| match &doc.node(child).kind {
                        NodeKind::Text(t) if !t.trim().is_empty() => Some(t.trim()),
                        _ => None,
                    })
        {
            let _ = write!(row, "  {}", preview(text));
        }
        size += row.len();
        indices.insert(id, elements.len());
        elements.push(row);
    }
    // One layout traversal, even for a wildcard query. Report the first box.
    if let Some(layout) = layout {
        for (rect, fragment) in layout.fragments() {
            if let FragmentKind::Box(paint) = &fragment.kind
                && !paint.generated
                && let Some(id) = fragment.node
                && let Some(index) = indices.remove(&id)
            {
                let row = &mut elements[index];
                let _ = write!(
                    row,
                    "    {:.1} × {:.1} px   x={:.1} y={:.1}",
                    rect.width, rect.height, rect.x, rect.y
                );
                if !query.is_empty() {
                    let crate::css::Color(r, g, b, a) = paint.background;
                    let _ = write!(
                        row,
                        "\n    padding: {:.1?}   border-width: {:.1?}   background-color: #{r:02x}{g:02x}{b:02x}{a:02x}   opacity: {:.2}",
                        paint.padding, paint.border_width, paint.opacity
                    );
                }
            }
        }
    }
    let count = elements.len();
    let mut output = crate::ui_format!("要素 {count} 件", "{count} elements");
    if truncated {
        output.push_str(crate::ui!(
            "（一部のみ表示。セレクターで絞り込めます）",
            " (truncated, refine the selector)"
        ));
    }
    if layout.is_none() {
        output.push_str(crate::ui!("  レイアウト未取得", "  Layout unavailable"));
    }
    for row in elements {
        output.push('\n');
        output.push_str(&row);
    }
    output
}

#[test]
fn selector_and_redaction() {
    let doc = crate::html::parse(
        "<main><input type=password value=secret><p class=x>日本語</p><p>other</p></main>",
    );
    let text = inspect(&doc, None, "main > p.x, input");
    assert!(text.contains("日本語") && text.contains("password"));
    assert!(!text.contains("secret") && !text.contains("other"));
    assert!(!inspect(&doc, None, "[").contains("<main"));
    assert!(inspect(&doc, None, "").contains("  <main>"));
}

#[test]
fn bounded_tree() {
    let doc = crate::html::parse(&"<br>".repeat(900));
    assert_eq!(
        inspect(&doc, None, "br").matches("<br>").count(),
        MAX_ELEMENTS
    );
}
