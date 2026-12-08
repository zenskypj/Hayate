//! XHTML uses XML tokenization and element creation instead of HTML error recovery.

use std::{error::Error, fmt};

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
            Self::InvalidEncoding => f.write_str("XHTML の文字エンコーディングが無効です。"),
            Self::InternalDtd => f.write_str("XHTML の内部 DTD には対応していません。"),
            Self::Syntax(error) => write!(f, "XHTML の構文エラーです。{error}"),
        }
    }
}

impl Error for XhtmlError {}

pub(crate) fn parse_xhtml(source: &str) -> Result<Document, XhtmlError> {
    if has_internal_dtd(source) {
        return Err(XhtmlError::InternalDtd);
    }
    let parsed = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )
    .map_err(XhtmlError::Syntax)?;
    let mut document = Document::new_xml();
    let mut pending = parsed
        .root()
        .children()
        .rev()
        .map(|node| (Document::ROOT, node))
        .collect::<Vec<_>>();
    while let Some((parent, node)) = pending.pop() {
        let kind = match node.node_type() {
            roxmltree::NodeType::Element => {
                let tag = node.tag_name();
                let namespace = match tag.namespace() {
                    Some("http://www.w3.org/1999/xhtml") => Namespace::Html,
                    Some("http://www.w3.org/2000/svg") => Namespace::Svg,
                    Some("http://www.w3.org/1998/Math/MathML") => Namespace::MathMl,
                    _ => Namespace::Other,
                };
                let attributes = node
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
        if template {
            parent = document.insert(parent, None, NodeKind::Fragment);
        }
        pending.extend(node.children().rev().map(|child| (parent, child)));
    }
    document.initialize_selected_contents();
    Ok(document)
}

// Preserve external document type identifiers for validation without loading their DTD.
// Reject internal subsets before invoking the XML reader so entity expansion stays disabled.
fn has_internal_dtd(source: &str) -> bool {
    let mut source = source.trim_start_matches('\u{feff}');
    loop {
        source = source.trim_start_matches([' ', '\t', '\n', '\r']);
        if let Some(comment) = source.strip_prefix("<!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                return false;
            };
            source = rest;
        } else if let Some(instruction) = source.strip_prefix("<?") {
            let Some((_, rest)) = instruction.split_once("?>") else {
                return false;
            };
            source = rest;
        } else {
            break;
        }
    }
    let Some(declaration) = source.strip_prefix("<!DOCTYPE") else {
        return false;
    };
    let mut quote = None;
    for character in declaration.chars() {
        match quote {
            Some(end) if character == end => quote = None,
            Some(_) => {}
            None => match character {
                '"' | '\'' => quote = Some(character),
                '[' => return true,
                '>' => return false,
                _ => {}
            },
        }
    }
    false
}
