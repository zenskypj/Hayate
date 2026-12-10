use hayate::js::{ErrorKind, Limits, Realm, Value};

fn assert_true(source: &str) {
    let mut realm = Realm::default();
    assert_eq!(realm.evaluate(source).unwrap(), Value::Boolean(true));
}

#[test]
fn prepared_declarations_keep_hoisting_order_and_fresh_closures() {
    assert_true(
        r#"
        function make(seed) {
            var before = typeof read;
            var repeated;
            var repeated = seed;
            function read() { return -1; }
            let lexical = seed * 10;
            function read() { return repeated + lexical; }
            return [before, hidden, read, function() { repeated++; return read(); }];
            if (false) { var hidden = 99; }
        }
        var first = make(2);
        var second = make(7);
        first[0] === "function" && first[1] === undefined &&
            first[2]() === 22 && second[2]() === 77 &&
            first[3]() === 23 && first[2]() === 23 && second[2]() === 77;
        "#,
    );
}

#[test]
fn prepared_parameters_keep_defaults_rest_and_arguments_environments() {
    assert_true(
        r#"
        var outside = 40;
        function defaults(a = outside, capture = () => a) {
            var a = 9;
            var outside = 100;
            return [capture(), a, arguments.length];
        }
        function extras(first, ...tail) {
            return first + tail[0] + tail.length + arguments.length;
        }
        function named(arguments) { return arguments; }
        function arrowCapture(a) { return () => arguments[0] + a; }
        defaults().join() === "40,9,0" && defaults(3).join() === "3,9,1" &&
            extras(2, 5, 8) === 12 && named(19) === 19 && arrowCapture(7)() === 14;
        "#,
    );
}

#[test]
fn prepared_destructuring_preserves_initializer_order() {
    assert_true(
        r#"
        var seen = [];
        function unpack(
            { a = (seen.push("a"), 3), b = (seen.push("b"), a + 1) } = {},
            [c = (seen.push("c"), b + 1)] = [],
            ...tail
        ) {
            var a;
            return [a, b, c, tail.length].join();
        }
        var first = unpack(undefined, undefined, 8, 9);
        var second = unpack({a: 10}, []);
        first === "3,4,5,2" && second === "10,11,12,0" &&
            seen.join() === "a,b,c,b,c";
        "#,
    );
}

#[test]
fn binding_reads_follow_eval_with_and_binding_deletion() {
    assert_true(
        r#"
        function resolveNames() {
            var x = 1;
            var box = {x: 7};
            var seen = [];
            with (box) {
                seen.push(x);
                x = 8;
                seen.push(x);
                delete box.x;
                seen.push(x);
            }
            eval("var local = 13;");
            seen.push(local);
            var read = function() { return x; };
            x = 3;
            seen.push(read());
            return seen.join();
        }
        removableBinding = 20;
        survivingBinding = 30;
        function readGlobals() { return removableBinding + survivingBinding; }
        var before = readGlobals();
        delete removableBinding;
        var after = survivingBinding;
        removableBinding = 40;
        var result = resolveNames() === "7,8,1,13,3" &&
            resolveNames() === "7,8,1,13,3" && before === 50 && after === 30 &&
            readGlobals() === 70;
        delete removableBinding;
        delete survivingBinding;
        result;
        "#,
    );
}

#[test]
fn assignment_and_parameter_tdz_errors_keep_the_binding_name() {
    // Binding names in messages are a Hayate diagnostic contract. ECMAScript
    // requires the exception classes, but other engines may omit those names.
    assert_true(
        r#"
        function failures() {
            var temporal = false;
            try { delayed = 2; }
            catch (error) {
                temporal = error.name === "ReferenceError" && error.message.includes("delayed");
            }
            let delayed;
            const fixed = 3;
            var constant = false;
            try { fixed = 4; }
            catch (error) {
                constant = error.name === "TypeError" && error.message.includes("fixed");
            }
            return temporal && constant;
        }
        function parameter(first = second, second = 2) { return first; }
        var parameters = 0;
        for (var i = 0; i < 2; i++) {
            try { parameter(); }
            catch (error) {
                if (error.name === "ReferenceError" && error.message.includes("second")) parameters++;
            }
        }
        failures() && failures() && parameters === 2;
        "#,
    );
}

#[test]
fn bound_calls_preserve_argument_order_receiver_and_proxy_arguments() {
    assert_true(
        r#"
        var first = {base: 100};
        var other = {base: 900};
        function target(a, b, c, d) { return this.base + a + b * 10 + c * 100 + d * 1000; }
        var chain = target.bind(first, 1).bind(other, 2).bind(null).bind(null, 3);
        var observed = false;
        var proxy = new Proxy(target, {
            apply(fn, receiver, args) {
                observed = fn === target && receiver === first && args.join() === "1,2,3,4";
                return Reflect.apply(fn, receiver, args);
            }
        });
        var proxyBound = proxy.bind(first, 1).bind(other, 2);
        chain(4) === 4421 && proxyBound(3, 4) === 4421 && observed;
        "#,
    );
}

#[test]
fn binding_a_proxy_observes_its_prototype_before_own_length_and_name() {
    assert_true(
        r#"
        var seen = [];
        var prototype = Object.create(Function.prototype);
        function target(a, b, c) { return a + b + c; }
        var proxy = new Proxy(target, {
            getPrototypeOf() { seen.push("prototype"); return prototype; },
            getOwnPropertyDescriptor(fn, name) {
                seen.push("own:" + name);
                return Reflect.getOwnPropertyDescriptor(fn, name);
            },
            get(fn, name, receiver) {
                seen.push("get:" + name);
                return Reflect.get(fn, name, receiver);
            }
        });
        var bound = Function.prototype.bind.call(proxy, null, 1);
        var order = seen.join() === "prototype,own:length,get:length,get:name";
        var marker = {};
        var stopped = [];
        var abrupt = new Proxy(target, {
            getPrototypeOf() { stopped.push("prototype"); throw marker; },
            getOwnPropertyDescriptor() { stopped.push("own"); },
            get() { stopped.push("get"); }
        });
        var caught = false;
        try { Function.prototype.bind.call(abrupt); }
        catch (error) { caught = error === marker; }
        order && Object.getPrototypeOf(bound) === prototype && bound.length === 2 &&
            bound.name === "bound target" && bound(2, 3) === 6 &&
            caught && stopped.join() === "prototype";
        "#,
    );
}

#[test]
fn bound_construction_preserves_the_target_and_prototype() {
    assert_true(
        r#"
        function Base(a, b) { this.total = a + b; this.target = new.target; }
        var ignored = {total: -1};
        var bound = Base.bind(ignored, 4).bind(null, 5);
        var instance = new bound();
        instance.total === 9 && instance.target === Base &&
            Object.getPrototypeOf(instance) === Base.prototype &&
            instance instanceof Base && instance instanceof bound && ignored.total === -1;
        "#,
    );
}

#[test]
fn reflective_bound_construction_rewrites_only_matching_new_targets() {
    assert_true(
        r#"
        function Target(a, b) { this.total = a + b; this.seen = new.target; }
        function Other() {}
        var inner = Target.bind(null, 10);
        var outer = inner.bind(null, 20);
        var single = Reflect.construct(inner, [2], inner);
        var nested = Reflect.construct(outer, [], outer);
        var explicitInner = Reflect.construct(outer, [], inner);
        var alternate = Reflect.construct(outer, [], Other);
        var proxyArguments = false;
        var proxy = new Proxy(Target, {
            construct(target, args, newTarget) {
                proxyArguments = target === Target && args.join() === "5,6" && newTarget === proxy;
                return Reflect.construct(target, args, newTarget);
            }
        });
        var proxyBound = proxy.bind(null, 5);
        var proxied = Reflect.construct(proxyBound, [6], proxyBound);
        single.total === 12 && single.seen === Target &&
            Object.getPrototypeOf(single) === Target.prototype &&
            nested.total === 30 && nested.seen === Target &&
            explicitInner.total === 30 && explicitInner.seen === Target &&
            alternate.total === 30 && alternate.seen === Other &&
            Object.getPrototypeOf(alternate) === Other.prototype &&
            proxyArguments && proxied.total === 11 && proxied.seen === proxy &&
            Object.getPrototypeOf(proxied) === Target.prototype;
        "#,
    );
}

#[test]
fn long_bound_chains_keep_captured_values_alive_across_gc() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
            function weighted() {
                var sum = 0;
                for (var i = 0; i < arguments.length; i++) sum += arguments[i].value * i;
                return sum;
            }
            var bound = weighted;
            for (var i = 0; i < 64; i++) {
                bound = bound.bind(null, {value: i});
                if (i % 3 === 0) bound = bound.bind(null);
            }
            "#,
        )
        .unwrap();
    realm.collect_garbage();
    assert_eq!(realm.evaluate("bound()").unwrap(), Value::Number(85_344.0));
}

#[test]
fn dynamic_functions_remain_distinct_after_plan_eviction_and_collection() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
            var functions = [];
            var total = 0;
            for (var i = 0; i < 600; i++) {
                var fn = new Function("a", "var saved = " + i + "; return a + saved;");
                functions.push(fn);
                total += fn(1);
            }
            var retained = functions[511];
            functions = null;
            fn = null;
            "#,
        )
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate(
                r#"
                var valid = total === 180300 && retained(1) === 512;
                for (var i = 0; i < 80; i++) {
                    var next = new Function("a", "var saved = " + (1000 + i) + "; return a + saved;");
                    valid = valid && next(2) === 1002 + i;
                }
                valid;
                "#,
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn optimized_calls_and_bound_chains_still_enforce_execution_limits() {
    let mut steps = Realm::new(Limits {
        steps: 100,
        ..Limits::default()
    });
    assert_eq!(
        steps
            .evaluate("function leaf(x) { var a = x; return a + 1; } while (true) leaf(1);")
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    let mut depth = Realm::new(Limits {
        call_depth: 8,
        ..Limits::default()
    });
    assert_eq!(
        depth
            .evaluate("function recurse() { return recurse(); } recurse();")
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );

    let mut bound = Realm::new(Limits {
        steps: 300,
        ..Limits::default()
    });
    bound
        .evaluate("var bound = function() { return 1; };")
        .unwrap();
    // Each setup task has its own budget. One final call still charges the
    // cumulative argument count at all 32 bound layers, exceeding 300 steps.
    for _ in 0..32 {
        bound.evaluate("bound = bound.bind(null, 1);").unwrap();
    }
    assert_eq!(
        bound.evaluate("bound();").unwrap_err().kind,
        ErrorKind::Limit
    );
}
