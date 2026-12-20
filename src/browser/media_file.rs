//! Shared HTML source selection and media-src policy for file playback.
use super::{Page, document_base, embed_policy::SourceLists, resource_address};
use crate::html::{Document, NodeId, forms};
use url::Url;

#[cfg(not(target_os = "android"))]
use super::video_service::MAX_SOURCE_BYTES;
#[cfg(target_os = "android")]
const MAX_SOURCE_BYTES: usize = 256 * 1024 * 1024;

impl Page {
    pub(super) fn playback_policy(&self) -> SourceLists {
        let mut policy = self.media_sources.clone();
        for (_, entry) in self.document().walk(Document::ROOT) {
            if forms::is_html(entry, "meta")
                && entry
                    .attribute("http-equiv")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("content-security-policy"))
                && let Some(value) = entry.attribute("content")
            {
                policy.add_media_policy(value);
            }
        }
        policy
    }

    pub(super) fn file_video_sources(&self, node: NodeId) -> Vec<Url> {
        let doc = self.document();
        let element = doc.node(node);
        let base = document_base(doc, &self.url);
        let resolve = |value: &str| {
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            if value.get(..5).is_some_and(|prefix| {
                prefix.eq_ignore_ascii_case("data:") || prefix.eq_ignore_ascii_case("blob:")
            }) {
                return (value.len() <= MAX_SOURCE_BYTES)
                    .then(|| Url::parse(value).ok())
                    .flatten();
            }
            resource_address(&base, value)
        };
        if let Some(src) = element.attribute("src") {
            return resolve(src).into_iter().collect();
        }
        doc.dom_children(node)
            .iter()
            .filter_map(|&id| {
                let child = doc.node(id);
                if !forms::is_html(child, "source") {
                    return None;
                }
                resolve(child.attribute("src")?)
            })
            .take(5)
            .collect()
    }

    #[cfg(target_os = "android")]
    pub(crate) fn android_media(
        &self,
        node: NodeId,
        network: &super::Network,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<super::download::Download, super::LoadError> {
        let policy = self.playback_policy();
        let mut load = super::Load::new(network, cancel, Some(self.url.clone()), false);
        load.media_sources = Some(&policy);
        for url in self.file_video_sources(node) {
            if !matches!(url.scheme(), "http" | "https") || !policy.allows(&self.url, &url) {
                continue;
            }
            let opened = match load.open(
                url,
                super::Kind::Video,
                self.url.scheme() == "https",
                None,
                false,
                None,
            ) {
                Ok(response) => response,
                Err(super::LoadError::Cancelled) => return Err(super::LoadError::Cancelled),
                Err(_) => continue,
            };
            if !(200..300).contains(&opened.status)
                || !matches!(
                    opened.media.mime.as_str(),
                    "video/mp4"
                        | "video/webm"
                        | "video/3gpp"
                        | "video/x-matroska"
                        | "audio/mpeg"
                        | "audio/mp4"
                        | "audio/ogg"
                        | "application/ogg"
                        | "audio/wav"
                        | "audio/x-wav"
                        | "audio/flac"
                        | "audio/aac"
                        | "audio/webm"
                )
            {
                continue;
            }
            let name = super::download::filename(&opened.url, None, None);
            return Ok(
                super::download::Download::new(name, opened.body.into_body())
                    .with_limit(MAX_SOURCE_BYTES as u64),
            );
        }
        Err(super::LoadError::UnsupportedMedia(
            "再生できる動画・音声ファイルがありません".into(),
        ))
    }
}
