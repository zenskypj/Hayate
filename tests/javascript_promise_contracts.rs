//! ECMA-262 Promise combinators and Promise.prototype.finally:
//! https://tc39.es/ecma262/2026/multipage/control-abstraction-objects.html
use hayate::js::{ErrorKind, Limits, Realm, Value};

fn check_after_jobs(setup: &str, check: &str) {
    let mut realm = Realm::default();
    realm.evaluate(setup).unwrap();
    assert_eq!(realm.evaluate(check).unwrap(), Value::Boolean(true));
}

#[test]
fn promise_combinators_close_iterators_when_constructor_resolve_throws() {
    check_after_jobs(
        r#"
        var closed = 0, results = [];
        const original = {}, secondary = {};
        Promise.resolve = function() { throw original; };
        for (const method of ['all', 'allSettled', 'any', 'race']) {
            const iterable = { [Symbol.iterator]() { return {
                next() { return { value: 1, done: false }; },
                return() { closed++; throw secondary; }
            }; }};
            Promise[method](iterable).catch(error => results.push(error === original));
        }
    "#,
        "closed === 4 && results.length === 4 && results.every(Boolean)",
    );
}

#[test]
fn promise_combinators_close_iterators_when_then_getter_or_call_throws() {
    check_after_jobs(
        r#"
        var closed = 0, results = [];
        const original = {};
        for (const failInGetter of [true, false]) {
            Promise.resolve = function() { return {
                get then() {
                    if (failInGetter) throw original;
                    return function() { throw original; };
                }
            }; };
            for (const method of ['all', 'allSettled', 'any', 'race']) {
                const iterable = { [Symbol.iterator]() { return {
                    next() { return { value: 1, done: false }; },
                    return() { closed++; return {}; }
                }; }};
                Promise[method](iterable).catch(error => results.push(error === original));
            }
        }
    "#,
        "closed === 8 && results.length === 8 && results.every(Boolean)",
    );
}

#[test]
fn promise_combinators_do_not_swallow_host_limits_during_iterator_close() {
    for method in ["all", "allSettled", "any", "race"] {
        let mut realm = Realm::new(Limits {
            allocations: 256,
            steps: 100_000,
            ..Limits::default()
        });
        let source = format!(
            r#"
            Promise.resolve = function() {{ throw 'original rejection'; }};
            const iterable = {{ [Symbol.iterator]() {{ return {{
                next() {{ return {{ value: 1, done: false }}; }},
                return() {{ let kept; for (;;) {{ kept = {{ kept }}; }} }}
            }}; }} }};
            Promise.{method}(iterable);
        "#
        );
        let error = realm.evaluate(&source).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit, "{method}");
        assert!(error.message.contains("allocation"), "{method}: {error:?}");
    }
}

#[test]
fn promise_combinators_do_not_close_after_iterator_step_failures() {
    check_after_jobs(
        r#"
        var closed = 0, results = [];
        const original = {};
        for (const phase of ['next', 'done', 'value']) {
            for (const method of ['all', 'allSettled', 'any', 'race']) {
                const iterable = { [Symbol.iterator]() { return {
                    next() {
                        if (phase === 'next') throw original;
                        return {
                            get done() { if (phase === 'done') throw original; return false; },
                            get value() { throw original; }
                        };
                    },
                    return() { closed++; return {}; }
                }; }};
                Promise[method](iterable).catch(error => results.push(error === original));
            }
        }
    "#,
        "closed === 0 && results.length === 12 && results.every(Boolean)",
    );
}

#[test]
fn promise_combinators_get_resolve_before_the_iterator_and_only_once() {
    check_after_jobs(
        r#"
        var log = '', results = [];
        Object.defineProperty(Promise, 'resolve', { get() { log += 'resolve;'; throw 'original'; } });
        const iterable = { get [Symbol.iterator]() { log += 'iterator;'; throw 'iterator'; } };
        for (const method of ['all', 'allSettled', 'any', 'race']) {
            Promise[method](iterable).catch(error => results.push(error === 'original'));
        }
    "#,
        "log === 'resolve;resolve;resolve;resolve;' && results.length === 4 && results.every(Boolean)",
    );
}

#[test]
fn finally_uses_its_captured_species_to_resolve_cleanup_results() {
    check_after_jobs(
        r#"
        var constructions = 0, speciesReads = 0, callbacks, forwarded, rejected;
        function Species(executor) {
            constructions++;
            executor(function() {}, function() {});
            this.then = function(fulfilled) { return fulfilled(); };
        }
        const holder = { get [Symbol.species]() { speciesReads++; return Species; } };
        const receiver = {
            constructor: holder,
            then(fulfilled, reject) { callbacks = [fulfilled, reject]; return 'sentinel'; }
        };
        var returned = Promise.prototype.finally.call(receiver, () => 42);
        receiver.constructor = undefined;
        forwarded = callbacks[0]('original value');
        try { callbacks[1]('original rejection'); }
        catch (error) { rejected = error; }
    "#,
        "returned === 'sentinel' && constructions === 2 && speciesReads === 1 && forwarded === 'original value' && rejected === 'original rejection'",
    );
}

#[test]
fn finally_rejects_invalid_species_before_calling_then() {
    check_after_jobs(
        r#"
        var errors = 0, thenCalls = 0;
        for (const species of [42, {}, () => {}]) {
            const receiver = {
                constructor: { [Symbol.species]: species },
                then() { thenCalls++; }
            };
            try { Promise.prototype.finally.call(receiver, undefined); }
            catch (error) { if (error instanceof TypeError) errors++; }
        }
    "#,
        "errors === 3 && thenCalls === 0",
    );
}

#[test]
fn finally_checks_proxy_species_without_observing_construct_traps() {
    check_after_jobs(
        r#"
        var traps = 0, thenCalls = 0, errors = 0;
        const handler = { get construct() { traps++; throw 'construct getter'; } };
        const valid = new Proxy(function() {}, handler);
        const invalid = new Proxy(() => {}, handler);
        const revocable = Proxy.revocable(function() {}, {});
        revocable.revoke();
        for (const species of [valid, invalid, revocable.proxy]) {
            const receiver = {
                constructor: { [Symbol.species]: species },
                then() { thenCalls++; return 'sentinel'; }
            };
            try { Promise.prototype.finally.call(receiver, undefined); }
            catch (error) { if (error instanceof TypeError) errors++; }
        }
    "#,
        "traps === 0 && thenCalls === 2 && errors === 1",
    );
}

#[test]
fn finally_uses_native_constructor_capabilities_instead_of_prototype_presence() {
    // Proxy has [[Construct]] without an own prototype. Symbol and BigInt
    // also have [[Construct]], although their constructor bodies throw: the
    // generic then below never invokes those bodies. Cover bound and Proxy
    // wrappers without observing the construct trap during IsConstructor.
    check_after_jobs(
        r#"
        var accepted = 0, errors = 0, thenCalls = 0, traps = 0;
        const handler = { get construct() { traps++; throw 'construct getter'; } };
        for (const intrinsic of [Proxy, Symbol, BigInt]) {
            for (const species of [intrinsic, intrinsic.bind(null), new Proxy(intrinsic, handler)]) {
                const receiver = {
                    constructor: { [Symbol.species]: species },
                    then() { thenCalls++; return 42; }
                };
                try {
                    if (Promise.prototype.finally.call(receiver, () => {}) === 42) accepted++;
                } catch (error) {
                    if (error instanceof TypeError) errors++;
                }
            }
        }
    "#,
        "accepted === 9 && errors === 0 && thenCalls === 9 && traps === 0",
    );
}

#[test]
fn finally_keeps_its_captured_species_alive_across_garbage_collection() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        var calls = 0, cleanup;
        var Species = function(executor) {
            calls++;
            executor(function() {}, function() {});
            this.then = function(fulfilled) { return fulfilled(); };
        };
        var receiver = {
            constructor: { [Symbol.species]: Species },
            then(fulfilled) { cleanup = fulfilled; }
        };
        Promise.prototype.finally.call(receiver, () => 42);
        receiver = undefined;
        Species = undefined;
    "#,
        )
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate("cleanup('kept') === 'kept' && calls === 1")
            .unwrap(),
        Value::Boolean(true)
    );
}
