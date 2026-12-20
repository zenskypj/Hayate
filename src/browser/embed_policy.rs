use ureq::http::HeaderMap;
use url::Url;

pub(super) fn policies(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all("content-security-policy")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
}

pub(super) fn sources<'a>(policy: &'a str, name: &str) -> Option<&'a str> {
    policy.split(';').find_map(|directive| {
        let directive = directive.trim();
        let end = directive
            .find(char::is_whitespace)
            .unwrap_or(directive.len());
        directive[..end]
            .eq_ignore_ascii_case(name)
            .then(|| directive[end..].trim())
    })
}

pub(super) fn matches_source(source: &str, document: &Url, target: &Url) -> bool {
    if source == "*" {
        return matches!(target.scheme(), "http" | "https");
    }
    if source.eq_ignore_ascii_case("'self'") {
        return target.origin() == document.origin();
    }
    if let Some(scheme) = source.strip_suffix(':') {
        return scheme.eq_ignore_ascii_case(target.scheme());
    }
    if source.starts_with('\'') || source.starts_with('/') {
        return false;
    }
    let (scheme, authority) = source
        .split_once("://")
        .unwrap_or((document.scheme(), source));
    let wildcard = authority.strip_prefix("*.");
    let candidate = wildcard.unwrap_or(authority);
    let Ok(url) = Url::parse(&format!("{scheme}://{candidate}")) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.scheme() != target.scheme()
        || url.port_or_known_default() != target.port_or_known_default()
    {
        return false;
    }
    let (Some(allowed_host), Some(target_host)) = (url.host_str(), target.host_str()) else {
        return false;
    };
    let host = if wildcard.is_some() {
        target_host
            .strip_suffix(allowed_host)
            .is_some_and(|prefix| prefix.ends_with('.'))
    } else {
        target_host == allowed_host
    };
    host && if url.path().ends_with('/') {
        target.path().starts_with(url.path())
    } else {
        target.path() == url.path()
    }
}

#[derive(Clone, Default)]
pub(super) struct SourceLists(Vec<String>);

impl SourceLists {
    pub(super) fn images(headers: &HeaderMap) -> Self {
        let mut result = Self::default();
        for policy in policies(headers) {
            result.add_image_policy(policy);
        }
        result
    }

    pub(super) fn add_image_policy(&mut self, policy: &str) {
        if let Some(value) = sources(policy, "img-src").or_else(|| sources(policy, "default-src")) {
            self.0.push(value.to_owned());
        }
    }

    pub(super) fn frames(headers: &HeaderMap) -> Self {
        Self(
            policies(headers)
                .filter_map(|policy| {
                    sources(policy, "frame-src")
                        .or_else(|| sources(policy, "child-src"))
                        .or_else(|| sources(policy, "default-src"))
                })
                .map(str::to_owned)
                .collect(),
        )
    }

    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    pub(super) fn media(headers: &HeaderMap) -> Self {
        let mut result = Self::default();
        for policy in policies(headers) {
            result.add_media_policy(policy);
        }
        result
    }

    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    pub(super) fn add_media_policy(&mut self, policy: &str) {
        if let Some(value) = sources(policy, "media-src").or_else(|| sources(policy, "default-src"))
        {
            self.0.push(value.to_owned());
        }
    }

    pub(super) fn allows(&self, parent: &Url, target: &Url) -> bool {
        self.0.iter().all(|policy| {
            policy
                .split_ascii_whitespace()
                .any(|source| matches_source(source, parent, target))
        })
    }
}

pub(super) fn allows_embedding(headers: &HeaderMap, url: &Url, ancestors: &[Url]) -> bool {
    // Sandboxed browsing contexts need an opaque origin and their own restrictions.
    if policies(headers).any(|policy| sources(policy, "sandbox").is_some()) {
        return false;
    }
    let mut enforced = false;
    for policy in policies(headers).filter_map(|policy| sources(policy, "frame-ancestors")) {
        enforced = true;
        if !ancestors.iter().all(|ancestor| {
            policy
                .split_ascii_whitespace()
                .any(|source| matches_source(source, url, ancestor))
        }) {
            return false;
        }
    }
    enforced
        || headers
            .get_all("x-frame-options")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .all(|value| {
                value.trim().eq_ignore_ascii_case("sameorigin")
                    && ancestors
                        .iter()
                        .all(|parent| parent.origin() == url.origin())
            })
}
