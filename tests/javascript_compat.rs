//! Cross-cutting ECMAScript regression tests for the browser and shell engine.
use hayate::js::{Realm, Value};

fn check(source: &str) {
    let mut realm = Realm::default();
    assert_eq!(realm.evaluate(source).unwrap(), Value::Boolean(true));
}

#[test]
fn legacy_script_wrappers_are_line_comments_only_in_the_script_grammar() {
    check(
        r#"
        <!--
        var count = 2;
        count++;<!-- old browser fallback
        if (count-->0) count++;
        /* markup */ --> end of script
        count === 3 && '<!--' === '<' + '!--'
    "#,
    );
    check("/*note*/ --> markup\n'use strict'; let ok=true;/*a\nb*/ --> close\nok");
    check("let n=1\u{2028}--> skip\u{2029}n === 1");
    for text in [
        "<!-- html\ntrue",
        "/* note */ --> hidden\ntrue",
        "let n=0;\n--> html",
    ] {
        assert!(hayate::js::check_script(text).is_ok(), "{text}");
        assert!(hayate::js::check_module(text).is_err(), "{text}");
    }
    assert!(hayate::js::check_module("let n=3; n-->0;").is_ok());
}

#[test]
fn annex_b_html_formatters_observe_conversion_order_and_preserve_utf16() {
    check(
        r#"
        let calls = [];
        const receiver = { toString() { calls.push('this'); return '<\ud800&'; } };
        const attr = { toString() { calls.push('attr'); return '"\udc00"&'; } };
        const result = String.prototype.link.call(receiver, attr);
        const formats = { big:'big', blink:'blink', bold:'b', fixed:'tt', italics:'i',
            small:'small', strike:'strike', sub:'sub', sup:'sup' };
        result === '<a href="&quot;\udc00&quot;&"><\ud800&</a>' &&
        'x'.anchor() === '<a name="undefined">x</a>' &&
        'y'.fontcolor('red') === '<font color="red">y</font>' &&
        'z'.fontsize(2) === '<font size="2">z</font>' &&
        Object.keys(formats).every(key => {
            const tag = formats[key];
            return 'a'[key](attr) === '<'+tag+'>a</'+tag+'>' &&
                String.prototype[key].length === 0 &&
                !Object.getOwnPropertyDescriptor(String.prototype[key], 'name').writable;
        }) && calls.join() === 'this,attr'
    "#,
    );
}

#[test]
fn string_search_and_code_units_handle_symbols_and_infinite_indices() {
    check(
        r#"
        let caught = 0;
        for (const method of ['includes', 'startsWith', 'endsWith']) {
            try { 'aba'[method](/a/); } catch (e) { if (e instanceof TypeError) caught++; }
        }
        const needle = /a/;
        needle[Symbol.match] = false;
        caught === 3 && '/a/'.includes(needle) &&
        '\ud800'.codePointAt(0) === 0xd800 && '😀'.codePointAt(1) === 0xde00 &&
        'x'.codePointAt(Infinity) === undefined && 'x'.codePointAt(-Infinity) === undefined &&
        'x'.repeat(NaN) === '' && 'x'.repeat(-0.5) === ''
    "#,
    );
}

#[test]
fn error_options_and_aggregate_iteration_have_observable_order() {
    check(
        r#"
        let log = '';
        const options = Object.create({get cause() { log += 'c'; return 42; }});
        const values = { [Symbol.iterator]() { log += 'i'; return [1,2].values(); } };
        const error = new AggregateError(values, {toString(){ log += 'm'; return '\ud800'; }}, options);
        const suppressed = SuppressedError(3, 4, undefined, options);
        log === 'mci' && error.cause === 42 && error.message === '\ud800' &&
        error.errors.join() === '1,2' && Object.keys(error).length === 0 &&
        !Object.hasOwn(error, 'name') && !Object.hasOwn(new Error(), 'message') &&
        Error.isError(error) && Error.isError(new TypeError()) &&
        !Error.isError(Object.create(Error.prototype)) && !Error.isError(new Proxy(error, {})) &&
        suppressed.error === 3 && suppressed.suppressed === 4 && !('cause' in suppressed)
    "#,
    );
}

#[test]
fn promise_capabilities_use_the_receiver_constructor() {
    check(
        r#"
        let called = 0;
        function Custom(executor) {
            called += executor.length;
            executor(() => 123, () => 456);
        }
        const pair = Promise.withResolvers.call(Custom);
        pair.promise instanceof Custom && pair.resolve() === 123 && pair.reject() === 456 &&
        called === 2 && Promise.prototype[Symbol.toStringTag] === 'Promise'
    "#,
    );
}

#[test]
fn disposable_stack_captures_once_moves_and_preserves_nested_errors() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        let calls = [], first = {}, second = {};
        class Stack extends DisposableStack {}
        let stack = new Stack();
        stack.defer(() => { calls.push(1); throw first; });
        stack.adopt(2, v => { calls.push(v); throw second; });
        const resource = { n:3, get [Symbol.dispose]() {
            calls.push(0);
            return function() { calls.push(this.n); moved.dispose(); };
        }};
        stack.use(resource);
        let moved = stack.move();
    "#,
        )
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate(
                r#"
        let suppressed, closed;
        try { moved[Symbol.dispose](); } catch (error) { suppressed = error; }
        try { stack.use(null); } catch (error) { closed = error instanceof ReferenceError; }
        stack.disposed && moved.disposed && closed && !(moved instanceof Stack) &&
        suppressed instanceof SuppressedError && suppressed.error === first &&
        suppressed.suppressed === second && calls.join() === '0,3,2,1'
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn async_stack_awaits_in_order_ignores_sync_return_and_keeps_callbacks_alive() {
    let mut realm = Realm::default();
    realm.evaluate(r#"
        let log = [], result, unblock;
        const stack = new AsyncDisposableStack();
        stack.use({ [Symbol.dispose]() { log.push('sync'); return {then() { log.push('wrong'); }}; } });
        stack.adopt('two', async v => { log.push(v); throw 2; });
        stack.defer(() => new Promise((resolve, reject) => { unblock = reject; }));
        stack.disposeAsync().catch(e => { result = e; });
        stack.disposeAsync().then(() => log.push('already'));
    "#).unwrap();
    realm.collect_garbage();
    realm.evaluate("unblock(1);").unwrap();
    assert_eq!(
        realm
            .evaluate(
                r#"
        log.join() === 'already,two,sync' && result instanceof SuppressedError &&
        result.error === 2 && result.suppressed === 1 && stack.disposed
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn array_species_spreading_and_proxy_operations_are_observable() {
    check(
        r#"
        let log = [];
        class List extends Array { static get [Symbol.species]() { return Container; } }
        function Container(n) { this.n = n; }
        const source = List.of(1, 2);
        const input = new Proxy({length: 3, 1: 'b', [Symbol.isConcatSpreadable]: true}, {
            has(t, k) { log.push(k); return k in t; }
        });
        const result = source.concat(input);
        const flat = source.flatMap(x => [x, x]);
        const filtered = source.filter(x => x > 1);
        const sliced = source.slice(1);
        const mapped = source.map(x => x * 2);
        const removed = source.splice(1);
        const revoked = Proxy.revocable([], {});
        revoked.revoke();
        let throws = false;
        try { Array.isArray(revoked.proxy); } catch (e) { throws = e instanceof TypeError; }
        throws && log.join() === '0,1,2' && Array.isArray(source) &&
        [result, flat, filtered, sliced, mapped, removed].every(x => x instanceof Container) &&
        result.length === 5 && !(2 in result) && result[3] === 'b' &&
        flat[3] === 2 && mapped.n === 2 && mapped[1] === 4 && filtered[0] === 2 &&
        sliced.length === 1 && removed[0] === 2 && removed.length === 1
    "#,
    );
}

#[test]
fn unscopables_and_spread_opt_out_are_honoured() {
    check(
        r#"
        let values = 'outer', result, a = [1,2];
        a[Symbol.isConcatSpreadable] = false;
        with (a) { result = values; }
        let b = [].concat(a);
        result === 'outer' && b[0] === a && b.length === 1 &&
        Object.getPrototypeOf(Array.prototype[Symbol.unscopables]) === null
    "#,
    );
}

#[test]
fn error_stack_is_captured_at_creation_and_can_be_shadowed() {
    check(
        r#"
        function example() { return new Error('boom'); }
        const e = example(), trace = e.stack;
        const original = !Object.hasOwn(e, 'stack') && trace.includes('example') && trace.includes('boom');
        e.stack = 'replacement';
        const changed = e.stack === 'replacement' && Object.hasOwn(e, 'stack');
        delete e.stack;
        original && changed && e.stack === trace && Object.create(e).stack === undefined
    "#,
    );
}

#[test]
fn keyed_promise_combinators_preserve_symbol_keys_and_getter_order() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        const sym = Symbol('entry');
        let resolve, values, states;
        const input = Object.create({inherited:1});
        input.later = new Promise(f => resolve = f);
        input.early = 2;
        Object.defineProperty(input, 'absent', {get(){throw 'read';}});
        input[sym] = 3;
        Promise.allKeyed(input).then(x => values = x);
        Promise.allSettledKeyed({bad:Promise.reject(42)}).then(x => states = x);
        resolve(1);
    "#,
        )
        .unwrap();
    assert_eq!(
        realm
            .evaluate(
                r#"
        Object.getPrototypeOf(values) === null && Object.keys(values).join() === 'later,early' &&
        values.later === 1 && values[sym] === 3 && states.bad.status === 'rejected' &&
        states.bad.reason === 42
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn iterator_zip_preserves_order_padding_and_closes_in_reverse() {
    check(
        r#"
      const calls = [];
      function source(key, size) {
        let n = 0;
        return { next() { calls.push(key); return n++ < size ? { value: n } : { done: true } },
            return() { calls.push('close '+key); return {} } };
      }
      const zip = Iterator.zip([source('a', 1),source('b', 2),source('c', 2)]);
      if (calls.length || zip.next().value.join() !== '1,1,1' || !zip.next().done || !zip.next().done) throw 'next';
      if (calls.join() !== 'a,b,c,a,close c,close b') throw 'close';
      let strict = false;
      try { Iterator.zip([[],[2]], {mode:'strict'}).next() } catch(e) { strict = e instanceof TypeError }
      const key = Symbol('key');
      const data = Iterator.zipKeyed({x:[1,2], ignored:undefined, [key]:[5]}, {mode:'longest', padding:{[key]:7}}).toArray();
      strict && data.length === 2 && data[1].x === 2 && data[0][key] === 5 && data[1][key] === 7 &&
        Object.getPrototypeOf(data[0]) === null && !('ignored' in data[0]) &&
        JSON.stringify(Iterator.zip([[1], [2, 3]], {mode:'longest',padding:[9]}).toArray()) === '[[1,2],[9,3]]'
    "#,
    );
}

#[test]
fn iterator_helper_reentrance_abrupt_completion_and_gc() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        const z = Iterator.zipKeyed({x: [1], y: [2,3]}, {mode:'longest', padding:{x:{a:5}}});
        const first = z.next().value;
    "#,
        )
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate(
                r#"
        const second = z.next().value;
        let n = 0, threw = false;
        const iterator = Iterator.from({next(){ return {value:1} }, return(){ n++; return {} }});
        const lazy = iterator.map(() => lazy.next());
        try { lazy.next(); } catch(e) { threw = e instanceof TypeError }
        threw && n === 1 && lazy.next().done && second.x.a === 5 && second.y === 3 && z.next().done
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn functions_retain_exact_source_and_exclude_trailing_trivia() {
    check(
        r#"
        function /*here*/ f ( a ) { return a; }
        const g = async function* g( ) { yield 1; };
        const arrow = (x = 2)  => /x+/gi /* not part of the expression */;
        const object = { get ['abc']() { return 1 }, *method() { yield 2 } };
        class A { static async x () { } }
        const get = Object.getOwnPropertyDescriptor(object, "abc").get;
        const dynamic = new Function("x", "return x");
        f.toString() === 'function /*here*/ f ( a ) { return a; }' &&
        g.toString() === 'async function* g( ) { yield 1; }' &&
        String(arrow) === '(x = 2)  => /x+/gi' &&
        String(get) === "get ['abc']() { return 1 }" &&
        String(object.method) === '*method() { yield 2 }' &&
        String(A.x) === 'async x () { }' &&
        String(dynamic) === 'function anonymous(x\n) {\nreturn x\n}' &&
        String(new Proxy(f, {})).includes('[native code]')
    "#,
    );
}

#[test]
fn legacy_numeric_and_string_literals_obey_enclosing_strictness() {
    check(
        r#"
    const bad = text => { try { Function(text); } catch(e) { return e instanceof SyntaxError; } return false; };
    077 === 63 && 08 === 8 && 009.5 === 9.5 && 08e2 === 800 && 010.toString() === '8' &&
    '\141\377\400\8\9' === 'a\xff 089' && '\08' === '\x008' &&
    bad("'use strict'; 017;") && bad("'use strict'; '\\9'") &&
    bad("'\\7'; 'use strict';") && bad("00n") && bad("01_2") && bad("0_2") &&
    bad("`\\7`") && (s=>s[0])`\7` === undefined
    "#,
    );
}
