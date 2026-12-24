pub(crate) mod canvas;
pub(crate) mod forms;
pub(crate) mod numbers;
mod tokenizer;
mod tree;
mod xhtml;

pub use tokenizer::{Attribute, AttributeNamespace, Tag, TextMode, Token, Tokenizer};
pub(crate) use tree::{
    AttributeHandle, AttributeState, CssomRule, CssomSheet, CustomElementMutation, InsertPosition,
    LiveCursor, MediaState, Mutation, MutationRecord, Nodes, ObserverKey, ObserverOptions,
    TreeError, parse_srcdoc, parse_with_initial_document,
};
pub use tree::{
    Document, FragmentContext, Namespace, Node, NodeId, NodeKind, parse, parse_fragment,
    parse_input,
};
pub(crate) use xhtml::{XhtmlError, parse_xhtml, parse_xml_with_scripts};

pub(crate) fn decode_fragment(value: &str) -> String {
    let mut decoded = Vec::new();
    let mut bytes = value.bytes().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let mut lookahead = bytes.clone();
            let digit = |value: u8| char::from(value).to_digit(16);
            if let (Some(a), Some(b)) = (
                lookahead.next().and_then(digit),
                lookahead.next().and_then(digit),
            ) {
                decoded.push((a * 16 + b) as u8);
                bytes = lookahead;
                continue;
            }
        }
        decoded.push(byte);
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
