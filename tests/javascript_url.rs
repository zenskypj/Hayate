use hayate::js::{Realm, Value};

#[test]
fn url_and_search_params_stay_live_across_mutations() {
    let result = Realm::default()
        .evaluate(
            r#"
        const u = new URL('../dir?q=a%20b&a=2&a=3#start', 'https://例え.テスト:443/some/index');
        const params = u.searchParams;
        const order = [];
        params.forEach((value, key, source) => {
            if (source !== params) throw Error('wrong receiver');
            order.push(key + ':' + value);
        });
        const parsed = new URLSearchParams([['key','a b'], ['key','x']]);
        parsed.delete('key', 'x');
        params.sort();
        params.set('a', 'modified');
        params.append('punctuation', '@++ ~');
        const oldHref = u.href;
        const iterator = params.entries();
        const first = iterator.next();
        params.append('later', 'yes');
        const remaining = [...iterator];
        const secondPass = [];
        for (const entry of params) secondPass.push(entry[0]);
        u.search = '?valid%20name=%E7%8C%AB';
        u.hash = '#猫';
        const secondHref = u.toJSON();
        u.href = 'http://host.test/?x=1';
        u.port = 8080;
        u.username = 'a b';
        u.pathname = '/new name';
        params.delete('x');
        const record = new URLSearchParams({b: 'x', a: 'y'});
        u.protocol === 'http:' && u.hostname === 'host.test' && u.port === '8080' &&
        u.origin === 'http://host.test:8080' && u.host === 'host.test:8080' &&
        u.href === 'http://a%20b@host.test:8080/new%20name' &&
        params === u.searchParams && params.size === 0 &&
        oldHref === 'https://xn--r8jz45g.xn--zckzah/dir?a=modified&q=a+b&punctuation=%40%2B%2B+%7E#start' &&
        secondHref.endsWith('?valid%20name=%E7%8C%AB#%E7%8C%AB') &&
        !first.done && first.value.join(':') === 'a:modified' &&
        remaining.length === 3 && remaining[2][0] === 'later' &&
        secondPass.join(',') === 'a,q,punctuation,later' &&
        order.join(',') === 'q:a b,a:2,a:3' && parsed.has('key', 'a b') &&
        parsed.getAll('key').length === 1 && parsed.toString() === 'key=a+b' &&
        record.toString() === 'b=x&a=y' &&
        URL.canParse('/absolute-path', 'https://example.test/') && !URL.canParse('/relative') &&
        URL.parse('http://?') === null && URL.parse('https://example.test').pathname === '/' &&
        u instanceof URL && params instanceof URLSearchParams
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
#[test]
fn uri_functions_preserve_reserved_escapes_and_reject_invalid_encoding() {
    let mut realm = hayate::js::Realm::default();
    let result = realm
        .evaluate(
            r#"
        let rejected = 0;
        for (const value of ['%', '%F0%9F', '%ED%A0%80', '%C0%AF', '%00%FF']) {
            try { decodeURIComponent(value); } catch (error) {
                if (error instanceof URIError) rejected++;
            }
        }
        try { encodeURI('\uD800'); } catch (error) {
            if (error instanceof URIError) rejected++;
        }
        rejected === 6 &&
            encodeURI('https://example.test/?q=空#🙂') ===
                'https://example.test/?q=%E7%A9%BA#%F0%9F%99%82' &&
            encodeURIComponent('a+b &') === 'a%2Bb%20%26' &&
            decodeURI('%2f%3F%23%20') === '%2f%3F%23 ' &&
            decodeURIComponent('%2F%F0%9F%99%82+a') === '/🙂+a'
    "#,
        )
        .unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
}

#[test]
fn opaque_url_preserves_the_escaped_trailing_space_when_query_is_removed() {
    assert_eq!(
        Realm::default()
            .evaluate(
                r#"
        const u = new URL('custom:path  ?a=1');
        u.searchParams.delete('a');
        const original = u.href;
        u.href='another:value #fragment';
        original==='custom:path %20' && u.pathname==='value%20'
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn search_params_consumes_iterators_before_record_members() {
    assert_eq!(
        Realm::default()
            .evaluate(
                r#"
        let reads = 0;
        const source = {
            ignored: 123,
            get [Symbol.iterator]() {
                reads++;
                return () => [['a','b'], ['a','c']][Symbol.iterator]();
            }
        };
        const result = new URLSearchParams(source);
        reads === 1 && result.toString() === 'a=b&a=c'
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}
