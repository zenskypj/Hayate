use crate::hash::HashMap;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use url::Url;

use super::{Kind, Load, RequestPolicy, embed_policy::SourceLists, resource_address};
use crate::{
    html::{Document, Namespace, Node, NodeId},
    layout::svg::Sprite,
};

pub(super) const MAX_SPRITE_BYTES: usize = 256 * 1024;
const MAX_SPRITES: usize = 16;
const MAX_REFERENCES: usize = 1024;

#[derive(Clone)]
pub(crate) struct SvgUse {
    pub href: String,
    pub target: String,
    pub definitions: Arc<str>,
}

#[derive(Clone, Default)]
pub(crate) struct SvgUses {
    pub(super) policy: SourceLists,
    pub uses: Arc<HashMap<NodeId, SvgUse>>,
    key: Option<(u64, Url)>,
    sprites: HashMap<Url, Option<Arc<Sprite>>>,
    retry_at: Option<Instant>,
}

impl SvgUses {
    pub(crate) fn get(&self, id: NodeId, node: &Node) -> Option<&SvgUse> {
        let reference = self.uses.get(&id)?;
        (node
            .attribute("href")
            .or_else(|| node.attribute("xlink:href"))?
            == reference.href)
            .then_some(reference)
    }

    pub(super) fn refresh(
        &mut self,
        load: &mut Load<'_>,
        document: &Document,
        page: &Url,
        base: &Url,
    ) {
        let now = Instant::now();
        let key = (document.revision, base.clone());
        let retry = self.retry_at.is_some_and(|deadline| now >= deadline);
        if self.key.as_ref() == Some(&key) && !retry {
            return;
        }
        if retry {
            self.sprites.retain(|_, sprite| sprite.is_some());
        }

        let mut policy = self.policy.clone();
        if let Some((head, _)) = document.walk(Document::ROOT).find(|(_, node)| {
            node.namespace() == Some(Namespace::Html) && node.name() == Some("head")
        }) {
            for (_, node) in document.walk(head) {
                if node.namespace() == Some(Namespace::Html)
                    && node.name() == Some("meta")
                    && node
                        .attribute("http-equiv")
                        .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
                    && let Some(value) = node.attribute("content")
                {
                    policy.add_image_policy(value);
                }
            }
        }

        let mut current = HashMap::default();
        let mut definitions = HashMap::default();
        let mut uses = HashMap::default();
        for (id, node) in document.walk(Document::ROOT) {
            if node.namespace() != Some(Namespace::Svg) || node.name() != Some("use") {
                continue;
            }
            let Some(href) = node
                .attribute("href")
                .or_else(|| node.attribute("xlink:href"))
            else {
                continue;
            };
            let reference = href.trim();
            if reference.starts_with('#') || reference.is_empty() || reference.len() > 2048 {
                continue;
            }
            let Some(mut url) = resource_address(base, reference) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https")
                || url.origin() != page.origin()
                || !policy.allows(page, &url)
            {
                continue;
            }
            let Some(fragment) = url
                .fragment()
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
            else {
                continue;
            };
            url.set_fragment(None);
            if current.len() >= MAX_SPRITES && !current.contains_key(&url) {
                continue;
            }
            let sprite = current.entry(url.clone()).or_insert_with(|| {
                self.sprites.get(&url).cloned().unwrap_or_else(|| {
                    let kind = Kind::SvgUse;
                    let opened = load
                        .open(
                            url.clone(),
                            kind,
                            page.scheme() == "https",
                            None,
                            false,
                            Some(RequestPolicy::SvgUse(page, &policy)),
                        )
                        .ok()?;
                    if opened.media.mime != "image/svg+xml" {
                        return None;
                    }
                    let response = load.read(kind, opened).ok()?;
                    let source = response.media.text(&response.data, encoding_rs::UTF_8);
                    Sprite::parse(&source, url.as_str()).map(Arc::new)
                })
            });
            let Some(sprite) = sprite else { continue };
            let definition = definitions
                .entry((url, fragment.clone()))
                .or_insert_with(|| sprite.definition(&fragment));
            if let Some((target, definitions)) = definition {
                uses.insert(
                    id,
                    SvgUse {
                        href: href.to_owned(),
                        target: target.clone(),
                        definitions: Arc::clone(definitions),
                    },
                );
                if uses.len() >= MAX_REFERENCES {
                    break;
                }
            }
        }
        self.retry_at = current
            .values()
            .any(Option::is_none)
            .then(|| now + Duration::from_secs(10));
        self.sprites = current;
        self.uses = Arc::new(uses);
        self.key = Some(key);
    }
}
