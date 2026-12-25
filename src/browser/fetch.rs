mod cors;
pub(super) use cors::allows as cors_allows;

use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use ureq::{
    AsSendBody,
    http::{HeaderMap, Method, Request},
};
use url::Url;

use super::{Network, cookies::Site, document_base, resource_address};
use crate::html::Document;

const NETWORK_ERROR: &str = "Network request failed";
/// Upper bound for one `fetch()` response body kept in memory.
pub(crate) const FETCH_BODY_LIMIT: usize = 32 * 1024 * 1024;
/// Upper bound for response bodies held by concurrent fetches in one tab.
pub(crate) const TAB_FETCH_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub(crate) struct FetchBudget {
    limit: usize,
    used: AtomicUsize,
}

impl FetchBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            used: AtomicUsize::new(0),
        }
    }

    pub(crate) fn reserve(self: &Arc<Self>, bytes: usize) -> Option<FetchBudgetGuard> {
        let mut current = self.used.load(Ordering::Relaxed);
        loop {
            let next = current.checked_add(bytes)?;
            if next > self.limit {
                return None;
            }
            match self.used.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(FetchBudgetGuard {
                        budget: Arc::clone(self),
                        reserved: bytes,
                    });
                }
                Err(value) => current = value,
            }
        }
    }
}

pub(crate) struct FetchBudgetGuard {
    budget: Arc<FetchBudget>,
    reserved: usize,
}

impl FetchBudgetGuard {
    /// A cloned buffered body owns a separate copy of the response bytes.
    pub(crate) fn duplicate(&self) -> Option<Self> {
        self.budget.reserve(self.reserved)
    }

    pub(crate) fn grow(&mut self, bytes: usize) -> Result<(), &'static str> {
        let mut additional = self
            .budget
            .reserve(bytes)
            .ok_or("Fetch memory limit exceeded")?;
        self.reserved += bytes;
        additional.reserved = 0;
        Ok(())
    }

    pub(crate) fn empty() -> Self {
        Self {
            budget: Arc::new(FetchBudget::new(0)),
            reserved: 0,
        }
    }
}

impl std::fmt::Debug for FetchBudgetGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FetchBudgetGuard")
    }
}

impl Drop for FetchBudgetGuard {
    fn drop(&mut self) {
        if self.reserved != 0 {
            self.budget.used.fetch_sub(self.reserved, Ordering::AcqRel);
        }
    }
}

fn append_body(bytes: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<(), &'static str> {
    let length = bytes.len().checked_add(chunk.len()).ok_or(NETWORK_ERROR)?;
    if length > limit {
        return Err(NETWORK_ERROR);
    }
    bytes.try_reserve(chunk.len()).map_err(|_| NETWORK_ERROR)?;
    bytes.extend_from_slice(chunk);
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Redirect {
    Follow,
    Error,
    Manual,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

pub(crate) struct FetchRequest {
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    pub credentials: Credentials,
    pub same_origin_only: bool,
    pub redirect: Redirect,
}

#[derive(Debug)]
pub(crate) struct FetchResponse {
    pub url: String,
    pub status: u16,
    pub status_text: &'static str,
    pub redirected: bool,
    pub cors: bool,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    pub budget: FetchBudgetGuard,
}

impl FetchResponse {
    pub(crate) fn opaque() -> Self {
        Self {
            url: String::new(),
            status: 0,
            status_text: "",
            redirected: false,
            cors: false,
            headers: HeaderMap::new(),
            body: None,
            budget: FetchBudgetGuard::empty(),
        }
    }
}

pub(crate) type FetchResult = Result<FetchResponse, &'static str>;

pub(crate) enum FetchEvent {
    Headers(FetchResponse),
    Chunk(Vec<u8>, FetchBudgetGuard),
    Complete(FetchResult),
}

// Dropping a request stops further transport work independently of the page lifetime.
pub(crate) struct FetchTask {
    pub receiver: mpsc::Receiver<FetchResult>,
    active: Arc<std::sync::Mutex<Option<ureq::Agent>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for FetchTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(agent) = self.active.lock().unwrap_or_else(|e| e.into_inner()).take() {
            agent.shutdown();
        }
    }
}

struct Cancellation {
    page: Arc<AtomicBool>,
    request: Arc<AtomicBool>,
    active: Arc<std::sync::Mutex<Option<ureq::Agent>>>,
}

impl Cancellation {
    fn check(&self) -> Result<(), &'static str> {
        if self.page.load(Ordering::Relaxed) || self.request.load(Ordering::Relaxed) {
            Err("Fetch was cancelled")
        } else {
            Ok(())
        }
    }
}

pub(crate) struct FetchContext {
    network: Network,
    source: Url,
    pub(crate) user_agent: &'static str,
    cancel: Arc<AtomicBool>,
    preflight_cache: Arc<cors::PreflightCache>,
}

impl FetchContext {
    pub(crate) fn body_budget(&self) -> &Arc<FetchBudget> {
        &self.network.fetch_budget
    }

    pub(crate) fn set_preferences(&mut self, settings: Arc<super::settings::Settings>) {
        self.network.preferences = Some(settings);
    }

    pub(crate) fn preferences(&self) -> Arc<super::settings::Settings> {
        self.network.preferences()
    }

    pub(crate) fn indexed_storage(&self) -> super::storage::Area {
        self.network.storage_areas(&self.source).0
    }

    pub(crate) fn fork(&self) -> Self {
        Self {
            network: self.network.clone(),
            source: self.source.clone(),
            user_agent: self.user_agent,
            cancel: Arc::new(AtomicBool::new(false)),
            preflight_cache: Arc::default(),
        }
    }

    pub(crate) fn extension_resource(&self, url: &Url) -> Option<(String, Vec<u8>)> {
        self.network.extension_resource(url)
    }

    pub(crate) fn document_url(&self) -> &Url {
        &self.source
    }

    pub(crate) fn set_document_url(&mut self, url: &Url) {
        self.source.clone_from(url);
    }
}

impl Drop for FetchContext {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FetchContext {
    pub fn new(network: Network, source: Url, user_agent: &'static str) -> Self {
        Self {
            network,
            source,
            user_agent,
            cancel: Arc::default(),
            preflight_cache: Arc::default(),
        }
    }

    pub fn resolve(
        &self,
        document: Option<&Document>,
        address: &str,
        same_origin_only: bool,
    ) -> Result<Url, &'static str> {
        let document_base_url;
        let base = if let Some(document) = document {
            document_base_url = document_base(document, &self.source);
            &document_base_url
        } else {
            &self.source
        };
        let url = resource_address(base, address).ok_or("Invalid fetch URL")?;
        check_target(&url, &self.source, same_origin_only)?;
        Ok(url)
    }

    pub fn start(&self, url: Url, request: FetchRequest) -> Result<FetchTask, &'static str> {
        self.launch(url, request, false, None)
    }

    pub fn stream(
        &self,
        url: Url,
        request: FetchRequest,
        opaque: bool,
    ) -> Result<(FetchTask, mpsc::Receiver<FetchEvent>), &'static str> {
        let (tx, rx) = mpsc::sync_channel(8);
        Ok((self.launch(url, request, opaque, Some(tx))?, rx))
    }

    fn launch(
        &self,
        url: Url,
        request: FetchRequest,
        opaque: bool,
        events: Option<mpsc::SyncSender<FetchEvent>>,
    ) -> Result<FetchTask, &'static str> {
        let network = self.network.clone();
        let source = self.source.clone();
        let user_agent = self.user_agent;
        let preflight_cache = Arc::clone(&self.preflight_cache);
        let request_cancel = Arc::new(AtomicBool::new(false));
        let active = Arc::new(std::sync::Mutex::new(None));
        let cancel = Cancellation {
            active: Arc::clone(&active),
            page: Arc::clone(&self.cancel),
            request: Arc::clone(&request_cancel),
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        network
            .fetch_workers
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |active| {
                (active < 24).then_some(active + 1)
            })
            .map_err(|_| "Too many active requests")?;

        // Reserve one of the browser-wide slots until the transport is done, also on spawn failure.
        let slot = WorkerSlot(Arc::clone(&network.fetch_workers));
        std::thread::Builder::new()
            .name("hayate-fetch".into())
            .spawn(move || {
                let _slot = slot;
                let target = crate::console_log::target(&url);
                let started = std::time::Instant::now();
                crate::console_log::event("fetch", format_args!("{} {target}", request.method));
                let result = exchange(
                    &network,
                    &source,
                    url,
                    request,
                    user_agent,
                    &cancel,
                    &preflight_cache,
                    opaque,
                    events.as_ref(),
                );
                crate::console_log::event(
                    "fetch result",
                    format_args!(
                        "{target} {} {}ms",
                        result.as_ref().err().copied().unwrap_or("ok"),
                        started.elapsed().as_millis()
                    ),
                );
                // Network/CORS failures invalidate previously granted permissions. Clearing
                // the document's cache is deliberately more conservative than URL-only eviction.
                if let Err(error) = &result
                    && std::env::var_os("KAZE_TRACE").is_some()
                {
                    eprintln!("KAZE_FETCH error {error}");
                }
                if result.is_err() {
                    preflight_cache.clear();
                }
                if let Some(events) = events {
                    let _ = events.send(FetchEvent::Complete(result));
                } else {
                    let _ = sender.send(result);
                }
            })
            .map_err(|_| "Cannot start the request")?;
        Ok(FetchTask {
            receiver,
            cancel: request_cancel,
            active,
        })
    }
}

struct WorkerSlot(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn check_target(url: &Url, source: &Url, same_origin_only: bool) -> Result<(), &'static str> {
    if same_origin_only && url.origin() != source.origin() {
        return Err("Fetch requires a same-origin target");
    }
    if source.scheme() == "https" && url.scheme() != "https" {
        return Err("Fetch target would load mixed content");
    }
    // Fetch Standard's blocked HTTP(S) ports.
    if matches!(
        url.port_or_known_default(),
        Some(
            0
            | 1
            | 7
            | 9
            | 11
            | 13
            | 15
            | 17
            | 19..=23
            | 25
            | 37
            | 42
            | 43
            | 53
            | 69
            | 77
            | 79
            | 87
            | 95
            | 101..=104
            | 109..=111
            | 113
            | 115
            | 117
            | 119
            | 123
            | 135
            | 137
            | 139
            | 143
            | 161
            | 179
            | 389
            | 427
            | 465
            | 512..=515
            | 526
            | 530..=532
            | 540
            | 548
            | 554
            | 556
            | 563
            | 587
            | 601
            | 636
            | 989
            | 990
            | 993
            | 995
            | 1719
            | 1720
            | 1723
            | 2049
            | 3659
            | 4045
            | 4190
            | 5060
            | 5061
            | 6000
            | 6566
            | 6665..=6669
            | 6679
            | 6697
            | 10080,
        )
    ) {
        return Err("Fetch target uses a blocked port");
    }
    Ok(())
}

fn exchange(
    network: &Network,
    source: &Url,
    mut url: Url,
    mut request: FetchRequest,
    user_agent: &str,
    cancel: &Cancellation,
    preflight_cache: &cors::PreflightCache,
    opaque: bool,
    events: Option<&mpsc::SyncSender<FetchEvent>>,
) -> FetchResult {
    let deadline = Instant::now() + Duration::from_secs(35);
    let source_origin = source.origin();
    let mut origin = source_origin.ascii_serialization();
    let site = Site::of(source);
    let mut same_site = true;
    let mut cors = false;
    let include = request.credentials == Credentials::Include;
    let rules = network.extension_rules(false);
    let preferences = network.preferences();
    let language = preferences.accept_language();
    let identity = preferences.platform.identity(user_agent);
    for redirects in 0..=20 {
        cancel.check()?;
        super::apply_extension_rules(
            &rules,
            &mut url,
            Some(source),
            super::RuleKind::Fetch,
            request.method.as_str(),
        )
        .map_err(|_| "Request blocked by an extension")?;
        if !super::social_embeds::permitted(preferences.social_embeds, source, &url) {
            return Err("Third-party social embed blocked");
        }
        check_target(&url, source, request.same_origin_only)?;
        let same_origin = url.origin() == source_origin;
        cors |= !same_origin;
        same_site &= site.matches(&url);
        let credentials = include || (!cors && request.credentials == Credentials::SameOrigin);
        let agent = network.agent(&url);
        // shutdown() affects the entire pool. Keep streamed fetches isolated
        // so cancelling one blocked read cannot interrupt another request.
        let agent = if events.is_some() {
            let isolated = ureq::Agent::new_with_config(agent.config().clone());
            let mut active = cancel.active.lock().unwrap_or_else(|e| e.into_inner());
            cancel.check()?;
            *active = Some(isolated.clone());
            isolated
        } else {
            agent
        };
        if cors && !opaque {
            cors::preflight(
                &agent,
                &url,
                &origin,
                &request,
                include,
                time_left(deadline)?,
                &identity,
                preflight_cache,
            )?;
            cancel.check()?;
        }
        let mut builder = Request::builder()
            .method(request.method.clone())
            .uri(&url[..url::Position::AfterQuery]);
        let headers = builder.headers_mut().ok_or(NETWORK_ERROR)?;
        headers.clone_from(&request.headers);
        if !headers.contains_key("accept") {
            headers.insert("accept", "*/*".parse().unwrap());
        }
        if !headers.contains_key("accept-language") {
            headers.insert(
                "accept-language",
                language.parse().map_err(|_| NETWORK_ERROR)?,
            );
        }
        if !headers.contains_key("user-agent") {
            headers.insert(
                "user-agent",
                identity.user_agent.parse().map_err(|_| NETWORK_ERROR)?,
            );
        }
        if !headers.contains_key("sec-fetch-site") {
            headers.insert(
                "sec-fetch-site",
                super::fetch_site(Some(source), &url).parse().unwrap(),
            );
        }
        if !headers.contains_key("sec-fetch-mode") {
            headers.insert(
                "sec-fetch-mode",
                if opaque {
                    "no-cors"
                } else if request.same_origin_only {
                    "same-origin"
                } else {
                    "cors"
                }
                .parse()
                .unwrap(),
            );
        }
        if !headers.contains_key("sec-fetch-dest") {
            headers.insert("sec-fetch-dest", "empty".parse().unwrap());
        }
        if let Some(hints) = identity.client_hints(&url) {
            for (name, value) in hints {
                if !headers.contains_key(name) {
                    headers.insert(name, value.parse().map_err(|_| NETWORK_ERROR)?);
                }
            }
        }
        if (cors && !opaque) || (request.method != Method::GET && request.method != Method::HEAD) {
            builder = builder.header("origin", origin.as_str());
        }
        if credentials {
            let cookies = network.cookies.request_header(&url, same_site, false);
            if !cookies.is_empty() {
                builder = builder.header("cookie", cookies);
            }
        }
        cancel.check()?;
        let timeout = time_left(deadline)?;
        let cache_request = super::cache::Request::new(
            &url,
            Some(source),
            request.method.as_str(),
            builder.headers_ref().cloned().unwrap_or_default(),
        );
        let event_stream = request
            .headers
            .get_all("accept")
            .iter()
            .filter_map(|h| h.to_str().ok())
            .flat_map(|h| h.split(','))
            .any(is_event_stream);
        let cached = if event_stream {
            super::cache::Lookup::Miss
        } else {
            network.cache.lookup(&cache_request)
        };
        let mut from_cache = matches!(cached, super::cache::Lookup::Fresh(_));
        if let super::cache::Lookup::Stale(value) = &cached {
            for (name, value) in value.validators() {
                builder = builder.header(name, value);
            }
        }
        let mut response = if let super::cache::Lookup::Fresh(value) = &cached {
            value.response()
        } else {
            match request.body.clone() {
                Some(body) => send(&agent, builder.body(body), timeout, events.is_some()),
                // An absent POST/PUT payload has known length zero. Passing ()
                // makes the transport send a separate chunk terminator, which
                // can race an early streaming response and reset the socket.
                None if matches!(request.method, Method::POST | Method::PUT) => send(
                    &agent,
                    builder.body(Vec::<u8>::new()),
                    timeout,
                    events.is_some(),
                ),
                None => send(&agent, builder.body(()), timeout, events.is_some()),
            }
            .map_err(|_| NETWORK_ERROR)?
        };
        if response.status().as_u16() == 304
            && let super::cache::Lookup::Stale(value) = &cached
        {
            response = network
                .cache
                .revalidated(&cache_request, value, response.headers());
            from_cache = true;
        }
        if request.method != Method::GET
            && request.method != Method::HEAD
            && (200..400).contains(&response.status().as_u16())
        {
            network.cache.clear();
        }

        cancel.check()?;
        if credentials {
            network.cookies.receive(
                &url,
                response
                    .headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|value| value.to_str().ok()),
                same_site,
                false,
            );
        }
        if cors && !opaque && !cors::allows(response.headers(), &origin, include) {
            return Err("CORS response denied");
        }
        let status = response.status();
        crate::console_log::event(
            "fetch headers",
            format_args!("{status} {}", crate::console_log::target(&url)),
        );
        if std::env::var_os("KAZE_TRACE").is_some() {
            eprintln!(
                "KAZE_FETCH {} {} {}",
                request.method,
                status.as_u16(),
                url[..url::Position::AfterQuery].to_owned()
            );
        }
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
            && let Some(location) = response.headers().get("location")
        {
            match request.redirect {
                Redirect::Error => return Err("Fetch encountered a redirect"),
                Redirect::Manual => {
                    return Ok(FetchResponse {
                        url: url[..url::Position::AfterQuery].to_owned(),
                        status: 0,
                        status_text: "",
                        redirected: redirects != 0,
                        cors,
                        headers: HeaderMap::new(),
                        body: None,
                        budget: FetchBudgetGuard::empty(),
                    });
                }
                Redirect::Follow => (),
            }
            if redirects == 20 {
                return Err("Too many fetch redirects");
            }
            let target = location
                .to_str()
                .ok()
                .and_then(|value| resource_address(&url, value))
                .ok_or("Invalid fetch redirect")?;
            check_target(&target, source, request.same_origin_only)?;
            if target.origin() != url.origin() {
                request.headers.remove("authorization");
                if !same_origin {
                    origin = "null".to_owned();
                }
            }
            if (matches!(status.as_u16(), 301 | 302) && request.method == Method::POST)
                || (status.as_u16() == 303
                    && request.method != Method::GET
                    && request.method != Method::HEAD)
            {
                request.method = Method::GET;
                request.body = None;
                for name in [
                    "content-encoding",
                    "content-language",
                    "content-location",
                    "content-type",
                ] {
                    request.headers.remove(name);
                }
            }
            url = target;
            continue;
        }
        if opaque {
            return Ok(FetchResponse::opaque());
        }
        let response_headers = response.headers().clone();
        // Fetch and XHR clients may ask for */* even on an SSE endpoint.
        let event_stream = event_stream
            || response_headers
                .get("content-type")
                .and_then(|h| h.to_str().ok())
                .is_some_and(is_event_stream);
        let mut headers = response_headers.clone();
        headers.remove("set-cookie");
        headers.remove("set-cookie2");
        if cors {
            cors::filter(&mut headers, include);
        }
        let mut budget = network
            .fetch_budget
            .reserve(0)
            .ok_or("Fetch memory limit exceeded")?;
        let body = if request.method == Method::HEAD
            || matches!(status.as_u16(), 101 | 103 | 204 | 205 | 304)
        {
            None
        } else {
            if let Some(events) = events {
                events
                    .send(FetchEvent::Headers(FetchResponse {
                        url: url[..url::Position::AfterQuery].to_owned(),
                        status: status.as_u16(),
                        status_text: status.canonical_reason().unwrap_or(""),
                        redirected: redirects != 0,
                        cors,
                        headers: headers.clone(),
                        body: None,
                        budget: FetchBudgetGuard::empty(),
                    }))
                    .map_err(|_| "Fetch was cancelled")?;
            }
            let mut total = 0;
            let mut cache_copy = !from_cache && !event_stream;
            let mut reader = response.body_mut().as_reader();
            let mut bytes = Vec::new();
            let mut chunk = [0; 8192];
            loop {
                cancel.check()?;
                if events.is_none() {
                    time_left(deadline)?;
                }
                let count = reader.read(&mut chunk).map_err(|_| NETWORK_ERROR)?;
                if count == 0 {
                    break;
                }
                cancel.check()?;
                total += count;
                if total > FETCH_BODY_LIMIT {
                    return Err("Fetch body limit exceeded");
                }
                if let Some(events) = events {
                    let lease = network
                        .fetch_budget
                        .reserve(count)
                        .ok_or("Fetch memory limit exceeded")?;
                    events
                        .send(FetchEvent::Chunk(chunk[..count].to_vec(), lease))
                        .map_err(|_| "Fetch was cancelled")?;
                    // A cache candidate is optional. Never let a second copy
                    // of a large response crowd out its consumer.
                    if cache_copy && (total > 2 * 1024 * 1024 || budget.grow(count).is_err()) {
                        cache_copy = false;
                        bytes = Vec::new();
                        budget = FetchBudgetGuard::empty();
                    }
                    if !cache_copy {
                        continue;
                    }
                } else {
                    budget.grow(count)?;
                }
                append_body(&mut bytes, &chunk[..count], FETCH_BODY_LIMIT)?;
            }
            (events.is_none() || cache_copy).then_some(bytes)
        };
        cancel.check()?;
        if !from_cache
            && !event_stream
            && let Some(bytes) = &body
        {
            network
                .cache
                .store(&cache_request, status.as_u16(), &response_headers, bytes);
        }
        return Ok(FetchResponse {
            url: url[..url::Position::AfterQuery].to_owned(),
            status: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or(""),
            redirected: redirects != 0,
            cors,
            headers,
            body,
            budget,
        });
    }
    Err("Too many fetch redirects")
}

fn is_event_stream(value: &str) -> bool {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
}

fn time_left(deadline: Instant) -> Result<Duration, &'static str> {
    deadline
        .checked_duration_since(Instant::now())
        .map(|remaining| remaining.min(Duration::from_secs(6)))
        .ok_or("Fetch timed out")
}

fn send(
    agent: &ureq::Agent,
    request: Result<Request<impl AsSendBody>, ureq::http::Error>,
    timeout: Duration,
    streaming: bool,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let options = agent.configure_request(request?);
    // A live response can outlast the initial header deadline. Bound each
    // idle read instead, keeping the worker count and byte caps unchanged.
    let options = if streaming {
        options
            .timeout_resolve(Some(timeout))
            .timeout_send_request(Some(timeout))
            .timeout_send_body(Some(timeout))
            .timeout_recv_response(Some(timeout))
            .timeout_per_read(Some(Duration::from_secs(60)))
    } else {
        options.timeout_global(Some(timeout))
    };
    agent.run(options.build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_body_reading_stops_at_the_limit() {
        let mut bytes = Vec::new();
        super::append_body(&mut bytes, b"1234", 8).unwrap();
        super::append_body(&mut bytes, b"5678", 8).unwrap();
        assert_eq!(bytes, b"12345678");
        assert_eq!(
            super::append_body(&mut bytes, b"9", 8),
            Err("Network request failed")
        );
    }

    #[test]
    fn tab_budget_caps_concurrent_bodies_and_releases_on_drop() {
        let budget = std::sync::Arc::new(super::FetchBudget::new(8));
        let first = budget.reserve(5).expect("first reservation");
        assert!(budget.reserve(4).is_none());
        drop(first);
        assert!(budget.reserve(8).is_some());
    }

    #[test]
    fn invalid_configured_user_agent_returns_an_error_instead_of_panicking() {
        let network = Network {
            preferences: Some(Arc::default()),
            ..Network::default()
        };
        let context = FetchContext::new(
            network,
            Url::parse("http://127.0.0.1:65530/").unwrap(),
            "Hayate\r\nX-Injected: yes",
        );
        let request = FetchRequest {
            method: Method::GET,
            headers: HeaderMap::new(),
            body: None,
            credentials: Credentials::Omit,
            same_origin_only: false,
            redirect: Redirect::Follow,
        };
        let task = context.start(context.source.clone(), request).unwrap();
        assert_eq!(
            task.receiver
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap_err(),
            "Network request failed"
        );
    }
}
