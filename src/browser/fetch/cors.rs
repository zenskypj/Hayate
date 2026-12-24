mod cache;
pub(super) use cache::PreflightCache;

use std::time::{Duration, Instant};

use ureq::http::{HeaderMap, HeaderName, Method, Request};
use url::Url;

use super::{FetchRequest, send};

const RESPONSE_HEADERS: &[&str] = &[
    "cache-control",
    "content-language",
    "content-length",
    "content-type",
    "expires",
    "last-modified",
    "pragma",
];

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a [u8]> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.as_bytes())
}

fn tokens(headers: &HeaderMap, name: &str) -> Option<Vec<Vec<u8>>> {
    headers
        .get_all(name)
        .iter()
        .flat_map(|value| value.as_bytes().split(|&byte| byte == b','))
        .map(<[u8]>::trim_ascii)
        .filter(|item| !item.is_empty())
        .map(|item| HeaderName::from_bytes(item).ok().map(|_| item.to_vec()))
        .collect()
}

pub(in crate::browser) fn allows(headers: &HeaderMap, origin: &str, include: bool) -> bool {
    let Some(allowed) = single_header(headers, "access-control-allow-origin") else {
        return false;
    };
    if !include && allowed == b"*" {
        return true;
    }
    allowed == origin.as_bytes()
        && (!include || single_header(headers, "access-control-allow-credentials") == Some(b"true"))
}

pub(super) fn filter(headers: &mut HeaderMap, include: bool) {
    let exposed = tokens(headers, "access-control-expose-headers").unwrap_or_default();
    if !include && exposed.iter().any(|name| name == b"*") {
        return;
    }
    headers.retain(|name, _| {
        RESPONSE_HEADERS.contains(&name.as_str())
            || exposed
                .iter()
                .any(|item| item.eq_ignore_ascii_case(name.as_str().as_bytes()))
    });
}

fn unsafe_byte(byte: u8) -> bool {
    (byte < 0x20 && byte != b'\t') || byte == 0x7f || b"\"():<>?@[\\]{}".contains(&byte)
}

fn safelisted(name: &HeaderName, value: &[u8]) -> bool {
    if value.len() > 128 {
        return false;
    }
    match name.as_str() {
        "accept" => !value.iter().copied().any(unsafe_byte),
        "accept-language" | "content-language" => value
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || b" *,-.;=".contains(&byte)),
        "content-type" => {
            !value.iter().copied().any(unsafe_byte)
                && value
                    .split(|&byte| byte == b';')
                    .next()
                    .is_some_and(|media| {
                        [
                            b"application/x-www-form-urlencoded".as_slice(),
                            b"multipart/form-data",
                            b"text/plain",
                        ]
                        .iter()
                        .any(|mime| media.trim_ascii().eq_ignore_ascii_case(mime))
                    })
        }
        "range" => value.strip_prefix(b"bytes=").is_some_and(|range| {
            let mut parts = range.splitn(2, |&byte| byte == b'-');
            let start = parts.next().unwrap();
            let Some(end) = parts.next() else {
                return false;
            };
            let number = |bytes: &[u8]| {
                if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
                    return None;
                }
                std::str::from_utf8(bytes).ok()?.parse::<u64>().ok()
            };
            number(start)
                .is_some_and(|start| end.is_empty() || number(end).is_some_and(|end| start <= end))
        }),
        _ => false,
    }
}

fn safe_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::POST)
}

pub(super) fn preflight(
    agent: &ureq::Agent,
    url: &Url,
    origin: &str,
    request: &FetchRequest,
    include: bool,
    timeout: Duration,
    identity: &crate::browser::settings::DeviceIdentity,
    cache: &PreflightCache,
) -> Result<(), &'static str> {
    const DENIED: &str = "CORS preflight denied";
    let mut unsafe_names = Vec::new();
    let mut safe_names = Vec::new();
    let mut safe_bytes = 0;
    for name in request.headers.keys() {
        let values = request.headers.get_all(name);
        let mut iter = values.iter();
        let first = iter.next().unwrap();
        if iter.next().is_none() && safelisted(name, first.as_bytes()) {
            safe_names.push(name.as_str());
            safe_bytes += first.as_bytes().len();
        } else {
            unsafe_names.push(name.as_str());
        }
    }
    if safe_bytes > 1024 {
        unsafe_names.extend(safe_names);
    }
    if unsafe_names.is_empty() && safe_method(&request.method) {
        return Ok(());
    }
    unsafe_names.sort_unstable();
    let cache_key = cache::Key::new(origin, url, include, &request.method, &unsafe_names);
    if cache_key
        .as_ref()
        .is_some_and(|key| cache.contains(key, Instant::now()))
    {
        return Ok(());
    }
    let mut builder = Request::builder()
        .method(Method::OPTIONS)
        .uri(&url[..url::Position::AfterQuery])
        .header("user-agent", identity.user_agent.as_str())
        .header("origin", origin)
        .header("access-control-request-method", request.method.as_str());
    if let Some(hints) = identity.client_hints(url) {
        for (name, value) in hints {
            builder = builder.header(name, value);
        }
    }
    if !unsafe_names.is_empty() {
        builder = builder.header("access-control-request-headers", unsafe_names.join(","));
    }
    let response = send(agent, builder.body(()), timeout, false).map_err(|_| DENIED)?;
    let headers = response.headers();
    if !response.status().is_success() || !allows(headers, origin, include) {
        return Err(DENIED);
    }
    let methods = tokens(headers, "access-control-allow-methods").ok_or(DENIED)?;
    if !safe_method(&request.method)
        && !methods.iter().any(|method| {
            method == request.method.as_str().as_bytes() || (!include && method == b"*")
        })
    {
        return Err(DENIED);
    }
    let names = tokens(headers, "access-control-allow-headers").ok_or(DENIED)?;
    if unsafe_names.iter().any(|&name| {
        !names.iter().any(|allowed| {
            allowed.eq_ignore_ascii_case(name.as_bytes())
                || (!include && name != "authorization" && allowed == b"*")
        })
    }) {
        return Err(DENIED);
    }
    // Cache only this fully validated permission set. Exact matching is more
    // conservative than reusing every method/header granted by the response.
    if let Some(key) = cache_key {
        cache.insert(key, cache::max_age(headers), Instant::now());
    }
    Ok(())
}
