//! A conservative, document-local CORS permission cache. Each document owns a
//! separate cache, so permissions cannot leak across tabs, top-level sites or
//! navigations before the browser has a complete network-partition-key model.

use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

use ureq::http::{HeaderMap, Method};
use url::Url;

const MAX_ENTRIES: usize = 256;
const MAX_KEY_BYTES: usize = 16 * 1024;
const MAX_AGE_SECONDS: u64 = 2 * 60 * 60;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::browser::fetch) struct Key {
    origin: String,
    url: String,
    credentials: bool,
    method: Method,
    headers: Vec<String>,
}

impl Key {
    pub(in crate::browser::fetch) fn new(
        origin: &str,
        url: &Url,
        credentials: bool,
        method: &Method,
        headers: &[&str],
    ) -> Option<Self> {
        // A serialized opaque origin is not a unique identity.
        if origin == "null" {
            return None;
        }
        let url = &url[..url::Position::AfterQuery];
        let size = headers.iter().fold(
            origin
                .len()
                .saturating_add(url.len())
                .saturating_add(method.as_str().len()),
            |bytes, header| bytes.saturating_add(header.len()).saturating_add(1),
        );
        if size > MAX_KEY_BYTES {
            return None;
        }
        Some(Self {
            origin: origin.to_owned(),
            url: url.to_owned(),
            credentials,
            method: method.clone(),
            headers: headers.iter().map(|header| (*header).to_owned()).collect(),
        })
    }
}

struct Entry {
    key: Key,
    expires: Instant,
}

#[derive(Default)]
pub(in crate::browser::fetch) struct PreflightCache {
    entries: Mutex<VecDeque<Entry>>,
}

impl PreflightCache {
    pub(in crate::browser::fetch) fn contains(&self, key: &Key, now: Instant) -> bool {
        let Ok(mut entries) = self.entries.lock() else {
            return false;
        };
        entries.retain(|entry| now < entry.expires);
        let Some(position) = entries.iter().position(|entry| &entry.key == key) else {
            return false;
        };
        let entry = entries.remove(position).unwrap();
        entries.push_back(entry);
        true
    }

    pub(in crate::browser::fetch) fn insert(&self, key: Key, max_age: Duration, now: Instant) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|entry| now < entry.expires && entry.key != key);
        if max_age.is_zero() {
            return;
        }
        while entries.len() >= MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(Entry {
            key,
            expires: now + max_age.min(Duration::from_secs(MAX_AGE_SECONDS)),
        });
    }

    pub(in crate::browser::fetch) fn clear(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }
}

pub(super) fn max_age(headers: &HeaderMap) -> Duration {
    let value = super::single_header(headers, "access-control-max-age")
        .map(<[u8]>::trim_ascii)
        .filter(|value| !value.is_empty() && value.iter().all(u8::is_ascii_digit));
    let seconds = value.map_or(5, |value| {
        value.iter().fold(0_u64, |number, digit| {
            number
                .saturating_mul(10)
                .saturating_add(u64::from(digit - b'0'))
                .min(MAX_AGE_SECONDS)
        })
    });
    Duration::from_secs(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str) -> Key {
        Key::new(
            "https://page.example",
            &Url::parse(&format!("https://api.example/{path}")).unwrap(),
            false,
            &Method::PUT,
            &["x-test"],
        )
        .unwrap()
    }

    #[test]
    fn expiry_zero_age_and_capacity_are_enforced_without_sleeping() {
        let cache = PreflightCache::default();
        let now = Instant::now();
        cache.insert(key("first"), Duration::from_secs(5), now);
        assert!(cache.contains(&key("first"), now + Duration::from_secs(4)));
        assert!(!cache.contains(&key("first"), now + Duration::from_secs(5)));
        cache.insert(key("first"), Duration::ZERO, now);
        assert!(!cache.contains(&key("first"), now));
        for index in 0..MAX_ENTRIES {
            cache.insert(key(&index.to_string()), Duration::from_secs(10), now);
        }
        assert!(cache.contains(&key("0"), now));
        cache.insert(key("extra"), Duration::from_secs(10), now);
        assert!(cache.contains(&key("0"), now));
        assert!(!cache.contains(&key("1"), now));
        assert_eq!(cache.entries.lock().unwrap().len(), MAX_ENTRIES);
        cache.clear();
        assert!(!cache.contains(&key("0"), now));
    }

    #[test]
    fn permissions_are_partitioned_by_origin_url_credentials_method_and_headers() {
        let cache = PreflightCache::default();
        let now = Instant::now();
        let original = key("resource?version=1");
        cache.insert(original.clone(), Duration::from_secs(10), now);
        assert!(cache.contains(&key("resource?version=1#fragment"), now));
        for changed in [
            Key {
                origin: "https://other.example".into(),
                ..original.clone()
            },
            key("resource?version=2"),
            Key {
                credentials: true,
                ..original.clone()
            },
            Key {
                method: Method::DELETE,
                ..original.clone()
            },
            Key {
                headers: vec!["authorization".into()],
                ..original.clone()
            },
        ] {
            assert!(!cache.contains(&changed, now));
        }
        assert!(!PreflightCache::default().contains(&original, now));
        assert!(
            Key::new(
                "null",
                &Url::parse("https://api.example").unwrap(),
                false,
                &Method::PUT,
                &[]
            )
            .is_none()
        );
        assert!(
            Key::new(
                &"a".repeat(MAX_KEY_BYTES),
                &Url::parse("https://api.example").unwrap(),
                false,
                &Method::PUT,
                &[]
            )
            .is_none()
        );
    }

    #[test]
    fn max_age_uses_fetch_default_and_caps_server_values() {
        let mut headers = HeaderMap::new();
        assert_eq!(max_age(&headers).as_secs(), 5);
        for (value, expected) in [
            ("0", 0),
            ("60", 60),
            ("invalid", 5),
            ("999999999999999999999999999999", MAX_AGE_SECONDS),
        ] {
            headers.insert("access-control-max-age", value.parse().unwrap());
            assert_eq!(max_age(&headers).as_secs(), expected);
        }
        headers.append("access-control-max-age", "60".parse().unwrap());
        assert_eq!(max_age(&headers).as_secs(), 5);
    }
}
