use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use hayate::browser::{Network, Page};

#[derive(Default)]
struct Counts {
    options: usize,
    requests: usize,
}

struct Server {
    address: SocketAddr,
    counts: Arc<Mutex<Counts>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let counts = Arc::new(Mutex::new(Counts::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_counts = Arc::clone(&counts);
        let worker_stop = Arc::clone(&stop);
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if worker_stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(stream) = stream {
                    respond(stream, &worker_counts).unwrap();
                }
            }
        });
        Self {
            address,
            counts,
            stop,
            worker: Some(worker),
        }
    }

    fn page(&self, network: &Network) -> Page {
        network
            .load(
                url::Url::parse(&format!("http://{}/page", self.address)).unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap()
    }

    fn run(&self, page: &mut Page, body: &str) -> String {
        page.scripts()
            .evaluate(&format!(
                r#"
            var remote = 'http://localhost:{}';
            document.getElementById('out').textContent = 'pending';
            var sequence = Promise.resolve();
            {body}
            sequence.then(() => {{ document.getElementById('out').textContent = 'ok'; }},
                error => {{ window.lastFetchError = String(error); document.getElementById('out').textContent = error.name; }});
        "#,
                self.address.port()
            ))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while page.has_pending_fetch() && Instant::now() < deadline {
            if !page.scripts().poll_fetch() {
                thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(!page.has_pending_fetch(), "loopback fetch did not complete");
        let out = page.document().element_by_id("out").unwrap();
        let result = page.document().text_content(out);
        if result != "ok" {
            eprintln!(
                "fetch error: {:?}; requests: {:?}",
                page.scripts().evaluate("lastFetchError"),
                self.counts()
            );
        }
        result
    }

    fn counts(&self) -> (usize, usize) {
        let counts = self.counts.lock().unwrap();
        (counts.options, counts.requests)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn respond(mut stream: TcpStream, counts: &Mutex<Counts>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut origin = String::new();
    let mut requested_headers = String::new();
    let mut content_length = 0;
    let mut transfer_encoding = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "origin" => origin = value.trim().to_owned(),
                "access-control-request-headers" => requested_headers = value.trim().to_owned(),
                "content-length" => content_length = value.trim().parse().unwrap(),
                "transfer-encoding" => transfer_encoding = value.trim().to_owned(),
                _ => (),
            }
        }
    }
    reader.read_exact(&mut vec![0; content_length])?;
    // Empty PUT bodies may still use chunked framing. Consume the terminator
    // before closing, otherwise unread TCP data can turn the response into RST.
    if transfer_encoding.eq_ignore_ascii_case("chunked") {
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap(), 16)
                .map_err(std::io::Error::other)?;
            if size == 0 {
                loop {
                    line.clear();
                    if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                        break;
                    }
                }
                break;
            }
            reader.read_exact(&mut vec![0; size])?;
            let mut ending = [0; 2];
            reader.read_exact(&mut ending)?;
            assert_eq!(&ending, b"\r\n");
        }
    }
    let method = first.split_whitespace().next().unwrap();
    let path = first.split_whitespace().nth(1).unwrap();
    let mut headers = String::new();
    let body;
    let status;
    if path == "/page" {
        status = "200 OK";
        body = "<!doctype html><p id=out>waiting</p>";
    } else if method == "OPTIONS" {
        counts.lock().unwrap().options += 1;
        status = if path == "/denied" {
            "403 Forbidden"
        } else {
            "204 No Content"
        };
        body = "";
        headers.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nAccess-Control-Allow-Methods: PUT, DELETE\r\n"));
        let names = if path == "/wildcard" {
            "*"
        } else {
            &requested_headers
        };
        headers.push_str(&format!("Access-Control-Allow-Headers: {names}\r\n"));
        let age = if path == "/zero" { "0" } else { "600" };
        headers.push_str(&format!("Access-Control-Max-Age: {age}\r\n"));
    } else {
        let request_number = {
            let mut counts = counts.lock().unwrap();
            counts.requests += 1;
            counts.requests
        };
        status = "200 OK";
        body = "ok";
        if path != "/response-changes" || request_number != 2 {
            headers.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\n"));
        }
    }
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

#[test]
fn five_repeated_requests_need_one_preflight_and_new_documents_get_a_fresh_cache() {
    let server = Server::start();
    let network = Network::default();
    let mut page = server.page(&network);
    let script = r#"
        for (let index = 0; index < 5; index++) {
            sequence = sequence.then(() => fetch(remote + '/resource#' + index, {
                method: 'PUT', headers: {'X-Test': String(index)}
            })).then(response => response.text());
        }
    "#;
    assert_eq!(server.run(&mut page, script), "ok");
    assert_eq!(server.counts(), (1, 5));
    let mut next_document = server.page(&network);
    let result = server.run(&mut next_document, script);
    assert_eq!(
        result,
        "ok",
        "{:?}",
        next_document.scripts().evaluate("lastFetchError")
    );
    assert_eq!(server.counts(), (2, 10));
}

#[test]
fn max_age_zero_and_rejected_preflights_are_not_reused() {
    for (path, expected_requests) in [("zero", 3), ("denied", 0)] {
        let server = Server::start();
        let mut page = server.page(&Network::default());
        let script = format!(
            r#"
            for (let index = 0; index < 3; index++) {{
                sequence = sequence.then(() => fetch(remote + '/{path}', {{
                    method: 'PUT', headers: {{'X-Test': 'value'}}
                }})).catch(() => undefined);
            }}
        "#
        );
        assert_eq!(server.run(&mut page, &script), "ok");
        assert_eq!(server.counts(), (3, expected_requests));
    }
}

#[test]
fn changing_method_headers_url_or_credentials_requires_a_new_permission() {
    let server = Server::start();
    let mut page = server.page(&Network::default());
    assert_eq!(server.run(&mut page, r#"
        sequence = sequence.then(() => fetch(remote + '/resource', {method: 'PUT', headers: {'X-Test':'1'}}))
            .then(() => fetch(remote + '/resource', {method: 'DELETE', headers: {'X-Test':'1'}}))
            .then(() => fetch(remote + '/resource', {method: 'PUT', headers: {'X-Other':'1'}}))
            .then(() => fetch(remote + '/other', {method: 'PUT', headers: {'X-Test':'1'}}))
            .then(() => fetch(remote + '/resource', {method: 'PUT', headers: {'X-Test':'1'}, credentials: 'include'}));
    "#), "ok");
    assert_eq!(server.counts(), (5, 5));
}

#[test]
fn a_cached_wildcard_does_not_authorize_an_authorization_header() {
    let server = Server::start();
    let mut page = server.page(&Network::default());
    assert_eq!(server.run(&mut page, r#"
        sequence = sequence.then(() => fetch(remote + '/wildcard', {method:'PUT', headers:{'X-Test':'1'}}))
            .then(() => fetch(remote + '/wildcard', {method:'PUT', headers:{Authorization:'secret'}}));
    "#), "TypeError");
    assert_eq!(server.counts(), (2, 1));
}

#[test]
fn actual_response_cors_checks_still_run_and_failures_clear_cached_permissions() {
    let server = Server::start();
    let mut page = server.page(&Network::default());
    for (expected, counts) in [("ok", (1, 1)), ("TypeError", (1, 2)), ("ok", (2, 3))] {
        assert_eq!(
            server.run(
                &mut page,
                r#"
            sequence = sequence.then(() => fetch(remote + '/response-changes', {method:'PUT'}));
        "#
            ),
            expected
        );
        assert_eq!(server.counts(), counts);
    }
}
