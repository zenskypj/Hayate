//! Bounded private HTTP cache. Credentials are deliberately ineligible; cache
//! hits still flow through the caller's extension, CORS and embedding checks.

use crate::hash::HashMap;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use ureq::http::{HeaderMap, HeaderValue, Response};
use url::Url;

const LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Request {
    key: (String, String),
    pub headers: HeaderMap,
    eligible: bool,
    revalidate: bool,
}

impl Request {
    pub(super) fn new(
        url: &Url,
        partition: Option<&Url>,
        method: &str,
        headers: HeaderMap,
    ) -> Self {
        let control = directives(&headers);
        let eligible = method == "GET"
            && !headers.contains_key("authorization")
            && !headers.contains_key("cookie")
            && !headers.contains_key("range")
            && !headers.contains_key("if-none-match")
            && !headers.contains_key("if-modified-since")
            && !headers.contains_key("if-match")
            && !headers.contains_key("if-unmodified-since")
            && !control.contains_key("no-store");
        let revalidate =
            control.contains_key("no-cache") || control.get("max-age").is_some_and(|v| v == "0");
        Self {
            key: (
                partition.unwrap_or(url).origin().ascii_serialization(),
                url[..url::Position::AfterQuery].into(),
            ),
            headers,
            eligible,
            revalidate,
        }
    }
}

#[derive(Clone)]
pub(super) struct Cached {
    status: ureq::http::StatusCode,
    headers: HeaderMap,
    body: Arc<[u8]>,
    vary: Vec<(String, Vec<Vec<u8>>)>,
    fresh_until: Instant,
    used: u64,
    size: usize,
}

impl Cached {
    pub(super) fn response(&self) -> Response<ureq::Body> {
        let mut response = Response::new(ureq::Body::builder().data(self.body.to_vec()));
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers.clone();
        response
    }

    pub(super) fn validators(&self) -> Vec<(&'static str, HeaderValue)> {
        if let Some(etag) = self.headers.get("etag") {
            vec![("if-none-match", etag.clone())]
        } else if let Some(date) = self.headers.get("last-modified") {
            vec![("if-modified-since", date.clone())]
        } else {
            Vec::new()
        }
    }
}

pub(super) enum Lookup {
    Miss,
    Fresh(Cached),
    Stale(Cached),
}

#[derive(Default)]
struct Entries {
    rows: HashMap<(String, String), Vec<Cached>>,
    bytes: usize,
    sequence: u64,
}

impl Entries {
    fn trim_to(&mut self, limit: usize) {
        if self.bytes <= limit {
            return;
        }
        if limit == 0 {
            *self = Self::default();
            return;
        }
        // A normal insertion usually needs just one eviction. For a bulk
        // trim, find the LRU cutoff once instead of rescanning all variants
        // for each row while holding the cache lock.
        let ages = || self.rows.values().flatten().map(|row| (row.used, row.size));
        let Some((oldest, size)) = ages().min_by_key(|&(used, _)| used) else {
            return;
        };
        let mut cutoff = oldest;
        let bulk = self.bytes - size > limit;
        if bulk {
            let mut ordered: Vec<_> = ages().collect();
            ordered.sort_unstable_by_key(|&(used, _)| used);
            let mut remaining = self.bytes;
            for (used, size) in ordered {
                remaining -= size;
                cutoff = used;
                if remaining <= limit {
                    break;
                }
            }
        }
        self.rows.retain(|_, rows| {
            rows.retain(|row| {
                if row.used <= cutoff {
                    self.bytes -= row.size;
                    false
                } else {
                    true
                }
            });
            !rows.is_empty()
        });
        if bulk && self.rows.len() < self.rows.capacity() / 2 {
            self.rows.shrink_to_fit();
        }
    }
}

#[derive(Default)]
pub(super) struct HttpCache(Mutex<Entries>);

fn values(headers: &HeaderMap, name: &str) -> Vec<Vec<u8>> {
    headers
        .get_all(name)
        .iter()
        .map(|value| value.as_bytes().to_vec())
        .collect()
}

fn directives(headers: &HeaderMap) -> HashMap<String, String> {
    headers
        .get_all("cache-control")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|part| {
            let (name, value) = part.trim().split_once('=').unwrap_or((part.trim(), ""));
            (
                name.trim().to_ascii_lowercase(),
                value.trim().trim_matches('"').to_owned(),
            )
        })
        .collect()
}

fn freshness(headers: &HeaderMap) -> Duration {
    let control = directives(headers);
    if control.contains_key("no-cache") {
        return Duration::ZERO;
    }
    let date = |name: &str| {
        headers.get(name).and_then(|value| {
            time::OffsetDateTime::parse(
                value.to_str().ok()?,
                &time::format_description::well_known::Rfc2822,
            )
            .ok()
        })
    };
    let now = time::OffsetDateTime::now_utc();
    let lifetime = if control.contains_key("max-age") {
        control
            .get("max-age")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        date("expires")
            .map(|expires| {
                (expires - date("date").unwrap_or(now))
                    .whole_seconds()
                    .max(0) as u64
            })
            .unwrap_or(0)
    };
    let age = headers
        .get("age")
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .unwrap_or(0);
    let apparent_age = headers
        .get("date")
        .and_then(|value| {
            let date = time::OffsetDateTime::parse(
                value.to_str().ok()?,
                &time::format_description::well_known::Rfc2822,
            )
            .ok()?;
            Some(
                (time::OffsetDateTime::now_utc() - date)
                    .whole_seconds()
                    .max(0) as u64,
            )
        })
        .unwrap_or(0);
    Duration::from_secs(
        lifetime
            .saturating_sub(age.max(apparent_age))
            .min(31_536_000),
    )
}

impl HttpCache {
    pub(super) fn trim_to(&self, limit: usize) {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.trim_to(limit);
    }

    pub(super) fn clear(&self) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Entries::default();
    }

    pub(super) fn remove_origin(&self, origin: &str) {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys = entries
            .rows
            .keys()
            .filter(|(partition, _)| partition == origin)
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(rows) = entries.rows.remove(&key) {
                let freed: usize = rows.iter().map(|row| row.size).sum();
                entries.bytes = entries.bytes.saturating_sub(freed);
            }
        }
    }

    pub(super) fn lookup(&self, request: &Request) -> Lookup {
        if !request.eligible {
            return Lookup::Miss;
        }
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.sequence = entries.sequence.wrapping_add(1);
        let sequence = entries.sequence;
        let Some(row) = entries.rows.get_mut(&request.key).and_then(|rows| {
            rows.iter_mut().find(|row| {
                row.vary
                    .iter()
                    .all(|(name, value)| &values(&request.headers, name) == value)
            })
        }) else {
            return Lookup::Miss;
        };
        row.used = sequence;
        if !request.revalidate && Instant::now() < row.fresh_until {
            Lookup::Fresh(row.clone())
        } else {
            Lookup::Stale(row.clone())
        }
    }

    pub(super) fn store(&self, request: &Request, status: u16, headers: &HeaderMap, body: &[u8]) {
        self.store_body(request, status, headers, body.len(), || Arc::from(body));
    }

    fn store_body(
        &self,
        request: &Request,
        status: u16,
        headers: &HeaderMap,
        len: usize,
        body: impl FnOnce() -> Arc<[u8]>,
    ) {
        if !request.eligible || !matches!(status, 200 | 301 | 308) {
            return;
        }
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Only reuse permanent redirects with explicit, unexpired freshness.
        // The caller still resolves Location and checks each hop on every hit.
        let lifetime = freshness(headers);
        if (status != 200 && (!headers.contains_key("location") || lifetime.is_zero()))
            || directives(headers).contains_key("no-store")
            || headers.contains_key("set-cookie")
            || headers
                .get_all("vary")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .any(|name| name.trim() == "*")
        {
            if let Some(old) = entries.rows.remove(&request.key) {
                entries.bytes -= old.iter().map(|r| r.size).sum::<usize>();
            }
            return;
        }
        let mut vary = Vec::new();
        for name in headers
            .get_all("vary")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
        {
            let name = name.trim().to_ascii_lowercase();
            if !name.is_empty() {
                vary.push((name.clone(), values(&request.headers, &name)));
            }
        }
        vary.sort_by(|a, b| a.0.cmp(&b.0));
        vary.dedup_by(|a, b| a.0 == b.0);
        let size = len
            + headers
                .iter()
                .map(|(k, v)| k.as_str().len() + v.as_bytes().len())
                .sum::<usize>()
            + request.key.0.len()
            + request.key.1.len()
            + vary
                .iter()
                .map(|(k, v)| k.len() + v.iter().map(Vec::len).sum::<usize>())
                .sum::<usize>();
        if size > LIMIT {
            return;
        }
        let mut headers = headers.clone();
        // Bodies are stored after ureq's decompression, so never decode twice.
        headers.remove("content-encoding");
        headers.remove("transfer-encoding");
        headers.insert("content-length", len.to_string().parse().unwrap());
        entries.sequence = entries.sequence.wrapping_add(1);
        let row = Cached {
            status: ureq::http::StatusCode::from_u16(status).expect("supported cache status"),
            fresh_until: Instant::now() + lifetime,
            headers,
            body: body(),
            vary,
            size,
            used: entries.sequence,
        };
        let rows = entries.rows.entry(request.key.clone()).or_default();
        // A changed Vary field list supersedes the previous representation set.
        let keep = |old: &Cached| {
            old.vary != row.vary
                && old
                    .vary
                    .iter()
                    .map(|(name, _)| name)
                    .eq(row.vary.iter().map(|(name, _)| name))
        };
        let removed = rows
            .iter()
            .filter(|old| !keep(old))
            .map(|r| r.size)
            .sum::<usize>();
        rows.retain(keep);
        rows.push(row);
        entries.bytes = entries.bytes - removed + size;
        entries.trim_to(LIMIT);
    }

    pub(super) fn revalidated(
        &self,
        request: &Request,
        cached: &Cached,
        headers: &HeaderMap,
    ) -> Response<ureq::Body> {
        let mut merged = cached.headers.clone();
        for name in headers.keys() {
            if !matches!(
                name.as_str(),
                "content-length" | "content-encoding" | "transfer-encoding" | "connection"
            ) {
                merged.remove(name);
                for value in headers.get_all(name) {
                    merged.append(name.clone(), value.clone());
                }
            }
        }
        self.store_body(
            request,
            cached.status.as_u16(),
            &merged,
            cached.body.len(),
            || Arc::clone(&cached.body),
        );
        let mut response = cached.response();
        *response.headers_mut() = merged;
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(cookie: bool, language: &str) -> Request {
        let mut headers = HeaderMap::new();
        headers.insert("accept-language", language.parse().unwrap());
        if cookie {
            headers.insert("cookie", "secret=1".parse().unwrap());
        }
        Request::new(
            &Url::parse("https://example.test/a").unwrap(),
            None,
            "GET",
            headers,
        )
    }
    #[test]
    fn respects_freshness_vary_credentials_and_no_store() {
        let cache = HttpCache::default();
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        headers.insert("vary", "Accept-Language".parse().unwrap());
        cache.store(&request(false, "ja"), 200, &headers, b"Japanese");
        assert!(matches!(
            cache.lookup(&request(false, "ja")),
            Lookup::Fresh(_)
        ));
        assert!(matches!(cache.lookup(&request(false, "en")), Lookup::Miss));
        assert!(matches!(cache.lookup(&request(true, "ja")), Lookup::Miss));
        headers.insert("cache-control", "no-store".parse().unwrap());
        cache.store(&request(false, "ja"), 200, &headers, b"secret");
        assert!(matches!(cache.lookup(&request(false, "ja")), Lookup::Miss));
    }
    #[test]
    fn trimming_keeps_recent_variants_and_retained_responses() {
        let cache = HttpCache::default();
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        headers.insert("vary", "accept-language".parse().unwrap());
        let older = request(false, "ja");
        let newer = request(false, "en");
        cache.store(&newer, 200, &headers, b"newer");
        cache.store(&older, 200, &headers, b"older");
        let Lookup::Fresh(retained) = cache.lookup(&older) else {
            panic!("missing response")
        };
        assert!(matches!(cache.lookup(&newer), Lookup::Fresh(_)));
        cache.trim_to(retained.size);
        assert!(matches!(cache.lookup(&older), Lookup::Miss));
        assert!(matches!(cache.lookup(&newer), Lookup::Fresh(_)));
        assert_eq!(&*retained.body, b"older");
    }

    #[test]
    fn permanent_redirects_preserve_status_vary_and_expiry() {
        let cache = HttpCache::default();
        let mut headers = HeaderMap::new();
        headers.insert("location", "/article".parse().unwrap());
        headers.insert("vary", "Accept-Language".parse().unwrap());
        let ja = request(false, "ja");
        cache.store(&ja, 301, &headers, b"");
        assert!(matches!(cache.lookup(&ja), Lookup::Miss));
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        for code in [301, 308] {
            cache.store(&ja, code, &headers, b"");
            let Lookup::Fresh(row) = cache.lookup(&ja) else {
                panic!("missing redirect")
            };
            assert_eq!(row.response().status().as_u16(), code);
            assert_eq!(row.response().headers()["location"], "/article");
            assert!(matches!(cache.lookup(&request(false, "en")), Lookup::Miss));
            assert!(matches!(cache.lookup(&request(true, "ja")), Lookup::Miss));
        }
        headers.insert("set-cookie", "session=value".parse().unwrap());
        cache.store(&ja, 301, &headers, b"");
        assert!(matches!(cache.lookup(&ja), Lookup::Miss));
    }

    #[test]
    fn revalidation_reuses_body_and_updates_policy() {
        let cache = HttpCache::default();
        let request = request(false, "ja");
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "no-cache".parse().unwrap());
        headers.insert("etag", "\"v1\"".parse().unwrap());
        cache.store(&request, 200, &headers, b"body");
        let Lookup::Stale(cached) = cache.lookup(&request) else {
            panic!("must revalidate")
        };
        assert_eq!(cached.validators()[0].0, "if-none-match");
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        let mut response = cache.revalidated(&request, &cached, &headers);
        assert_eq!(response.body_mut().read_to_string().unwrap(), "body");
        let Lookup::Fresh(updated) = cache.lookup(&request) else {
            panic!("revalidated response should be fresh")
        };
        assert!(Arc::ptr_eq(&cached.body, &updated.body));
    }

    #[test]
    fn bulk_trim_preserves_recent_variants_and_byte_accounting() {
        let cache = HttpCache::default();
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        headers.insert("vary", "accept-language".parse().unwrap());
        for lang in ["ja", "fr", "en", "es", "de", "it"] {
            cache.store(&request(false, lang), 200, &headers, lang.as_bytes());
        }
        let Lookup::Fresh(ja) = cache.lookup(&request(false, "ja")) else {
            panic!()
        };
        cache.trim_to(2 * ja.size);
        assert_eq!(cache.0.lock().unwrap().bytes, 2 * ja.size);
        for lang in ["ja", "it"] {
            assert!(matches!(
                cache.lookup(&request(false, lang)),
                Lookup::Fresh(_)
            ));
        }
        assert!(matches!(cache.lookup(&request(false, "de")), Lookup::Miss));
        cache.trim_to(0);
        assert!(cache.0.lock().unwrap().rows.is_empty());
        assert_eq!(&*ja.body, b"ja");
    }

    #[test]
    fn changed_vary_and_conditional_requests_do_not_reuse_an_old_variant() {
        let cache = HttpCache::default();
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        headers.insert("vary", "Accept-Language".parse().unwrap());
        cache.store(&request(false, "ja"), 200, &headers, b"Japanese");
        headers.remove("vary");
        cache.store(&request(false, "en"), 200, &headers, b"universal");
        let Lookup::Fresh(row) = cache.lookup(&request(false, "ja")) else {
            panic!("fresh universal variant")
        };
        assert_eq!(&*row.body, b"universal");
        headers.insert("vary", "*".parse().unwrap());
        cache.store(&request(false, "en"), 200, &headers, b"uncacheable");
        assert!(matches!(cache.lookup(&request(false, "ja")), Lookup::Miss));
        let mut conditional = HeaderMap::new();
        conditional.insert("if-none-match", "\"external\"".parse().unwrap());
        assert!(
            !Request::new(
                &Url::parse("https://example.test/a").unwrap(),
                None,
                "GET",
                conditional
            )
            .eligible
        );
    }

    #[test]
    fn expires_and_age_control_freshness_and_304_preserves_repeated_security_headers() {
        let cache = HttpCache::default();
        let request = request(false, "ja");
        let mut headers = HeaderMap::new();
        headers.insert("date", "Fri, 01 Jan 2100 00:00:00 GMT".parse().unwrap());
        headers.insert("expires", "Fri, 01 Jan 2100 00:01:00 GMT".parse().unwrap());
        assert_eq!(freshness(&headers), Duration::from_secs(60));
        headers.insert("age", "61".parse().unwrap());
        assert_eq!(freshness(&headers), Duration::ZERO);
        cache.store(&request, 200, &headers, b"body");
        let Lookup::Stale(cached) = cache.lookup(&request) else {
            panic!("expired")
        };
        let mut updated = HeaderMap::new();
        updated.append(
            "content-security-policy",
            "script-src 'none'".parse().unwrap(),
        );
        updated.append(
            "content-security-policy",
            "frame-src 'none'".parse().unwrap(),
        );
        let response = cache.revalidated(&request, &cached, &updated);
        assert_eq!(
            response
                .headers()
                .get_all("content-security-policy")
                .iter()
                .count(),
            2
        );
    }
}
