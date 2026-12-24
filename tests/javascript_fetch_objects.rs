use hayate::js::{Limits, Realm, Value};

fn check(source: &str) -> Value {
    Realm::new(Limits::default()).evaluate(source).unwrap()
}

#[test]
fn headers_constructor_and_mutation_follow_the_fetch_standard() {
    assert_eq!(
        check(
            r#"
        const headers = new Headers({'Content-Type': 'text/plain', 'X-Test': 'a'});
        const initial = headers instanceof Headers &&
            Object.prototype.toString.call(headers) === '[object Headers]' &&
            headers.get('content-type') === 'text/plain' && headers.has('x-test');
        headers.append('x-test', 'b');
        const appended = headers.get('x-test') === 'a, b';
        headers.set('x-test', 'c');
        const replaced = headers.get('x-test') === 'c';
        headers.delete('x-test');
        const deleted = !headers.has('x-test') && headers.get('missing') === null;
        const pair = new Headers([['a', '1'], ['b', '2']]);
        const ordered = Array.from(pair.keys()).join(',') === 'a,b' &&
            Array.from(pair.values()).join(',') === '1,2' &&
            JSON.stringify(Array.from(pair.entries())) === '[["a","1"],["b","2"]]';
        const visited = [];
        pair.forEach((value, name) => visited.push(name + '=' + value));
        const copy = new Headers(pair);
        let rejected = false;
        try { new Headers({'x': 'a\r\nb'}); } catch (error) { rejected = error.name === 'TypeError'; }
        initial && appended && replaced && deleted && ordered &&
            visited.join('&') === 'a=1&b=2' && copy !== pair && copy.get('a') === '1' &&
            JSON.stringify(copy.getSetCookie()) === '[]' &&
            rejected && typeof Headers === 'function' && Headers.length === 0
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn file_extends_blob_with_name_and_last_modified() {
    let mut page = hayate::js::ScriptPage::parse("<body></body>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const file = new File(['hello ', 'world'], 'note.txt',
            {type: 'text/plain', lastModified: 1700000000000});
        const blank = new File([], 'x');
        file instanceof File && file instanceof Blob &&
            file.name === 'note.txt' && file.size === 11 && file.type === 'text/plain' &&
            file.lastModified === 1700000000000 &&
            Object.prototype.toString.call(file) === '[object File]' &&
            Object.prototype.toString.call(new Blob([])) === '[object Blob]' &&
            blank.size === 0 && blank.lastModified > 0 && blank.name === 'x'
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
#[test]
fn file_preserves_line_endings_unless_native_is_requested() {
    let mut page = hayate::js::ScriptPage::parse("<body></body>", Limits::default());
    let native_size = if cfg!(windows) { 9 } else { 6 };
    let result = page
        .evaluate(&format!(
            r#"
        const text = "a\r\nb\rc\n";
        let reads = 0;
        const options = {{get endings() {{ reads++; return "native"; }}}};
        new File([text], "note.txt").size === 7 &&
            new File([text], "note.txt", {{}}).size === 7 &&
            new File([text], "note.txt", {{endings: "transparent"}}).size === 7 &&
            new File([text], "note.txt", options).size === {native_size} &&
            new File([new Uint8Array([13, 10])], "data.bin", options).size === 2 &&
            reads === 2
        "#,
        ))
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn response_constructor_exposes_status_headers_and_body() {
    assert_eq!(
        check(
            r#"
        const response = new Response('hello',
            {status: 201, statusText: 'Created', headers: {'X-Test': '1'}});
        const initial = response instanceof Response &&
            Object.prototype.toString.call(response) === '[object Response]' &&
            response.status === 201 && response.statusText === 'Created' &&
            response.ok === true && response.headers.get('x-test') === '1' &&
            response.bodyUsed === false && response.type === 'default' &&
            response.redirected === false && response.url === '';
        const blank = new Response(null);
        const errors = [];
        for (const use of [
            () => new Response('x', {status: 199}),
            () => new Response('x', {status: 204}),
        ]) {
            try { use(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        initial && blank.status === 200 && !blank.ok === false &&
            errors.join(',') === 'RangeError,TypeError'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn request_constructor_copies_options_and_input() {
    assert_eq!(
        check(
            r#"
        const request = new Request('/api/x',
            {method: 'POST', headers: {'X-A': '1'}, credentials: 'include'});
        const copy = new Request(request);
        let rejected = false;
        try { new Request('/x', {body: 'y'}); } catch (error) { rejected = error.name === 'TypeError'; }
        request instanceof Request && !(request instanceof Response) &&
            Object.prototype.toString.call(request) === '[object Request]' &&
            request.url === '/api/x' && request.method === 'POST' &&
            request.headers.get('x-a') === '1' && request.body === null &&
            request.bodyUsed === false && request.credentials === 'include' &&
            request.mode === 'cors' && request.cache === 'default' &&
            request.redirect === 'follow' && request.keepalive === false &&
            copy !== request && copy.url === '/api/x' && copy.method === 'POST' &&
            rejected && new Request('/x').method === 'GET' && Request.length === 1
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn request_bodies_and_cancellation_follow_the_source() {
    assert_eq!(
        hayate::js::ScriptPage::parse("<!doctype html>", Limits::default())
            .evaluate(
                r#"
        const control = new AbortController();
        const first = new Request('/send', {method:'post', body:'example', signal:control.signal});
        const second = new Request(first, {credentials:'omit'});
        const before = first.bodyUsed && !second.bodyUsed && second.signal !== first.signal &&
            second.signal instanceof AbortSignal && !second.signal.aborted;
        control.abort('stop');
        const read = second.text();
        before && second.signal.reason === 'stop' && second.bodyUsed && read instanceof Promise &&
            second.headers.get('content-type') === 'text/plain;charset=UTF-8' &&
            new Request('/x').signal instanceof AbortSignal
        "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn cloning_buffered_fetch_objects_keeps_readers_and_headers_independent() {
    assert_eq!(
        check(
            r#"
        const r = new Response('body', {status:201,headers:{'x-a':'a'}});
        const c = r.clone();
        c.headers.set('x-a','b');
        const reader = c.body.getReader();
        let locked = false, consumed = false;
        try { c.clone(); } catch (e) { locked = e.name === 'TypeError'; }
        reader.cancel();
        r.text();
        try { r.clone(); } catch (e) { consumed = e.name === 'TypeError'; }
        const q = new Request('/a',{method:'POST',body:'payload'});
        const other = q.clone();
        other.bytes();
        locked && consumed && r.bodyUsed && c.status === 201 && c.headers.get('x-a') === 'b' &&
            r.headers.get('x-a') === 'a' && !q.bodyUsed && other.bodyUsed && other.method === 'POST'
        "#
        ),
        Value::Boolean(true)
    );
}

fn body_log(source: &str) -> Vec<String> {
    let mut page = hayate::js::ScriptPage::parse("<!doctype html><body>", Limits::default());
    page.evaluate(source).unwrap();
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    page.take_output()
}

#[test]
fn response_from_a_stream_reads_byte_ranges_and_respects_locking() {
    assert_eq!(
        body_log(
            r#"
        let send;
        const source = new ReadableStream({start(c){ send = c }});
        const response = new Response(source);
        const reading = response.text();
        console.log(response.body === source, source.locked, response.bodyUsed);
        try { new Response(source) } catch (e) { console.log(e.name) }
        const bytes = new Uint8Array([9,239,187,191,227,129,130,9]);
        send.enqueue(bytes.subarray(1,5));
        Promise.resolve().then(() => {
            send.enqueue(bytes.subarray(5,7));
            send.close();
        });
        Promise.all([reading, response.bytes().catch(error => error.name)])
            .then(result => console.log(result.join(',')));
    "#
        ),
        ["true true true", "TypeError", "あ,TypeError"]
    );
}

#[test]
fn response_clone_splits_stream_with_independent_chunks() {
    assert_eq!(
        body_log(
            r#"
        const original = new ReadableStream({
            start(c) { c.enqueue(new Uint8Array([65,66])); c.close() }
        });
        const response = new Response(original);
        const copy = response.clone();
        console.log(response.body !== original, response.body !== copy.body, original.locked);
        const a = response.body.getReader(), b = copy.body.getReader();
        Promise.all([a.read(), b.read()]).then(([x,y]) => {
            x.value[0] = 1;
            console.log(x.value.join(','), y.value.join(','), response.bodyUsed, copy.bodyUsed);
        });
    "#
        ),
        ["true true true", "1,66 65,66 true true"]
    );
}

#[test]
fn response_rejects_invalid_chunks_and_propagates_source_errors() {
    assert_eq!(
        body_log(
            r#"
        const reason = new Error('network stopped');
        const invalid = new ReadableStream({start(c){ c.enqueue('bad'); c.close() }});
        const broken = new ReadableStream({pull(c){ c.error(reason) }});
        const disturbed = new ReadableStream({start(c){ c.enqueue(0); c.close() }});
        const reader = disturbed.getReader();
        reader.read(); reader.releaseLock();
        try { new Response(disturbed) } catch(e) { console.log(e.name) }
        Promise.all([new Response(invalid).blob().catch(e => e.name),
                     new Response(broken).arrayBuffer().catch(e => e === reason)])
            .then(values => console.log(values.join(',')));
    "#
        ),
        ["TypeError", "TypeError,true"]
    );
}

#[test]
fn response_body_formats_round_trip_text_blobs_and_forms() {
    assert_eq!(
        body_log(
            r#"
        const data = new FormData();
        data.append('msg', 'あ');
        data.append('msg', 'b');
        data.append('a;b', new Blob(['abc'], {type:'text/plain'}), 'name.txt');
        const params = new URLSearchParams('a=1&a=2&b=x+y');
        const response = new Response(params);
        console.log(response.headers.get('content-type'));
        const text = new Response(42, {headers:{'Content-Type':'TEXT/PLAIN'}});
        Promise.all([response.formData(), text.blob(), new Response(data).formData(),
                     new Response(new Blob(['ok'], {type:'text/css'})).blob()])
            .then(([form, blob, multi, css]) => {
                const file = multi.get('a;b');
                console.log(form.getAll('a').join(','), form.get('b'), blob.size, blob.type);
                console.log(multi.getAll('msg').join(','), file.name, file.size, file.type, css.type);
                return blob.text();
            }).then(value => console.log(value));
    "#
        ),
        [
            "application/x-www-form-urlencoded;charset=UTF-8",
            "1,2 x y 2 text/plain",
            "あ,b name.txt 3 text/plain text/css",
            "42"
        ]
    );
}

#[test]
fn static_responses_validate_status_and_apply_the_proper_headers_guard() {
    assert_eq!(
        body_log(
            r#"
        const json = Response.json({key:9}, {status:201, headers:{'Set-Cookie':'blocked'}});
        console.log(json.status, json.headers.get('content-type'), json.headers.has('set-cookie'));
        const error = Response.error(), redirect = Response.redirect("https://example.org", 307);
        console.log(error.status, error.type, error.ok, redirect.status, redirect.headers.get('location'));
        const errors = [];
        for (const action of [
           () => error.clone().headers.set('x', 'y'),
           () => redirect.headers.delete('Location'),
           () => Response.json(undefined),
           () => Response.redirect('https://example.org', 300),
           () => new Response(null, {statusText:'a\nb'}),
           () => new Headers([['one','two','three']]),
        ]) try { action(); } catch(e) { errors.push(e.name) }
        console.log(errors.join(','));
        json.json().then(v => console.log(v.key));
    "#
        ),
        [
            "201 application/json false",
            "0 error false 307 https://example.org/",
            "TypeError,TypeError,TypeError,RangeError,TypeError,TypeError",
            "9"
        ]
    );
}

#[test]
fn headers_iterate_cookie_lines_and_apply_request_guards() {
    assert_eq!(
        check(
            r#"
        const h = new Headers([['Set-Cookie','a=1'],['SET-cookie','b=2'],['X-Test','é']]);
        const calls = [];
        h.forEach((value,key) => calls.push(key+'='+value));
        const r = new Request('https://example.org/', {mode:'no-cors',
            headers:{'X-Extra':'x', 'Content-Type':'text/plain', 'Accept':'a'.repeat(127)}});
        r.headers.append('Accept','b');
        r.headers.set('Content-Type','application/json');
        r.headers.set('Accept-Language','en@gb');
        const clone = r.clone();
        clone.headers.set('X-Extra','y');
        calls.join('|')==='set-cookie=a=1|set-cookie=b=2|x-test=é' &&
            Array.from(h.values()).join('|')==='a=1|b=2|é' &&
            r.headers.get('accept').length===127 && r.headers.get('content-type')==='text/plain' &&
            !r.headers.has('accept-language') && !r.headers.has('x-extra') && !clone.headers.has('x-extra')
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn form_data_retains_file_identity_and_iterates_live_entries() {
    let mut page = hayate::js::ScriptPage::parse("<!doctype html><body>", Limits::default());
    assert_eq!(
        page.evaluate(
            r#"
        const f = new File(['x'], 'a', {lastModified: 42}), fd = new FormData();
        fd.append('a', f);
        fd.append('b', 'skip');
        fd.append('c', f, 'renamed');
        const iter = fd.entries(), first = iter.next().value;
        fd.delete('b');
        const second = iter.next().value;
        const seen = [];
        fd.forEach(function(value,key) {
            this.push(key);
            if (key === 'a') fd.append('d','last');
        },seen);
        first[1] === f && fd.get('a') === f && second[0]==='c' &&
            second[1] !== f && second[1] === fd.getAll('c')[0] &&
            second[1].name==='renamed' && second[1].lastModified===42 && seen.join()==='a,c,d'
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn web_pair_iterators_keep_array_iterator_descriptors_intact() {
    assert_eq!(
        check(
            r#"
        const descriptor = it => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(it), 'next');
        const next = descriptor(new Headers().keys());
        next.writable && next.enumerable && next.configurable &&
            !descriptor([].keys()).enumerable
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn encode_into_preserves_every_unused_byte_at_utf8_boundaries() {
    // Compare the entire decoded destination at once, including its sentinel suffix.
    for start in (0..70).step_by(5) {
        let source = r#"
            const encoder = new TextEncoder(), decoder = new TextDecoder();
            for (const middle of ['ä', '€']) {
                for (let prefix = START; prefix < START + 5; ++prefix) {
                    const input = 'a'.repeat(prefix) + middle + 'b'.repeat(40);
                    for (let length = 0; length <= 3 * input.length; ++length) {
                        const bytes = new Uint8Array(length).fill(113);
                        const {read, written} = encoder.encodeInto(input, bytes);
                        const expected = input.slice(0, read) + 'q'.repeat(length - written);
                        if (decoder.decode(bytes) !== expected)
                            throw Error([middle, prefix, length, read, written].join(','));
                    }
                }
            }
            true
        "#
        .replace("START", &start.to_string());
        let mut realm = Realm::new(Limits {
            steps: 10_000_000,
            allocations: 500_000,
            ..Limits::default()
        });
        assert_eq!(realm.evaluate(&source).unwrap(), Value::Boolean(true));
    }
}
