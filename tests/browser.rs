use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use hayate::{
    browser::{LoadError, Network, address},
    css::Viewport,
    layout::{FragmentKind, layout_with_resources},
    raster::RasterMeasurer,
};
use image::{ImageEncoder, codecs::png::PngEncoder};

struct Server {
    address: SocketAddr,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(stream) = stream {
                    let _ = respond(stream);
                }
            }
        });
        Self {
            address,
            cancel,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> url::Url {
        address(&format!("http://{}{path}", self.address)).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn respond(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut request = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    request.read_line(&mut first)?;
    let mut content_length = 0;
    let mut content_type = String::new();
    let mut cookies = String::new();
    let mut host = String::new();
    let mut referer = String::new();
    let mut origin = String::new();
    let mut custom = String::new();
    let mut authorization = String::new();
    let mut requested_method = String::new();
    let mut requested_headers = String::new();
    loop {
        let mut line = String::new();
        if request.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                content_length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("Content-Type") {
                content_type = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Cookie") {
                cookies = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Host") {
                host = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Referer") {
                referer = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Origin") {
                origin = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("X-Hayate-Test") {
                custom = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Authorization") {
                authorization = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Access-Control-Request-Method") {
                requested_method = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("Access-Control-Request-Headers") {
                requested_headers = value.trim().to_owned();
            }
        }
    }
    let mut submitted = vec![0; content_length];
    request.read_exact(&mut submitted)?;
    let method = first.split_whitespace().next().unwrap_or("");
    let mut redirect = None::<String>;
    let mut set_cookies = Vec::new();
    let mut headers = Vec::<(&str, String)>::new();
    let port = host.rsplit_once(':').map(|(_, port)| port).unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("");
    let (status, media, body) = match path {
        "/truly-simple" => ("200 OK", "text/html; charset=utf-8", include_bytes!("fixtures/truly-simple.html").to_vec()),
        "/svg-use" | "/svg-use-blocked" => {
            if path.ends_with("-blocked") {
                headers.push(("Content-Security-Policy", "img-src 'none'".into()));
            }
            ("200 OK", "text/html", br##"<!doctype html>
                <svg id="icon" style="color:#008040" width="20" height="20"><use href="/sprite.svg#square"/></svg>
                <svg id="second" width="20" height="20"><use xlink:href="/sprite.svg#painted"/></svg>
                <svg id="redirect" width="20" height="20"><use href="/sprite-off-origin#square"/></svg>
            "##.to_vec())
        }
        "/sprite.svg" => ("200 OK", "image/svg+xml", br##"<svg xmlns="http://www.w3.org/2000/svg">
             <defs>
               <symbol id="square" viewBox="0 0 10 10"><rect width="10" height="10" fill="currentColor"/></symbol>
               <symbol id="painted" viewBox="0 0 10 10"><rect width="10" height="10" fill="url(#blue)"/></symbol>
               <linearGradient id="blue"><stop stop-color="#004080"/></linearGradient>
             </defs>
          </svg>"##.to_vec()),
        "/sprite-off-origin" => {
            redirect = Some(format!("http://localhost:{port}/sprite.svg"));
            ("302 Found", "text/plain", Vec::new())
        }
        "/script-policy" => {
            use base64::{Engine, engine::general_purpose::STANDARD};
            use sha2::{Digest, Sha256};
            let integrity = STANDARD.encode(Sha256::digest(b"window.verified = true;"));
            headers.push(("Content-Security-Policy", "script-src 'self' 'nonce-hayate-test'".into()));
            headers.push(("Content-Security-Policy", "default-src 'none'; script-src 'self' 'nonce-hayate-test'".into()));
            let page = format!(r#"<!doctype html>
                <script>window.unexpectedInline = true;</script>
                <script nonce="hayate-test">
                    window.allowedInline = true;
                    window.rejected = 0;
                    for (const compile of [() => eval('1'), () => Function('return 1'), () => setTimeout('1')]) {{
                        try {{ compile(); }} catch (error) {{ window.rejected++; }}
                    }}
                    const script = document.createElement('script');
                    script.textContent = 'window.unexpectedDynamic = true;';
                    document.head.appendChild(script);
                </script>
                <script src="/integrity-valid.js" integrity="sha256-{integrity}"></script>
                <script src="/integrity-other.js" integrity="sha256-{integrity}"></script>
                <script type="module" src="/integrity-module.js" integrity="sha256-{integrity}"></script>
                <body onload="window.unexpectedOnload = true;">
            "#);
            ("200 OK", "text/html", page.into_bytes())
        }
        "/integrity-valid.js" => ("200 OK", "text/javascript", b"window.verified = true;".to_vec()),
        "/integrity-other.js" => ("200 OK", "text/javascript", b"window.unexpectedClassic = true;".to_vec()),
        "/integrity-module.js" => ("200 OK", "text/javascript", b"window.unexpectedModule = true;".to_vec()),
        "/strict-dynamic-script-policy" => {
            headers.push(("Content-Security-Policy", "script-src 'self' 'nonce-hayate-test' 'strict-dynamic'".into()));
            ("200 OK", "text/html", br#"<!doctype html>
                <script src="/integrity-other.js"></script>
                <script nonce="hayate-test">
                    const script = document.createElement('script');
                    script.src = '/integrity-valid.js';
                    document.head.appendChild(script);
                </script>
            "#.to_vec())
        }
        "/module-nonce" => {
            headers.push(("Content-Security-Policy", "script-src 'nonce-fixture-module'".into()));
            ("200 OK", "text/html", br#"<!doctype html>
                <script type="importmap" nonce="fixture-module">
                    {"imports":{"fixture:entry":"/module-nonce-entry.js"}}
                </script>
                <script type="module" nonce="fixture-module">
                    window.importFromModule = () => import('fixture:entry').then(async entry => {
                        window.moduleResult = await entry.read();
                    }, error => { window.moduleError = String(error); });
                </script>
            "#.to_vec())
        }
        "/module-nonce-entry.js" => ("200 OK", "text/javascript", br#"
            import {value} from './module-nonce-leaf.js';
            export async function read() {
                return value + (await import('./module-nonce-data.json', {with:{type:'json'}})).default.value;
            }
        "#.to_vec()),
        "/module-nonce-leaf.js" => ("200 OK", "text/javascript", b"export const value = 19;".to_vec()),
        "/module-nonce-data.json" => ("200 OK", "application/json", br#"{"value":23}"#.to_vec()),
        "/meta-script-policy" => ("200 OK", "text/html", br#"<!doctype html>
            <meta http-equiv="Content-Security-Policy" content="default-src 'none'">
            <script src="/integrity-valid.js"></script>
            <script>window.unexpectedInline = true;</script>
        "#.to_vec()),
        "/xhr-response" => {
            headers.push(("X-Hayate-Test", "present".into()));
            ("200 OK", "application/json", br#"{"ready":true}"#.to_vec())
        }
        "/embed-observer-parent" => (
            "200 OK", "text/html",
            br#"<!doctype html><style>body{margin:0}iframe{display:block;border:0;width:80px;height:60px}</style><iframe src="/embed-observer-child"></iframe>"#.to_vec(),
        ),
        "/embed-observer-child" => (
            "200 OK", "text/html",
            br##"<!doctype html><style>body{margin:0}</style><div id=target style="height:60px"></div>
            <script>
            fetch("/embed-observer-trigger").then(() => {
                const target = document.getElementById("target");
                const observer = new IntersectionObserver(([entry]) => {
                    if (!entry.isIntersecting) return;
                    observer.disconnect();
                    const image = new Image();
                    image.onload = () => {
                        target.style.backgroundColor = image.naturalWidth === 2 ? "#00785f" : "red";
                    };
                    image.src = "/assets/image.png";
                });
                observer.observe(target);
            });
            </script>"##.to_vec(),
        ),
        "/embed-observer-trigger" => {
            thread::sleep(Duration::from_millis(550));
            ("200 OK", "text/plain", b"ready".to_vec())
        }
        "/embedded-capture-many" => (
            "200 OK", "text/html",
            format!(
                "<!doctype html><style>body{{margin:0}}iframe{{display:block;width:80px;height:24px;border:0}}</style>{}",
                "<iframe src='/embedded-capture-item'></iframe>".repeat(30),
            ).into_bytes(),
        ),
        "/embedded-capture-item" => (
            "200 OK", "text/html",
            b"<!doctype html><style>body{margin:0;background:#00785f}</style>".to_vec(),
        ),
        "/ordinary-worker.js" => (
            "200 OK", "text/javascript",
            b"onmessage = event => postMessage({ answer: event.data.input + 1, dom: typeof document });".to_vec(),
        ),
        "/module-worker.js" => (
            "200 OK", "text/javascript",
            b"import {value} from './module-nonce-leaf.js';\
              import data from './module-nonce-data.json' with {type: 'json'};\
              const later = await Promise.resolve(3);\
              postMessage([value, data.value, later, name, import.meta.resolve('./x.js')].join());".to_vec(),
        ),
        "/module-worker-policy" => {
            headers.push(("Content-Security-Policy", "script-src 'unsafe-inline' blob:".into()));
            ("200 OK", "text/html", b"<!doctype html><title>policy</title>".to_vec())
        }
        "/worker-import.js" => (
            "200 OK", "text/javascript",
            b"self.importedValue = 7;".to_vec(),
        ),
        "/port-worker.js" => (
            "200 OK", "text/javascript",
            b"importScripts('/worker-import.js');\
              const channel = new MessageChannel();\
              postMessage({ ready: importedValue }, [channel.port2]);\
              channel.port1.onmessage = event => channel.port1.postMessage('pong:' + event.data);"
                .to_vec(),
        ),
        "/image-referrer" => (
            "200 OK", "text/html", format!(
                "<img id=with-origin src='http://localhost:{port}/require-image-origin'>\
                <img id=without-origin referrerpolicy=no-referrer src='http://localhost:{port}/reject-image-origin'>"
            ).into_bytes(),
        ),
        "/require-image-origin" | "/reject-image-origin" => {
            let expected = if path == "/require-image-origin" {
                format!("http://127.0.0.1:{port}/")
            } else {
                String::new()
            };
            if referer == expected {
                ("200 OK", "image/png", include_bytes!("../packaging/hayate-icon.png").to_vec())
            } else {
                ("403 Forbidden", "text/plain", Vec::new())
            }
        }
        "/inline-frames" | "/inline-frames-policy" => {
            if path.ends_with("policy") {
                headers.push(("Content-Security-Policy", "frame-src 'self'".into()));
            }
            ("200 OK", "text/html", format!(
                "<!doctype html><p>Parent</p>\
                <iframe id=first src='http://localhost:{port}/inline-child' width=180 height=90 frameborder=0></iframe>\
                <iframe id=second src='http://localhost:{port}/inline-xfo'></iframe>\
                <iframe id=third src='http://localhost:{port}/inline-csp'></iframe>"
            ).into_bytes())
        }
        "/inline-child" | "/inline-xfo" | "/inline-csp" => {
            if path == "/inline-xfo" {
                headers.push(("X-Frame-Options", "SAMEORIGIN".into()));
            } else if path == "/inline-csp" {
                headers.push(("Content-Security-Policy", "frame-ancestors 'none'".into()));
            }
            let body = if path == "/inline-child" {
                "<!doctype html><p id=inside>Embedded</p><script>setTimeout(() => document.querySelector('p').textContent = 'Updated', 1)</script>"
            } else {
                "<p>Blocked</p>"
            };
            ("200 OK", "text/html", body.as_bytes().to_vec())
        }
        "/inline-markup" => (
            "200 OK", "text/html",
            br#"<!doctype html>
            <iframe id="markup" style="width:220px;height:80px" src="/inline-xfo"
              srcdoc="<p>Inline markup</p><script>document.body.textContent='Unexpected'</script>"></iframe>
            <iframe id="sandboxed" sandbox src="/inline-child"></iframe>"#.to_vec(),
        ),
        "/heading-starts-hidden" | "/heading-script-fails" | "/heading-hidden-from-assistive-tech" => {
            let script = if path == "/heading-starts-hidden" { "" } else { "<script>missingStartup()</script>" };
            let hidden = if path == "/heading-hidden-from-assistive-tech" { " aria-hidden=true" } else { "" };
            ("200 OK", "text/html", format!(r#"
                <!doctype html><body><header><h1>Site name</h1></header>
                <main><div id="opening" style="opacity:0"{hidden}><h1>Published title</h1></div>
                  <div id="other" style="opacity:0">Separate hidden content</div>
                </main>{script}
            "#).into_bytes())
        }
        "/sibling-modules" => (
            "200 OK", "text/html", br#"
                <script>var order = [];</script>
                <script type=module src=/siblings-entry.js></script>
                <script type=module>
                    import "/sibling-bad.js";
                    import "/sibling-missing.js";
                </script>
            "#.to_vec(),
        ),
        "/siblings-entry.js" => (
            "200 OK", "text/javascript", br#"
                import {a} from "./sibling-a.js";
                import {b} from "./sibling-b.js";
                export function label() { return "entry"; }
                order.push(a + b + label());
            "#.to_vec(),
        ),
        "/sibling-a.js" | "/sibling-b.js" | "/sibling-bad.js" => {
            let body = match path {
                "/sibling-a.js" => r#"
                    import {label} from "./siblings-entry.js";
                    import {b} from "./sibling-b.js";
                    export const a = "a";
                    order.push(label(), b, a);
                "#,
                "/sibling-b.js" => r#"export const b = "b"; order.push(b);"#,
                _ => "export const broken = ;",
            };
            let mut source = vec![b' '; 64 * 1024];
            source.extend_from_slice(body.as_bytes());
            ("200 OK", "text/javascript", source)
        }
        "/module-page" => (
            "200 OK", "text/html",
            format!(r#"<!doctype html><body>
            <script type="importmap">{{"imports":{{"fixture-state":"/state-module.js","fixture-cross":"http://localhost:{port}/cors-module.js"}}}}</script>
            <script>window.moduleOrder = ["classic"]; var value = "classic scope";</script>
            <script type="module" src="/entry-module.js"></script>
            <script>
              document.addEventListener("DOMContentLoaded", () => {{
                window.moduleOrder.push("ready");
              }});
              moduleOrder.push("parser finished");
              import("http://localhost:{port}/blocked-module.js").then(
                () => window.corsRejected = false, () => window.corsRejected = true
              );
            </script>"#).into_bytes(),
        ),
        "/state-module.js" => ("200 OK", "text/javascript", br#"
            window.moduleOrder.push("state");
            export let value = 1;
            export function increase() { value += 1; }
            export default function get() { return value; }
        "#.to_vec()),
        "/facade-module.js" => ("200 OK", "text/javascript", br#"
            export {value as forwarded} from "fixture-state";
            export * as namespace from "fixture-state";
        "#.to_vec()),
        "/entry-module.js" => ("200 OK", "text/javascript", br#"
            import state, {increase, value} from "fixture-state";
            import {forwarded, namespace} from "./facade-module.js";
            import {allowed} from "fixture-cross";
            if (this !== undefined || document.currentScript !== null || value !== 1 || !allowed)
                throw new Error("module scope or initial value");
            increase();
            if (state() !== 2 || value !== 2 || forwarded !== 2 || namespace.value !== 2 ||
                !import.meta.url.endsWith("/entry-module.js"))
                throw new Error("module bindings");
            if (Object.keys(namespace).join(",") !== "default,increase,value") throw new Error("namespace keys");
            window.moduleOrder.push("entry");
            performance.mark("module-running", {startTime: 12});
            import("fixture-state").then(result => {
                if (result !== namespace || result.value !== 2) throw new Error("module cache");
                document.body.setAttribute("data-modules", "PASS");
            });
        "#.to_vec()),
        "/cors-module.js" => {
            headers.push(("Access-Control-Allow-Origin", "*".into()));
            ("200 OK", "text/javascript", b"export const allowed = true;".to_vec())
        }
        "/blocked-module.js" => (
            "200 OK", "text/javascript", b"window.corsRejected = false; export const allowed = false;".to_vec(),
        ),
        "/location-start" => {
            redirect = Some("/location-final?q=Web%20Assembly#result".into());
            ("302 Found", "text/plain", Vec::new())
        }
        "/location-final?q=Web%20Assembly" => (
            "200 OK",
            "text/html",
            br#"<!doctype html><base href="/assets/"><script>
                const initialLocation = [
                    location.pathname, location.search, location.hash,
                    decodeURIComponent((location.search + location.hash).substring(1)),
                    document.URL === location.href,
                    document.location === window.location,
                    document.defaultView === window,
                    String(location) === location.href,
                    document.baseURI === location.origin + '/assets/'
                ].join('|');
                location.search = 'q=next';
            </script>"#.to_vec(),
        ),
        "/legacy-frames" => (
            "200 OK",
            "text/html",
            b"<title>Legacy frames</title><frameset cols='18,82'><frame src='/frame-menu' name='menu'><frame src='/frame-body' name='body'></frameset>".to_vec(),
        ),
        "/frame-menu" => (
            "200 OK",
            "text/html",
            b"<body bgcolor='#eef'><a href='/frame-body' target='body'>Menu link</a></body>".to_vec(),
        ),
        "/frame-body" => (
            "200 OK",
            "text/html",
            b"<body background='/assets/image.png'><h1 align='center'>Frame body</h1></body>".to_vec(),
        ),
        "/wasm.wasm" | "/wasm-wrong-type" | "/wasm-not-found" => {
            let status = if path == "/wasm-not-found" { "404 Not Found" } else { "200 OK" };
            let media = if path == "/wasm-wrong-type" { "application/octet-stream" } else { "application/wasm" };
            // (module (func (export "answer") (result i32) i32.const 42))
            let body = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x03\x02\x01\0\x07\x0a\x01\x06answer\0\0\x0a\x06\x01\x04\0\x41\x2a\x0b";
            (status, media, body.to_vec())
        }
        "/redirect" => {
            redirect = Some("/page".into());
            ("302 Found", "text/plain", Vec::new())
        }
        "/page" => {
            let html = r#"<!doctype html><meta charset="utf-8">
                <title>資産付きページ</title><base href="/assets/">
                <style>#marker { color: blue }</style><link id=sheet rel=stylesheet href="page.css">
                <script src="page.js" defer></script><script src="not-script.txt"></script>
                <p id=marker>initial</p><img id=picture src="image.png" alt="pixel" width=32>
                <a id=next href="../plain">next</a>
                <script>document.body.addEventListener("click", event => event.preventDefault())</script>"#;
            let encoded = encoding_rs::SHIFT_JIS.encode(html).0.into_owned();
            ("200 OK", "text/html; charset=Shift_JIS", encoded)
        }
        "/search-fixture" => (
            "200 OK",
            "text/html; charset=utf-8",
            br#"<!doctype html>
                <title>WebAssembly results</title>
                <style>
                    body { font-family: sans-serif; }
                    .result { display: block; margin: 8px; }
                    .result-title { color: #1257a6; font-size: 18px; }
                    .result-url { color: #188038; }
                </style>
                <main id=results aria-label="Search results">
                  <article class=result>
                    <a class=result-title href="https://webassembly.org/">WebAssembly</a>
                    <cite class=result-url>https://webassembly.org/</cite>
                    <p>WebAssembly is a code format for the web.</p>
                  </article>
                  <article class=result>
                    <a class=result-title href="https://developer.mozilla.org/en-US/docs/WebAssembly">WebAssembly | MDN</a>
                    <cite class=result-url>https://developer.mozilla.org/</cite>
                    <p>WebAssembly enables high-performance applications.</p>
                  </article>
                </main>
                <script>
                  const results = document.querySelectorAll('.result');
                  document.title = `${results.length} results for WebAssembly`;
                    const firstResult = results[0];
                  firstResult.scrollIntoView({block: 'nearest'});
                  firstResult.setAttribute(
                    'data-rect-width',
                    String(firstResult.getBoundingClientRect().width)
                  );
                  document.getElementById('results').setAttribute(
                    'data-browser-api',
                    [
                      new Date(0).toGMTString(),
                      String(performance.timing.navigationStart > 0),
                      String(performance.now() >= 0)
                    ].join('|')
                  );
                  document.getElementById('results').setAttribute(
                    'data-summary',
                    new Intl.ListFormat('en-US').format(
                      Array.from(results).map(result => result.querySelector('.result-title').textContent)
                    )
                  );
                </script>"#.to_vec(),
        ),
        "/google-results-fixture" => (
            "200 OK",
            "text/html; charset=utf-8",
            br#"<!doctype html><title>WebAssembly - Google Search</title>
              <div id="search" role="main" aria-label="Search results">
                <div class="MjjYud" data-ved="1"><a href="https://webassembly.org/"><h3 role="heading" aria-level="3">WebAssembly</h3></a><cite>https://webassembly.org/</cite><span>WebAssembly is a standard.</span></div>
                <div class="MjjYud" data-ved="2"><a href="https://developer.mozilla.org/en-US/docs/WebAssembly"><h3 role="heading" aria-level="3">WebAssembly | MDN</h3></a><cite>https://developer.mozilla.org/</cite><span>Learn WebAssembly.</span></div>
              </div>
              <script>
                const cards = document.querySelectorAll('.MjjYud');
                const links = Array.from(cards).map(card =>
                  new URL(card.querySelector('a').getAttribute('href'))
                );
                const result = {};
                Object.defineProperties(result, {
                  count: {value: new Intl.NumberFormat('en-US').format(cards.length)},
                  firstHost: {value: links[0].hostname},
                  cardWidth: {value: cards[0].getBoundingClientRect().width}
                });
                document.getElementById('search').setAttribute('data-result-count', result.count);
                document.getElementById('search').setAttribute('data-first-host', result.firstHost);
                document.getElementById('search').setAttribute('data-card-width', String(result.cardWidth));
              </script>"#.to_vec(),
        ),
        "/test-app/" => (
            "200 OK",
            "text/html",
            br#"<!doctype html><title>Sample site</title><link rel=manifest href="/test-app/site.webmanifest">"#.to_vec(),
        ),
        "/test-app/site.webmanifest" => (
            "200 OK",
            "application/manifest+json",
            br#"{"name":"Sample App","id":"sample-app","start_url":"./home","scope":"./","display":"standalone"}"#.to_vec(),
        ),
        "/test-app/home" => ("200 OK", "text/html", b"<title>App Home</title>".to_vec()),
        "/assets/page.css" => (
            "200 OK",
            "text/css",
            b"#marker {color: red} img {width:24px}".to_vec(),
        ),
        "/dynamic-scripts" => (
            "200 OK", "text/html",
            br#"<!doctype html><p id=marker></p><script id=initial>
            const marker = document.getElementById('marker');
            marker.dataset.initial = document.currentScript.id;
            const script = document.createElement("script");
            script.id = "external";
            script.src = "/assets/dynamic.js";
            script.addEventListener("load", () => marker.dataset.loaded = "yes");
            script.onload = () => marker.dataset.handler = "yes";
            document.head.appendChild(script);
            const inert = document.createElement('div');
            inert.innerHTML = '<script>marker.dataset.inert="no"<\/script>';
            document.body.appendChild(inert);
            </script>"#.to_vec(),
        ),
        "/assets/dynamic.js" => (
            "200 OK", "text/javascript",
            br#"marker.dataset.external = document.currentScript.id;
                Promise.resolve().then(() => marker.dataset.after = String(document.currentScript));"#.to_vec(),
        ),
        "/assets/page.js" => (
            "200 OK",
            "text/javascript",
            br#"
            document.getElementById("marker").textContent = "after defer";
            document.getElementById("picture").setAttribute("height", "13");
        "#
            .to_vec(),
        ),
        "/assets/not-script.txt" => (
            "200 OK",
            "application/json",
            b"throw 'invalid MIME ran';".to_vec(),
        ),
        "/lazy-pictures" => (
            "200 OK", "text/html",
            br#"<!doctype html><style>body {margin:0} img {display:block}</style>
            <script>const trace = [];</script>
            <img id="first" loading=lazy src="/assets/replacement.png" onload="trace.push('first')">
            <img srcset="" onerror="trace.push('error')">
            <img id="zero" srcset="/assets/image.png 2w" sizes="0px">
            <div style="height:5000px"></div>
            <picture><source srcset="/assets/image.png 1x">
            <img id="far" height=20 width=40 src="/assets/replacement.png" loading=lazy onload="trace.push('far')"></picture>
            <script>
                const first = document.getElementById('first'), far = document.getElementById('far');
                window.onload = () => trace.push('window:'+first.complete+':'+far.complete);
            </script>"#.to_vec()
        ),
        "/image-order" => (
            "200 OK", "text/html",
            br#"<!doctype html><body><script>
                const trace = [], image = new Image();
                image.onload = () => trace.push('image:' + image.naturalWidth);
                image.onerror = () => trace.push('failed');
                image.src = 'image.png';
                const base = document.createElement('base');
                base.setAttribute('href','/assets/');
                document.head.appendChild(base);
                window.addEventListener('load', () => {
                    trace.push('window:' + image.complete);
                    base.setAttribute('href','/missing/');
                    document.body.appendChild(image);
                });
            </script>"#.to_vec()
        ),
        "/assets/replacement.png" | "/assets/image.png" => {
            let mut png = Vec::new();
            let width = if path == "/assets/replacement.png" {
                4
            } else {
                2
            };
            let pixels = vec![200; width as usize * 4];
            PngEncoder::new(&mut png)
                .write_image(&pixels, width, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            ("200 OK", "image/png", png)
        }
        "/navigation-timing" => {
            thread::sleep(Duration::from_millis(40));
            ("200 OK", "text/html", br#"<!doctype html><script>
              const initialNavigation = performance.getEntriesByType('navigation')[0];
              const observedBeforeLoad = initialNavigation.responseEnd > initialNavigation.fetchStart
                  && initialNavigation.loadEventEnd === 0 && initialNavigation.duration === 0;
            </script>"#.to_vec())
        }
        "/query-encoding" => (
            "200 OK",
            "text/html; charset=Shift_JIS",
            br#"<!doctype html><body>
            <a id=link></a><iframe name=receipt></iframe>
            <form target=receipt action='/receipt'><input name=q></form>
            <script>
                const link = document.querySelector('a');
                link.href = '/?q=\u3042';
                window.initialQuery = link.search;
                const frame = document.querySelector('iframe');
                const form = document.querySelector('form');
                const input = document.querySelector('input');
                const queries = [];
                input.value = '\u3042';
                form.submit();
                frame.onload = () => {
                    queries.push(frame.contentWindow.location.search);
                    if (queries.length === 1) {
                        form.acceptCharset = 'EUC-JP';
                        form.submit();
                    }
                };
            </script>"#.to_vec(),
        ),
        "/receipt?q=%82%A0" | "/receipt?q=%A4%A2" => (
            "200 OK", "text/html", b"<!doctype html><p>Received</p>".to_vec(),
        ),
        "/scripted-form-parent" => (
            "200 OK",
            "text/html",
            b"<iframe src=/scripted-form-frame></iframe>".to_vec(),
        ),
        "/sandbox-parent" => (
            "200 OK",
            "text/html",
            br#"<!doctype html><body><script>
                var received = [];
                addEventListener("message", event => received.push(event.data));
                for (const [name, src, tokens] of [
                    ["widget", "/sandbox-widget", "allow-scripts allow-same-origin"],
                    ["opaque", "/sandbox-widget", "allow-scripts allow-forms"],
                    ["outer", "/sandbox-nested", "allow-scripts allow-same-origin"],
                ]) {
                    const frame = document.createElement("iframe");
                    frame.name = name;
                    frame.sandbox = tokens;
                    frame.src = src;
                    document.body.append(frame);
                }
            </script>"#.to_vec(),
        ),
        "/sandbox-widget" => (
            "200 OK",
            "text/html",
            br#"<!doctype html><p>Static</p><form method=post action=/scripted-form-receipt>
                <input name=field value=frame></form><script>
                document.querySelector("p").textContent = "Scripted";
                top.postMessage(name, "*");
                document.querySelector("form").requestSubmit();
            </script>"#.to_vec(),
        ),
        "/sandbox-nested" => (
            "200 OK",
            "text/html",
            b"<!doctype html><iframe name=inner src=/sandbox-widget></iframe>".to_vec(),
        ),
        "/scripted-form-frame" => (
            "200 OK",
            "text/html",
            br#"<!doctype html><form method=post action=/scripted-form-receipt>
                <input name=field value=frame></form>
                <script>document.querySelector("form").requestSubmit()</script>"#.to_vec(),
        ),
        "/scripted-form-receipt" if method == "POST" && submitted == b"field=frame" => (
            "200 OK",
            "text/html",
            b"<p>FrameReceipt</p>".to_vec(),
        ),
        "/forms" => (
            "200 OK",
            "text/html; charset=utf-8",
            r#"<!doctype html><base href="/assets/">
              <form id=form method=POST action="redirect307">
                <input id=term name=q value=before>
                <input name=ignore type=checkbox>
                <input id=check name=check type=checkbox>
                <input name=_charset_ type=hidden>
                <fieldset disabled><legend><input name=legend value=ok></legend><input name=ignore value=no></fieldset>
                <textarea name=lines>1
2</textarea>
                <select name=choice><option disabled>first<option value=two>second</select>
                <button id=send name=which value=post>Send</button>
                <button id=get name=which value=get formmethod=get formaction="/echo?old=discard#keep">Find</button>
                <button id=plain name=which value=plain formenctype=text/plain formaction="/echo-plain">Plain text</button>
                <button id=cancel formmethod=get formaction="/forbidden">Cancel</button>
              </form>
              <input form=form name=tail value=last>
              <script>
                var form = document.getElementById("form");
                var term = document.getElementById("term");
                form.addEventListener("submit", event => {
                    if (event.submitter.id === "cancel") { event.preventDefault(); }
                    else if (event.submitter.id === "send") { term.value = "東京 + test"; }
                });
                document.getElementById("check").checked = true;
              </script>"#.as_bytes().to_vec(),
        ),
        "/assets/redirect307" => {
            redirect = Some("../redirect303".into());
            ("307 Temporary Redirect", "text/plain", Vec::new())
        }
        "/redirect303" => {
            let expected = b"q=%E6%9D%B1%E4%BA%AC+%2B+test&check=on&_charset_=UTF-8&legend=ok&lines=1%0D%0A2&choice=two&which=post&tail=last";
            if method == "POST" && content_type == "application/x-www-form-urlencoded" && submitted == expected {
                redirect = Some("/echo?post=ok".into());
                ("303 See Other", "text/plain", Vec::new())
            } else {
                ("400 Bad Request", "text/plain", submitted)
            }
        }
        path if path.starts_with("/echo?") => (
            "200 OK",
            "text/plain; charset=utf-8",
            format!("{method} {path} length={content_length}").into_bytes(),
        ),
        "/echo-plain" if method == "POST" && content_type == "text/plain" => {
            ("200 OK", "text/plain; charset=utf-8", submitted)
        }
        "/import-page" => (
            "200 OK", "text/html; charset=utf-8",
            br#"<!doctype html><base href="/inline/">
                <style id=inline>
                    @import "false.css" supports(display: unsupported-layout);
                    @import "width.css" supports(display: flex) screen and (min-width:400px);
                    #target {height:10px}
                    @import "late.css";
                </style>
                <link rel=stylesheet href=/assets/css-jump>
                <div id=target></div>"#.to_vec(),
        ),
        "/assets/css-jump" => {
            redirect = Some("/theme/root.css".into());
            ("302 Found", "text/plain", Vec::new())
        }
        "/theme/root.css" => (
            "200 OK", "text/css",
            br#"@import url(deep/core.css);
                @import "wrong-type";
                #target {height:20px}"#.to_vec(),
        ),
        "/theme/deep/core.css" => (
            "200 OK", "text/css",
            br#"@import "../root.css";
                #target {height:15px; padding-left:3px}"#.to_vec(),
        ),
        "/theme/wrong-type" => (
            "200 OK", "text/plain",
            b"#target {width:95px}".to_vec(),
        ),
        "/inline/width.css" => ("200 OK", "text/css", b"#target {width:34px}".to_vec()),
        "/computed-page" => (
            "200 OK", "text/html",
            br#"<!doctype html><style id=inline>
                html { --ink: blue }
                #tile { width: 45%; padding: 5px; border: 2px solid red }
                @media (min-width:450px) { #tile { width: 50% } }
                </style>
                <link rel=stylesheet href="/computed.css">
                <main style="width:400px"><div id=tile>example</div></main>
                <script>
                    window.report = [];
                    let tile = document.getElementById('tile');
                    let style = getComputedStyle(tile);
                    report.push(style.color, style.getPropertyValue('font-size'), style.width);
                    document.getElementById('inline').textContent += '#tile { width: 130px }';
                    report.push(style.width);
                </script>
                <script src="/computed-deferred.js" defer></script>"#.to_vec()
        ),
        "/computed.css" => (
            "200 OK", "text/css",
            b"@import '/computed-import.css' layer(theme); main { font-size: 22px }".to_vec()
        ),
        "/computed-import.css" => (
            "200 OK", "text/css",
            b"#tile { color: var(--ink); background-color: rgba(0, 128, 0, 0.5) }".to_vec()
        ),
        "/computed-deferred.js" => (
            "200 OK", "text/javascript",
            b"report.push(getComputedStyle(document.getElementById('tile')).backgroundColor);".to_vec()
        ),
        "/layer-page" => (
            "200 OK", "text/html",
            br#"<!doctype html>
                <style>
                @layer reset, framework.components;
                @import "/layer-import.css" layer(framework.components) supports(display:grid);
                @import "/layer-anonymous.css" layer screen and (min-width:400px);
                @layer late;
                @import "/inline/false.css";
                @layer reset { #box { width: 20px; height: 10px !important } }
                @layer framework.components { #box { width: 40px } }
                </style><div id=box></div>"#.to_vec(),
        ),
        "/layer-import.css" => (
            "200 OK", "text/css",
            b"@import '/layer-nested.css' layer(nested); #box { width: 25px; height: 14px !important }".to_vec(),
        ),
        "/layer-nested.css" => (
            "200 OK", "text/css", b"#box { width: 15px; padding-left:5px }".to_vec(),
        ),
        "/layer-anonymous.css" => (
            "200 OK", "text/css", b"#box { width: 68px; height: 15px !important }".to_vec(),
        ),
        "/inline/false.css" => {
            set_cookies.push("unsupported_import_fetched=1; Path=/");
            ("200 OK", "text/css", b"#target {height:999px}".to_vec())
        }
        "/inline/late.css" => ("200 OK", "text/css", b"#target {width:999px}".to_vec()),
        "/inline/new.css" => ("200 OK", "text/css", b"#target {width:60px}".to_vec()),
        "/xml-script" | "/xhtml-script" | "/text-xml-script" => {
            headers.push(("Content-Security-Policy", "script-src 'self' 'nonce-xml'".into()));
            let mime=match path{
                "/xhtml-script"=>"application/xhtml+xml",
                "/text-xml-script"=>"text/xml",
                _=>"application/xml"
            };
            ("200 OK",mime,br#"<html xmlns="http://www.w3.org/1999/xhtml"><head>
                <script nonce="xml"><![CDATA[
                var story=[document.contentType, document.getElementById('later')===null];
                try {document.write('<p/>')} catch(e) { story.push(e.name); }
                ]]></script>
                <script src="/xml-lib.js"/>
                <script>story.push('blocked')</script>
                <script xmlns="urn:example" nonce="xml">story.push('unknown namespace')</script>
                </head><body>
                <template><script nonce="xml">story.push('inert')</script></template>
                <p id="later" /><script nonce="xml">story.push(document.getElementById('later').localName);</script>
                </body></html>"#.to_vec())
        }
        "/xml-lib.js" => ("200 OK","text/javascript",b"story.push('loaded')".to_vec()),
        "/xhtml" => {
            let source = r#"<?xml version="1.0" encoding="UTF-16"?>
                <!DOCTYPE html SYSTEM "unused.dtd">
                <html xmlns="http://www.w3.org/1999/xhtml">
                <head><title>日本語の XHTML</title>
                <style><![CDATA[div > p { color: red } #box { width: 42px }]]></style>
                </head><body><div id="box"/><p id="after" Data-Case="Kept">Hello &amp; XML</p></body></html>"#;
            let body = [0xff, 0xfe].into_iter().chain(
                source.encode_utf16().flat_map(u16::to_le_bytes)
            ).collect();
            ("200 OK", "application/xhtml+xml", body)
        }
        "/invalid-xhtml" => (
            "200 OK", "application/xhtml+xml", b"<html><body></html>".to_vec(),
        ),
        "/internal-dtd" => (
            "200 OK", "application/xhtml+xml",
            br#"<!DOCTYPE html [<!ENTITY greeting "hello">]><html>&greeting;</html>"#.to_vec(),
        ),
        "/session/start" => {
            set_cookies.extend([
                "server=alive; Path=/; HttpOnly; SameSite=Strict",
                "lax=alive; Path=/; SameSite=Lax",
                "private=only; Path=/session",
                "discarded=unsafe; Path=/; SameSite=None",
                "expired=gone; Path=/; Max-Age=0",
            ]);
            redirect = Some("/session/continue".into());
            ("302 Found", "text/plain", Vec::new())
        }
        "/session/continue" => (
            "200 OK", "text/html; charset=utf-8",
            format!(r#"<!doctype html><p id=incoming>{cookies}</p><p id=script></p>
                <script>
                    document.cookie = "client=on; Path=/";
                    document.cookie = "server=bad; Path=/";
                    document.cookie = "spoof=bad; Path=/; HttpOnly";
                    document.getElementById("script").textContent = document.cookie;
                </script>"#).into_bytes(),
        ),
        "/session/expire" => {
            set_cookies.push("lax=gone; Max-Age=0; Path=/");
            ("200 OK", "text/plain", Vec::new())
        }
        "/foreign" => (
            "200 OK", "text/html; charset=utf-8",
            format!(r#"<!doctype html><p id=network>pending</p>
                <script src="http://127.0.0.1:{port}/stamp.js"></script>
                <form id=foreign action="http://127.0.0.1:{port}/cookie-post" method=post>
                    <button id=submit>Send</button>
                </form>"#).into_bytes(),
        ),
        "/own-resource" => (
            "200 OK", "text/html; charset=utf-8",
            b"<!doctype html><p id=network>pending</p><script src=/stamp.js></script>".to_vec(),
        ),
        "/stamp.js" => {
            set_cookies.push("resource=kept; Path=/; SameSite=Lax");
            ("200 OK", "text/javascript",
             format!("document.getElementById('network').textContent = '{}';", cookies).into_bytes())
        }
        "/cookie-post" if method == "POST" && cookies.is_empty() => {
            redirect = Some("/cookie-echo".into());
            ("303 See Other", "text/plain", Vec::new())
        }
        "/session/hop" => {
            redirect = Some(format!("http://localhost:{port}/turn-back"));
            ("302 Found", "text/plain", Vec::new())
        }
        "/turn-back" => {
            redirect = Some(format!("http://127.0.0.1:{port}/cookie-echo"));
            ("302 Found", "text/plain", Vec::new())
        }
        "/fetch-abort" => ("200 OK", "text/html", b"<!doctype html><title>Abort</title>".to_vec()),
        "/fetch-abort-no-request" => {
            set_cookies.push("unexpected=1; Path=/");
            ("200 OK", "text/plain", b"unexpected".to_vec())
        }
        "/fetch-abort-response" => ("200 OK", "text/plain", b"buffered".to_vec()),
        "/fetch" => {
            set_cookies.push("api=session; Path=/; HttpOnly");
            ("200 OK", "text/html; charset=utf-8", br#"<!doctype html><base href="/api/">
                <p id=marker>initial</p><button id=go>Fetch</button>
                <script>
                var marker = document.getElementById('marker');
                var trace = 'sync';
                fetch('redirect', {
                    method: 'post', body: 'payload',
                    headers: [['X-Hayate-Test', ' custom '], ['Cookie', 'forged=1']]
                }).then(response => {
                    if (trace !== 'sync,microtask' || response.status !== 404 ||
                        response.ok || !response.redirected || response.bodyUsed ||
                        !response.headers.has('CONTENT-TYPE') ||
                        response.headers.get('Set-Cookie') !== null) { throw 'metadata'; }
                    return response.json().then(value => {
                        if (!response.bodyUsed || value.answer[0] !== 42) { throw 'JSON'; }
                        return response.text().then(() => { throw 'body reusable'; }, error => error.name);
                    });
                }).then(result => { marker.textContent = result; })
                  .catch(error => { marker.textContent = 'failure ' + error; });
                queueMicrotask(() => { trace += ',microtask'; });
                document.getElementById('go').addEventListener('click', () => {
                    fetch('cross').then(() => 'leaked', error => error.name)
                        .then(value => fetch('/cookie-echo#ignore', {credentials: 'omit'})
                            .then(response => response.text())
                            .then(cookies => { marker.textContent = value + ':' + cookies; }));
                });
                </script>"#.to_vec())
        }
        "/binary-request" if method == "POST" && submitted == [0, 128, 255]
            && content_type.is_empty() && custom == "binary" => {
            ("200 OK", "text/plain", b"received".to_vec())
        }
        "/api/redirect" if method == "POST" && submitted == b"payload"
            && cookies == "api=session" && custom == "custom"
            && origin == format!("http://{host}") => {
            redirect = Some("result".into());
            ("303 See Other", "text/plain", Vec::new())
        }
        "/api/result" if method == "GET" && cookies == "api=session" && content_type.is_empty() => {
            set_cookies.push("api_result=stored; Path=/");
            ("404 Not Found", "application/json", br#"{"answer":[42]}"#.to_vec())
        }
        "/api/cross" => {
            redirect = Some(format!("http://localhost:{port}/cookie-echo"));
            ("302 Found", "text/plain", Vec::new())
        }
        "/cors-seed" => {
            set_cookies.push("cross=permitted; Path=/; SameSite=None; Secure; HttpOnly");
            ("200 OK", "text/html", b"<!doctype html><p>seeded</p>".to_vec())
        }
        "/cors-page" => (
            "200 OK", "text/html",
            format!(r#"<!doctype html><p id=out>waiting</p><script>
                var remote = 'http://localhost:{port}';
                var out = document.getElementById('out');
                var get = fetch(remote + '/cors-open').then(response => {{
                    if (response.type !== 'cors' || response.headers.has('x-hidden') ||
                        response.headers.get('x-visible') !== 'shown' ||
                        response.headers.has('set-cookie')) throw 'filter';
                    return response.text();
                }});
                var write = get.then(payload => fetch(remote + '/cors-write', {{
                    method:'PUT', headers:{{'X-Hayate-Test':'preflight', 'Content-Type':'application/json'}},
                    credentials:'include', body: JSON.stringify({{ok:payload === 'default'}})
                }})).then(response => response.text());
                var denied = (promise) => promise.then(() => 'unexpected', error => error.name);
                var jump = fetch(remote+'/cors-jump', {{headers:{{Authorization:'test value'}}}})
                    .then(response => {{ if (!response.redirected) throw 'not redirected'; return response.text(); }});
                Promise.all([get,write,jump,
                    denied(fetch(remote+'/cors-open', {{credentials:'include'}})),
                    denied(fetch(remote+'/cors-open', {{mode:'same-origin'}})),
                    denied(fetch(remote+'/cors-denied', {{method:'PUT'}}))
                ]).then(values => {{ out.textContent = values.join('|'); }})
                  .catch(error => {{ out.textContent = 'failure ' + error; }});
            </script>"#).into_bytes(),
        ),
        "/cors-open" if origin == format!("http://127.0.0.1:{port}") => {
            headers.extend([
                ("Access-Control-Allow-Origin", "*".into()),
                ("Access-Control-Expose-Headers", "X-Visible, Set-Cookie".into()),
                ("X-Visible", "shown".into()),
                ("X-Hidden", "secret".into()),
            ]);
            set_cookies.push("not_exposed=yes; Path=/");
            ("200 OK", "text/plain", if cookies.is_empty() {b"default".to_vec()} else {b"credentialed".to_vec()})
        }
        "/cors-write" if method == "OPTIONS" && cookies.is_empty()
            && requested_method == "PUT" && requested_headers == "content-type,x-hayate-test"
            && origin == format!("http://127.0.0.1:{port}") => {
            headers.extend([
                ("Access-Control-Allow-Origin", origin),
                ("Access-Control-Allow-Credentials", "true".into()),
                ("Access-Control-Allow-Methods", "PUT".into()),
                ("Access-Control-Allow-Headers", "Content-Type, X-Hayate-Test".into()),
            ]);
            ("204 No Content", "text/plain", Vec::new())
        }
        "/cors-write" if method == "PUT" && cookies == "cross=permitted"
            && custom == "preflight" && submitted == br#"{"ok":true}"#
            && origin == format!("http://127.0.0.1:{port}") => {
            headers.extend([
                ("Access-Control-Allow-Origin", origin),
                ("Access-Control-Allow-Credentials", "true".into()),
            ]);
            ("200 OK", "text/plain", b"write".to_vec())
        }
        "/cors-jump" if method == "OPTIONS" && requested_method == "GET"
            && requested_headers == "authorization" && authorization.is_empty() => {
            headers.push(("Access-Control-Allow-Origin", "*".into()));
            headers.push(("Access-Control-Allow-Headers", "Authorization".into()));
            ("204 No Content", "text/plain", Vec::new())
        }
        "/cors-jump" if authorization == "test value"
            && origin == format!("http://127.0.0.1:{port}") => {
            headers.push(("Access-Control-Allow-Origin", "*".into()));
            redirect = Some(format!("http://127.0.0.1:{port}/cors-return"));
            ("302 Found", "text/plain", Vec::new())
        }
        "/cors-return" if origin == "null" && authorization.is_empty()
            && cookies.is_empty() => {
            headers.push(("Access-Control-Allow-Origin", "null".into()));
            ("200 OK", "text/plain", b"redirected".to_vec())
        }
        "/cors-denied" if method == "OPTIONS" => (
            "403 Forbidden", "text/plain", Vec::new(),
        ),
        "/cors-denied" => {
            set_cookies.push("unexpected_write=1; Path=/; SameSite=None; Secure");
            ("200 OK", "text/plain", Vec::new())
        }
        "/cookie-echo" | "/session-cookie-lookalike" => ("200 OK", "text/plain", cookies.into_bytes()),
        "/plain" => (
            "200 OK",
            "text/plain; charset=utf-8",
            b"<script>bad</script>&\n".to_vec(),
        ),
        "/loop" => {
            redirect = Some("/loop".into());
            ("301 Moved Permanently", "text/plain", Vec::new())
        }
        _ => (
            "404 Not Found",
            "text/html",
            b"<title>missing</title>".to_vec(),
        ),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {media}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )?;
    if let Some(location) = redirect {
        write!(stream, "Location: {location}\r\n")?;
    }
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    for cookie in set_cookies {
        write!(stream, "Set-Cookie: {cookie}\r\n")?;
    }
    write!(stream, "\r\n")?;
    stream.write_all(&body)
}

#[test]
fn installed_site_apps_persist_and_require_browser_initiated_installation() {
    let profile = tempfile::tempdir().unwrap();
    let server = Server::start();
    let source = server.url("/test-app/");
    let cancel = AtomicBool::new(false);
    let network = Network::default().with_extension_profile(profile.path());
    let mut install = address("hayate:apps").unwrap();
    install
        .query_pairs_mut()
        .append_pair("install", source.as_str());
    let unauthorized = network
        .navigate_from(install.clone(), &source, &cancel)
        .unwrap();
    assert!(
        !unauthorized
            .document()
            .text_content(hayate::html::Document::ROOT)
            .contains("Sample App")
    );
    assert!(
        network
            .load(install, &cancel)
            .unwrap()
            .document()
            .text_content(hayate::html::Document::ROOT)
            .contains(hayate::ui!("追加しました", "Site app added."))
    );
    let reopened = Network::default().with_extension_profile(profile.path());
    let manager = reopened
        .load(address("hayate:apps").unwrap(), &cancel)
        .unwrap();
    let start = server.url("/test-app/home");
    let link = manager
        .document()
        .walk(hayate::html::Document::ROOT)
        .find_map(|(id, node)| (node.attribute("href") == Some(start.as_str())).then_some(id))
        .unwrap();
    let launch = manager.link(link).unwrap();
    assert_eq!(
        reopened
            .navigate_from(launch, manager.url(), &cancel)
            .unwrap()
            .title(),
        "App Home"
    );
}

#[test]
fn initial_scripts_see_the_redirected_location_and_can_navigate() {
    use hayate::js::Value;

    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/location-start"), &AtomicBool::new(false))
        .unwrap();
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(
        page.scripts().evaluate("initialLocation").unwrap(),
        Value::String(
            "/location-final|?q=Web%20Assembly|#result|q=Web Assembly#result|true|true|true|true|true"
                .into()
        ),
    );
    assert_eq!(
        page.scripts().take_navigation().as_deref(),
        Some(server.url("/location-final?q=next#result").as_str()),
    );
}

#[test]
fn http_document_uses_final_url_charsets_assets_and_script_order() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network
        .load(server.url("/redirect#marker"), &cancel)
        .unwrap();
    assert_eq!(page.url(), &server.url("/page#marker"));
    assert_eq!(page.status(), Some(200));
    assert_eq!(page.title(), "資産付きページ");
    let document = page.document();
    let marker = document.element_by_id("marker").unwrap();
    let picture = document.element_by_id("picture").unwrap();
    let next = document.element_by_id("next").unwrap();
    assert_eq!(document.text_content(marker), "after defer");
    assert_eq!(page.link(next), Some(server.url("/plain")));
    assert_eq!(page.resources().images.get(&picture).unwrap().width, 2);
    let mut shaper = RasterMeasurer::new().unwrap();
    let layout = layout_with_resources(
        document,
        page.resources(),
        Viewport {
            width: 500.0,
            height: 300.0,
        },
        &mut shaper,
    );
    assert!(layout.fragments().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Text(paint) if paint.color == hayate::css::Color(255,0,0,255) && paint.text == "after")
    }));
    assert!(layout.fragments().any(|(rect, fragment)| {
        matches!(fragment.kind, FragmentKind::Image(_)) && rect.width == 24.0 && rect.height == 13.0
    }));
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert!(!page.scripts().click(next).unwrap());
    page.scripts()
        .evaluate(r#"document.getElementById("picture").setAttribute("src", "replacement.png")"#)
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert_eq!(page.resources().images.get(&picture).unwrap().width, 4);
}

#[test]
fn real_search_result_fixture_runs_scripts_and_renders_result_text() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network
        .load(server.url("/search-fixture"), &cancel)
        .unwrap();
    let document = page.document();
    let results = document
        .walk(hayate::html::Document::ROOT)
        .filter(|(_, node)| node.attribute("class") == Some("result"))
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 2);
    assert_eq!(page.title(), "2 results for WebAssembly");
    let results_node = document.element_by_id("results").unwrap();
    let summary = document
        .node(results_node)
        .attribute("data-summary")
        .unwrap();
    assert_eq!(summary, "WebAssembly and WebAssembly | MDN");
    assert_eq!(
        document.node(results[0].0).attribute("data-rect-width"),
        Some("768")
    );
    assert!(
        document
            .node(results_node)
            .attribute("data-browser-api")
            .is_some_and(|value| value.ends_with("|true|true"))
    );
    let mut shaper = RasterMeasurer::new().unwrap();
    let layout = page.layout(
        Viewport {
            width: 1280.0,
            height: 800.0,
        },
        &mut shaper,
    );
    let text = layout
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(paint) => Some(paint.text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert!(text.contains("WebAssembly"));
    assert!(text.contains("webassembly.org"));
    assert!(text.contains("WebAssembly enables high-performance applications."));
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
}

#[test]
fn google_result_fixture_covers_result_cards_and_number_formatting() {
    let server = Server::start();
    let network = Network::default();
    let mut page = network
        .load(
            server.url("/google-results-fixture"),
            &AtomicBool::new(false),
        )
        .unwrap();
    let document = page.document();
    let cards = document
        .walk(hayate::html::Document::ROOT)
        .filter(|(_, node)| node.attribute("class") == Some("MjjYud"))
        .collect::<Vec<_>>();
    assert_eq!(cards.len(), 2);
    let search = document.element_by_id("search").unwrap();
    assert_eq!(
        document.node(search).attribute("data-result-count"),
        Some("2")
    );
    assert_eq!(
        document.node(search).attribute("data-first-host"),
        Some("webassembly.org")
    );
    assert_eq!(
        document.node(search).attribute("data-card-width"),
        Some("784")
    );
    assert_eq!(document.node(cards[0].0).attribute("data-ved"), Some("1"));
    assert_eq!(page.title(), "WebAssembly - Google Search");
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
}

#[test]
fn builtin_settings_page_is_addressable_and_renders() {
    for input in ["hayate:settings", "hayate:settings?theme=dark"] {
        let url = address(input).unwrap();
        assert_eq!(url.scheme(), "hayate");
        assert_eq!(url.path(), "settings");
    }
    assert!(matches!(
        address("hayate:unknown"),
        Err(LoadError::UnsupportedScheme)
    ));
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let page = network
        .load(address("hayate:settings").unwrap(), &cancel)
        .unwrap();
    let text = page.document().text_content(hayate::html::Document::ROOT);
    assert!(text.contains(hayate::ui!("設定", "Settings")), "{text}");
    assert!(text.contains(hayate::ui!("外観", "Appearance")), "{text}");
    assert!(
        page.document()
            .walk(hayate::html::Document::ROOT)
            .any(|(_, node)| {
                node.name() == Some("select") && node.attribute("name") == Some("theme")
            })
    );
    let clear = network
        .load(address("hayate:settings?clear_data=1").unwrap(), &cancel)
        .unwrap();
    assert_eq!(
        clear.url().query(),
        Some("clear_data=1"),
        "the browser chrome must see the request for its confirmation dialog"
    );
}

#[test]
fn builtin_settings_categories_and_search_find_the_relevant_controls() {
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let tabs = network
        .load(address("hayate:settings?section=tabs").unwrap(), &cancel)
        .unwrap();
    assert_eq!(tabs.url().query(), Some("section=tabs"));
    let tabs_document = tabs.document();
    assert!(
        tabs_document
            .walk(hayate::html::Document::ROOT)
            .any(|(_, node)| {
                node.attribute("name") == Some("section") && node.attribute("value") == Some("tabs")
            })
    );
    assert!(
        !tabs_document
            .walk(hayate::html::Document::ROOT)
            .any(|(_, node)| { node.attribute("id") == Some("search_engine") })
    );

    let search = network
        .load(address("hayate:settings?q=COOKIE").unwrap(), &cancel)
        .unwrap();
    let document = search.document();
    let text = document.text_content(hayate::html::Document::ROOT);
    assert!(
        text.contains(hayate::ui!("設定の検索結果", "Settings search results"))
            && text.contains(hayate::ui!("閲覧データを消去", "Clear browsing data")),
        "{text}"
    );
    assert!(
        document
            .walk(hayate::html::Document::ROOT)
            .filter_map(|(id, _)| search.link(id))
            .any(|url| url.query() == Some("clear_data=1"))
    );
    assert!(
        !text.contains(hayate::ui!("タブの休止と上限", "Tab suspension and limits")),
        "{text}"
    );

    let mut editable_search = network
        .load(
            address(hayate::ui!(
                "hayate:settings?q=ライト",
                "hayate:settings?q=Light"
            ))
            .unwrap(),
            &cancel,
        )
        .unwrap();
    let form = editable_search
        .document()
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.attribute("class") == Some("setting-form"))
        .map(|(id, _)| id)
        .expect("the real theme choices are searchable");
    // An edit must not navigate away from the search or send the whole form.
    assert!(
        editable_search
            .form_submission(form, None)
            .unwrap()
            .is_none()
    );
    editable_search
        .scripts()
        .evaluate(
            r#"
        const themeChoice = document.getElementById('theme');
        themeChoice.value='dark';
        themeChoice.dispatchEvent(new Event('change',{bubbles:true}));
    "#,
        )
        .unwrap();
    assert_eq!(
        editable_search.document().node(form).attribute("data-save"),
        Some("theme=dark")
    );
    assert!(
        editable_search
            .url()
            .query_pairs()
            .any(|(key, value)| key == "q" && value == hayate::ui!("ライト", "Light"))
    );

    let confirmation = network
        .load(
            address("hayate:settings?section=browser&confirm_reset=1").unwrap(),
            &cancel,
        )
        .unwrap();
    let document = confirmation.document();
    assert!(
        document
            .text_content(hayate::html::Document::ROOT)
            .contains(hayate::ui!("設定を初期化しますか", "Reset settings?"))
    );
    assert!(
        document
            .walk(hayate::html::Document::ROOT)
            .filter_map(|(id, _)| confirmation.link(id))
            .any(|link| link
                .query_pairs()
                .any(|(key, value)| key == "confirmed" && value == "1"))
    );

    let unmatched = network
        .load(address("hayate:settings?q=%3Cscript%3E").unwrap(), &cancel)
        .unwrap();
    let document = unmatched.document();
    assert!(
        document
            .text_content(hayate::html::Document::ROOT)
            .contains(hayate::ui!(
                "一致する設定がありません",
                "No matching settings"
            ))
    );
    assert!(
        !document
            .walk(hayate::html::Document::ROOT)
            .any(|(_, node)| node.name() == Some("script"))
    );
}

#[test]
fn builtin_settings_confirms_leaving_a_dirty_view() {
    let cancel = AtomicBool::new(false);
    let mut page = Network::default()
        .load(address("hayate:settings").unwrap(), &cancel)
        .unwrap();
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    let tabs = page
        .document()
        .walk(hayate::html::Document::ROOT)
        .filter_map(|(node, _)| page.link(node).map(|url| (node, url)))
        .find(|(_, url)| url.query() == Some("section=tabs"))
        .unwrap()
        .0;
    assert!(page.scripts().click(tabs).unwrap());
    page.scripts().evaluate(
        "const theme = document.getElementById('theme'); theme.selectedIndex = 1 - theme.selectedIndex;"
    ).unwrap();
    assert!(!page.scripts().click(tabs).unwrap());
    assert!(
        page.document()
            .walk(hayate::html::Document::ROOT)
            .any(|(_, node)| {
                node.attribute("id") == Some("settings-discard") && node.attribute("open").is_some()
            })
    );
}

#[test]
fn builtin_settings_invalid_submission_preserves_other_changes_and_search() {
    let cancel = AtomicBool::new(false);
    let _ = hayate::browser::settings::Settings::load();
    let source = address(hayate::ui!(
        "hayate:settings?q=既定",
        "hayate:settings?q=default"
    ))
    .unwrap();
    let mut target = source.clone();
    target
        .query_pairs_mut()
        .append_pair("save", "1")
        .append_pair("search_engine", "custom")
        .append_pair("zoom", "125")
        .append_pair("custom_search_url", "unfinished <example>");
    let page = Network::default()
        .navigate_from(target, &source, &cancel)
        .unwrap();
    assert_eq!(page.url(), &source);
    let doc = page.document();
    let form = doc.node(doc.element_by_id("settings-edit").unwrap());
    assert!(form.attribute("data-unsaved").is_some());
    let url = doc.node(doc.element_by_id("custom_search_url").unwrap());
    assert_eq!(url.attribute("value"), Some("unfinished <example>"));
    assert!(doc.walk(hayate::html::Document::ROOT).any(|(_, node)| {
        node.name() == Some("option")
            && node.attribute("value") == Some("custom")
            && node.attribute("selected").is_some()
    }));
    let zoom = doc.element_by_id("zoom").unwrap();
    assert!(
        doc.walk(zoom)
            .any(|(_, node)| node.attribute("value") == Some("125")
                && node.attribute("selected").is_some())
    );
}

#[test]
fn builtin_licenses_page_opens_from_settings() {
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let settings = network
        .load(address("hayate:settings").unwrap(), &cancel)
        .unwrap();
    let link = settings
        .document()
        .walk(hayate::html::Document::ROOT)
        .filter_map(|(id, _)| settings.link(id))
        .find(|url| url.path() == "licenses")
        .expect("license link in settings");
    assert_eq!(link, address("hayate:licenses").unwrap());
    let licenses = network.load(link, &cancel).unwrap();
    assert_eq!(
        licenses.title(),
        hayate::ui!(
            "オープンソースライセンス – Hayate Browser",
            "Open source licenses – Hayate Browser"
        )
    );
    let text = licenses
        .document()
        .text_content(hayate::html::Document::ROOT);
    assert!(text.contains("Mozilla Public License Version 2.0"));
    assert!(text.contains("Material Symbols"));
    assert!(text.contains("rustls"));
}

#[test]
fn scheme_redirect_cancel_and_plain_text_are_handled() {
    let network = Network::default();
    let server = Server::start();
    let stop = AtomicBool::new(false);
    let plain = network.load(server.url("/plain"), &stop).unwrap();
    assert_eq!(
        plain.document().text_content(hayate::html::Document::ROOT),
        "<script>bad</script>&\n"
    );
    assert!(matches!(
        address("file:///tmp/a"),
        Err(LoadError::UnsupportedScheme)
    ));
    assert!(matches!(
        address("http://user@localhost"),
        Err(LoadError::InvalidAddress)
    ));
    assert!(matches!(
        network.load(server.url("/loop"), &stop),
        Err(LoadError::Redirect)
    ));
    assert_eq!(
        network
            .load(server.url("/no-file"), &stop)
            .unwrap()
            .status(),
        Some(404)
    );
    stop.store(true, Ordering::Relaxed);
    assert!(matches!(
        network.load(server.url("/page"), &stop),
        Err(LoadError::Cancelled)
    ));
}

#[test]
fn navigation_timing_exposes_the_actual_network_and_document_milestones() {
    let server = Server::start();
    let url = server.url("/navigation-timing");
    let mut page = Network::default()
        .load(url, &AtomicBool::new(false))
        .unwrap();
    let result = page
        .scripts()
        .evaluate(
            r#"
        const entry = performance.getEntriesByType("navigation")[0];
        observedBeforeLoad && entry instanceof PerformanceNavigationTiming
            && entry instanceof PerformanceResourceTiming && entry instanceof PerformanceEntry
            && Object.prototype.toString.call(entry) === "[object PerformanceNavigationTiming]"
            && entry.initiatorType === "navigation" && entry.name === location.href && entry.startTime === 0
            && entry.responseStart - entry.fetchStart >= 35
            && entry.responseEnd >= entry.responseStart
            && entry.domInteractive >= entry.responseEnd
            && entry.domContentLoadedEventEnd >= entry.domContentLoadedEventStart
            && entry.loadEventEnd >= entry.loadEventStart
            && entry.duration === entry.loadEventEnd
            && performance.timing.responseStart - performance.timeOrigin === entry.responseStart
            && performance.now() >= entry.loadEventEnd
    "#,
        )
        .unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
}

#[test]
fn native_form_submission_serializes_controls_dispatches_submit_and_follows_redirects() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/forms"), &cancel).unwrap();
    let node = |page: &hayate::browser::Page, id| page.document().element_by_id(id).unwrap();
    let form = node(&page, "form");
    assert!(page.scripts().errors().is_empty());

    let cancelled = node(&page, "cancel");
    assert!(
        page.form_submission(form, Some(cancelled))
            .unwrap()
            .is_none()
    );

    let search = node(&page, "get");
    let request = page.form_submission(form, Some(search)).unwrap().unwrap();
    let target = "/echo?q=before&check=on&_charset_=UTF-8&legend=ok&lines=1%0D%0A2&choice=two&which=get&tail=last";
    assert_eq!(request.url(), &server.url(&format!("{target}#keep")));
    let results = network.submit(request, &cancel).unwrap();
    assert_eq!(results.url().fragment(), Some("keep"));
    assert_eq!(
        results
            .document()
            .text_content(hayate::html::Document::ROOT),
        format!("GET {target} length=0")
    );

    let plain = node(&page, "plain");
    let request = page.form_submission(form, Some(plain)).unwrap().unwrap();
    let results = network.submit(request, &cancel).unwrap();
    assert_eq!(results.status(), Some(200));
    assert_eq!(
        results
            .document()
            .text_content(hayate::html::Document::ROOT),
        "q=before\ncheck=on\n_charset_=UTF-8\nlegend=ok\nlines=1\n2\nchoice=two\nwhich=plain\ntail=last\n"
    );

    let send = node(&page, "send");
    let request = page.form_submission(form, Some(send)).unwrap().unwrap();
    assert_eq!(request.url(), &server.url("/assets/redirect307"));
    let result = network.submit(request, &cancel).unwrap();
    assert_eq!(result.url(), &server.url("/echo?post=ok"));
    assert_eq!(
        result.document().text_content(hayate::html::Document::ROOT),
        "GET /echo?post=ok length=0"
    );
}

#[test]
fn http_stylesheet_imports_keep_their_origin_order_media_and_final_url() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/import-page"), &cancel).unwrap();
    let target = page.document().element_by_id("target").unwrap();
    let bounds = |page: &hayate::browser::Page, width| {
        let mut measure = RasterMeasurer::new().unwrap();
        page.layout(
            Viewport {
                width,
                height: 300.0,
            },
            &mut measure,
        )
        .box_rect(target)
        .unwrap()
    };
    assert_eq!(
        page.scripts().evaluate("document.cookie").unwrap(),
        hayate::js::Value::String("".into())
    );
    let wide = bounds(&page, 500.0);
    assert_eq!(wide.width, 37.0);
    assert_eq!(wide.height, 20.0);
    assert_eq!(bounds(&page, 300.0).width, 284.0);

    page.scripts()
        .evaluate(r#"document.getElementById("inline").textContent = '@import "new.css";'"#)
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert_eq!(bounds(&page, 500.0).width, 63.0);
}

#[test]
fn xhtml_loading_uses_xml_namespaces_encoding_and_empty_elements() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let page = network.load(server.url("/xhtml"), &cancel).unwrap();
    let doc = page.document();
    let first = doc.element_by_id("box").unwrap();
    let second = doc.element_by_id("after").unwrap();
    assert_eq!(page.title(), "日本語の XHTML");
    assert_eq!(doc.node(first).parent, doc.node(second).parent);
    assert!(doc.node(first).children.is_empty());
    assert_eq!(doc.node(second).attribute("Data-Case"), Some("Kept"));
    assert_eq!(doc.text_content(second), "Hello & XML");
    let mut measure = RasterMeasurer::new().unwrap();
    let layout = page.layout(
        Viewport {
            width: 500.0,
            height: 300.0,
        },
        &mut measure,
    );
    assert_eq!(layout.box_rect(first).unwrap().width, 42.0);
    for url in ["/invalid-xhtml", "/internal-dtd"] {
        assert!(matches!(
            network.load(server.url(url), &cancel),
            Err(LoadError::InvalidXhtml(_))
        ));
    }
}

#[test]
fn cookies_survive_redirects_and_follow_navigation_and_script_scope() {
    use hayate::html::Document;
    let server = Server::start();
    let network = Network::default();
    let open_tab = network.clone();
    let cancel = AtomicBool::new(false);
    let text = |page: &hayate::browser::Page, id| {
        let doc = page.document();
        doc.text_content(doc.element_by_id(id).unwrap())
    };

    let page = network.load(server.url("/session/start"), &cancel).unwrap();
    assert_eq!(page.url(), &server.url("/session/continue"));
    assert_eq!(
        text(&page, "incoming"),
        "private=only; server=alive; lax=alive"
    );
    assert_eq!(text(&page, "script"), "private=only; lax=alive; client=on");
    let echo = open_tab
        .load(server.url("/session-cookie-lookalike"), &cancel)
        .unwrap();
    assert_eq!(
        echo.document().text_content(Document::ROOT),
        "server=alive; lax=alive; client=on"
    );

    let mut cross_site = server.url("/foreign");
    cross_site.set_host(Some("localhost")).unwrap();
    let mut foreign = open_tab.load(cross_site.clone(), &cancel).unwrap();
    assert_eq!(text(&foreign, "network"), "");
    let echo = open_tab
        .navigate_from(server.url("/cookie-echo"), &cross_site, &cancel)
        .unwrap();
    assert_eq!(
        echo.document().text_content(Document::ROOT),
        "lax=alive; client=on"
    );
    let form = foreign.document().element_by_id("foreign").unwrap();
    let submit = foreign.document().element_by_id("submit").unwrap();
    let request = foreign
        .form_submission(form, Some(submit))
        .unwrap()
        .unwrap();
    let result = open_tab.submit(request, &cancel).unwrap();
    assert_eq!(result.status(), Some(200));
    assert_eq!(
        result.document().text_content(Document::ROOT),
        "lax=alive; client=on"
    );
    let redirected = open_tab.load(server.url("/session/hop"), &cancel).unwrap();
    assert_eq!(
        redirected.document().text_content(Document::ROOT),
        "lax=alive; client=on"
    );

    let same_site = open_tab.load(server.url("/own-resource"), &cancel).unwrap();
    assert_eq!(
        text(&same_site, "network"),
        "server=alive; lax=alive; client=on"
    );
    open_tab
        .load(server.url("/session/expire"), &cancel)
        .unwrap();
    let echo = open_tab.load(server.url("/cookie-echo"), &cancel).unwrap();
    assert_eq!(
        echo.document().text_content(Document::ROOT),
        "server=alive; client=on; resource=kept"
    );
}

#[test]
fn svg_use_loads_same_origin_sprites_and_updates_references() {
    let server = Server::start();
    let viewport = Viewport {
        width: 320.0,
        height: 100.0,
    };
    let network = Network::default().with_viewport(viewport);
    let cancel = AtomicBool::new(false);
    let mut measure = RasterMeasurer::new().unwrap();
    let mut page = network.load(server.url("/svg-use"), &cancel).unwrap();
    let icon = page.document().element_by_id("icon").unwrap();
    let second = page.document().element_by_id("second").unwrap();
    let redirect = page.document().element_by_id("redirect").unwrap();
    let output = tempfile::tempdir().unwrap();
    let png = output.path().join("sprite.png");
    let has_color = |layout: &hayate::layout::LayoutPage, id, color: u32| {
        let rect = layout.box_rect(id).unwrap();
        hayate::raster::write_png(layout, &png).unwrap();
        let bitmap = image::open(&png).unwrap().to_rgb8();
        let [_, r, g, b] = color.to_be_bytes();
        bitmap
            .get_pixel(
                (rect.x + rect.width / 2.0) as u32,
                (rect.y + rect.height / 2.0) as u32,
            )
            .0
            == [r, g, b]
    };
    let layout = page.layout(viewport, &mut measure);
    assert!(has_color(&layout, icon, 0xff008040));
    assert!(has_color(&layout, second, 0xff004080));
    assert!(!has_color(&layout, redirect, 0xff000000));

    page.scripts()
        .evaluate(
            r##"document.querySelector('#icon use').setAttribute('href', '/sprite.svg#painted')"##,
        )
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert!(has_color(
        &page.layout(viewport, &mut measure),
        icon,
        0xff004080
    ));

    let blocked = network
        .load(server.url("/svg-use-blocked"), &cancel)
        .unwrap();
    let icon = blocked.document().element_by_id("icon").unwrap();
    assert!(!has_color(
        &blocked.layout(viewport, &mut measure),
        icon,
        0xff008040
    ));
}

#[test]
fn scripts_obey_document_csp_and_external_integrity() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/script-policy"), &cancel).unwrap();
    assert_eq!(
        page.scripts().evaluate(r#"
            allowedInline && verified && rejected === 3 &&
            [typeof unexpectedInline, typeof unexpectedDynamic, typeof unexpectedOnload,
             typeof unexpectedClassic, typeof unexpectedModule].every(value => value === 'undefined')
        "#).unwrap(),
        hayate::js::Value::Boolean(true),
    );
    let mut page = network
        .load(server.url("/strict-dynamic-script-policy"), &cancel)
        .unwrap();
    assert_eq!(
        page.scripts()
            .evaluate("verified && typeof unexpectedClassic === 'undefined'")
            .unwrap(),
        hayate::js::Value::Boolean(true),
    );
    let mut page = network
        .load(server.url("/meta-script-policy"), &cancel)
        .unwrap();
    assert_eq!(
        page.scripts()
            .evaluate("typeof verified === 'undefined' && typeof unexpectedInline === 'undefined'")
            .unwrap(),
        hayate::js::Value::Boolean(true),
    );
}

#[test]
fn module_imports_keep_the_originating_nonce_across_tasks() {
    use hayate::js::Value;

    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/module-nonce"), &cancel).unwrap();
    page.scripts().evaluate("importFromModule()").unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert_eq!(
        page.scripts()
            .evaluate("typeof moduleError === 'undefined' && moduleResult === 42")
            .unwrap(),
        Value::Boolean(true)
    );

    // A fetch without a referring module cannot use the cached entry's nonce.
    page.scripts()
        .evaluate("import('fixture:entry').catch(error => { window.rejected = error instanceof TypeError })")
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert_eq!(
        page.scripts().evaluate("rejected").unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn large_sibling_modules_preserve_cycles_side_effect_order_and_error_precedence() {
    use hayate::js::{ErrorKind, Value};

    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/sibling-modules"), &AtomicBool::new(false))
        .unwrap();
    let scripts = page.scripts();
    assert_eq!(
        scripts.evaluate("order.join('/')").unwrap(),
        Value::String("b/entry/b/a/abentry".into())
    );
    assert_eq!(scripts.errors().len(), 1, "{:?}", scripts.errors());
    let error = &scripts.errors()[0];
    assert_eq!(error.kind, ErrorKind::Syntax);
    assert!(error.message.contains("/sibling-bad.js"), "{error:?}");
    assert!(error.offset.unwrap() >= 64 * 1024);
}

#[test]
fn browser_modules_link_live_exports_in_document_order_and_enforce_cors() {
    use hayate::js::Value;

    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/module-page"), &cancel).unwrap();
    let scripts = page.scripts();
    assert!(scripts.errors().is_empty(), "{:?}", scripts.errors());
    assert_eq!(
        scripts
            .evaluate("document.body.getAttribute('data-modules')")
            .unwrap(),
        Value::String("PASS".into())
    );
    assert_eq!(
        scripts.evaluate("moduleOrder.join('/')").unwrap(),
        Value::String("classic/parser finished/state/entry/ready".into())
    );
    assert_eq!(
        scripts.evaluate("value").unwrap(),
        Value::String("classic scope".into())
    );
    assert_eq!(
        scripts.evaluate("corsRejected").unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        scripts
            .evaluate("performance.getEntriesByName('module-running')[0].startTime")
            .unwrap(),
        Value::Number(12.0)
    );
}

#[test]
fn fetch_resumes_scripts_with_cookies_and_checks_each_redirect_origin() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/fetch"), &cancel).unwrap();
    let marker = page.document().element_by_id("marker").unwrap();
    assert_eq!(page.document().text_content(marker), "initial");
    let settle = |page: &mut hayate::browser::Page| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while page.has_pending_fetch() && std::time::Instant::now() < deadline {
            if !page.scripts().poll_fetch() {
                thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(!page.has_pending_fetch());
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
    };
    settle(&mut page);
    assert_eq!(page.document().text_content(marker), "TypeError");
    assert_eq!(
        page.scripts().evaluate("document.cookie").unwrap(),
        hayate::js::Value::String("api_result=stored".into())
    );
    let button = page.document().element_by_id("go").unwrap();
    page.scripts().click(button).unwrap();
    settle(&mut page);
    assert_eq!(page.document().text_content(marker), "TypeError:");
}

#[test]
fn failed_page_startup_reveals_the_published_main_title_only() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let viewport = Viewport {
        width: 600.0,
        height: 400.0,
    };
    let mut measure = RasterMeasurer::new().unwrap();
    for (path, expected) in [
        ("/heading-starts-hidden", 0.0),
        ("/heading-script-fails", 1.0),
        ("/heading-hidden-from-assistive-tech", 0.0),
    ] {
        let mut page = network.load(server.url(path), &cancel).unwrap();
        let title = page.document().element_by_id("opening").unwrap();
        let other = page.document().element_by_id("other").unwrap();
        let (layout, _) = page.render_layout(viewport, &mut measure, 1.0);
        let opacity = |node| {
            layout.fragments().find_map(|(_, fragment)| {
                if fragment.node == Some(node)
                    && let FragmentKind::Box(paint) = &fragment.kind
                {
                    Some(paint.opacity)
                } else {
                    None
                }
            })
        };
        assert_eq!(opacity(title), Some(expected), "{path}");
        assert_eq!(opacity(other), Some(0.0), "{path}");
        assert_eq!(
            page.document().node(title).attribute("style"),
            Some("opacity:0")
        );
    }
}

#[test]
fn legacy_frames_render_separate_documents_and_backgrounds() {
    let server = Server::start();
    let page = Network::default()
        .load(server.url("/legacy-frames"), &AtomicBool::new(false))
        .unwrap();
    let viewport = Viewport {
        width: 1000.0,
        height: 400.0,
    };
    let layout = page.layout(viewport, &mut RasterMeasurer::new().unwrap());
    assert_eq!(page.title(), "Legacy frames");
    assert_eq!(layout.fragments[0].rect.width, 180.0);
    assert_eq!(layout.fragments[1].rect.x, 180.0);
    assert!(layout.fragments().any(|(rect, fragment)| rect.x < 180.0
        && matches!(&fragment.kind, FragmentKind::Text(text) if text.text.contains("Menu"))));
    assert!(layout.fragments().any(|(rect, fragment)| rect.x >= 180.0
        && matches!(&fragment.kind, FragmentKind::Text(text) if text.text.contains("Frame"))));
    assert!(
        layout
            .fragments()
            .any(|(_, fragment)| matches!(&fragment.kind, FragmentKind::TiledBackground(_)))
    );
}

#[test]
fn cross_origin_iframes_own_their_viewport_and_respect_embedding_policies() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/inline-frames"), &cancel).unwrap();
    let viewport = Viewport {
        width: 900.0,
        height: 500.0,
    };
    let first = page.document().element_by_id("first").unwrap();
    let mut measure = RasterMeasurer::new().unwrap();
    let layout = page.layout(viewport, &mut measure);
    let rect = layout.box_rect(first).unwrap();
    assert_eq!((rect.width, rect.height), (180.0, 90.0));
    assert!(layout.fragments().any(|(_, fragment)| {
        fragment.node == Some(first)
            && matches!(&fragment.kind, FragmentKind::Box(paint) if paint.background.3 == 0)
    }));
    assert!(page.document().element_by_id("inside").is_none());
    let embedded = layout
        .fragments()
        .find_map(|(rect, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Embedded")
                .then_some((rect, fragment.node))
        })
        .unwrap();
    assert_eq!(embedded.1, None);
    assert_eq!(
        layout.node_at(embedded.0.x + 2.0, embedded.0.y + 2.0),
        Some(first)
    );
    assert!(!layout.fragments().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Blocked")
    }));
    thread::sleep(Duration::from_millis(10));
    assert!(page.poll_embedded_tasks(&cancel));
    assert!(
        page.layout(viewport, &mut measure)
            .fragments()
            .any(|(_, fragment)| {
                matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Updated")
            })
    );

    let blocked = network
        .load(server.url("/inline-frames-policy"), &cancel)
        .unwrap();
    assert!(
        !blocked
            .layout(viewport, &mut measure)
            .fragments()
            .any(|(_, fragment)| {
                matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Embedded")
            })
    );
}

#[test]
fn named_iframe_submission_uses_document_encoding_and_keeps_parent_and_src() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let url = server.url("/query-encoding");
    let mut page = Network::default().load(url.clone(), &cancel).unwrap();
    for _ in 0..8 {
        page.scripts().poll_timer();
        page.poll_embedded_tasks(&cancel);
    }
    assert_eq!(page.url(), &url);
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
            if (window.initialQuery !== '?q=%82%A0') throw initialQuery;
            if (queries.join(',') !== '?q=%82%A0,?q=%A4%A2') throw 'queries ' + queries;
            frame.getAttribute('src') === null && form.acceptCharset === 'EUC-JP'
        "#
            )
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn scripted_form_submission_stays_in_its_frame() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let url = server.url("/scripted-form-parent");
    let mut page = Network::default().load(url.clone(), &cancel).unwrap();
    assert!(page.poll_embedded_tasks(&cancel));
    assert_eq!(page.url(), &url);
    let mut measure = RasterMeasurer::new().unwrap();
    let layout = page.layout(
        Viewport {
            width: 500.0,
            height: 300.0,
        },
        &mut measure,
    );
    let text: Vec<_> = layout
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(text.contains(&"FrameReceipt"), "{text:?}");
}

#[test]
fn sandboxed_frames_follow_their_tokens_and_restrict_nested_frames() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let mut page = Network::default()
        .load(server.url("/sandbox-parent"), &cancel)
        .unwrap();
    for _ in 0..12 {
        page.poll_embedded_tasks(&cancel);
        page.scripts().poll_timer();
    }
    assert!(page.scripts().errors().is_empty());
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
            const [widget, opaque] = document.querySelectorAll("iframe");
            [received.sort().join(), widget.contentDocument.querySelector("p").textContent,
                opaque.contentDocument].join("/")
        "#
            )
            .unwrap(),
        hayate::js::Value::String("inner,widget/Scripted/".into())
    );
    let mut measure = RasterMeasurer::new().unwrap();
    let viewport = Viewport {
        width: 1000.0,
        height: 600.0,
    };
    let layout = page.layout(viewport, &mut measure);
    let mut text: Vec<_> = layout
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) if !text.text.trim().is_empty() => Some(text.text.as_str()),
            _ => None,
        })
        .filter(|text| ["Static", "Scripted", "FrameReceipt"].contains(text))
        .collect();
    text.sort_unstable();
    // Without allow-forms neither frame may leave its document.
    assert_eq!(text, ["Scripted", "Scripted", "Static"]);
}

#[test]
fn inline_markup_and_sandboxed_frames_render_without_running_scripts() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/inline-markup"), &cancel).unwrap();
    let viewport = Viewport {
        width: 800.0,
        height: 400.0,
    };
    let mut measure = RasterMeasurer::new().unwrap();
    let (layout, _) = page.render_layout(viewport, &mut measure, 1.0);
    let rect = layout
        .box_rect(page.document().element_by_id("markup").unwrap())
        .unwrap();
    assert_eq!((rect.width, rect.height), (224.0, 84.0));
    assert!(layout.fragments().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Text(text) if text.text.contains("markup"))
    }));
    assert!(!page.poll_embedded_tasks(&cancel));
    assert!(!layout.fragments().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Text(text) if ["Unexpected", "Blocked", "Updated"].contains(&text.text.as_str()))
    }));
}

#[test]
fn cross_origin_images_send_only_the_origin_and_honor_no_referrer() {
    let server = Server::start();
    let page = Network::default()
        .load(server.url("/image-referrer"), &AtomicBool::new(false))
        .unwrap();
    for id in ["with-origin", "without-origin"] {
        let node = page.document().element_by_id(id).unwrap();
        assert!(page.resources().images.contains_key(&node), "{id}");
    }
}

#[test]
fn workers_finish_long_computations_within_their_time_limit() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        var answer, failure;
        const worker = new Worker(URL.createObjectURL(new Blob([`
            onmessage = event => {
                const port = event.ports[0];
                port.onmessage = ({data}) => {
                    const table = {};
                    let hash = 0;
                    for (let i = 0; i < data; i++) {
                        table['k' + i % 16] = hash;
                        hash = (hash * 31 + i + table['k' + (i + 5) % 16] | 0) >>> 1;
                    }
                    port.postMessage('done ' + (hash >= 0));
                };
            };
        `], {type: 'text/javascript'})));
        worker.onerror = event => failure = event.message;
        const {port1, port2} = new MessageChannel();
        port1.onmessage = event => answer = event.data;
        worker.postMessage(0, [port2]);
        port1.postMessage(400000);
    "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while std::time::Instant::now() < deadline
        && page
            .scripts()
            .evaluate("answer === undefined && failure === undefined")
            .unwrap()
            == hayate::js::Value::Boolean(true)
    {
        page.scripts().poll_timer();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        page.scripts().evaluate("answer || failure").unwrap(),
        hayate::js::Value::String("done true".into())
    );
}

#[test]
fn dedicated_workers_send_messages_from_separate_globals_and_can_be_terminated() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        var remoteResult, localResult, ticks = 0;
        const remote = new Worker(new URL('/ordinary-worker.js', location.href).href);
        remote.addEventListener('message', event => remoteResult = event.data);
        remote.postMessage({input: 41});
        const url = URL.createObjectURL(new Blob([`
          const canvas = new OffscreenCanvas(2, 2);
          const context = canvas.getContext('2d');
          context.fillStyle = 'red';
          context.fillRect(0, 0, 2, 2);
          const red = context.getImageData(1, 1, -1, -1).data[0];
          context.reset();
          const cleared = context.getImageData(0, 0, 1, 1).data[3] === 0;
          const id = setInterval(() => postMessage({
              worker: self === globalThis,
              canvas: context.canvas === canvas && red === 255 && cleared,
              streams: new TextEncoderStream().encoding === 'utf-8'
          }), 5);
        `
        ], {type: 'text/javascript'}));
        const local = new Worker(url);
        URL.revokeObjectURL(url);
        local.onmessage = (event) => {
            localResult = event.data;
            ++ticks;
            local.terminate();
        };
    "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        page.scripts().poll_timer();
        if page
            .scripts()
            .evaluate("remoteResult !== undefined && localResult !== undefined")
            .unwrap()
            == hayate::js::Value::Boolean(true)
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}",
            page.scripts().errors()
        );
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(30));
    page.scripts().poll_timer();
    assert_eq!(page.scripts().evaluate(
        "remoteResult.answer === 42 && remoteResult.dom === 'undefined' && localResult.worker && localResult.canvas && localResult.streams && ticks === 1"
    ).unwrap(), hayate::js::Value::Boolean(true));
}

fn wait_for_script(network: &Network, page: &mut hayate::browser::Page, condition: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while page.scripts().evaluate(condition).unwrap() != hayate::js::Value::Boolean(true) {
        assert!(
            std::time::Instant::now() < deadline,
            "{condition}: {:?} {:?}",
            page.scripts()
                .evaluate("JSON.stringify(globalThis.results)"),
            page.scripts().errors()
        );
        let changed = page.scripts().poll_fetch() | page.scripts().poll_timer();
        if changed || page.scripts().has_pending_module_imports() {
            network.refresh_assets(page, &AtomicBool::new(false));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn module_workers_link_dependencies_and_share_object_urls() {
    let server = Server::start();
    let network = Network::default();
    let mut page = network
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        globalThis.results = {};
        const blob = source => URL.createObjectURL(new Blob([source], {type: 'text/javascript'}));
        const run = (key, url, options) => {
            const worker = new Worker(url, options);
            worker.onmessage = event => { results[key] = event.data; worker.terminate(); };
            worker.onerror = event => { results[key] = 'error'; };
        };
        run('remote', '/module-worker.js', {type: 'module', name: 'job'});
        run('blob', blob(`import {value} from '${new URL('/module-nonce-leaf.js', location.href)}'; postMessage(value)`), {type: 'module'});
        run('classic', blob(`import('${blob('export const value = await 4')}').then(m => postMessage(m.value), e => postMessage(String(e)))`));
        run('missing', blob(`import '${new URL('/missing-module.js', location.href)}'`), {type: 'module'});
        try { new Worker('/module-worker.js', {type: 'shared'}); } catch (e) { results.type = e instanceof TypeError; }
        import(blob('export const value = 6; export const resolve = typeof import.meta.resolve')).then(m => results.page = m.value + m.resolve);
        import('data:text/javascript,export const value = await 8').then(m => results.data = m.value);
        import('data:application/json,{"value":9}', {with: {type: 'json'}}).then(m => results.json = m.default.value);
        const old = blob('export {}'); URL.revokeObjectURL(old);
        import(old).catch(e => results.revoked = e instanceof TypeError);
    "#,
        )
        .unwrap();
    wait_for_script(&network, &mut page, "Object.keys(results).length === 9");
    let expected = format!("19,23,3,job,{}", server.url("/x.js"));
    assert_eq!(
        page.scripts()
            .evaluate("[results.blob, results.classic, results.missing, results.type, results.page, results.revoked, results.data, results.json].join()")
            .unwrap(),
        hayate::js::Value::String("19,4,error,true,6function,true,8,9".into())
    );
    assert_eq!(
        page.scripts().evaluate("results.remote").unwrap(),
        hayate::js::Value::String(expected.as_str().into())
    );
}

#[test]
fn blob_workers_inherit_the_script_policy_of_their_page() {
    let server = Server::start();
    let network = Network::default();
    let mut page = network
        .load(server.url("/module-worker-policy"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        globalThis.results = {};
        const run = (key, source, options) => {
            const worker = new Worker(URL.createObjectURL(new Blob([source], {type: 'text/javascript'})), options);
            worker.onmessage = event => { results[key] = event.data; };
            worker.onerror = () => { results[key] = 'error'; };
        };
        run('module', `import {value} from '${new URL('/module-nonce-leaf.js', location.href)}'; postMessage(value)`, {type: 'module'});
        run('eval', `try { postMessage(eval('1')); } catch (e) { postMessage('blocked'); }`);
    "#,
        )
        .unwrap();
    wait_for_script(&network, &mut page, "Object.keys(results).length === 2");
    assert_eq!(
        page.scripts()
            .evaluate("results.module + ',' + results.eval")
            .unwrap(),
        hayate::js::Value::String("error,blocked".into())
    );
}

#[test]
fn workers_import_scripts_and_transfer_message_ports_both_ways() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        var ready, reply;
        const worker = new Worker('/port-worker.js');
        worker.onmessage = event => {
          ready = event.data.ready;
          const port = event.ports[0];
          port.onmessage = message => reply = message.data;
          port.postMessage('ping');
        };
    "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        page.scripts().poll_timer();
        if page
            .scripts()
            .evaluate("ready !== undefined && reply !== undefined")
            .unwrap()
            == hayate::js::Value::Boolean(true)
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}",
            page.scripts().errors()
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        page.scripts()
            .evaluate("ready === 7 && reply === 'pong:ping'")
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn audio_context_decodes_wav_and_resumes_after_a_trusted_pointer_click() {
    let mut page = hayate::js::ScriptPage::parse(
        "<button id=play>Play</button>",
        hayate::js::Limits::default(),
    );
    page.evaluate(
        r#"
        var resumed = false, decoded;
        const context = new AudioContext();
        context.resume().then(() => resumed = true);
        const bytes = new Uint8Array(48);
        const data = new DataView(bytes.buffer);
        function tag(offset, name) {
            for (let i = 0; i < name.length; i++) bytes[offset+i] = name.charCodeAt(i);
        }
        tag(0,'RIFF'); data.setUint32(4,40,true); tag(8,'WAVE'); tag(12,'fmt ');
        data.setUint32(16,16,true); data.setUint16(20,1,true); data.setUint16(22,1,true);
        data.setUint32(24,44100,true); data.setUint32(28,88200,true);
        data.setUint16(32,2,true); data.setUint16(34,16,true); tag(36,'data');
        data.setUint32(40,4,true); data.setInt16(44,16384,true); data.setInt16(46,-16384,true);
        context.decodeAudioData(bytes.buffer).then(buffer => decoded = buffer);
    "#,
    )
    .unwrap();
    assert_eq!(page.evaluate(
        "context.state === 'suspended' && !resumed && decoded.length === 2 && decoded.getChannelData(0)[1] === -0.5"
    ).unwrap(), hayate::js::Value::Boolean(true));
    let button = page.document().element_by_id("play").unwrap();
    page.click(button).unwrap();
    assert_eq!(
        page.evaluate("context.state === 'running' && resumed")
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
    assert_eq!(
        page.evaluate("context.close(); context.state").unwrap(),
        hayate::js::Value::String("closed".into())
    );
}

#[test]
fn image_constructor_and_performance_are_available_to_documents() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/page"), &cancel).unwrap();
    let result = page.scripts().evaluate(r#"
        const start = performance.now();
        const picture = new Image(12, 24);
        picture.id = 'constructed-image';
        picture.src = 'replacement.png';
        picture.alt = 'example';
        picture.width = 16;
        const source = picture.src;
        let invalidReceiver = false;
        try { performance.now.call({}); } catch (error) { invalidReceiver = error instanceof TypeError; }
        invalidReceiver && performance.now() >= start && performance.timeOrigin > 0 &&
            picture instanceof Image && picture instanceof HTMLImageElement &&
            picture.ownerDocument === document && !picture.isConnected &&
            picture.getAttribute('width') === '16' && picture.height === 24 &&
            picture.getAttribute('alt') === 'example'
    "#).unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
    assert_eq!(
        page.scripts().evaluate("source").unwrap(),
        hayate::js::Value::String(server.url("/assets/replacement.png").as_str().into()),
    );
    page.scripts()
        .evaluate("document.body.appendChild(picture)")
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    let node = page.document().element_by_id("constructed-image").unwrap();
    assert_eq!(page.resources().images.get(&node).unwrap().width, 4);
}

#[test]
fn binary_post_preserves_views_headers_and_single_use_request_bodies() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts().evaluate(r#"
        var uploadResult;
        const bytes = new Uint8Array([1,0,128,255,2]);
        const options = {method:'post', headers:{'X-Hayate-Test':'binary'}, body:bytes.subarray(1,4)};
        const request = new Request('/binary-request', options);
        const copy = new Request(request, {credentials:'omit'});
        const direct = fetch('/binary-request',options);
        bytes.fill(1);
        Promise.all([direct.then(r=>{
            const reader = r.clone().body.getReader();
            return reader.read().then(chunk=>{
                chunk.value[0] = 0;
                reader.cancel();
                return r.text();
            });
        }),fetch(copy, {cache:'no-store'}).then(r=>r.text()),
            fetch(copy).then(()=>false,e=>e.name), request.bodyUsed, copy.bodyUsed,
            copy.method, copy.headers.has('content-type')]).then(r=>uploadResult=r.join('|'));
    "#).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(
        page.scripts().evaluate("uploadResult").unwrap(),
        hayate::js::Value::String("received|received|TypeError|true|true|POST|false".into())
    );
}

#[test]
fn fetch_binary_bodies_and_wasm_streaming() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/page"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(r#"
            var wasmResults;
            const rejected = promise => promise.then(() => 'unexpected success', error => error.name);
            const url = '/wasm.wasm';
            const wasm = WebAssembly;
            Promise.all([
                fetch(url).then(response => response.arrayBuffer().then(buffer =>
                    buffer instanceof ArrayBuffer && response.bodyUsed && wasm.validate(buffer))),
                fetch(url).then(response => response.bytes().then(bytes =>
                    bytes instanceof Uint8Array && bytes[1] === 97 && wasm.validate(bytes))),
                wasm.instantiateStreaming(fetch(url)).then(result => result.instance.exports.answer()),
                fetch(url).then(response => wasm.compileStreaming(response).then(module =>
                    rejected(wasm.compileStreaming(response)).then(error =>
                        module instanceof wasm.Module && response.bodyUsed && error === 'TypeError'))),
                rejected(wasm.compileStreaming(fetch('/wasm-wrong-type'))),
                rejected(wasm.instantiateStreaming(fetch('/wasm-not-found'))),
                rejected(wasm.compileStreaming({ ok: true })),
                wasm.compileStreaming(Promise.reject('original')).catch(reason => reason)
            ]).then(result => { wasmResults = result.join('|'); });
        "#)
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert!(!page.has_pending_fetch());
    assert_eq!(
        page.scripts().evaluate("wasmResults").unwrap(),
        hayate::js::Value::String(
            "true|true|42|true|TypeError|TypeError|TypeError|original".into()
        )
    );
}

#[test]
fn cors_filters_responses_and_preflights_credentialed_requests() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut seed = server.url("/cors-seed");
    seed.set_host(Some("localhost")).unwrap();
    network.load(seed.clone(), &cancel).unwrap();

    let mut page = network.load(server.url("/cors-page"), &cancel).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    let out = page.document().element_by_id("out").unwrap();
    assert_eq!(
        page.document().text_content(out),
        "default|write|redirected|TypeError|TypeError|TypeError"
    );
    let seeded = network
        .load(seed.join("/cookie-echo").unwrap(), &cancel)
        .unwrap();
    assert_eq!(
        seeded.document().text_content(hayate::html::Document::ROOT),
        "cross=permitted"
    );
}

#[test]
fn web_storage_survives_navigation_and_isolates_tabs_and_origins() {
    use hayate::js::Value;

    let server = Server::start();
    let other_origin = Server::start();
    let profile = std::env::temp_dir().join(format!(
        "hayate-profile-test-{}-{}",
        std::process::id(),
        server.address.port()
    ));
    let db = profile.join("local.sqlite3");
    let cancel = AtomicBool::new(false);
    let url = server.url("/own-resource");
    let browser = Network::with_storage_profile(db.clone());
    let first_tab = browser.new_tab();
    let second_tab = browser.new_tab();
    let mut page = first_tab.load(url.clone(), &cancel).unwrap();

    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
        localStorage.clear();
        sessionStorage.clear();
        localStorage.theme = 'dark';
        localStorage.setItem('private', '\ud800');
        localStorage.setItem('clear', 5);
        sessionStorage.setItem(10, 'cart');
        localStorage === window.localStorage && localStorage instanceof Storage &&
          localStorage.length === 3 && localStorage.key(0) === 'theme' &&
          localStorage.key(9) === null && localStorage.getItem('unknown') === null &&
          localStorage.unknown === undefined && localStorage.private === '\ud800' &&
          localStorage.getItem('clear') === '5' && typeof localStorage.clear === 'function' &&
          ('theme' in localStorage) && sessionStorage[10] === 'cart' &&
          Object.keys(localStorage).join(',') === 'theme,private' &&
          Object.entries(localStorage)[0][1] === 'dark';
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );

    let mut sibling = second_tab.load(url.clone(), &cancel).unwrap();
    assert_eq!(
        sibling
            .scripts()
            .evaluate("localStorage.theme === 'dark' && sessionStorage.length === 0")
            .unwrap(),
        Value::Boolean(true)
    );
    let mut external = first_tab
        .load(other_origin.url("/own-resource"), &cancel)
        .unwrap();
    assert_eq!(
        external
            .scripts()
            .evaluate("localStorage.length === 0 && sessionStorage.length === 0")
            .unwrap(),
        Value::Boolean(true)
    );

    let mut reopened = first_tab.load(server.url("/forms"), &cancel).unwrap();
    assert_eq!(reopened.scripts().evaluate(
        "delete localStorage.theme; !('theme' in localStorage) && sessionStorage[10] === 'cart'"
    ).unwrap(), Value::Boolean(true));

    {
        // A separate browser instance also sees committed values without overwriting them.
        let independent = Network::with_storage_profile(db.clone());
        let mut page = independent.load(url.clone(), &cancel).unwrap();
        assert_eq!(
            page.scripts()
                .evaluate("localStorage.private === '\\ud800' && sessionStorage.length === 0")
                .unwrap(),
            Value::Boolean(true)
        );
        page.scripts()
            .evaluate("localStorage.published = 'yes';")
            .unwrap();
        assert_eq!(
            sibling
                .scripts()
                .evaluate("localStorage.published")
                .unwrap(),
            Value::String("yes".into())
        );
    }

    drop((
        page, sibling, external, reopened, first_tab, second_tab, browser,
    ));
    let mut fresh = Network::with_storage_profile(db.clone())
        .load(url, &cancel)
        .unwrap();
    assert_eq!(
        fresh
            .scripts()
            .evaluate("localStorage.published === 'yes' && sessionStorage.length === 0")
            .unwrap(),
        Value::Boolean(true)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = std::fs::metadata(&db).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    drop(fresh);
    std::fs::remove_file(db).unwrap();
    std::fs::remove_dir(profile).unwrap();
}

#[test]
fn opaque_documents_deny_storage_access() {
    let mut page = hayate::js::ScriptPage::parse("<!doctype html>", Default::default());
    assert_eq!(
        page.evaluate(
            r#"
        let errors = [];
        try { localStorage; } catch (error) { errors.push(error.name); }
        try { window.sessionStorage; } catch (error) { errors.push(error.name); }
        errors.join(',') === 'SecurityError,SecurityError';
    "#
        )
        .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn storage_events_are_asynchronous_and_scoped_to_other_documents() {
    use hayate::js::Value;

    let server = Server::start();
    let other_origin = Server::start();
    let browser = Network::default();
    let cancel = AtomicBool::new(false);
    let source = server.url("/own-resource#writer");
    let mut writer = browser.new_tab().load(source.clone(), &cancel).unwrap();
    let mut listener = browser
        .new_tab()
        .load(server.url("/forms"), &cancel)
        .unwrap();
    let mut foreign = browser
        .new_tab()
        .load(other_origin.url("/own-resource"), &cancel)
        .unwrap();
    for page in [&mut writer, &mut listener, &mut foreign] {
        page.scripts()
            .evaluate(
                r#"
            let events = [];
            let handlerCount = 0;
            window.onstorage = () => { handlerCount += 1; };
            window.addEventListener('storage', event => {
                events.push([event.key, event.oldValue, event.newValue, event.url,
                    event.storageArea === localStorage, event.target === window,
                    event.currentTarget === window, event.bubbles, event.cancelable]);
            });
        "#,
            )
            .unwrap();
    }
    writer
        .scripts()
        .evaluate(
            r#"
        localStorage.a = '1';
        localStorage.a = '1';
        localStorage.setItem('a', '2');
        delete localStorage.a;
        localStorage.removeItem('a');
        localStorage.setItem('b', 'kept until clear');
        localStorage.clear();
        localStorage.clear();
        sessionStorage.setItem('private', 'other tabs cannot see this');
    "#,
        )
        .unwrap();
    assert_eq!(
        listener.scripts().evaluate("events.length").unwrap(),
        Value::Number(0.0)
    );
    assert!(!writer.scripts().poll_storage());
    assert!(!foreign.scripts().poll_storage());
    assert!(listener.scripts().poll_storage());
    assert!(!listener.scripts().poll_storage());
    assert_eq!(
        listener
            .scripts()
            .evaluate(&format!(
                r#"
        const url = '{}';
        events.length === 5 && handlerCount === 5 &&
        events[0][0] === 'a' && events[0][1] === null && events[0][2] === '1' &&
        events[0][3] === url && events[0][4] && events[0][5] && events[0][6] &&
        !events[0][7] && !events[0][8] &&
        events[1][1] === '1' && events[1][2] === '2' &&
        events[2][1] === '2' && events[2][2] === null &&
        events[3][0] === 'b' &&
        events[4][0] === null && events[4][1] === null && events[4][2] === null &&
        localStorage.length === 0 && sessionStorage.length === 0;
    "#,
                source.as_str()
            ))
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn layered_imports_keep_named_order_nested_rules_and_media_conditions() {
    let server = Server::start();
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/layer-page"), &cancel).unwrap();
    let target = page.document().element_by_id("box").unwrap();
    let bounds = |width| {
        page.layout(
            Viewport {
                width,
                height: 300.0,
            },
            &mut RasterMeasurer::new().unwrap(),
        )
        .box_rect(target)
        .unwrap()
    };
    assert_eq!(bounds(500.0).width, 73.0);
    assert_eq!(bounds(300.0).width, 45.0);
    assert_eq!(bounds(500.0).height, 10.0);
    assert_eq!(
        page.scripts().evaluate("document.cookie").unwrap(),
        hayate::js::Value::String("".into())
    );
}

#[test]
fn computed_style_reads_loaded_styles_during_parsing_and_is_live_after_dom_updates() {
    use hayate::js::Value;

    let server = Server::start();
    let network = Network::default().with_viewport(Viewport {
        width: 500.0,
        height: 300.0,
    });
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/computed-page"), &cancel).unwrap();
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
        report.join('|') === 'rgb(0, 0, 255)|22px|200px|130px|rgba(0, 128, 0, 0.5)' &&
        style.getPropertyValue('color') === style.color &&
        style.getPropertyValue('--ink') === 'blue' &&
        style.getPropertyValue('unknown') === '' &&
        style.getPropertyPriority('color') === '' &&
        style.item(0) === style[0] && style.item(0) === 'align-content' &&
        style.item(style.length - 1) === '--ink' &&
        style.item(style.length) === '' &&
        getComputedStyle(document.createElement('div')).length === 0;
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
        tile.setAttribute('style', 'box-sizing:border-box;width:100px; color:red');
        let caught = '';
        try { style.color = 'blue'; } catch (error) { caught += error.name; }
        try { style.removeProperty('color'); } catch (error) { caught += error.name; }
        caught === 'NoModificationAllowedErrorNoModificationAllowedError' &&
          style.color === 'rgb(255, 0, 0)' && style.width === '100px';
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );

    let small = network.with_viewport(Viewport {
        width: 400.0,
        height: 300.0,
    });
    let mut narrow = small.load(server.url("/computed-page"), &cancel).unwrap();
    assert_eq!(
        narrow.scripts().evaluate("report[2]").unwrap(),
        Value::String("180px".into())
    );
}

#[test]
fn aborting_fetch_rejects_pending_requests_and_unread_bodies() {
    let server = Server::start();
    let network = Network::default();
    let mut page = network
        .load(server.url("/fetch-abort"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        const stop = new AbortController();
        const before = AbortSignal.abort("pre-aborted");
        const body = new AbortController();
        const custom = { code: 42 };
        const output = [];
        fetch("/fetch-abort-no-request", { signal: before })
            .catch(error => output.push(error === "pre-aborted" ? "before" : "failure"));
        fetch("/fetch-abort-response", { signal: stop.signal })
            .catch(error => output.push(error === custom ? "pending" : "failure"));
        stop.abort(custom);
        fetch("/fetch-abort-response", { signal: body.signal }).then(response => {
            body.abort(custom);
            return response.text().then(() => output.push("body read"), error => {
                output.push(error === custom && response.bodyUsed ? "body" : "failure");
            });
        });
        fetch("/fetch-abort-response", { signal: {} })
            .catch(error => output.push(error instanceof TypeError ? "invalid" : "failure"));
        "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        if !page.scripts().poll_fetch() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert!(!page.has_pending_fetch());
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(
        page.scripts()
            .evaluate("output.join(',') + ':' + document.cookie")
            .unwrap(),
        hayate::js::Value::String("before,pending,invalid,body:".into())
    );
}

#[test]
fn dynamic_classic_scripts_load_once_and_report_the_current_script() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let network = Network::default();
    let mut page = network
        .load(server.url("/dynamic-scripts"), &cancel)
        .unwrap();
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(page.scripts().evaluate(
        r#"JSON.stringify([marker.dataset.initial, marker.dataset.external, marker.dataset.loaded,
                           marker.dataset.after, marker.dataset.handler, "inert" in marker.dataset])"#
    ).unwrap(), hayate::js::Value::String(r#"["initial","external","yes","null","yes",false]"#.into()));
    page.scripts()
        .evaluate("document.getElementById('external').remove(); marker.dataset.external = 'once';")
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    assert_eq!(
        page.scripts().evaluate("marker.dataset.external").unwrap(),
        hayate::js::Value::String("once".into())
    );
}

#[test]
fn url_capture_waits_for_frames_beyond_the_initial_render() {
    let server = Server::start();
    let profile = tempfile::tempdir().unwrap();
    let capture = profile.path().join("capture.png");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_hayate"))
        .env("XDG_DATA_HOME", profile.path())
        .env("LOCALAPPDATA", profile.path())
        .arg("--render-url")
        .arg(server.url("/embedded-capture-many").as_str())
        .arg(&capture)
        .args(["100", "760"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let image = image::open(capture).unwrap().to_rgb8();
    assert_eq!(image.get_pixel(15, 5).0, [0, 120, 95]);
    assert_eq!(image.get_pixel(15, 29 * 24 + 5).0, [0, 120, 95]);
}

#[test]
fn xhr_reads_response_headers_and_fires_async_events() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        const xhr = new XMLHttpRequest();
        const states = [];
        const events = [];
        xhr.onreadystatechange = () => states.push(xhr.readyState);
        xhr.onload = () => events.push("load");
        xhr.addEventListener("loadend", () => events.push("end"));
        xhr.onerror = () => events.push("error");
        xhr.open("GET", "/xhr-response");
        xhr.send();
        if (events.length !== 0 || xhr.readyState !== xhr.OPENED) throw "synchronous request";
    "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        page.scripts().poll_fetch();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
        states.join() === "1,2,3,4" && events.join() === "load,end" &&
        xhr.status === 200 && JSON.parse(xhr.responseText).ready &&
        xhr.getResponseHeader("x-hayate-test") === "present" &&
        xhr.getAllResponseHeaders().includes("content-type: application/json")
    "#
            )
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn detached_image_loads_and_notifies_with_intrinsic_dimensions() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let network = Network::default();
    let mut page = network.load(server.url("/"), &cancel).unwrap();
    page.scripts()
        .evaluate(
            r#"
        const image = new Image();
        let ready = false;
        image.onload = () => {
            ready = image.complete && image.naturalWidth > 0 && image.naturalHeight > 0 &&
                image.parentNode === null;
        };
        image.src = "/assets/image.png";
        if (image.complete) throw "image completed synchronously";
    "#,
        )
        .unwrap();
    assert!(page.scripts().needs_script_resources());
    network.refresh_assets(&mut page, &cancel);
    assert!(page.scripts().poll_timer());
    assert_eq!(
        page.scripts().evaluate("ready").unwrap(),
        hayate::js::Value::Boolean(true)
    );
    assert!(page.scripts().errors().is_empty());
}

#[test]
fn url_capture_waits_for_an_embedded_observer_and_its_image_callback() {
    let server = Server::start();
    let profile = tempfile::tempdir().unwrap();
    let capture = profile.path().join("frame-observer.png");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_hayate"))
        .env("XDG_DATA_HOME", profile.path())
        .env("LOCALAPPDATA", profile.path())
        .arg("--render-url")
        .arg(server.url("/embed-observer-parent").as_str())
        .arg(&capture)
        .args(["100", "80"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        image::open(capture).unwrap().to_rgb8().get_pixel(20, 20).0,
        [0, 120, 95]
    );
}

#[test]
fn ui_font_picker_preserves_an_unknown_google_family_without_saving() {
    let cancel = AtomicBool::new(false);
    let source = address("hayate:settings").unwrap();
    let mut target = source.clone();
    target
        .query_pairs_mut()
        .append_pair("save", "1")
        .append_pair("ui_font", "google")
        .append_pair("ui_font_family", "Unknown <font>");
    let page = Network::default()
        .navigate_from(target, &source, &cancel)
        .unwrap();
    let doc = page.document();
    let picker = doc.element_by_id("ui_font").unwrap();
    let choices = doc.text_content(picker);
    for label in [
        "Noto Sans JP",
        "BIZ UDPGothic",
        "LINE Seed JP",
        hayate::ui!("OS の標準フォント", "System font"),
        "Google Fonts",
    ] {
        assert!(choices.contains(label));
    }
    assert!(
        doc.node(doc.element_by_id("settings-edit").unwrap())
            .attribute("data-unsaved")
            .is_some()
    );
    assert_eq!(
        doc.node(doc.element_by_id("ui_font_family").unwrap())
            .attribute("value"),
        Some("Unknown <font>")
    );
}

#[test]
fn builtin_setup_reuses_settings_controls_and_does_not_complete_on_navigation() {
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let page = network
        .load(
            address("hayate:settings?setup=1&setup_done=1").unwrap(),
            &cancel,
        )
        .unwrap();
    let doc = page.document();
    assert_eq!(page.url().query(), Some("setup=1"));
    for control in [
        "theme",
        "ui_font",
        "tab_bar_position",
        "search_engine",
        "hesearch_method",
        "setup-next",
    ] {
        assert!(doc.element_by_id(control).is_some(), "{control}");
    }
    let search = doc.element_by_id("search_engine").unwrap();
    assert!(doc.text_content(search).contains("HeSearch"));
}

#[test]
fn narrow_article_menu_filter_and_invalid_form_selection() {
    let server = Server::start();
    for width in [320., 768.] {
        let viewport = Viewport {
            width,
            height: 640.,
        };
        let network = Network::default().with_viewport(viewport);
        let mut page = network
            .load(server.url("/truly-simple"), &AtomicBool::new(false))
            .unwrap();
        let mut measurer = RasterMeasurer::new().unwrap();
        page.layout(viewport, &mut measurer);
        page.scripts().evaluate(r#"
            const picture = document.querySelector('img').getBoundingClientRect();
            const copy = document.querySelector('p').getBoundingClientRect();
            if (picture.width !== 64 || copy.left < picture.right || copy.right > innerWidth + 1)
                throw new Error('layout '+[picture.width,picture.right,copy.left,copy.right,innerWidth]);
            byId('toggle').click();
            if (byId('menu').hidden) throw new Error('open');
            byId('filter').click();
            if (!byId('full').hidden) throw new Error('filter');
            byId('toggle').click();
            if (!byId('menu').hidden) throw new Error('close');
            byId('submit').click();
            const person = byId('person');
            if (byId('error').hidden || document.activeElement !== person ||
                person.selectionStart !== 0 || person.selectionEnd !== 5) throw new Error('invalid');
            person.value = 'A🌠';
            if (person.selectionStart !== 3 || person.selectionEnd !== 3) throw new Error('UTF-16 caret');
            person.select();
            if (person.selectionStart !== 0 || person.selectionEnd !== 3) throw new Error('UTF-16 range');
            byId('submit').click();
            if (!byId('error').hidden) throw new Error('valid');
        "#).unwrap();
    }
}

fn indexed_script(page: &mut hayate::browser::Page, code: &str) {
    let scripts = page.scripts();
    scripts.evaluate(code).unwrap();
    let started = std::time::Instant::now();
    while let Some(delay) = scripts.next_timer_delay() {
        assert!(
            started.elapsed() + delay < Duration::from_secs(5),
            "IndexedDB request stalled"
        );
        thread::sleep(delay);
        scripts.poll_timer();
        assert!(scripts.errors().is_empty(), "{:?}", scripts.errors());
    }
    let result = scripts.evaluate("trace.join(',')").unwrap();
    assert_eq!(result, hayate::js::Value::String("ok".into()));
}

#[test]
fn indexed_database_persists_graphs_and_indexes_across_pages_and_partitions_origins() {
    let server = Server::start();
    let other = Server::start();
    let cancel = AtomicBool::new(false);
    let profile = std::env::temp_dir().join(format!(
        "hayate-idb-{}-{}",
        std::process::id(),
        server.address.port()
    ));
    let path = profile.join("data.sqlite3");
    let url = server.url("/own-resource");
    {
        let browser = Network::with_storage_profile(path.clone());
        let mut page = browser.load(url.clone(), &cancel).unwrap();
        indexed_script(
            &mut page,
            r#"
        const trace = [];
        const r=indexedDB.open('catalog',2);
        if (r.readyState!=='pending') throw Error('expected a pending request');
        r.onerror=()=>{throw r.error};
        r.onupgradeneeded=e=>{
            if(e.oldVersion!==0||e.newVersion!==2||!e.isTrusted||e.target!==r) throw Error('upgrade');
            const db=r.result;
            const store=db.createObjectStore('items',{keyPath:'meta.id',autoIncrement:true});
            store.createIndex('tags','tags',{multiEntry:true});
            const item={tags:['a','a','b'],payload:new Uint16Array([456,789]),n:12345678901234567890n,
                        date:new Date(2020),pattern:/hayate/i,blob:new Blob(['hello']),nan:NaN,neg:-0};
            item.self=item;
            const put=store.add(item);
            put.onsuccess=()=>{ if(put.result!==1||item.meta!==undefined)throw Error('generated key'); };
            store.add({tags:['b']});
        };
        r.onsuccess=()=>{
            if(r.result.version!==2 || r.transaction!==null) throw Error('open');
            const tx=r.result.transaction('items');
            const idx=tx.objectStore('items').index('tags');
            const ids=idx.getAllKeys('b');
            ids.onsuccess=()=>{if(ids.result.join()!=='1,2')throw Error('index');};
            tx.oncomplete=()=>{trace.push('ok');r.result.close()};
        };"#,
        );
    }
    {
        let browser = Network::with_storage_profile(path.clone());
        let mut page = browser.load(url, &cancel).unwrap();
        indexed_script(
            &mut page,
            r#"
        const trace = [];
        indexedDB.databases().then(list=>{if(list.length!==1||list[0].version!==2)throw Error('names')});
        const r=indexedDB.open('catalog');
        r.onupgradeneeded=()=>{throw Error('unexpected upgrade')};
        r.onsuccess=()=>{
            const db=r.result;
            const tx=db.transaction(['items']);
            const store=tx.objectStore('items');
            const req=store.get(1);
            req.onsuccess=()=>{
                const x=req.result;
                if(x.self!==x || x.meta.id!==1 || x.payload[1]!==789 || x.n!==12345678901234567890n ||
                   x.date.getTime()!==2020 || !x.pattern.test("HAYATE") || x.blob.size!==5 ||
                   !Number.isNaN(x.nan) || !Object.is(x.neg,-0)) throw Error('structured clone');
            };
            const cursor=store.index('tags').openCursor(IDBKeyRange.bound('a','b'),'prev');
            const seen=[];
            cursor.onsuccess=()=>{
                const c=cursor.result;
                if(!c){ if(seen.join()!=='b2,b1,a1') throw Error('order '+seen);trace.push('ok');return; }
                seen.push(c.key+c.primaryKey);c.continue();
            };
            tx.oncomplete=()=>db.close();
        };"#,
        );
        let mut isolated = browser.load(other.url("/own-resource"), &cancel).unwrap();
        indexed_script(
            &mut isolated,
            "const trace=[]; indexedDB.databases().then(a=>trace.push(a.length?'leak':'ok'));",
        );
    }
    std::fs::remove_dir_all(profile).unwrap();
}

#[test]
fn indexed_database_cancelled_request_and_transaction_rollback() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/own-resource"), &AtomicBool::new(false))
        .unwrap();
    indexed_script(
        &mut page,
        r#"
    const trace=[], r=indexedDB.open('rollback');
    r.onupgradeneeded=()=>{
        const s=r.result.createObjectStore('x');
        s.createIndex('u','v',{unique:true});
        s.add({v:42},[1,'a']);
    };
    r.onsuccess=()=>{
        const db=r.result, tx=db.transaction('x','readwrite'), s=tx.objectStore('x');
        const dup=s.add({v:42},2);
        let caught=false;
        tx.onerror=e=>{if(e.target!==dup || dup.error.name!=='ConstraintError') throw Error('error path');
            caught=true;e.preventDefault();};
        const put=s.put({v:3},3);
        put.onsuccess=()=>{if(!caught)throw Error('missing error');tx.abort();};
        tx.oncomplete=()=>{throw Error('abort committed')};
        tx.onabort=()=>{
            const reader=db.transaction('x'), req=reader.objectStore('x').getAllRecords();
            req.onsuccess=()=>{
                if(req.result.length!==1 || req.result[0].value.v!==42)throw Error('rollback');
                trace.push('ok');
            };
        };
    };"#,
    );
}

#[test]
fn xml_scripts_follow_parser_order_namespaces_and_script_policy() {
    let server = Server::start();
    for (path, mime) in [
        ("/xml-script", "application/xml"),
        ("/text-xml-script", "text/xml"),
        ("/xhtml-script", "application/xhtml+xml"),
    ] {
        let mut page = Network::default()
            .load(server.url(path), &AtomicBool::new(false))
            .unwrap();
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        let expected = format!("{mime},true,InvalidStateError,loaded,p");
        assert_eq!(
            page.scripts().evaluate("story.join(',')").unwrap(),
            hayate::js::Value::String(expected.as_str().into())
        );
        assert_eq!(
            page.scripts()
                .evaluate("document.createElement('Mixed').localName")
                .unwrap(),
            hayate::js::Value::String("Mixed".into())
        );
    }
}

#[test]
fn picture_tracks_decoded_fallback_density_and_live_source_attributes() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let network = Network::default();
    let mut page = network.load(server.url("/"), &cancel).unwrap();
    page.scripts().evaluate(r#"
        const picture = document.createElement('picture'), candidate = document.createElement('source');
        const image = new Image();
        candidate.media = '(min-width: 1px)';
        candidate.srcset = 'data:image/png;base64,AAAA 1x, /assets/replacement.png 2x';
        picture.append(candidate,image);
        document.body.appendChild(picture);
        image.src='/assets/image.png';
        image.decoding = 'ASYNC';
        image.fetchPriority = 'HIGH';
        let decoded=0, failures=0, loads=0;
        image.onload=()=>loads++;
        image.decode().then(()=>decoded++,()=>failures++);
        if(image.complete || image.currentSrc !== '') throw 'completed too early';
    "#).unwrap();
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..5 {
        page.scripts().poll_timer();
    }
    assert_eq!(
        page.scripts()
            .evaluate(
                r#"
        image.complete && image.currentSrc.endsWith('/assets/replacement.png') &&
        image.src.endsWith('/assets/image.png') && image.naturalWidth===2 && image.width===2 &&
        decoded===1 && failures===0 && loads===1 && image.decoding==='async' &&
        image.fetchPriority==='high' && candidate.getAttribute('media') === candidate.media
    "#
            )
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
    page.scripts()
        .evaluate(
            r#"
        candidate.setAttribute('srcset','/assets/replacement.png 4w');
        candidate.sizes='4px';
        image.decode().then(()=>decoded++,()=>failures++);
    "#,
        )
        .unwrap();
    assert!(page.scripts().needs_script_resources());
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..5 {
        page.scripts().poll_timer();
    }
    assert_eq!(
        page.scripts()
            .evaluate("decoded===2 && image.naturalWidth===4 && image.width===4 && loads===2")
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
    page.scripts()
        .evaluate(
            r#"
        candidate.media="print";
        image.decode().catch(e=>{if(e.name==='EncodingError') failures++});
        image.setAttribute('srcset','/assets/image.png 1x');
        image.style.width='32px';
    "#,
        )
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..5 {
        page.scripts().poll_timer();
    }
    assert_eq!(page.scripts().evaluate("failures===1 && image.currentSrc.endsWith('/assets/image.png') && image.srcset==='/assets/image.png 1x' && image.naturalWidth===2 && image.width===32").unwrap(),hayate::js::Value::Boolean(true));
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
}

#[test]
fn unavailable_images_settle_decode_and_recover_after_namespaced_attribute_writes() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let network = Network::default();
    let mut page = network.load(server.url("/"), &cancel).unwrap();
    page.scripts()
        .evaluate(
            r#"
        const image = new Image(), events = [];
        image.onload = () => events.push('load');
        image.onerror = () => events.push('error');
        image.setAttributeNS(null,'src','http://[invalid');
        image.decode().catch(e => events.push(e.name));
    "#,
        )
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..5 {
        page.scripts().poll_timer();
    }
    assert_eq!(page.scripts().evaluate(
        "image.complete && image.naturalWidth === 0 && events.sort().join(',') === 'EncodingError,error'"
    ).unwrap(), hayate::js::Value::Boolean(true));
    page.scripts()
        .evaluate(
            r#"
        events.length = 0;
        image.setAttributeNS(null,'src','/assets/image.png');
        image.decode().then(() => events.push('decoded'));
    "#,
        )
        .unwrap();
    assert!(page.scripts().needs_script_resources());
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..5 {
        page.scripts().poll_timer();
    }
    assert_eq!(page.scripts().evaluate(
        "image.complete && image.naturalWidth === 2 && events.sort().join(',') === 'decoded,load'"
    ).unwrap(), hayate::js::Value::Boolean(true));
    assert_eq!(page.scripts().evaluate(
        "image.removeAttributeNS(null,'src'); image.complete && image.currentSrc === '' && image.naturalWidth === 0"
    ).unwrap(), hayate::js::Value::Boolean(true));
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
}

#[test]
fn eager_image_precedes_window_load_and_retains_its_resolved_url_until_mutated() {
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let network = Network::default();
    let mut page = network.load(server.url("/image-order"), &cancel).unwrap();
    for _ in 0..4 {
        page.scripts().poll_timer();
    }
    assert_eq!(page.scripts().evaluate(
        "trace.join() + ':' + image.currentSrc.endsWith('/assets/image.png') + ':' + image.src.endsWith('/missing/image.png')"
    ).unwrap(), hayate::js::Value::String("image:2,window:true:true:true".into()));
    page.scripts()
        .evaluate("image.src = 'replacement.png'; base.setAttribute('href','/assets/')")
        .unwrap();
    network.refresh_assets(&mut page, &cancel);
    for _ in 0..4 {
        page.scripts().poll_timer();
    }
    assert_eq!(
        page.scripts().evaluate("trace.join()").unwrap(),
        hayate::js::Value::String("image:2,window:true,image:4".into())
    );
}

#[test]
fn written_iframe_paints_with_its_own_viewport_and_does_not_claim_parent_nodes() {
    let network = Network::default();
    let server = Server::start();
    let cancel = AtomicBool::new(false);
    let mut page = network.load(server.url("/"), &cancel).unwrap();
    page.scripts().evaluate(r#"
        const frame = document.createElement('iframe');
        frame.width=180;
        frame.height=60;
        frame.id='child-frame';
        document.body.appendChild(frame);
        const child=frame.contentDocument;
        child.open();
        child.write('<!doctype html><style>p{display:none}@media(width:180px){p{display:block}}</style><p id=secret>Written</p>');
        child.close();
    "#).unwrap();
    network.refresh_assets(&mut page, &cancel);
    let viewport = Viewport {
        width: 800.,
        height: 600.,
    };
    let mut measure = RasterMeasurer::new().unwrap();
    let first = page.layout(viewport, &mut measure);
    let written = |layout: &hayate::layout::LayoutPage| {
        layout.fragments().any(|(_, fragment)| {
            fragment.node.is_none()
                && matches!(&fragment.kind, FragmentKind::Text(text) if text.text=="Written")
        })
    };
    assert!(written(&first));
    assert!(page.document().element_by_id("secret").is_none());
    page.scripts().evaluate("frame.width = '350'").unwrap();
    let (second, _) = page.render_layout(viewport, &mut measure, 1.);
    assert!(!written(&second));
}

#[test]
fn lazy_pictures_wait_for_a_visible_box_and_never_hold_window_load() {
    let server = Server::start();
    let viewport = Viewport {
        width: 360.,
        height: 640.,
    };
    let cancel = AtomicBool::new(false);
    let network = Network::default().with_viewport(viewport);
    let mut page = network.load(server.url("/lazy-pictures"), &cancel).unwrap();
    let mut measure = RasterMeasurer::new().unwrap();
    for phase in 0..2 {
        for _ in 0..4 {
            let (_, retry) = page.render_layout(viewport, &mut measure, 1.);
            let timer = page.scripts().poll_timer();
            if retry || timer {
                network.refresh_assets(&mut page, &cancel);
            }
        }
        if phase == 0 {
            assert_eq!(
                page.scripts().evaluate("trace.join()").unwrap(),
                hayate::js::Value::String("window:false:false,first".into())
            );
            assert_eq!(page.scripts().evaluate("first.naturalWidth === 4 && far.currentSrc === '' && document.getElementById('zero').naturalWidth === 0").unwrap(),
                hayate::js::Value::Boolean(true));
            page.scripts()
                .evaluate("far.referrerPolicy='no-referrer';far.crossOrigin='anonymous'")
                .unwrap();
            network.refresh_assets(&mut page, &cancel);
            assert_eq!(
                page.scripts().evaluate("far.complete").unwrap(),
                hayate::js::Value::Boolean(false)
            );
            page.scripts().evaluate("far.scrollIntoView()").unwrap();
        }
    }
    assert_eq!(
        page.scripts()
            .evaluate("trace.join() + ':' + far.naturalWidth")
            .unwrap(),
        hayate::js::Value::String("window:false:false,first,far:2".into())
    );
}

#[test]
fn auto_sizes_reselects_after_layout_including_picture_and_density_changes() {
    let server = Server::start();
    let viewport = Viewport {
        width: 390.,
        height: 844.,
    };
    let cancel = AtomicBool::new(false);
    let network = Network::default().with_viewport(viewport);
    let mut page = network.load(server.url("/"), &cancel).unwrap();
    page.scripts().evaluate(r#"
        const box = document.createElement('div');
        box.style.width = '80px';
        box.innerHTML = '<picture><source srcset="/assets/image.png 100w, /assets/replacement.png 300w"><img style="display:block;width:100%;height:12px;border:2px solid;padding:8px" loading=lazy sizes="auto, 100vw"></picture>';
        document.body.prepend(box);
        const photo = box.querySelector('img');
        let seen = [];
        photo.onload = () => seen.push(photo.currentSrc.split('/').pop());
    "#).unwrap();
    let mut measure = RasterMeasurer::new().unwrap();
    for (style, expected) in [
        ("80px", "image.png|80|1"),
        ("240px", "image.png,replacement.png|240|3"),
        ("300px", "image.png,replacement.png|300|4"),
    ] {
        page.scripts()
            .evaluate(&format!("box.style.width='{style}'"))
            .unwrap();
        network.refresh_assets(&mut page, &cancel);
        let mut idle = false;
        for _ in 0..8 {
            let (_, retry) = page.render_layout(viewport, &mut measure, 1.);
            let work = page.scripts().poll_timer();
            if !retry && !work {
                idle = true;
                break;
            }
            network.refresh_assets(&mut page, &cancel);
        }
        assert!(idle, "unstable selection");
        assert_eq!(
            page.scripts()
                .evaluate("[seen.join(),photo.width,photo.naturalWidth].join('|')")
                .unwrap(),
            hayate::js::Value::String(expected.into())
        );
    }
}

#[test]
fn xhr_decodes_override_charset_and_byte_order_mark() {
    let server = Server::start();
    let mut page = Network::default()
        .load(server.url("/"), &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(
            r#"
        const decoded = [];
        for (const data of ['%80','%FF%FE%41%00']) {
            const request = new XMLHttpRequest();
            request.open('GET', 'data:text/plain,'+data);
            request.overrideMimeType('text/plain; charset="windows-1252"');
            request.onload = () => decoded.push(request.responseText);
            request.send();
        }
    "#,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while page.has_pending_fetch() && std::time::Instant::now() < deadline {
        page.scripts().poll_fetch();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        page.scripts().evaluate("decoded.sort().join('')").unwrap(),
        hayate::js::Value::String("A€".into())
    );
}
