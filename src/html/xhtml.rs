//! XHTML uses XML tokenization and element creation instead of HTML error recovery.

use std::{
    borrow::Cow,
    error::Error,
    fmt::{self, Write},
};

use super::{Attribute, AttributeNamespace, Document, Namespace, NodeKind};

const MAX_XML_NODES: u32 = 100_000;

#[derive(Debug)]
pub(crate) enum XhtmlError {
    InvalidEncoding,
    InternalDtd,
    Syntax(roxmltree::Error),
}

impl fmt::Display for XhtmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEncoding => f.write_str(crate::ui!(
                "XHTML の文字エンコーディングが無効です。",
                "Invalid XHTML character encoding."
            )),
            Self::InternalDtd => f.write_str(crate::ui!(
                "XHTML の内部 DTD には対応していません。",
                "Internal DTDs in XHTML are unsupported."
            )),
            Self::Syntax(error) => crate::ui_write!(
                f,
                "XHTML の構文エラーです。{error}",
                "XHTML syntax error: {error}"
            ),
        }
    }
}

impl Error for XhtmlError {}

pub(crate) fn parse_xhtml(source: &str) -> Result<Document, XhtmlError> {
    parse_xml_with_scripts(source, Document::new_xml(), |_, _| None)
}

pub(crate) fn parse_xml_with_scripts(
    source: &str,
    mut document: Document,
    mut script: impl FnMut(&mut Document, super::NodeId) -> Option<String>,
) -> Result<Document, XhtmlError> {
    let expanded = expand_html_references(source)?;
    let source = expanded.as_ref();
    let parsed = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )
    .map_err(XhtmlError::Syntax)?;
    document.set_xml_mode();
    let mut pending = parsed
        .root()
        .children()
        .rev()
        .map(|node| (Document::ROOT, node, false, false))
        .collect::<Vec<_>>();
    // A close marker fires only after the text and CDATA of the script
    // have been inserted. Later siblings are invisible to parser-blocking JS.
    while let Some((parent, node, closing, inert)) = pending.pop() {
        if closing {
            let mut ancestor = parent;
            while let Some(next) = document.dom_parent(ancestor) {
                ancestor = next;
            }
            if ancestor == Document::ROOT {
                script(&mut document, parent);
            }
            continue;
        }
        let kind = match node.node_type() {
            roxmltree::NodeType::Element => {
                let tag = node.tag_name();
                let namespace = Namespace::from_uri(tag.namespace().unwrap_or_default());
                let mut attributes: Vec<_> = node
                    .attributes()
                    .map(|attribute| {
                        let namespace = attribute.namespace().map(AttributeNamespace::from_uri);
                        Attribute {
                            name: source[attribute.range_qname()].to_owned(),
                            value: attribute.value().to_owned(),
                            namespace,
                        }
                    })
                    .collect();
                // roxmltree reports in-scope namespaces separately from
                // attributes. Materialize declarations introduced here only.
                for ns in node.namespaces() {
                    if node.parent_element().is_some_and(|parent| {
                        parent.lookup_namespace_uri(ns.name()) == Some(ns.uri())
                    }) {
                        continue;
                    }
                    attributes.push(Attribute {
                        namespace: Some(AttributeNamespace::Xmlns),
                        name: ns
                            .name()
                            .map_or_else(|| "xmlns".to_owned(), |prefix| format!("xmlns:{prefix}")),
                        value: ns.uri().to_owned(),
                    });
                }
                NodeKind::Element {
                    namespace,
                    name: tag.name().to_owned(),
                    attributes,
                }
            }
            roxmltree::NodeType::Text => NodeKind::Text(node.text().unwrap_or("").to_owned()),
            roxmltree::NodeType::Comment => NodeKind::Comment(node.text().unwrap_or("").to_owned()),
            roxmltree::NodeType::PI => {
                let instruction = node.pi().unwrap();
                NodeKind::ProcessingInstruction {
                    target: instruction.target.to_owned(),
                    data: instruction.value.unwrap_or("").to_owned(),
                }
            }
            roxmltree::NodeType::Root => unreachable!(),
        };
        let template = matches!(&kind, NodeKind::Element { namespace: Namespace::Html, name, .. } if name == "template");
        let mut parent = document.insert(parent, None, kind);
        if node.is_element() {
            // Multiple prefixes may denote the same URI. The source QName
            // identifies the prefix actually used on this element.
            let qualified = source[node.range().start + 1..]
                .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
                .next()
                .unwrap_or_default();
            let prefix = qualified.split_once(':').map(|(prefix, _)| prefix);
            if prefix.is_some() || document.node(parent).namespace() == Some(Namespace::Other) {
                document.set_node_namespace(parent, node.tag_name().namespace(), prefix);
            }
        }
        if !inert
            && document.node(parent).name() == Some("script")
            && matches!(
                document.node(parent).namespace(),
                Some(Namespace::Html | Namespace::Svg)
            )
        {
            pending.push((parent, node, true, false));
        }
        if template {
            parent = document.insert(parent, None, NodeKind::Fragment);
        }
        pending.extend(
            node.children()
                .rev()
                .map(|child| (parent, child, false, inert || template)),
        );
    }
    document.initialize_selected_contents();
    Ok(document)
}

// Preserve external document type identifiers for validation without loading their DTD.
// Reject internal subsets before invoking the XML reader so entity expansion stays disabled.
fn external_doctype(source: &str) -> Result<Option<(&str, &str)>, XhtmlError> {
    let mut source = source.trim_start_matches('\u{feff}');
    loop {
        source = source.trim_start_matches([' ', '\t', '\n', '\r']);
        if let Some(comment) = source.strip_prefix("<!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                return Ok(None);
            };
            source = rest;
        } else if let Some(instruction) = source.strip_prefix("<?") {
            let Some((_, rest)) = instruction.split_once("?>") else {
                return Ok(None);
            };
            source = rest;
        } else {
            break;
        }
    }
    let Some(declaration) = source.strip_prefix("<!DOCTYPE") else {
        return Ok(None);
    };
    let mut quote = None;
    for (index, character) in declaration.char_indices() {
        match quote {
            Some(end) if character == end => quote = None,
            Some(_) => {}
            None => match character {
                '"' | '\'' => quote = Some(character),
                '[' => return Err(XhtmlError::InternalDtd),
                '>' => return Ok(Some((&declaration[..index], &declaration[index + 1..]))),
                _ => {}
            },
        }
    }
    Ok(None)
}

// HTML's XML parser recognizes precisely these public identifiers. The
// matching entity set is compiled into the HTML tokenizer, so an external
// resource or an author-supplied declaration is never used here.
// https://html.spec.whatwg.org/multipage/xhtml.html#parsing-xhtml-documents
fn has_html_entities(doctype: &str) -> bool {
    let Some((_, external)) = doctype.trim_start().split_once(char::is_whitespace) else {
        return false;
    };
    let Some(public) = external.trim_start().strip_prefix("PUBLIC") else {
        return false;
    };
    let public = public.trim_start();
    let Some(quote @ ('"' | '\'')) = public.chars().next() else {
        return false;
    };
    let Some((name, _)) = public[1..].split_once(quote) else {
        return false;
    };
    matches!(
        name,
        "-//W3C//DTD XHTML 1.0 Transitional//EN"
            | "-//W3C//DTD XHTML 1.1//EN"
            | "-//W3C//DTD XHTML 1.0 Strict//EN"
            | "-//W3C//DTD XHTML 1.0 Frameset//EN"
            | "-//W3C//DTD XHTML Basic 1.0//EN"
            | "-//W3C//DTD XHTML 1.1 plus MathML 2.0//EN"
            | "-//W3C//DTD XHTML 1.1 plus MathML 2.0 plus SVG 1.1//EN"
            | "-//W3C//DTD MathML 2.0//EN"
            | "-//WAPFORUM//DTD XHTML Mobile 1.0//EN"
            | "-//WAPFORUM//DTD XHTML Mobile 1.1//EN"
            | "-//WAPFORUM//DTD XHTML Mobile 1.2//EN"
    )
}

fn expand_html_references(source: &str) -> Result<Cow<'_, str>, XhtmlError> {
    let Some((_, mut rest)) = external_doctype(source)?.filter(|(d, _)| has_html_entities(d))
    else {
        return Ok(Cow::Borrowed(source));
    };
    let mut output = String::new();
    let mut start = source;
    while let Some(index) = rest.find(['&', '<']) {
        rest = &rest[index..];
        let terminator = if rest.starts_with("<!--") {
            Some("-->")
        } else if rest.starts_with("<![CDATA[") {
            Some("]]>")
        } else if rest.starts_with("<?") {
            Some("?>")
        } else {
            None
        };
        if let Some(terminator) = terminator {
            let Some((_, next)) = rest.split_once(terminator) else {
                break;
            };
            rest = next;
            continue;
        }
        if let Some(name) = rest.strip_prefix('&')
            && let Some((n, text)) = super::tokenizer::named_reference(name, false)
            && name.as_bytes()[n - 1] == b';'
            && !matches!(&name[..n], "amp;" | "lt;" | "gt;" | "apos;" | "quot;")
        {
            // Numeric references cannot become markup, quotes or new
            // references when the XML parser consumes them.
            output.push_str(&start[..start.len() - rest.len()]);
            for ch in text.chars() {
                write!(output, "&#{};", ch as u32).unwrap();
            }
            rest = &name[n..];
            start = rest;
        } else {
            rest = &rest[1..];
        }
    }
    if output.is_empty() {
        Ok(Cow::Borrowed(source))
    } else {
        output.push_str(start);
        Ok(Cow::Owned(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_entities_are_local_and_only_apply_to_xml_text_and_attributes() {
        let xml = r#"<?xml version="1.0"?><!-- &copy; -->
            <!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "about:invalid">
            <html xmlns="http://www.w3.org/1999/xhtml" title="&nbsp;&QUOT;">
            <?test &copy;?>&copy;&NotEqualTilde;&amp;nbsp;<![CDATA[&copy;]]></html>"#;
        let expanded = expand_html_references(xml).unwrap();
        assert!(expanded.contains("title=\"&#160;&#34;\""));
        assert!(
            expanded.contains("<?test &copy;?>&#169;&#8770;&#824;&amp;nbsp;<![CDATA[&copy;]]>")
        );
        assert!(parse_xhtml(xml).is_ok());
        assert!(parse_xhtml(&xml.replace("Strict", "Unrecognized")).is_err());
        assert!(parse_xhtml(&xml.replace("&nbsp;", "&nbsp")).is_err());
        assert!(parse_xhtml("<p>&nbsp;</p>").is_err());
        assert!(matches!(
            parse_xhtml("<!DOCTYPE p [<!ENTITY a 'x'>]><p>&a;</p>"),
            Err(XhtmlError::InternalDtd)
        ));
    }
}
