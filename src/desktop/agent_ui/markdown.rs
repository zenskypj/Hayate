use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

fn escape(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\t' => out.push(ch),
            _ if !ch.is_control() => out.push(ch),
            _ => {}
        }
    }
}

// Only emit fixed Pango tags. Never load remote images or activate model-provided links.
pub(super) fn render(source: &str) -> String {
    let mut out = String::new();
    let mut lists = Vec::new();
    let mut links = Vec::new();
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { .. } => out.push_str("<span size=\"large\" weight=\"bold\">"),
                Tag::Strong => out.push_str("<b>"),
                Tag::Emphasis => out.push_str("<i>"),
                Tag::Strikethrough => out.push_str("<s>"),
                Tag::CodeBlock(_) => out.push_str("<tt>"),
                Tag::BlockQuote(_) => out.push_str("┃  "),
                Tag::List(index) => {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    lists.push(index);
                }
                Tag::Item => {
                    out.push_str(&"  ".repeat(lists.len().saturating_sub(1).min(8)));
                    if let Some(Some(n)) = lists.last_mut() {
                        out.push_str(&format!("{n}. "));
                        *n = n.saturating_add(1);
                    } else {
                        out.push_str("•  ");
                    }
                }
                Tag::Link { dest_url, .. } => {
                    links.push(dest_url);
                    out.push_str("<u>");
                }
                Tag::TableHead => out.push_str("<b>"),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => out.push_str("</span>\n"),
                TagEnd::Strong => out.push_str("</b>"),
                TagEnd::Emphasis => out.push_str("</i>"),
                TagEnd::Strikethrough => out.push_str("</s>"),
                TagEnd::CodeBlock => out.push_str("</tt>\n"),
                TagEnd::Paragraph => out.push_str(if lists.is_empty() { "\n\n" } else { "\n" }),
                TagEnd::List(_) => {
                    lists.pop();
                    if lists.is_empty() {
                        out.push('\n');
                    }
                }
                TagEnd::Item if !out.ends_with('\n') => out.push('\n'),
                TagEnd::Link => {
                    out.push_str("</u>");
                    if let Some(url) = links.pop() {
                        out.push_str(" (");
                        escape(&mut out, &url);
                        out.push(')');
                    }
                }
                TagEnd::TableHead => out.push_str("</b>\n"),
                TagEnd::TableCell => out.push_str("  │  "),
                TagEnd::TableRow | TagEnd::Table => out.push('\n'),
                _ => {}
            },
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                escape(&mut out, &text)
            }
            Event::Code(code) => {
                out.push_str("<tt>");
                escape(&mut out, &code);
                out.push_str("</tt>");
            }
            Event::HardBreak | Event::SoftBreak => out.push('\n'),
            Event::Rule => out.push_str("──────────\n"),
            Event::TaskListMarker(done) => out.push_str(if done { "☑ " } else { "☐ " }),
            _ => {}
        }
    }
    out.trim_end().to_owned()
}

#[test]
fn formats_and_escapes() {
    let s = render("## **例**\n\n1. `a & b`\n2. <b>unsafe</b>\n\n[link](https://example.org)");
    assert!(
        s.contains("<b>例</b>")
            && s.contains("1. <tt>a &amp; b</tt>")
            && s.contains("&lt;b&gt;unsafe")
            && !s.contains("<a ")
    );
}
