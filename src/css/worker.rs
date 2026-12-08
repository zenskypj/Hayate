use std::io;

use super::{Stylesheet, Token, syntax::stylesheet_from_tokens};

pub(crate) fn parse_isolated_stylesheet(source: &str) -> io::Result<Stylesheet> {
    if source.is_empty() {
        return Ok(Stylesheet::default());
    }
    // Each token consumes source bytes. This allows for the largest fixed token record,
    // JSON escaping and the newline while bounding output from the worker.
    let packet_limit = source.len().saturating_mul(128);
    let packet = crate::sandbox::capture(
        &["--tokenize-css".into(), "-".into()],
        source.as_bytes(),
        packet_limit,
    )?;
    let mut tokens = Vec::new();
    // Every token consumes at least one source byte. Decode records individually
    // so the worker cannot feed a nested component tree to the browser.
    let mut records = serde_json::Deserializer::from_slice(&packet).into_iter::<Token>();
    for record in records.by_ref().take(source.len()) {
        let token = record?;
        if matches!(token, Token::Open(ch) if !matches!(ch, '(' | '[' | '{'))
            || matches!(token, Token::Close(ch) if !matches!(ch, ')' | ']' | '}'))
        {
            return Err(io::Error::other("invalid stylesheet delimiter"));
        }
        tokens.push(token);
    }
    if records.next().is_some() {
        return Err(io::Error::other("stylesheet worker exceeded token limit"));
    }
    Ok(stylesheet_from_tokens(tokens))
}
