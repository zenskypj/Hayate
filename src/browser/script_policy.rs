use std::sync::Arc;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use sha2::{Digest, Sha256, Sha384, Sha512};
use ureq::http::HeaderMap;
use url::Url;

use super::embed_policy::{matches_source, policies, sources};

#[derive(Clone, Default)]
pub(crate) struct ScriptPolicy {
    rules: Vec<Rule>,
}

#[derive(Clone)]
struct Rule {
    element: Option<String>,
    attribute: Option<String>,
    general: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct ScriptAttributes {
    pub nonce: Option<Arc<str>>,
    pub integrity: Option<String>,
    pub runtime_created: bool,
}

impl ScriptAttributes {
    pub fn from_node(node: &crate::html::Node, runtime_created: bool) -> Self {
        Self {
            nonce: node.attribute("nonce").map(Arc::from),
            integrity: node.attribute("integrity").map(str::to_owned),
            runtime_created,
        }
    }
}

impl ScriptPolicy {
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let mut policy = Self::default();
        for header in policies(headers) {
            policy.add(header, true);
        }
        policy
    }

    pub fn add(&mut self, policy: &str, header: bool) {
        let general = sources(policy, "script-src").or_else(|| sources(policy, "default-src"));
        let sandboxed =
            header && sources(policy, "sandbox").is_some_and(|value| !has(value, "allow-scripts"));
        self.rules.push(if sandboxed {
            let deny = Some("'none'".to_owned());
            Rule {
                element: deny.clone(),
                attribute: deny.clone(),
                general: deny,
            }
        } else {
            Rule {
                element: sources(policy, "script-src-elem")
                    .or(general)
                    .map(str::to_owned),
                attribute: sources(policy, "script-src-attr")
                    .or(general)
                    .map(str::to_owned),
                general: general.map(str::to_owned),
            }
        });
    }

    pub fn allows_inline(&self, source: &str, nonce: Option<&str>, attribute: bool) -> bool {
        self.rules.iter().all(|rule| {
            let list = if attribute {
                &rule.attribute
            } else {
                &rule.element
            };
            list.as_deref().is_none_or(|list| {
                let allowed_inline = has(list, "'unsafe-inline'")
                    && !list
                        .split_ascii_whitespace()
                        .any(|token| token.starts_with("'nonce-") || quoted_hash(token).is_some())
                    && !has(list, "'strict-dynamic'");
                allowed_inline
                    || (!attribute && matches_nonce(list, nonce))
                    || ((!attribute || has(list, "'unsafe-hashes'"))
                        && list
                            .split_ascii_whitespace()
                            .filter_map(quoted_hash)
                            .any(|hash| hash.matches(source.as_bytes())))
            })
        })
    }

    pub fn allows_external(
        &self,
        document: &Url,
        url: &Url,
        attributes: &ScriptAttributes,
    ) -> bool {
        self.rules.iter().all(|rule| {
            rule.element.as_deref().is_none_or(|list| {
                matches_nonce(list, attributes.nonce.as_deref())
                    || attributes.integrity.as_deref().is_some_and(|metadata| {
                        let hashes = parse_hashes(metadata);
                        !hashes.is_empty()
                            && hashes.iter().all(|hash| {
                                list.split_ascii_whitespace()
                                    .filter_map(quoted_hash)
                                    .any(|allowed| allowed == *hash)
                            })
                    })
                    || if has(list, "'strict-dynamic'") {
                        attributes.runtime_created
                    } else {
                        list.split_ascii_whitespace()
                            .any(|token| matches_source(token, document, url))
                    }
            })
        })
    }

    pub fn allows_eval(&self) -> bool {
        self.rules.iter().all(|rule| {
            rule.general
                .as_deref()
                .is_none_or(|list| has(list, "'unsafe-eval'"))
        })
    }
}

fn has(list: &str, keyword: &str) -> bool {
    list.split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case(keyword))
}

fn matches_nonce(list: &str, nonce: Option<&str>) -> bool {
    nonce
        .filter(|value| !value.is_empty())
        .is_some_and(|value| {
            list.split_ascii_whitespace().any(|token| {
                token
                    .strip_prefix("'nonce-")
                    .and_then(|token| token.strip_suffix('\''))
                    == Some(value)
            })
        })
}

#[derive(PartialEq, Eq)]
struct Hash {
    bits: u16,
    bytes: Vec<u8>,
}

impl Hash {
    fn parse(token: &str) -> Option<Self> {
        let (name, value) = token.split_once('-')?;
        let bits = match name {
            "sha256" => 256,
            "sha384" => 384,
            "sha512" => 512,
            _ => return None,
        };
        let value = value.trim_end_matches('=');
        let bytes = STANDARD_NO_PAD
            .decode(value)
            .or_else(|_| URL_SAFE_NO_PAD.decode(value))
            .ok()?;
        (bytes.len() == usize::from(bits / 8)).then_some(Self { bits, bytes })
    }

    fn matches(&self, source: &[u8]) -> bool {
        match self.bits {
            256 => Sha256::digest(source)[..] == self.bytes,
            384 => Sha384::digest(source)[..] == self.bytes,
            512 => Sha512::digest(source)[..] == self.bytes,
            _ => false,
        }
    }
}

fn quoted_hash(token: &str) -> Option<Hash> {
    Hash::parse(token.strip_prefix('\'')?.strip_suffix('\'')?)
}

fn parse_hashes(metadata: &str) -> Vec<Hash> {
    metadata
        .split_ascii_whitespace()
        .filter_map(|token| Hash::parse(token.split_once('?').map_or(token, |(hash, _)| hash)))
        .collect()
}

fn strongest_hashes(metadata: &str) -> Option<Vec<Hash>> {
    let mut hashes = parse_hashes(metadata);
    let strongest = hashes.iter().map(|hash| hash.bits).max()?;
    hashes.retain(|hash| hash.bits == strongest);
    Some(hashes)
}

pub(crate) struct ScriptDigests {
    sha256: [u8; 32],
    sha384: [u8; 48],
    sha512: [u8; 64],
}

impl ScriptDigests {
    pub fn new(source: &[u8]) -> Self {
        Self {
            sha256: Sha256::digest(source).into(),
            sha384: Sha384::digest(source).into(),
            sha512: Sha512::digest(source).into(),
        }
    }

    pub fn matches(&self, metadata: &str) -> bool {
        metadata.trim().is_empty()
            || strongest_hashes(metadata).is_some_and(|hashes| {
                hashes.iter().any(|hash| match hash.bits {
                    256 => hash.bytes == self.sha256,
                    384 => hash.bytes == self.sha384,
                    512 => hash.bytes == self.sha512,
                    _ => false,
                })
            })
    }
}

pub(crate) fn integrity_matches(metadata: Option<&str>, source: &[u8]) -> bool {
    metadata
        .filter(|value| !value.trim().is_empty())
        .is_none_or(|metadata| {
            strongest_hashes(metadata)
                .is_some_and(|hashes| hashes.iter().any(|hash| hash.matches(source)))
        })
}
