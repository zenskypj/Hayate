//! Cookie policy shared by navigations, subresources, and the document's script API.

use std::{
    cmp::Reverse,
    sync::{Arc, Mutex, MutexGuard},
};

use cookie::{
    SameSite,
    time::{Duration, OffsetDateTime},
};
use cookie_store::{Cookie, CookieDomain, CookieExpiration};
use url::{Host, Url};

const MAX_COOKIE_SIZE: usize = 4096;
const MAX_ATTRIBUTE_SIZE: usize = 1024;
const MAX_COOKIES: usize = 3000;
const MAX_COOKIES_PER_SITE: usize = 180;
const MAX_REQUEST_HEADER: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Site {
    Http { secure: bool, domain: String },
    Opaque,
}

impl Site {
    pub(super) fn of(url: &Url) -> Self {
        if !matches!(url.scheme(), "http" | "https") {
            return Self::Opaque;
        }
        let Some(host) = url.host() else {
            return Self::Opaque;
        };
        let domain = match host {
            Host::Domain(domain) => registrable(domain).to_owned(),
            _ => url.host_str().unwrap().to_owned(),
        };
        Self::Http {
            secure: url.scheme() == "https",
            domain,
        }
    }

    pub(super) fn matches(&self, url: &Url) -> bool {
        !matches!(self, Self::Opaque) && *self == Self::of(url)
    }
}

fn registrable(host: &str) -> &str {
    psl::domain_str(host).unwrap_or(host)
}

fn is_secure(url: &Url) -> bool {
    url.scheme() == "https"
        || url.scheme() == "http"
            && match url.host() {
                Some(Host::Domain(host)) => host == "localhost" || host.ends_with(".localhost"),
                Some(Host::Ipv4(host)) => host.is_loopback(),
                Some(Host::Ipv6(host)) => host.is_loopback(),
                None => false,
            }
}

fn host<'a>(cookie: &'a Cookie<'_>) -> &'a str {
    match &cookie.domain {
        CookieDomain::HostOnly(domain) | CookieDomain::Suffix(domain) => domain,
        _ => unreachable!("a parsed cookie has a canonical domain"),
    }
}

fn domain_suffix(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|left| left.ends_with('.'))
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request
        .strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}

fn strict_prefix(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len())
        .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
}

fn effective_same_site(cookie: &Cookie<'_>) -> SameSite {
    cookie.same_site().unwrap_or(SameSite::Lax)
}

#[derive(Default)]
pub(crate) struct CookieJar(Mutex<Contents>);

#[derive(Default)]
struct Contents {
    sequence: u64,
    cookies: Vec<Stored>,
}

struct Stored {
    cookie: Cookie<'static>,
    site: String,
    created: u64,
    visited: u64,
}

impl CookieJar {
    fn contents(&self) -> MutexGuard<'_, Contents> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn request_header(
        &self,
        url: &Url,
        same_site: bool,
        safe_navigation: bool,
    ) -> String {
        self.contents()
            .serialize(url, false, same_site, safe_navigation)
    }

    pub(super) fn receive(
        &self,
        url: &Url,
        values: impl Iterator<Item = impl AsRef<str>>,
        same_site: bool,
        navigation: bool,
    ) {
        let mut contents = self.contents();
        for value in values {
            contents.store(url, value.as_ref(), false, same_site || navigation);
        }
    }
}

#[derive(Clone)]
pub(crate) struct DocumentCookies {
    pub(crate) jar: Arc<CookieJar>,
    pub(crate) url: Url,
}

impl DocumentCookies {
    pub(crate) fn get(&self) -> String {
        self.jar.contents().serialize(&self.url, true, true, false)
    }

    pub(crate) fn set(&self, value: &str) {
        self.jar.contents().store(&self.url, value, true, true);
    }
}

impl Contents {
    fn store(&mut self, url: &Url, value: &str, script: bool, first_party: bool) {
        if value.len() > MAX_COOKIE_SIZE + 8 * MAX_ATTRIBUTE_SIZE
            || value
                .bytes()
                .any(|byte| !matches!(byte, 0x09 | 0x20..=0x7e))
            || !matches!(url.scheme(), "http" | "https")
            || value.split(';').skip(1).any(|part| {
                part.split('=')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("partitioned")
            })
        {
            return;
        }
        let Ok(mut cookie) = Cookie::parse(value, url) else {
            return;
        };
        let name = cookie.name();
        if name.len() + cookie.value().len() > MAX_COOKIE_SIZE
            || cookie
                .domain()
                .is_some_and(|domain| domain.len() > MAX_ATTRIBUTE_SIZE)
            || cookie
                .path()
                .is_some_and(|path| path.len() > MAX_ATTRIBUTE_SIZE)
        {
            return;
        }
        let secure_origin = is_secure(url);
        let secure = cookie.secure().unwrap_or(false);
        let http_only = cookie.http_only().unwrap_or(false);
        if (secure && !secure_origin)
            || (script && http_only)
            || (effective_same_site(&cookie) == SameSite::None && !secure)
            || (!first_party && effective_same_site(&cookie) != SameSite::None)
            || (strict_prefix(name, "__Secure-") && !secure)
            || (strict_prefix(name, "__Host-")
                && (!secure || cookie.domain().is_some() || cookie.path() != Some("/")))
        {
            return;
        }

        if let CookieDomain::Suffix(domain) = &cookie.domain
            && (psl::suffix_str(domain) == Some(domain.as_str())
                || !matches!(url.host(), Some(Host::Domain(_))))
        {
            if Some(domain.as_str()) != url.host_str() {
                return;
            }
            cookie.domain = CookieDomain::HostOnly(domain.clone());
        }

        let now = OffsetDateTime::now_utc();
        if let CookieExpiration::AtUtc(expiry) = &mut cookie.expires {
            *expiry = (*expiry).min(now + Duration::days(400));
        }
        self.cookies.retain(|entry| !entry.cookie.expires_by(&now));
        if !secure_origin
            && self.cookies.iter().any(|entry| {
                let existing = &entry.cookie;
                existing.secure().unwrap_or(false)
                    && existing.name() == cookie.name()
                    && (domain_suffix(host(&cookie), host(existing))
                        || domain_suffix(host(existing), host(&cookie)))
                    && path_matches(cookie.path.as_ref(), existing.path.as_ref())
            })
        {
            return;
        }
        let existing = self.cookies.iter().position(|entry| {
            entry.cookie.domain == cookie.domain
                && entry.cookie.path.as_ref() == cookie.path.as_ref()
                && entry.cookie.name() == cookie.name()
        });
        if script
            && existing.is_some_and(|index| self.cookies[index].cookie.http_only().unwrap_or(false))
        {
            return;
        }
        if cookie.expires_by(&now) {
            if let Some(index) = existing {
                self.cookies.swap_remove(index);
            }
            return;
        }

        self.sequence += 1;
        if let Some(index) = existing {
            self.cookies[index].cookie = cookie.into_owned();
            self.cookies[index].visited = self.sequence;
            return;
        }
        let site = match url.host() {
            Some(Host::Domain(_)) => registrable(host(&cookie)).to_owned(),
            _ => host(&cookie).to_owned(),
        };
        if self
            .cookies
            .iter()
            .filter(|entry| entry.site == site)
            .count()
            >= MAX_COOKIES_PER_SITE
        {
            self.evict(Some(&site));
        }
        if self.cookies.len() >= MAX_COOKIES {
            self.evict(None);
        }
        self.cookies.push(Stored {
            cookie: cookie.into_owned(),
            site,
            created: self.sequence,
            visited: self.sequence,
        });
    }

    fn evict(&mut self, site: Option<&str>) {
        if let Some((index, _)) = self
            .cookies
            .iter()
            .enumerate()
            .filter(|(_, entry)| site.is_none_or(|site| entry.site == site))
            .min_by_key(|(_, entry)| {
                (
                    entry.cookie.secure().unwrap_or(false),
                    entry.visited,
                    entry.created,
                )
            })
        {
            self.cookies.swap_remove(index);
        }
    }

    fn serialize(
        &mut self,
        url: &Url,
        script: bool,
        same_site: bool,
        safe_navigation: bool,
    ) -> String {
        let now = OffsetDateTime::now_utc();
        self.cookies.retain(|entry| !entry.cookie.expires_by(&now));
        let mut matching = self
            .cookies
            .iter_mut()
            .filter(|entry| {
                let cookie = &entry.cookie;
                cookie.domain.matches(url)
                    && path_matches(url.path(), cookie.path.as_ref())
                    && (!cookie.secure().unwrap_or(false) || is_secure(url))
                    && (!script || !cookie.http_only().unwrap_or(false))
                    && (same_site
                        || match effective_same_site(cookie) {
                            SameSite::None => true,
                            SameSite::Lax => safe_navigation,
                            SameSite::Strict => false,
                        })
            })
            .collect::<Vec<_>>();
        matching.sort_by_key(|entry| (Reverse(entry.cookie.path.len()), entry.created));
        self.sequence += 1;
        let mut result = String::new();
        for entry in matching {
            let cookie = &entry.cookie;
            let prefix = if result.is_empty() { "" } else { "; " };
            let size = prefix.len() + cookie.name().len() + 1 + cookie.value().len();
            if !script && result.len() + size > MAX_REQUEST_HEADER {
                break;
            }
            result.push_str(prefix);
            result.push_str(cookie.name());
            result.push('=');
            result.push_str(cookie.value());
            entry.visited = self.sequence;
        }
        result
    }
}
