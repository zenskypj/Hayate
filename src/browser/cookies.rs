//! Cookie policy shared by navigations, subresources, and the document's script API.

mod persistence;
pub(crate) mod service;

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
pub(crate) struct CookieJar {
    contents: Mutex<Contents>,
    persistence: Option<Mutex<persistence::Database>>,
    remote: Option<Arc<dyn Fn(Operation) -> String + Send + Sync>>,
    shared: Option<service::Client>,
}

/// Cookie messages cross the renderer boundary; only the desktop owns the jar
/// and its database. Session cookies never enter the persistent representation.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Operation {
    Get {
        url: Url,
        script: bool,
        same_site: bool,
        safe_navigation: bool,
    },
    Set {
        url: Url,
        values: Vec<String>,
        script: bool,
        first_party: bool,
    },
}

#[derive(Default)]
struct Contents {
    sequence: u64,
    cookies: Vec<Stored>,
}

#[derive(Clone)]
struct Stored {
    cookie: Cookie<'static>,
    site: String,
    created: u64,
    visited: u64,
    created_at: i64,
    origin: Url,
}

impl CookieJar {
    fn contents(&self) -> MutexGuard<'_, Contents> {
        self.contents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn request_header(
        &self,
        url: &Url,
        same_site: bool,
        safe_navigation: bool,
    ) -> String {
        self.execute(Operation::Get {
            url: url.clone(),
            script: false,
            same_site,
            safe_navigation,
        })
    }

    pub(super) fn receive(
        &self,
        url: &Url,
        values: impl Iterator<Item = impl AsRef<str>>,
        same_site: bool,
        navigation: bool,
    ) {
        // Most responses have no Set-Cookie. Avoid a synchronous round trip
        // through both the desktop and the shared profile service in that case.
        let values: Vec<_> = values
            .take(256)
            .map(|value| value.as_ref().to_owned())
            .collect();
        if values.is_empty() {
            return;
        }
        self.execute(Operation::Set {
            url: url.clone(),
            values,
            script: false,
            first_party: same_site || navigation,
        });
    }

    pub(crate) fn remote(callback: impl Fn(Operation) -> String + Send + Sync + 'static) -> Self {
        Self {
            contents: Mutex::default(),
            persistence: None,
            remote: Some(Arc::new(callback)),
            shared: None,
        }
    }

    pub(crate) fn shared_profile(profile: &std::path::Path) -> std::io::Result<Arc<Self>> {
        let mut jar = Self::default();
        jar.shared = Some(service::Client::open(profile)?);
        Ok(Arc::new(jar))
    }

    pub(crate) fn persistent(path: &std::path::Path) -> std::io::Result<Arc<Self>> {
        let (database, contents) = persistence::Database::open(path)?;
        Ok(Arc::new(Self {
            contents: Mutex::new(contents),
            persistence: Some(Mutex::new(database)),
            remote: None,
            shared: None,
        }))
    }

    pub(crate) fn execute(&self, operation: Operation) -> String {
        if let Some(shared) = &self.shared {
            return match shared.request(service::Request::Cookie(operation)) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("Hayate Cookie service: {error}");
                    String::new()
                }
            };
        }
        if let Some(remote) = &self.remote {
            return remote(operation);
        }
        let mut contents = self.contents();
        match operation {
            Operation::Get {
                url,
                script,
                same_site,
                safe_navigation,
            } => contents.serialize(&url, script, same_site, safe_navigation),
            Operation::Set {
                url,
                values,
                script,
                first_party,
            } => {
                for value in values.into_iter().take(256) {
                    contents.store(&url, &value, script, first_party);
                }
                String::new()
            }
        }
    }

    /// Removes every cookie of the registrable domain the URL belongs to.
    pub(crate) fn clear_site(&self, url: &Url) -> std::io::Result<()> {
        if let Some(shared) = &self.shared {
            return shared
                .request(service::Request::ClearSite(url.clone()))
                .map(drop);
        }
        let site = match Site::of(url) {
            Site::Http { domain, .. } => domain,
            Site::Opaque => return Ok(()),
        };
        let mut contents = self.contents();
        if let Some(database) = &self.persistence {
            database
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear_site(&site)?;
        }
        contents.cookies.retain(|entry| entry.site != site);
        Ok(())
    }

    pub(crate) fn clear_since(&self, since: i64) -> std::io::Result<()> {
        if let Some(shared) = &self.shared {
            return shared
                .request(service::Request::ClearSince(since))
                .map(drop);
        }
        // The jar lock serializes clear with network and document.cookie writes.
        let mut contents = self.contents();
        contents.cookies.retain(|entry| entry.created_at < since);
        if let Some(database) = &self.persistence {
            database
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .save(&contents)?;
        }
        Ok(())
    }

    pub(crate) fn flush(&self) -> std::io::Result<()> {
        if let Some(shared) = &self.shared {
            return shared.request(service::Request::Flush).map(drop);
        }
        if let Some(database) = &self.persistence {
            let contents = self.contents();
            database
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .save(&contents)?;
        }
        Ok(())
    }
}

impl Drop for CookieJar {
    fn drop(&mut self) {
        if self.persistence.is_some()
            && let Err(error) = self.flush()
        {
            eprintln!("Hayate Cookie save: {error}");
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
        self.jar.execute(Operation::Get {
            url: self.url.clone(),
            script: true,
            same_site: true,
            safe_navigation: false,
        })
    }

    pub(crate) fn set(&self, value: &str) {
        self.jar.execute(Operation::Set {
            url: self.url.clone(),
            values: vec![value.to_owned()],
            script: true,
            first_party: true,
        });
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
            // RFC 6265 storage identity is name/domain/path. An explicit
            // Domain attribute replaces the host-only flag on the same key,
            // just as replacing it with a host-only cookie does in reverse.
            host(&entry.cookie) == host(&cookie)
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
            self.cookies[index].origin = url.clone();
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
            created_at: now.unix_timestamp(),
            origin: url.clone(),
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

#[cfg(test)]
mod site_clear_tests {
    use super::*;

    fn set(jar: &CookieJar, url: &str, value: &str) {
        jar.execute(Operation::Set {
            url: Url::parse(url).unwrap(),
            values: vec![format!("token={value}")],
            script: false,
            first_party: true,
        });
    }

    fn get(jar: &CookieJar, url: &str) -> String {
        jar.execute(Operation::Get {
            url: Url::parse(url).unwrap(),
            script: false,
            same_site: true,
            safe_navigation: true,
        })
    }

    #[test]
    fn clearing_a_site_keeps_other_sites_and_subdomains_are_included() {
        let jar = CookieJar::default();
        set(&jar, "https://www.example.com/", "example");
        set(&jar, "https://shop.example.com/", "shop");
        set(&jar, "https://other.test/", "other");
        assert!(get(&jar, "https://www.example.com/").contains("example"));
        jar.clear_site(&Url::parse("https://www.example.com/").unwrap())
            .unwrap();
        assert!(!get(&jar, "https://www.example.com/").contains("example"));
        assert!(!get(&jar, "https://shop.example.com/").contains("shop"));
        assert!(get(&jar, "https://other.test/").contains("other"));
    }
    #[test]
    fn parent_site_clear_is_visible_to_cookie_clients_and_survives_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cookies.sqlite3");
        let parent = CookieJar::persistent(&path).unwrap();
        let client = CookieJar::remote({
            let parent = Arc::clone(&parent);
            move |operation| parent.execute(operation)
        });
        let site = "https://www.example.com/";
        let other = "https://other.test/";
        for (url, value) in [(site, "first"), (other, "second")] {
            parent.execute(Operation::Set {
                url: Url::parse(url).unwrap(),
                values: vec![format!("token={value}; Max-Age=3600")],
                script: false,
                first_party: true,
            });
        }
        parent.flush().unwrap();
        let another_window = CookieJar::persistent(&path).unwrap();
        let subdomain = Url::parse("https://shop.example.com/").unwrap();
        another_window.receive(
            &subdomain,
            ["token=another; Max-Age=3600"].iter(),
            true,
            true,
        );
        another_window.flush().unwrap();
        assert_eq!(get(&client, site), "token=first");
        parent.clear_site(&Url::parse(site).unwrap()).unwrap();
        assert_eq!(get(&client, site), "");
        assert_eq!(get(&client, other), "token=second");
        let reopened = CookieJar::persistent(&path).unwrap();
        assert_eq!(get(&reopened, site), "");
        assert_eq!(get(&reopened, subdomain.as_str()), "");
        assert_eq!(get(&reopened, other), "token=second");
    }

    fn site_domain(url: &str) -> Option<String> {
        match Site::of(&Url::parse(url).unwrap()) {
            Site::Http { domain, .. } => Some(domain),
            Site::Opaque => None,
        }
    }

    #[test]
    fn clearing_uses_the_registrable_domain_not_a_public_suffix() {
        // A public suffix must never become the deletion scope: clearing
        // www.example.co.jp has to keep every other co.jp site.
        assert_eq!(
            site_domain("https://www.example.co.jp/").as_deref(),
            Some("example.co.jp")
        );
        assert_eq!(
            site_domain("https://a.b.example.co.jp/").as_deref(),
            Some("example.co.jp")
        );
        assert_eq!(
            site_domain("https://foo.github.io/").as_deref(),
            Some("foo.github.io")
        );
        assert_eq!(
            site_domain("https://a.foo.github.io/").as_deref(),
            Some("foo.github.io")
        );
        assert_eq!(
            site_domain("https://www.city.tokyo.jp/").as_deref(),
            Some("city.tokyo.jp")
        );
        // A bare public suffix has no registrable domain, so the scope falls
        // back to the host itself.
        assert_eq!(site_domain("https://co.jp/").as_deref(), Some("co.jp"));
        assert_eq!(
            site_domain("https://example.com/").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            site_domain("http://127.0.0.1/").as_deref(),
            Some("127.0.0.1")
        );

        let jar = CookieJar::default();
        set(&jar, "https://www.example.co.jp/", "a");
        set(&jar, "https://other.co.jp/", "b");
        jar.clear_site(&Url::parse("https://www.example.co.jp/").unwrap())
            .unwrap();
        assert!(!get(&jar, "https://www.example.co.jp/").contains("a"));
        assert!(get(&jar, "https://other.co.jp/").contains("b"));
    }
}
