//! Browser-side observations and validation for agent actions.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    browser::Page,
    css::Viewport,
    html::{
        Document, Node, NodeId,
        forms::{self, Input},
    },
    layout::{FragmentKind, LayoutPage, Rect},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Operation {
    Read,
    Find(String),
    Outline,
    Click {
        element: u32,
        approved: bool,
    },
    Fill {
        element: u32,
        value: String,
        approved: bool,
    },
    Capture,
    Article,
    LocalSummary {
        document: u64,
    },
    Translate,
    ApplyTranslation {
        token: u64,
        reply: String,
    },
    RestoreText,
    Point {
        element: u32,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Request {
    pub id: u64,
    pub observation: Option<u64>,
    pub version: u64,
    pub origin: String,
    pub top: f64,
    pub operation: Operation,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Signal {
    pub request: u64,
    pub outcome: Outcome,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Outcome {
    Page(Observation),
    Pointer {
        point: (f64, f64),
        label: String,
    },
    ReadOnly(String),
    Translation {
        spans: Vec<super::translation::Span>,
        applied: usize,
        skipped: usize,
        more: usize,
    },
    Image(String),
    Done,
    Busy,
    Review(String),
    Handoff(String),
    Error(String),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Observation {
    pub site: String,
    pub title: String,
    pub text: String,
    pub elements: Vec<Element>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Element {
    id: u32,
    role: String,
    label: String,
}

struct Target {
    node: NodeId,
    label: String,
    point: (f64, f64),
}

pub(super) struct Snapshot {
    url: Url,
    document: u64,
    revision: u64,
    forms: u64,
    targets: Vec<Target>,
}

pub(super) enum Click {
    Navigate(Url),
    Activate(NodeId),
    Review(String),
    Handoff(String),
}

pub(super) fn public_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn bounded(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() || *ch == '\n')
        .take(limit)
        .collect()
}

fn words_match(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    [
        "checkout",
        "check_out",
        "order-confirm",
        "confirm-order",
        "submit-order",
        "confirm order",
        "check-out",
        "place order",
        "place-order",
        "payment",
        "pay now",
        "purchase",
        "buy now",
        "complete order",
        "注文確定",
        "購入",
        "支払い",
        "お支払い",
        "決済",
    ]
    .iter()
    .any(|word| value.contains(word))
}

fn sensitive(node: &Node) -> bool {
    if forms::input(node) == Some(Input::Password) {
        return true;
    }
    let autocomplete = node
        .attribute("autocomplete")
        .unwrap_or("")
        .to_ascii_lowercase();
    autocomplete.split_ascii_whitespace().any(|part| {
        part.starts_with("cc-")
            || matches!(part, "current-password" | "new-password" | "one-time-code")
    }) || (forms::input(node).is_some()
        && ["name", "id", "aria-label"].iter().any(|key| {
            let value = node.attribute(key).unwrap_or("").to_ascii_lowercase();
            [
                "password",
                "passwd",
                "passcode",
                "one-time",
                "otp",
                "cvv",
                "cvc",
                "card-number",
                "cardnumber",
                "card_number",
                "security code",
                "verification code",
                "verification_code",
                "security_code",
                "認証コード",
                "暗証番号",
            ]
            .iter()
            .any(|needle| value.contains(needle))
        }))
}

pub(super) fn handoff(page: &Page) -> Option<String> {
    let doc = page.document();
    if words_match(page.script_url().path()) || words_match(&page.title()) {
        return Some(
            crate::ui!("決済の可能性があるページです。注文内容を確認し、購入する場合はページ上で確定してください。", "This may be a checkout page. Review the order and confirm any purchase on the page yourself.")
                .into(),
        );
    }
    if doc.walk(Document::ROOT).any(|(id, node)| {
        sensitive(node)
            || (node.attribute("src").is_some_and(words_match) && forms::is_html(node, "iframe"))
            || (forms::is_submitter(doc, id)
                && (words_match(node.attribute("value").unwrap_or(""))
                    || words_match(&doc.text_content(id)))
                || (forms::is_html(node, "form")
                    && node.attribute("action").is_some_and(words_match)))
    }) {
        return Some(
            crate::ui!("認証または決済の入力欄があります。必要な操作をページで行い、完了後に再開してください。", "This page has authentication or payment fields. Complete those steps on the page before continuing.")
                .into(),
        );
    }
    None
}

fn role(doc: &Document, id: NodeId) -> Option<&'static str> {
    let node = doc.node(id);
    if forms::disabled(doc, id) || sensitive(node) {
        return None;
    }
    if forms::is_html(node, "a") && node.attribute("href").is_some() {
        Some("link")
    } else if forms::is_submitter(doc, id) {
        Some("submit")
    } else if matches!(forms::input(node), Some(Input::Text | Input::Textarea))
        && node.attribute("readonly").is_none()
        && matches!(
            forms::input_type(node.attribute("type")),
            "text" | "search" | "email" | "url" | "tel" | "number"
        )
    {
        Some("textbox")
    } else if forms::is_html(node, "button")
        || forms::is_html(node, "summary")
        || node.attribute("role") == Some("button")
        || matches!(forms::input(node), Some(Input::Checkbox | Input::Radio))
        || node.attribute("onclick").is_some()
    {
        Some("button")
    } else {
        None
    }
}

fn viewport(size: Viewport, left: f64, top: f64) -> Rect {
    Rect {
        x: left,
        y: top,
        width: size.width,
        height: size.height,
    }
}

pub(super) fn find_text(
    layout: &LayoutPage,
    size: Viewport,
    left: f64,
    top: f64,
    query: String,
) -> String {
    let mut matches = super::find::Result {
        query,
        ..Default::default()
    };
    matches.refresh(layout, viewport(size, left, top), true);
    serde_json::json!({"matches_in_viewport": matches.hits.len(), "limited": matches.limited})
        .to_string()
}

pub(super) fn outline(page: &Page, layout: &LayoutPage, top: f64) -> String {
    let document = page.document();
    let mut headings = Vec::<(NodeId, u8, String)>::new();
    for (_, fragment) in layout.fragments() {
        let FragmentKind::Text(paint) = &fragment.kind else {
            continue;
        };
        let Some(node) = fragment.node else { continue };
        if !paint.searchable || paint.color.3 == 0 || paint.text.trim().is_empty() {
            continue;
        }
        let Some((heading, level)) = std::iter::once(node)
            .chain(forms::ancestors(document, node))
            .find_map(|id| {
                let level = document
                    .node(id)
                    .name()?
                    .strip_prefix('h')?
                    .parse::<u8>()
                    .ok()?;
                (1..=6).contains(&level).then_some((id, level))
            })
        else {
            continue;
        };
        if let Some((_, _, text)) = headings.iter_mut().find(|(id, _, _)| *id == heading) {
            if text.len() < 300 {
                text.push(' ');
                text.push_str(&bounded(paint.text.trim(), 100));
            }
        } else if headings.len() < 32 {
            headings.push((heading, level, bounded(paint.text.trim(), 100)));
        }
    }
    serde_json::json!({
        "headings": headings.into_iter().map(|(id,level,text)| serde_json::json!({
            "level": level,
            "text": text,
            "above_viewport": layout.box_rect(id).is_some_and(|rect| rect.y < top)
        })).collect::<Vec<_>>()
    })
    .to_string()
}

// Use rendered text across the document, without scrolling or exposing form values.
pub(super) fn article_text(page: &Page, layout: &LayoutPage) -> (String, bool) {
    let doc = page.document();
    let mut text = String::new();
    let mut remaining: usize = 24_000;
    let mut previous = None;
    for (_, fragment) in layout.fragments() {
        let (Some(id), FragmentKind::Text(paint)) = (fragment.node, &fragment.kind) else {
            continue;
        };
        if !paint.searchable || paint.color.3 == 0 || paint.text.is_empty() {
            continue;
        }
        if std::iter::once(id)
            .chain(forms::ancestors(doc, id))
            .any(|id| {
                let node = doc.node(id);
                matches!(
                    node.name(),
                    Some("nav" | "footer" | "button" | "input" | "textarea" | "select" | "iframe")
                ) || node.attribute("contenteditable").is_some()
                    || node.attribute("hidden").is_some()
                    || node.attribute("aria-hidden") == Some("true")
                    || matches!(
                        node.attribute("role"),
                        Some("textbox" | "navigation" | "menu")
                    )
            })
        {
            continue;
        }
        // Inline emphasis and links can split a single fact across text nodes.
        let block = forms::ancestors(doc, id).find(|&id| {
            matches!(
                doc.node(id).name(),
                Some(
                    "p" | "div"
                        | "article"
                        | "section"
                        | "li"
                        | "td"
                        | "th"
                        | "blockquote"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "body"
                )
            )
        });
        if !text.is_empty() && remaining > 0 {
            if previous != block {
                text.push('\n');
                remaining -= 1;
            } else if paint.search_space_before {
                text.push(' ');
                remaining -= 1;
            }
        }
        previous = block;
        let part = bounded(&paint.text, remaining + 1);
        let len = part.chars().count();
        if len > remaining {
            text.push_str(&bounded(&part, remaining));
            return (text, true);
        }
        remaining -= len;
        text.push_str(&part);
    }
    (text, false)
}

pub(super) fn observe(
    page: &Page,
    layout: &LayoutPage,
    size: Viewport,
    top: f64,
    document: u64,
) -> (Observation, Snapshot) {
    let doc = page.document();
    let area = viewport(size, page.viewport_left(), top);
    let mut text = String::new();
    let mut targets = Vec::new();
    let mut elements = Vec::new();
    let mut seen = HashSet::new();
    for (rect, fragment) in layout.fragments() {
        let Some(overlap) = rect.intersection(area) else {
            continue;
        };
        let point = (
            overlap.x + overlap.width / 2.0,
            overlap.y + overlap.height / 2.0,
        );
        let Some((hit, hit_fragment)) = layout.content_at(point.0, point.1) else {
            continue;
        };
        if let FragmentKind::Text(paint) = &fragment.kind
            && paint.searchable
            && paint.color.3 > 0
            && std::ptr::eq(fragment, hit_fragment)
            && text.len() < 7000
        {
            let part = paint.text.trim();
            if !part.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&bounded(part, 360));
            }
        }
        for id in std::iter::once(hit).chain(forms::ancestors(doc, hit)) {
            if elements.len() >= 60 {
                break;
            }
            if !seen.insert(id) {
                continue;
            }
            let Some(kind) = role(doc, id) else { continue };
            let node = doc.node(id);
            let label = node
                .attribute("aria-label")
                .or_else(|| node.attribute("placeholder"))
                .or_else(|| node.attribute("title"))
                .or_else(|| {
                    (kind == "submit")
                        .then(|| node.attribute("value"))
                        .flatten()
                })
                .map_or_else(|| doc.text_content(id), str::to_owned);
            let label = bounded(label.trim(), 130);
            let label = if label.is_empty() {
                bounded(node.attribute("name").unwrap_or(kind), 130)
            } else {
                label
            };
            targets.push(Target {
                node: id,
                label: label.clone(),
                point,
            });
            elements.push(Element {
                id: elements.len() as u32 + 1,
                role: kind.into(),
                label,
            });
        }
    }
    let url = page.script_url().clone();
    (
        Observation {
            site: url.origin().ascii_serialization(),
            title: bounded(&page.title(), 160),
            text,
            elements,
        },
        Snapshot {
            url,
            document,
            revision: doc.revision,
            forms: page.forms().interaction_revision(),
            targets,
        },
    )
}

impl Snapshot {
    pub fn target(
        &self,
        page: &Page,
        layout: &LayoutPage,
        size: Viewport,
        top: f64,
        document: u64,
        element: u32,
    ) -> Option<(NodeId, &str, (f64, f64))> {
        let doc = page.document();
        if self.url != *page.script_url()
            || self.document != document
            || self.revision != doc.revision
            || self.forms != page.forms().interaction_revision()
        {
            return None;
        }
        let target = self.targets.get(element.checked_sub(1)? as usize)?;
        let area = viewport(size, page.viewport_left(), top);
        let (x, y) = target.point;
        if x < area.x || x >= area.right() || y < area.y || y >= area.bottom() {
            return None;
        }
        let hit = layout.node_at(x, y)?;
        (hit == target.node || forms::ancestors(doc, hit).any(|parent| parent == target.node))
            .then_some((target.node, target.label.as_str(), target.point))
    }
}

pub(super) fn click(page: &Page, id: NodeId, label: &str, approved: bool) -> Click {
    let doc = page.document();
    if words_match(label) || forms::is_submitter(doc, id) {
        return Click::Handoff(crate::ui!("フォーム送信または購入の可能性があります。ページ上で内容を確認し、必要ならご自身で確定してください。", "This may submit a form or make a purchase. Review the page and confirm it yourself if appropriate.").into());
    }
    if let Some(link) = page.link_target(id) {
        if !public_url(&link.url) || link.download.is_some() || words_match(link.url.path()) {
            return Click::Handoff(
                crate::ui!(
                    "このリンクの内容をページ上で確認して操作してください。",
                    "Review this link and open it on the page yourself."
                )
                .into(),
            );
        }
        if link.url.origin() == page.script_url().origin()
            && !link.new_context
            && link
                .target
                .is_none_or(|target| target.is_empty() || target.eq_ignore_ascii_case("_self"))
        {
            return Click::Navigate(link.url);
        }
        return Click::Handoff(crate::ui_format!(
            "別サイトまたは別タブへのリンクです。ページで確認して開いてください。\n{label}\n{}",
            "This link opens another site or tab. Review it and open it yourself.\n{label}\n{}",
            link.url.origin().ascii_serialization()
        ));
    }
    let node = doc.node(id);
    if forms::is_html(node, "summary")
        || matches!(forms::input(node), Some(Input::Checkbox | Input::Radio))
    {
        return if approved {
            Click::Activate(id)
        } else {
            Click::Review(crate::ui_format!(
                "ページの項目を操作\n{label}",
                "Interact with page element\n{label}"
            ))
        };
    }
    if role(doc, id) == Some("button") {
        return Click::Handoff(crate::ui_format!(
            "このボタンの作用を確認できません。内容を確認し、必要ならページで操作してください。\n{label}",
            "The effect of this button is unclear. Review it and use it on the page yourself if needed.\n{label}"
        ));
    }
    Click::Handoff(
        crate::ui!(
            "対象をページ上で確認して操作してください。",
            "Review and interact with the item on the page yourself."
        )
        .into(),
    )
}

pub(super) fn fillable(doc: &Document, id: NodeId) -> bool {
    role(doc, id) == Some("textbox")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_hover_does_not_invalidate_a_form_but_edits_do() {
        let mut state = forms::FormState::default();
        let doc = crate::html::parse(r#"<input id="query">"#);
        let field = doc.element_by_id("query").unwrap();
        let before = state.interaction_revision();
        state.set_hovered(Some(field));
        state.set_hovered(None);
        assert_eq!(before, state.interaction_revision());
        state.set_value(&doc, field, "test".into());
        assert_ne!(before, state.interaction_revision());
    }

    #[test]
    fn password_one_time_codes_and_payment_fields_are_never_editable_targets() {
        let doc = crate::html::parse(
            r#"
            <input id="search" type="search">
            <input id="password" type="password">
            <input id="auth" autocomplete="one-time-code">
            <input id="card" autocomplete="cc-number">
            <input id="readonly" readonly>
            <input id="confirm" name="verification_code">
        "#,
        );
        let get = |name| doc.element_by_id(name).unwrap();
        assert!(fillable(&doc, get("search")));
        for name in ["password", "auth", "card", "readonly", "confirm"] {
            assert!(!fillable(&doc, get(name)), "{name}");
        }
        assert!(words_match("今すぐ購入"));
        assert!(words_match("/checkout/confirm-order"));
        assert!(!words_match("More results"));
    }
}
