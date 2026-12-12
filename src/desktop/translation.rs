//! Translation snapshots stay in the page worker. Only rendered text and
//! opaque, batch-local indices cross the model boundary.
use crate::{
    html::{Document, NodeId, NodeKind, forms},
    layout::{FragmentKind, LayoutPage},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Span {
    pub id: usize,
    pub text: String,
}

struct Part {
    node: NodeId,
    block: NodeId,
    source: String,
    visible: bool,
    offset: usize,
    translated: String,
}

impl Part {
    // Keep a long text node atomic: apply it only after all chunks validate.
    fn chunk(&self) -> &str {
        let remaining = &self.source[self.offset..];
        let Some((limit, _)) = remaining.char_indices().nth(1800) else {
            return remaining;
        };
        let candidate = &remaining[..limit];
        let end = candidate
            .char_indices()
            .rev()
            .find(|(i, c)| {
                *i > limit / 2
                    && (c.is_whitespace() || matches!(c, '。' | '！' | '？' | '.' | '!' | '?'))
            })
            .map_or(limit, |(i, c)| i + c.len_utf8());
        &remaining[..end]
    }
}

fn block(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut block = None;
    for parent in forms::ancestors(doc, id) {
        let node = doc.node(parent);
        if matches!(
            node.name(),
            Some(
                "input"
                    | "textarea"
                    | "select"
                    | "option"
                    | "button"
                    | "iframe"
                    | "frame"
                    | "script"
                    | "style"
                    | "pre"
                    | "code"
                    | "kbd"
                    | "samp"
                    | "svg"
                    | "math"
                    | "template"
                    | "noscript"
            )
        ) || node.attribute("contenteditable").is_some()
            || node.attribute("hidden").is_some()
            || node
                .attribute("translate")
                .is_some_and(|v| v.eq_ignore_ascii_case("no"))
            || node
                .attribute("class")
                .is_some_and(|v| v.split_whitespace().any(|s| s == "notranslate"))
            || node.attribute("aria-hidden") == Some("true")
            || matches!(
                node.attribute("role"),
                Some("textbox" | "searchbox" | "combobox")
            )
        {
            return None;
        }
        if matches!(
            node.name(),
            Some(
                "p" | "div"
                    | "li"
                    | "td"
                    | "th"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "blockquote"
                    | "section"
                    | "article"
                    | "body"
            )
        ) {
            block.get_or_insert(parent);
        }
    }
    block.or(doc.node(id).parent)
}

fn parts(doc: &Document, layout: &LayoutPage, top: f64, height: f64) -> Vec<Part> {
    let mut order = Vec::new();
    let mut rendered = HashMap::<NodeId, (String, bool)>::new();
    for (rect, f) in layout.fragments() {
        let (Some(id), FragmentKind::Text(t)) = (f.node, &f.kind) else {
            continue;
        };
        if !t.searchable || t.color.3 == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            continue;
        }
        let (text, visible) = rendered.entry(id).or_insert_with(|| {
            order.push(id);
            Default::default()
        });
        text.extend(t.text.chars().filter(|c| !c.is_whitespace()));
        *visible |= rect.bottom() > top && rect.y < top + height;
    }
    let mut groups = Vec::<Vec<Part>>::new();
    for node in order {
        let NodeKind::Text(source) = &doc.node(node).kind else {
            continue;
        };
        let (painted, visible) = rendered.remove(&node).unwrap();
        if painted.is_empty()
            || !painted.chars().any(char::is_alphabetic)
            || doc
                .translations
                .get(&node)
                .is_some_and(|(s, _)| s == source)
            || !source
                .chars()
                .filter(|c| !c.is_whitespace())
                .eq(painted.chars())
        {
            continue;
        }
        let Some(block) = block(doc, node) else {
            continue;
        };
        if groups.last().is_none_or(|g| g[0].block != block) {
            groups.push(Vec::new())
        }
        groups.last_mut().unwrap().push(Part {
            node,
            block,
            source: source.clone(),
            offset: 0,
            translated: String::new(),
            visible,
        });
    }
    groups.sort_by_key(|g| !g.iter().any(|part| part.visible));
    groups.into_iter().flatten().collect()
}

#[derive(Default)]
pub(super) struct Translation {
    document: u64,
    url: String,
    waiting: VecDeque<Part>,
    batch: Vec<Part>,
    pub token: u64,
    pub applied: usize,
    pub skipped: usize,
    pub more: usize,
}

impl Translation {
    pub fn start(
        &mut self,
        document: u64,
        url: &str,
        doc: &Document,
        layout: &LayoutPage,
        top: f64,
        height: f64,
    ) {
        *self = Self {
            document,
            url: url.to_owned(),
            ..Default::default()
        };
        let mut left = 24000;
        for part in parts(doc, layout, top, height) {
            let len = part.source.chars().count();
            if len > 24000 {
                self.skipped += 1;
                continue;
            }
            if len > left {
                self.more += len;
                continue;
            }
            left -= len;
            self.waiting.push_back(part);
        }
    }
    pub fn current(&self, document: u64, url: &str, token: u64) -> bool {
        self.document == document
            && self.url == url
            && token == self.token
            && !self.batch.is_empty()
    }
    pub fn next(&mut self, token: u64, doc: &Document, layout: &LayoutPage) -> Vec<Span> {
        self.token = token;
        if self.waiting.is_empty() {
            return vec![];
        }
        let valid = parts(doc, layout, 0., 0.)
            .into_iter()
            .map(|p| (p.node, p.source))
            .collect::<HashMap<_, _>>();
        let mut count = 0;
        while let Some(part) = self.waiting.front() {
            let n = part.source[part.offset..].chars().count();
            if !self.batch.is_empty() && (count + n > 1800 || self.batch.len() >= 48) {
                break;
            }
            let part = self.waiting.pop_front().unwrap();
            if valid.get(&part.node) != Some(&part.source) {
                self.skipped += 1;
                continue;
            }
            count += n;
            self.batch.push(part);
        }
        self.batch
            .iter()
            .enumerate()
            .map(|(id, p)| Span {
                id,
                text: p.chunk().trim().into(),
            })
            .collect()
    }
    pub fn apply(
        &mut self,
        doc: &Document,
        layout: &LayoutPage,
        reply: &str,
    ) -> Vec<(NodeId, (String, String))> {
        let Ok(spans) = serde_json::from_str::<Vec<Span>>(reply) else {
            self.skipped += self.batch.len();
            self.batch.clear();
            return vec![];
        };
        let valid = parts(doc, layout, 0., 0.)
            .into_iter()
            .map(|p| (p.node, (p.block, p.source)))
            .collect::<HashMap<_, _>>();
        let mut translated = vec![None; self.batch.len()];
        let mut bad = std::collections::HashSet::new();
        for span in spans {
            let Some(p) = self.batch.get(span.id) else {
                self.skipped += self.batch.len();
                self.batch.clear();
                return vec![];
            };
            let text = span.text.trim();
            if text.is_empty()
                || text.contains('\0')
                || translated[span.id].replace(text.to_owned()).is_some()
            {
                bad.insert(p.block);
            }
        }
        for (part, text) in self.batch.iter().zip(&translated) {
            if text.is_none()
                || valid
                    .get(&part.node)
                    .is_none_or(|(b, s)| *b != part.block || s != &part.source)
            {
                bad.insert(part.block);
            }
        }
        let mut out = Vec::new();
        for (mut part, text) in self.batch.drain(..).zip(translated) {
            if bad.contains(&part.block) {
                self.skipped += 1;
                continue;
            }
            let s = part.chunk();
            let len = s.len();
            let value = format!(
                "{}{}{}",
                &s[..s.len() - s.trim_start().len()],
                text.unwrap(),
                &s[s.trim_end().len()..]
            );
            part.translated.push_str(&value);
            part.offset += len;
            if part.offset < part.source.len() {
                self.waiting.push_front(part);
                continue;
            }
            out.push((part.node, (part.source, part.translated)));
            self.applied += 1;
        }
        out
    }
}

pub(super) fn anchor(layout: &LayoutPage, top: f64) -> Option<(NodeId, f64)> {
    let (rect, f) = layout.fragments().find(|(r, f)| {
        r.bottom() > top && f.node.is_some() && matches!(f.kind, FragmentKind::Text(_))
    })?;
    let id = f.node?;
    let y = layout
        .fragments()
        .find(|(_, f)| f.node == Some(id))
        .map_or(rect.y, |(r, _)| r.y);
    Some((id, top - y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        css::{Font, Viewport},
        layout::{TextMeasurer, TextMetrics, layout},
    };
    struct Metrics;
    impl TextMeasurer for Metrics {
        fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
            TextMetrics {
                advance: text.chars().count() as f64 * font.size / 2.,
                ascent: font.size * 0.75,
                descent: font.size * 0.25,
            }
        }
    }
    fn paint(doc: &Document) -> LayoutPage {
        layout(
            doc,
            Viewport {
                width: 300.,
                height: 150.,
            },
            &mut Metrics,
        )
    }
    #[test]
    fn translated_layout_preserves_dom_and_link_and_reflows() {
        let mut doc = crate::html::parse(
            "<p>Hello <a href='/'>world</a></p><pre>secret</pre><p hidden>hidden</p><code>skip</code><div contenteditable>draft</div><p translate=no>no</p><textarea>password</textarea>",
        );
        let source = doc.text_content(Document::ROOT);
        let before = paint(&doc);
        let mut t = Translation::default();
        t.start(1, "a", &doc, &before, 0., 150.);
        let spans = t.next(10, &doc, &before);
        assert_eq!(
            spans.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["Hello", "world"]
        );
        assert!(!t.current(2, "a", 10));
        assert!(!t.current(1, "b", 10));
        assert!(!t.current(1, "a", 11));
        let changes=t.apply(&doc,&before,r#"[{"id":1,"text":"<b>世界</b>"},{"id":0,"text":"あいうえおかきくけこあいうえおかきくけこあいうえおかきくけこあいうえおかきくけこ"}]"#);
        assert_eq!(changes.len(), 2);
        let link = changes[1].0;
        doc.translations.extend(changes);
        assert_eq!(source, doc.text_content(Document::ROOT));
        let after = paint(&doc);
        assert!(after.fragments().any(|(_, f)| f.node == Some(link)
            && matches!(&f.kind,FragmentKind::Text(t) if t.text.contains("世界"))));
        assert!(after.container.height >= before.container.height);
        doc.translations.clear();
        assert!(
            paint(&doc)
                .fragments()
                .any(|(_, f)| matches!(&f.kind,FragmentKind::Text(t) if t.text=="world"))
        );
    }
    #[test]
    fn long_nodes_are_committed_only_after_the_last_chunk() {
        let doc = crate::html::parse(&format!("<p>{}</p>", "Hello world. ".repeat(180)));
        let layout = paint(&doc);
        let mut t = Translation::default();
        t.start(1, "a", &doc, &layout, 0., 150.);
        let first = t.next(1, &doc, &layout);
        assert_eq!(first.len(), 1);
        assert!(first[0].text.chars().count() <= 1800);
        assert!(
            t.apply(&doc, &layout, r#"[{"id":0,"text":"first"}]"#)
                .is_empty()
        );
        assert_eq!(t.next(2, &doc, &layout).len(), 1);
        let output = t.apply(&doc, &layout, r#"[{"id":0,"text":"second"}]"#);
        assert_eq!(output[0].1.1.trim(), "first second");
    }

    #[test]
    fn reject_invalid_ids_and_changed_text() {
        for reply in [
            r#"[{"id":0,"text":"a"},{"id":0,"text":"b"}]"#,
            r#"[{"id":2,"text":"a"}]"#,
            "[]",
            "HTML",
            r#"[{"id":0,"text":"ok","html":"ignored"}]"#,
        ] {
            let doc = crate::html::parse("<p>Hello</p>");
            let page = paint(&doc);
            let mut t = Translation::default();
            t.start(1, "a", &doc, &page, 0., 150.);
            assert_eq!(t.next(1, &doc, &page).len(), 1);
            assert!(t.apply(&doc, &page, reply).is_empty());
        }
        let mut doc = crate::html::parse("<p>Hello</p>");
        let page = paint(&doc);
        let mut t = Translation::default();
        t.start(1, "a", &doc, &page, 0., 150.);
        t.next(1, &doc, &page);
        doc.replace_text(t.batch[0].node, "new".into());
        assert!(
            t.apply(&doc, &page, r#"[{"id":0,"text":"late"}]"#)
                .is_empty()
        );
    }
}
