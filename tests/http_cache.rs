use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use hayate::{browser::Network, js::Value};

const CACHE_FIXTURE: &str =
    "<!doctype html><title>Cache comparison</title><p>Identical document contents</p>";

struct Server {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<(String, HashMap<String, String>)>>>,
    body_bytes: Arc<Mutex<HashMap<String, usize>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let body_bytes = Arc::new(Mutex::new(HashMap::new()));
        let transferred = Arc::clone(&body_bytes);
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::Relaxed) {
                    break;
                }
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut input = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                if input.read_line(&mut first).unwrap() == 0 {
                    continue;
                }
                let path = first.split_whitespace().nth(1).unwrap().to_owned();
                let mut headers = HashMap::new();
                loop {
                    let mut line = String::new();
                    if input.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                    }
                }
                received
                    .lock()
                    .unwrap()
                    .push((path.clone(), headers.clone()));
                let mutated = received
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(path, _)| path == "/mutate");
                let revalidated = path == "/etag"
                    && headers
                        .get("if-none-match")
                        .is_some_and(|value| value == "\"first\"");
                let (status, cache, extra, body) = if revalidated {
                    ("304 Not Modified", "max-age=600", "ETag: \"first\"\r\n", "")
                } else {
                    match path.as_str() {
                        "/etag" => (
                            "200 OK",
                            "no-cache",
                            "ETag: \"first\"\r\n",
                            "<title>cached document</title><p>retained body</p>",
                        ),
                        "/perf-cached" => ("200 OK", "max-age=600", "", CACHE_FIXTURE),
                        "/perf-control" => ("200 OK", "no-store", "", CACHE_FIXTURE),
                        "/no-store" => ("200 OK", "no-store", "", "<p>uncacheable</p>"),
                        "/cookie" => (
                            "200 OK",
                            "max-age=600",
                            "Set-Cookie: session=private; Path=/\r\n",
                            "<p>credential response</p>",
                        ),
                        "/cors" => (
                            "200 OK",
                            "max-age=600",
                            "Access-Control-Allow-Origin: *\r\n",
                            "cross-origin body",
                        ),
                        "/mutate" if first.starts_with("POST ") => {
                            ("303 See Other", "no-store", "Location: /fresh\r\n", "")
                        }
                        "/fresh" if mutated => ("200 OK", "max-age=600", "", "updated body"),
                        "/page" => (
                            "200 OK",
                            "no-store",
                            "",
                            "<title>fetch fixture</title><p>ready</p>",
                        ),
                        "/form" => (
                            "200 OK",
                            "no-store",
                            "",
                            "<form id=mutation method=POST action=/mutate></form>",
                        ),
                        _ => (
                            "200 OK",
                            "max-age=600",
                            "",
                            "<title>cached document</title><p>retained body</p>",
                        ),
                    }
                };
                *transferred.lock().unwrap().entry(path).or_default() += body.len();
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: {cache}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        Self {
            address,
            requests,
            body_bytes,
            stop,
            thread: Some(thread),
        }
    }

    fn url(&self, path: &str) -> url::Url {
        url::Url::parse(&format!("http://{}{path}", self.address)).unwrap()
    }

    fn count(&self, path: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(url, _)| url == path)
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
fn repeated_navigation_reduces_body_transfer_against_no_store() {
    const VISITS: usize = 12;
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut samples = [Vec::new(), Vec::new()];
    for visit in 0..VISITS {
        for arm in [visit % 2, 1 - visit % 2] {
            let path = ["/perf-cached", "/perf-control"][arm];
            let start = Instant::now();
            let page = network.load(server.url(path), &cancel).unwrap();
            assert_eq!(page.title(), "Cache comparison");
            samples[arm].push(start.elapsed());
        }
    }
    assert_eq!(server.count("/perf-cached"), 1);
    assert_eq!(server.count("/perf-control"), VISITS);
    let bytes = server.body_bytes.lock().unwrap();
    assert_eq!(bytes["/perf-cached"], CACHE_FIXTURE.len());
    assert_eq!(bytes["/perf-control"], CACHE_FIXTURE.len() * VISITS);
    for (arm, (label, samples)) in ["cached", "control"]
        .into_iter()
        .zip(&mut samples)
        .enumerate()
    {
        samples.sort_unstable();
        let path = ["/perf-cached", "/perf-control"][arm];
        eprintln!(
            "{label} requests={} response_body_bytes={} median_navigation_us={}",
            server.count(path),
            bytes[path],
            (samples[5].as_micros() + samples[6].as_micros()) / 2
        );
    }
}

#[test]
fn fresh_navigation_avoids_transport_and_revalidation_reuses_the_document() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    for path in ["/fresh", "/etag"] {
        for _ in 0..3 {
            let page = network.load(server.url(path), &cancel).unwrap();
            assert_eq!(page.title(), "cached document");
            assert!(
                page.document()
                    .text_content(hayate::html::Document::ROOT)
                    .contains("retained body")
            );
        }
    }
    assert_eq!(server.count("/fresh"), 1);
    assert_eq!(server.count("/etag"), 2);
    let requests = server.requests.lock().unwrap();
    let revalidation = requests
        .iter()
        .filter(|(path, _)| path == "/etag")
        .nth(1)
        .unwrap();
    assert_eq!(revalidation.1.get("if-none-match").unwrap(), "\"first\"");
}

#[test]
fn no_store_and_cookie_responses_are_never_reused() {
    let server = Server::start();
    for path in ["/no-store", "/cookie"] {
        let network = Network::default();
        for _ in 0..2 {
            network
                .load(server.url(path), &AtomicBool::new(false))
                .unwrap();
        }
        assert_eq!(server.count(path), 2);
    }
    let requests = server.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|(path, _)| path == "/cookie")
            .nth(1)
            .unwrap()
            .1
            .get("cookie")
            .unwrap(),
        "session=private"
    );
}

#[test]
fn cached_fetch_still_checks_credentialed_cors() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts().evaluate(&format!(r#"
        var cacheResult = 'pending';
        var remote = 'http://localhost:{}/cors';
        fetch(remote, {{credentials:'omit'}}).then(r => r.text()).then(text => {{
            if (text !== 'cross-origin body') throw Error('wrong cached body');
            return fetch(remote, {{credentials:'include'}});
        }}).then(() => {{cacheResult = 'incorrectly allowed';}}, error => {{cacheResult = error.name;}});
    "#, server.address.port())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while page.has_pending_fetch() && Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!page.has_pending_fetch());
    assert_eq!(
        page.scripts().evaluate("cacheResult").unwrap(),
        Value::String("TypeError".into())
    );
    assert_eq!(
        server.count("/cors"),
        1,
        "credentialed CORS was rechecked on a fresh cache hit"
    );
}

#[test]
fn post_redirect_invalidates_fresh_fetch_before_the_following_get() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts().evaluate(r#"
        var mutationResult = 'pending';
        fetch('/fresh').then(r => r.text()).then(text => {
            if (!text.includes('retained body')) throw Error('wrong initial body');
            return fetch('/mutate', {method:'POST'});
        }).then(r => r.text()).then(text => { mutationResult = text; }, error => { mutationResult = error.name; });
    "#).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while page.has_pending_fetch() && Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!page.has_pending_fetch());
    assert_eq!(
        page.scripts().evaluate("mutationResult").unwrap(),
        Value::String("updated body".into())
    );
    assert_eq!(server.count("/fresh"), 2);
    assert_eq!(server.count("/mutate"), 1);
}

#[test]
fn submitted_form_redirect_invalidates_fresh_navigation() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    network.load(server.url("/fresh"), &cancel).unwrap();
    let mut page = network.load(server.url("/form"), &cancel).unwrap();
    let form = page.document().element_by_id("mutation").unwrap();
    let request = page.form_submission(form, None).unwrap().unwrap();
    let result = network.submit(request, &cancel).unwrap();
    assert_eq!(
        result.document().text_content(hayate::html::Document::ROOT),
        "updated body"
    );
    assert_eq!(server.count("/fresh"), 2);
}
