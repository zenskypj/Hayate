use hayate::{
    browser::Network,
    js::{Limits, ScriptPage, Value},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

fn check(source: &str) {
    let mut page = ScriptPage::parse("<!doctype html><body>", Limits::default());
    page.evaluate(&format!(
        "var result; (async()=>{{{source}}})().then(x=>result=x,e=>result=String(e))"
    ))
    .unwrap();
    assert_eq!(
        page.evaluate("result").unwrap(),
        Value::Boolean(true),
        "{:?}",
        page.errors()
    );
}

#[test]
fn declarations_release_resources_on_abrupt_and_async_exit() {
    check(
        r#"
        let seen=[];
        try {
          using a={[Symbol.dispose](){seen.push(1)}};
          await using b={async [Symbol.asyncDispose](){await 0;seen.push(2)}};
          throw 3;
        } catch(e){seen.push(e)}
        eval('{using x={[Symbol.dispose](){seen.push(4)}}}');
        return seen.join()==='2,1,3,4';
    "#,
    );
}

#[test]
fn currency_pattern_and_lock() {
    check(
        r#"
        const j=new Intl.NumberFormat('ja-JP',{style:'currency',currency:'jpy'});
        const p=new URLPattern({pathname:'/a/:id'});
        const lock=await navigator.locks.request('lock',async l=>l.name);
        return j.format(-1234.2)==='-￥1,234' && j.formatToParts(1)[0].type==='currency' &&
            p.exec('https://x/a/42').pathname.groups.id==='42' && !p.test('https://x/a/') &&
            lock==='lock' && !('serviceWorker' in navigator);
    "#,
    );
}

#[test]
fn compression_and_partial_reads() {
    check(
        r#"
        for(const format of ['gzip','deflate','deflate-raw']){
          const bytes=new Blob(['hello']).stream().pipeThrough(new CompressionStream(format))
            .pipeThrough(new DecompressionStream(format));
          if(await new Response(bytes).text()!=='hello')return false;
        }
        const source=new ReadableStream({type:'bytes',pull(c){
          const request=c.byobRequest;
          request.view[0]=77;request.respond(1);c.close();
        }});
        const input=new Uint8Array(8);
        const chunk=await source.getReader({mode:'byob'}).read(input);
        if(input.byteLength!==0 || chunk.value[0]!==77)return false;
        const stream=new ReadableStream({type:'bytes',start(c){c.enqueue(new Uint8Array([1,2,3]));c.close()}});
        const reader=stream.getReader({mode:'byob'});
        const a=await reader.read(new Uint8Array(2)), b=await reader.read(new Uint8Array(3));
        return a.value.length===2 && b.value.length===1 && b.value[0]===3 && (await reader.read(new Uint8Array(1))).done;
    "#,
    );
}

#[test]
fn ec_keys_roundtrip_usage_and_derivation() {
    check(
        r#"
        const s=crypto.subtle, bytes=new Uint8Array([1,2]), alg={name:'ECDSA',namedCurve:'P-256',hash:'SHA-256'};
        const pair=await s.generateKey(alg,false,['sign','verify']);
        const sig=await s.sign(alg,pair.privateKey,bytes);
        const pub=await s.importKey('raw',await s.exportKey('raw',pair.publicKey),alg,true,['verify']);
        if(sig.byteLength!==64 || !(await s.verify(alg,pub,sig,bytes)))return false;
        const jwk=await s.exportKey('jwk',pub);
        const verifying=await s.importKey('jwk',jwk,alg,false,['verify']);
        if(!(await s.verify(alg,verifying,sig,bytes)))return false;
        try{await s.exportKey('pkcs8',pair.privateKey);return false}catch(e){if(e.name!=='InvalidAccessError')return false}
        const ec={name:'ECDH',namedCurve:'P-256'};
        const a=await s.generateKey(ec,false,['deriveBits','deriveKey']),b=await s.generateKey(ec,false,['deriveBits']);
        const bits=async (a,b)=>new Uint8Array(await s.deriveBits({name:'ECDH',public:b.publicKey},a.privateKey,256)).join();
        const key=await s.deriveKey({name:'ECDH',public:b.publicKey},a.privateKey,{name:'AES-GCM',length:128},false,['encrypt']);
        return key.algorithm.length===128 && await bits(a,b)===await bits(b,a);
    "#,
    );
}

#[test]
fn rsa_operations_and_public_import() {
    check(
        r#"
        const s=crypto.subtle, data=new Uint8Array([9,8,7]);
        const alg={name:'RSA-OAEP',hash:'SHA-256',modulusLength:2048,publicExponent:new Uint8Array([1,0,1])};
        const pair=await s.generateKey(alg,true,['encrypt','decrypt']);
        const privateJwk=await s.exportKey('jwk',pair.privateKey);
        const imported=await s.importKey('jwk',privateJwk,alg,false,['decrypt']);
        const cipher=await s.encrypt(alg,pair.publicKey,data);
        if(new Uint8Array(await s.decrypt(alg,imported,cipher)).join()!=='9,8,7')return false;
        if(new Uint8Array(await s.decrypt(alg,pair.privateKey,cipher)).join()!=='9,8,7')return false;
        for(const name of ['RSA-PSS','RSASSA-PKCS1-v1_5']){
          const sign={name,hash:'SHA-256',saltLength:32};
          const priv=await s.importKey('pkcs8',await s.exportKey('pkcs8',pair.privateKey),sign,false,['sign']);
          const pub=await s.importKey('spki',await s.exportKey('spki',pair.publicKey),sign,true,['verify']);
          const signature=await s.sign(sign,priv,data);
          if(!(await s.verify(sign,pub,signature,data)) || await s.verify(sign,pub,signature,new Uint8Array(2)))return false;
        }
        return true;
    "#,
    );
}

fn request(listener: &TcpListener) -> (TcpStream, String) {
    let deadline = Instant::now() + Duration::from_secs(4);
    listener.set_nonblocking(true).unwrap();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(e) => panic!("waiting for test request: {e}"),
        }
    };
    listener.set_nonblocking(false).unwrap();
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut request).unwrap() > 0);
    }
    (stream, request)
}
fn network_check(script: &str, serve: impl FnOnce(TcpListener) + Send + 'static) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let worker = thread::spawn(move || {
        let (mut stream, _) = request(&listener);
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<!doctype html><body>").unwrap();
        drop(stream);
        serve(listener);
    });
    let mut page = Network::default()
        .load(url, &AtomicBool::new(false))
        .unwrap();
    page.scripts()
        .evaluate(&format!(
            "var result;(async()=>{{{script}}})().then(v=>result=v,e=>result=String(e))"
        ))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(7);
    while Instant::now() < deadline {
        page.scripts().poll_fetch();
        page.scripts().poll_timer();
        if page.scripts().evaluate("result").unwrap() != Value::Undefined {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    let result = page.scripts().evaluate("result").unwrap();
    assert_eq!(
        result,
        Value::Boolean(true),
        "{:?}",
        page.scripts().errors()
    );
    worker.join().unwrap();
}

#[test]
fn headers_before_eof_and_cancellation_interrupts_blocked_socket() {
    network_check(
        r#"
      for(const abort of [false,true]){
        const c=new AbortController();
        const r=await fetch('/slow',{signal:c.signal});
        const reader=r.body.getReader();
        reader.closed.catch(()=>{});
        if((await reader.read()).value[0]!==65)return false;
        if(abort){
          const next=reader.read();
          c.abort('stop');
          try{await next;return false}catch(e){if(e!=='stop')return false}
        }else await reader.cancel();
      }
      return true;
    "#,
        |listener| {
            for _ in 0..2 {
                let (mut stream, _) = request(&listener);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nA").unwrap();
                match stream.read(&mut [0]) {
                    Ok(0) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
                    other => panic!("socket still open {other:?}"),
                }
            }
        },
    );
}

#[test]
fn opaque_and_reconnecting_events() {
    network_check(
        r#"
      const res=await fetch('/opaque',{mode:'no-cors',headers:{'X-Private':'hidden'}});
      if(res.type!=='opaque'||res.status!==0||res.url||res.ok||res.body!==null||res.headers.has('x-secret')||await res.text()!=='')return false;
      const cache=await caches.open('opaque');
      await cache.put('/opaque',res);
      const hit=await cache.match('/opaque');
      if(hit.status!==0 || hit.type!=='opaque' || hit.body!==null)return false;
      return new Promise((resolve,reject)=>{
        const es=new EventSource('/events',{withCredentials:true});
        const seen=[];
        es.addEventListener('note',e=>seen.push(e.lastEventId+':'+e.data));
        es.onmessage=e=>{es.close();resolve(es.withCredentials && seen[0]==='7:a\nb' && e.data==='ok')};
      });
    "#,
        |listener| {
            let (mut stream, req) = request(&listener);
            assert!(!req.to_lowercase().contains("x-private"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nX-Secret: yes\r\nConnection: close\r\n\r\nsecret"
            )
            .unwrap();
            drop(stream);
            for i in 0..2 {
                let (mut stream, req) = request(&listener);
                if i == 1 {
                    assert!(req.to_lowercase().contains("last-event-id: 7"));
                }
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
                if i == 0 {
                    write!(
                        stream,
                        "retry: 10\r\nid: 7\nevent: note\ndata:a\rdata:b\n\n"
                    )
                    .unwrap();
                } else {
                    write!(stream, "data:ok\n\n").unwrap();
                }
            }
        },
    );
}

#[test]
fn current_entry_events_keep_the_source_entry_and_navigation_type() {
    network_check(
        r#"
        const start=navigation.currentEntry;
        const init=new NavigationCurrentEntryChangeEvent("test",{from:start,cancelable:true});
        if(!(init instanceof Event) || !init.cancelable || init.navigationType!==null || init.from!==start) return false;
        for(const bad of [{},{from:{}},{from:start,navigationType:'other'}]){
          try{new NavigationCurrentEntryChangeEvent("test",bad);return false}
          catch(e){if(!(e instanceof TypeError))return false}
        }
        const seen=[];
        navigation.addEventListener('currententrychange',e=>seen.push(e));
        navigation.updateCurrentEntry({state:7});
        if(navigation.currentEntry!==start || start.getState()!==7)return false;
        const pushed=await navigation.navigate('#one',{state:8}).committed;
        await navigation.navigate('#two',{history:'replace',state:9}).committed;
        return seen.length===3 && seen.every(e=>e instanceof NavigationCurrentEntryChangeEvent) &&
            seen[0].from===start && seen[0].navigationType===null &&
            seen[1].from===start && seen[1].navigationType==='push' &&
            seen[2].from===pushed && seen[2].navigationType==='replace' &&
            pushed.getState()===8 && navigation.currentEntry.getState()===9;
        "#,
        |_| {},
    );
}

#[test]
fn storage_scheduler_and_navigation() {
    network_check(
        r#"
      await cookieStore.set('a','b');
      if((await cookieStore.get('a')).value!=='b')return false;
      await cookieStore.delete('a');
      const cache=await caches.open('one');
      await cache.put('/k?a',new Response('hello',{headers:{'x-key':'yes'}}));
      const hit=await caches.match('/k',{ignoreSearch:true});
      if(hit.headers.get('x-key')!=='yes'||await hit.text()!=='hello')return false;
      await caches.delete('one');
      await scheduler.yield();
      const entry=await navigation.navigate('#frag',{state:42}).committed;
      return entry.url.endsWith('#frag') && entry.getState()===42 && await scheduler.postTask(()=>7)===7;
    "#,
        |_| {},
    );
}

#[test]
fn event_source_cross_origin_credentials_require_explicit_consent() {
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let script = r#"
      document.cookie='testcookie=ok; Path=/';
      const read=withCredentials=>new Promise(resolve=>{
        const es=new EventSource('http://OTHER/events',{withCredentials});
        es.onmessage=e=>{es.close();resolve(e.data)};
        es.onerror=()=>{es.close();resolve('denied')};
      });
      return await read(false)==='hello' && await read(true)==='denied' && await read(true)==='hello';
    "#
    .replace("OTHER", &other.local_addr().unwrap().to_string());
    network_check(&script, move |listener| {
        let origin = format!("http://{}", listener.local_addr().unwrap());
        for i in 0..3 {
            let (mut stream, req) = request(&other);
            let req = req.to_lowercase();
            assert!(req.contains(&format!("origin: {origin}")));
            assert_eq!(req.contains("testcookie=ok"), i != 0);
            let allow = if i == 2 { origin.as_str() } else { "*" };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: {allow}\r\n\
                 Access-Control-Allow-Credentials: true\r\nContent-Type: text/event-stream\r\n\
                 Connection: close\r\n\r\ndata:hello\n\n"
            )
            .unwrap();
        }
    });
}

/// The server withholds the next chunk until the page acknowledges the previous
/// one. A client that buffers until EOF cannot pass this test.
fn await_stream_ack(listener: &TcpListener) {
    let (mut socket, headers) = request(listener);
    assert!(headers.starts_with("GET /ack"));
    write!(
        socket,
        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

#[test]
fn xhr_exposes_split_utf8_and_bom_before_eof() {
    network_check(
        r#"
        return new Promise((resolve,reject)=>{
            const x = new XMLHttpRequest(), seen = [];
            x.open("POST", "/answer");
            x.overrideMimeType("text/plain;charset=windows-1252");
            x.onerror = () => reject("xhr error");
            x.onprogress = e => {
                if (!(e instanceof ProgressEvent) || !e.lengthComputable || e.total !== 10 ||
                    x.readyState !== 3 || x.response !== x.responseText) return reject("bad progress");
                seen.push(e.loaded + ":" + x.responseText);
                if (e.loaded === 1 || e.loaded === 7) fetch("/ack" + e.loaded);
            };
            x.onload = e => resolve(e.loaded === 10 && x.responseText === "概要\n" &&
                seen.includes("1:") && seen.includes("7:概") && !seen.join().includes("�"));
            x.send();
        });
        "#,
        |listener| {
            let (mut socket, headers) = request(&listener);
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("\r\ncontent-length: 0\r\n"));
            assert!(!headers.contains("transfer-encoding:"));
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: 10\r\nConnection: close\r\n\r\n").unwrap();
            let bytes = "\u{feff}概要\n".as_bytes();
            socket.write_all(&bytes[..1]).unwrap();
            await_stream_ack(&listener);
            socket.write_all(&bytes[1..7]).unwrap();
            await_stream_ack(&listener);
            socket.write_all(&bytes[7..]).unwrap();
        },
    );
}

#[test]
fn event_source_dispatches_before_eof_and_handles_split_crlf() {
    network_check(
        r#"
        return new Promise((resolve,reject)=>{
            const source = new EventSource("/sse");
            const seen = [];
            source.onerror = () => { source.close(); reject("sse error") };
            source.onmessage = e => {
                seen.push(e.data);
                if (seen.length === 1) fetch("/ack");
                else { source.close(); resolve(seen.join("|") === "概要|次\n行"); }
            };
        });
        "#,
        |listener| {
            let (mut socket, _) = request(&listener);
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n:data\r\ndata:概要\r\n\r").unwrap();
            await_stream_ack(&listener);
            write!(socket, "\ndata:次\r\ndata:行\r\n\r\n").unwrap();
        },
    );
}

#[test]
fn worker_receives_xhr_progress_and_sse_before_eof() {
    network_check(
        r#"
        return new Promise((resolve, reject) => {
            const worker = new Worker("/stream-worker.js");
            worker.onerror = e => { worker.terminate(); reject(e.message) };
            worker.onmessage = e => {
                if (e.data === "部分") fetch("/ack");
                else { worker.terminate(); fetch("/ack").then(() => resolve(e.data === "部分完了")); }
            };
        });
        "#,
        |listener| {
            let (mut socket, _) = request(&listener);
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nConnection: close\r\n\r\n").unwrap();
            socket
                .write_all(
                    br#"
                const x = new XMLHttpRequest();
                x.open("GET", "/chunks");
                x.addEventListener("progress", () => {
                    if (x.responseText.length === 2) postMessage(x.responseText);
                });
                x.onload = () => {
                    const s = new EventSource("/events");
                    s.onmessage = e => { s.close(); postMessage(x.responseText + e.data) };
                };
                x.send();
            "#,
                )
                .unwrap();
            drop(socket);
            let (mut socket, _) = request(&listener);
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n部分").unwrap();
            await_stream_ack(&listener);
            write!(socket, "完").unwrap();
            drop(socket);
            let (mut socket, _) = request(&listener);
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata:了\n\n").unwrap();
            await_stream_ack(&listener);
        },
    );
}

#[test]
fn fetch_decodes_chunked_ndjson_before_eof() {
    network_check(
        r#"
        const reply = await fetch("/answer", {method:"POST"});
        const reader = reply.body.pipeThrough(new TextDecoderStream()).getReader();
        let text = "", ack = false;
        while (true) {
            const {done, value} = await reader.read();
            if (done) break;
            text += value;
            if (!ack && text.endsWith("\n")) {
                ack = true;
                await fetch("/ack");
            }
        }
        return ack && text.trim().split("\n").map(line => JSON.parse(line).t).join("") === "回答";
        "#,
        |listener| {
            let (mut socket, headers) = request(&listener);
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("\r\ncontent-length: 0\r\n"));
            assert!(!headers.contains("transfer-encoding:"));
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
            let body = "{\"t\":\"回\"}\n{\"t\":\"答\"}\n";
            let (first, second) = body.as_bytes().split_at(body.find('\n').unwrap() + 1);
            // The first chunk ends inside the multibyte character.
            for (index, part) in [&first[..7], &first[7..], second].into_iter().enumerate() {
                write!(socket, "{:x}\r\n", part.len()).unwrap();
                socket.write_all(part).unwrap();
                write!(socket, "\r\n").unwrap();
                if index == 1 {
                    await_stream_ack(&listener);
                }
            }
            write!(socket, "0\r\n\r\n").unwrap();
        },
    );
}

#[test]
fn fetch_does_not_replay_cached_sse() {
    network_check(
        r#"
        const first = await (await fetch("/events")).text();
        const second = await (await fetch("/events")).text();
        return first === "data:1\n\n" && second === "data:2\n\n";
        "#,
        |listener| {
            for n in 1..=2 {
                let (mut socket, _) = request(&listener);
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: Text/Event-Stream; charset=utf-8\r\nCache-Control: max-age=3600\r\nConnection: close\r\n\r\ndata:{n}\n\n").unwrap();
            }
        },
    );
}

#[test]
fn abort_during_xhr_progress_does_not_complete_the_old_request() {
    network_check(
        r#"
        return new Promise((resolve, reject) => {
            const x = new XMLHttpRequest(), events = [];
            x.open("GET", "/old");
            x.onabort = () => events.push("abort");
            x.onerror = () => reject("xhr error");
            x.onprogress = () => {
                if (x.responseText !== "old") return;
                x.abort();
                x.open("GET", "/new");
                x.send();
            };
            x.onload = () => resolve(events.join() === "abort" && x.responseText === "new");
            x.send();
        });
        "#,
        |listener| {
            let (mut old, _) = request(&listener);
            write!(old, "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nold").unwrap();
            let (mut new, headers) = request(&listener);
            assert!(headers.starts_with("GET /new"));
            write!(new, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nnew").unwrap();
        },
    );
}

#[test]
fn streaming_capture_loads_scripts_inserted_by_progress_handlers_before_eof() {
    // Every byte needs an external script request to unlock the next byte.
    // Nine handshakes exceed the capture loop's five layout passes.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut page, _) = request(&listener);
        write!(
            page,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        page.write_all(
            br#"<!doctype html><style>
@keyframes reveal {from{opacity:0}to{opacity:1}}
.ready {animation:reveal 80ms both}
</style><body><section></section><script>
const answer = document.querySelector("section");
answer.addEventListener("animationend", () => document.body.style.background = "green");
const x = new XMLHttpRequest();
x.open("GET", "/data");
x.onprogress = () => {
    const n = x.responseText.length;
    const tag = document.createElement("script");
    if (n % 3 === 0) tag.src = "/step" + n;
    document.body.appendChild(tag);
    if (n % 3 === 1) tag.src = "/step" + n;
    if (n % 3 === 2) tag.setAttribute("src", "/step" + n);
};
x.onload = () => { if (x.responseText === "123456789") answer.className = "ready"; };
x.send();
</script>"#,
        )
        .unwrap();
        drop(page);
        let (mut data, headers) = request(&listener);
        assert!(headers.starts_with("GET /data "));
        write!(data, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 9\r\nConnection: close\r\n\r\n").unwrap();
        for n in 1..=9 {
            write!(data, "{n}").unwrap();
            let (mut script, headers) = request(&listener);
            assert!(headers.starts_with(&format!("GET /step{n} ")));
            write!(script, "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nConnection: close\r\n\r\nvoid 0;").unwrap();
        }
    });
    let profile = tempfile::tempdir().unwrap();
    let capture = profile.path().join("stream.png");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_hayate"))
        .env("XDG_DATA_HOME", profile.path())
        .env("LOCALAPPDATA", profile.path())
        .args(["--render-url", &url])
        .arg(&capture)
        .args(["120", "80"])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(output.status.success(), "{output:?}");
    let image = image::open(capture).unwrap().to_rgb8();
    assert_eq!(image.get_pixel(50, 40).0, [0, 128, 0]);
}
