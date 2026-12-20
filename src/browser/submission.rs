use std::borrow::Cow;

use encoding_rs::Encoding;
use url::{Url, form_urlencoded::byte_serialize};

use crate::html::{Document, NodeId, forms};

use super::{LoadError, Page, document_base, resource_address};

const MAX_BODY: usize = 1024 * 1024;

pub struct Submission {
    pub(super) url: Url,
    pub(super) post: Option<Post>,
    pub(super) secure: bool,
    pub(super) source: Url,
}

pub(super) struct Post {
    pub content_type: String,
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
        if !self
            .document
            .validate_form(form, submitter)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        if !self.document.submit(form, submitter).unwrap_or(false) {
            return Ok(None);
        }
        if forms::dialog_submission(self.document(), form, submitter) {
            let _ = self.document.submit_dialog(form, submitter);
            return Ok(None);
        }
        let prepared = prepare(
            self.document(),
            self.document.forms(),
            self.script_url(),
            self.encoding,
            form,
            submitter,
        )?;
        match prepared {
            Some(PreparedSubmission::Frame(node, submission)) => {
                self.document.queue_frame_submission(node, submission)?;
                Ok(None)
            }
            other => other
                .map(|submission| submission.resolve(settings))
                .transpose(),
        }
    }

    pub(crate) fn take_scripted_form_submission(
        &mut self,
        settings: &super::settings::Settings,
    ) -> Result<Option<Submission>, LoadError> {
        self.document
            .take_form_submission()
            .transpose()?
            .map(|submission| submission.resolve(settings))
            .transpose()
    }
}

pub(crate) enum PreparedSubmission {
    Navigate(Submission),
    Frame(NodeId, Submission),
    Search { query: String, source: Url },
}

impl PreparedSubmission {
    fn resolve(self, settings: &super::settings::Settings) -> Result<Submission, LoadError> {
        match self {
            Self::Navigate(submission) => Ok(submission),
            Self::Frame(..) => Err(LoadError::UnsupportedForm),
            Self::Search { query, source } => {
                let (url, term) = super::resolve_address(&query, |term| settings.search_url(term))?;
                if let Some(post) =
                    term.and_then(|term| super::hesearch::submission(settings, term))
                {
                    return Ok(post);
                }
                Ok(Submission {
                    url,
                    post: None,
                    secure: false,
                    source,
                })
            }
        }
    }
}

pub(crate) fn prepare(
    doc: &Document,
    state: &forms::FormState,
    source: &Url,
    encoding: &'static Encoding,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Result<Option<PreparedSubmission>, LoadError> {
    if !forms::ancestors(doc, form).any(|ancestor| ancestor == Document::ROOT) {
        return Ok(None);
    }
    let node = doc.node(form);
    let attribute = |override_name, name| {
        submitter
            .and_then(|id| doc.node(id).attribute(override_name))
            .or_else(|| node.attribute(name))
    };
    let base = document_base(doc, source);
    let target = attribute("formtarget", "target").or_else(|| {
        doc.walk(crate::html::Document::ROOT).find_map(|(_, node)| {
            forms::is_html(node, "base")
                .then(|| node.attribute("target"))
                .flatten()
        })
    });
    let frame = if let Some(name) =
        target.filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("_self"))
    {
        // Resolve the browsing context at submission time. Never promote an
        // absent, restricted or detached frame into a top-level navigation.
        if name.starts_with('_') {
            return Err(LoadError::UnsupportedForm);
        }
        let (id, entry) = doc
            .walk(Document::ROOT)
            .find(|(_, entry)| {
                forms::is_html(entry, "iframe") && entry.attribute("name") == Some(name)
            })
            .ok_or(LoadError::UnsupportedForm)?;
        if entry.attribute("sandbox").is_some() || entry.attribute("srcdoc").is_some() {
            return Err(LoadError::UnsupportedForm);
        }
        Some(id)
    } else {
        None
    };
    let navigate = |submission| match frame {
        Some(id) => PreparedSubmission::Frame(id, submission),
        None => PreparedSubmission::Navigate(submission),
    };
    let mut url = match attribute("formaction", "action").filter(|value| !value.trim().is_empty()) {
        Some("hayate:settings") if super::is_settings(source) => source.clone(),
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
    let multipart = posting && enctype.eq_ignore_ascii_case("multipart/form-data");
    let plain = posting && enctype.eq_ignore_ascii_case("text/plain");
    let encoding = node
        .attribute("accept-charset")
        .and_then(|labels| {
            labels
                .split_ascii_whitespace()
                .find_map(|label| Encoding::for_label(label.as_bytes()))
        })
        .unwrap_or(encoding)
        .output_encoding();
    if url.as_str() == super::HOME {
        if posting || frame.is_some() {
            return Err(LoadError::UnsupportedForm);
        }
        let entries = state.entries(doc, form, submitter, encoding.name());
        let input = entries
            .iter()
            .find(|(name, _)| name == "q")
            .map_or("", |(_, value)| value.trim());
        if input.is_empty() {
            return Ok(None);
        }
        return Ok(Some(PreparedSubmission::Search {
            query: input.to_owned(),
            source: source.clone(),
        }));
    }
    if multipart {
        let entries = state.entry_list(doc, form, submitter, encoding.name());
        let (body, content_type) =
            forms::multipart::encode(&entries, encoding).map_err(|_| LoadError::Budget)?;
        return Ok(Some(navigate(Submission {
            url,
            post: Some(Post { body, content_type }),
            secure,
            source: source.clone(),
        })));
    }
    let body = serialize(
        state.entries(doc, form, submitter, encoding.name()),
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
            }
            .into(),
            body,
        })
    } else {
        url.set_query(Some(
            std::str::from_utf8(&body).expect("URL encoding is ASCII"),
        ));
        None
    };
    Ok(Some(navigate(Submission {
        url,
        post,
        secure,
        source: source.clone(),
    })))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_submit_with_an_image_button_serializes_default_coordinates() {
        let mut page = Page::internal(
            Url::parse("https://example.test/form").unwrap(),
            r#"<form action="/submit"><input type="image" name="send"></form>"#.into(),
        );
        page.scripts()
            .evaluate(
                "document.querySelector('form').requestSubmit(document.querySelector('input'))",
            )
            .unwrap();
        let submission = page
            .take_scripted_form_submission(&Default::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            submission.url().as_str(),
            "https://example.test/submit?send.x=0&send.y=0"
        );
    }

    #[test]
    fn forms_multipart_submission_preserves_binary_files_and_checks_validity_before_submit() {
        let mut page = Page::internal(Url::parse("https://example.test/form").unwrap(),
            r#"<form id=f method=post enctype=multipart/form-data action=/upload><input id=t name=text required><input id=u name=upload type=file></form><script>let submitted=0;document.getElementById('f').addEventListener('submit',()=>submitted++);</script>"#.into());
        let form = page.document().element_by_id("f").unwrap();
        assert!(page.form_submission(form, None).unwrap().is_none());
        assert_eq!(
            page.scripts().evaluate("submitted").unwrap(),
            crate::js::Value::Number(0.0)
        );
        let text = page.document().element_by_id("t").unwrap();
        let upload = page.document().element_by_id("u").unwrap();
        page.scripts().edit_control(text, "hello".into()).unwrap();
        page.scripts()
            .select_files(
                upload,
                vec![forms::SelectedFile {
                    name: "data.bin".into(),
                    mime: "application/octet-stream".into(),
                    modified: 0,
                    bytes: vec![0, 255, 32].into(),
                }],
            )
            .unwrap();
        let submission = page.form_submission(form, None).unwrap().unwrap();
        assert_eq!(submission.url.as_str(), "https://example.test/upload");
        let post = submission.post.unwrap();
        assert!(
            post.content_type
                .starts_with("multipart/form-data; boundary=")
        );
        assert!(post.body.windows(3).any(|bytes| bytes == [0, 255, 32]));
        assert!(String::from_utf8_lossy(&post.body).contains("filename=\"data.bin\""));
        assert_eq!(
            page.scripts().evaluate("submitted").unwrap(),
            crate::js::Value::Number(1.0)
        );
    }
}
