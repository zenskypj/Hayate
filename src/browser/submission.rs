use std::borrow::Cow;

use encoding_rs::Encoding;
use url::{Url, form_urlencoded::byte_serialize};

use crate::html::{NodeId, forms};

use super::{LoadError, Page, document_base, resource_address};

const MAX_BODY: usize = 1024 * 1024;

pub struct Submission {
    pub(super) url: Url,
    pub(super) post: Option<Post>,
    pub(super) secure: bool,
    pub(super) source: Url,
}

pub(super) struct Post {
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Submission {
    pub fn url(&self) -> &Url {
        &self.url
    }
}

impl Page {
    pub fn form_submission(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<Option<Submission>, LoadError> {
        let settings = self.preferences.clone();
        self.form_submission_with_search(form, submitter, &settings)
    }

    pub(crate) fn form_submission_with_search(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
        settings: &super::settings::Settings,
    ) -> Result<Option<Submission>, LoadError> {
        let doc = self.document();
        if !forms::is_html(doc.node(form), "form")
            || !doc
                .walk(crate::html::Document::ROOT)
                .any(|(id, _)| id == form)
            || submitter.is_some_and(|id| {
                !forms::is_submitter(doc, id)
                    || forms::disabled(doc, id)
                    || forms::owner(doc, id) != Some(form)
            })
        {
            return Ok(None);
        }
        if !self.document.submit(form, submitter).unwrap_or(false) {
            return Ok(None);
        }
        let doc = self.document();
        if forms::dialog_submission(doc, form, submitter) {
            let _ = self.document.submit_dialog(form, submitter);
            return Ok(None);
        }
        if !doc
            .walk(crate::html::Document::ROOT)
            .any(|(id, _)| id == form)
        {
            return Ok(None);
        }
        let node = doc.node(form);
        let attribute = |override_name, name| {
            submitter
                .and_then(|id| doc.node(id).attribute(override_name))
                .or_else(|| node.attribute(name))
        };
        let source = self.script_url();
        let base = document_base(doc, source);
        let target = attribute("formtarget", "target").or_else(|| {
            doc.walk(crate::html::Document::ROOT).find_map(|(_, node)| {
                forms::is_html(node, "base")
                    .then(|| node.attribute("target"))
                    .flatten()
            })
        });
        if target.is_some_and(|value| !value.is_empty() && !value.eq_ignore_ascii_case("_self")) {
            return Err(LoadError::UnsupportedForm);
        }
        let mut url = match attribute("formaction", "action")
            .filter(|value| !value.trim().is_empty())
        {
            Some("kaze:settings") if super::is_settings(source) => source.clone(),
            Some(super::HOME) if source.as_str() == super::HOME => source.clone(),
            Some(action) => resource_address(&base, action).ok_or(LoadError::UnsupportedForm)?,
            None if matches!(source.scheme(), "http" | "https") => source.clone(),
            None => return Err(LoadError::UnsupportedForm),
        };
        let secure = source.scheme() == "https";
        if secure && url.scheme() != "https" {
            return Err(LoadError::MixedContent);
        }
        let method = attribute("formmethod", "method").unwrap_or("");
        let posting = method.eq_ignore_ascii_case("post");
        let enctype = attribute("formenctype", "enctype").unwrap_or("");
        if posting && enctype.eq_ignore_ascii_case("multipart/form-data") {
            return Err(LoadError::UnsupportedForm);
        }
        let plain = posting && enctype.eq_ignore_ascii_case("text/plain");
        let encoding = node
            .attribute("accept-charset")
            .and_then(|labels| {
                labels
                    .split_ascii_whitespace()
                    .find_map(|label| Encoding::for_label(label.as_bytes()))
            })
            .unwrap_or(self.encoding)
            .output_encoding();
        let entries = self
            .document
            .forms()
            .entries(doc, form, submitter, encoding.name());
        if url.as_str() == super::HOME {
            if posting {
                return Err(LoadError::UnsupportedForm);
            }
            let input = entries.iter().find(|(name, _)| name == "q")
                .map_or("", |(_, value)| value.trim());
            if input.is_empty() {
                return Ok(None);
            }
            url = super::address_with_search(input, settings)?;
            return Ok(Some(Submission {
                url,
                post: None,
                secure,
                source: source.clone(),
            }));
        }
        let body = serialize(
            entries,
            encoding,
            plain,
            if posting { MAX_BODY } else { 64 * 1024 },
        )?;
        let post = if posting {
            Some(Post {
                content_type: if plain {
                    "text/plain"
                } else {
                    "application/x-www-form-urlencoded"
                },
                body,
            })
        } else {
            url.set_query(Some(
                std::str::from_utf8(&body).expect("URL encoding is ASCII"),
            ));
            None
        };
        Ok(Some(Submission {
            url,
            post,
            secure,
            source: source.clone(),
        }))
    }
}

fn serialize(
    entries: Vec<(String, String)>,
    encoding: &'static Encoding,
    plain: bool,
    limit: usize,
) -> Result<Vec<u8>, LoadError> {
    let mut body = Vec::new();
    for (name, value) in entries {
        let name = normalize(&name);
        let value = normalize(&value);
        if name
            .len()
            .saturating_add(value.len())
            .saturating_add(body.len())
            > limit
        {
            return Err(LoadError::Budget);
        }
        let name = encoding.encode(&name).0;
        let value = encoding.encode(&value).0;
        if plain {
            body.extend_from_slice(&name);
            body.push(b'=');
            body.extend_from_slice(&value);
            body.extend_from_slice(b"\r\n");
        } else {
            if !body.is_empty() {
                body.push(b'&');
            }
            body.extend(byte_serialize(&name).flat_map(str::bytes));
            body.push(b'=');
            body.extend(byte_serialize(&value).flat_map(str::bytes));
        }
        if body.len() > limit {
            return Err(LoadError::Budget);
        }
    }
    Ok(body)
}

fn normalize(value: &str) -> Cow<'_, str> {
    if !value.contains(['\r', '\n']) {
        return Cow::Borrowed(value);
    }
    let mut normalized = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                normalized.push_str("\r\n");
            }
            '\n' => normalized.push_str("\r\n"),
            _ => normalized.push(ch),
        }
    }
    Cow::Owned(normalized)
}
