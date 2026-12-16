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
