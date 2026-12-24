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

#[test]
fn strict_updates_check_identifier_targets_and_deleted_bindings() {
    for expr in [
        "++eval",
        "(arguments)--",
        "--(eval)",
        "arguments++",
        "(eval) = 2",
    ] {
        let source = format!(r#""use strict"; {expr};"#);
        assert_eq!(
            Realm::default().evaluate(&source).unwrap_err().kind,
            ErrorKind::Syntax,
            "{expr}"
        );
    }
    assert_true(
        r#"
        var scope = { get x() { delete this.x; return 1n; } };
        var caught = false;
        with (scope) {
            (function () {
                "use strict";
                if (arguments === null) throw 1;
                try { x++; } catch (e) { caught = e instanceof ReferenceError; }
            })();
        }
        caught && !('x' in scope);
    "#,
    );
}

#[test]
fn strict_assignments_evaluate_the_rhs_before_rejecting_an_unbound_name() {
    assert_true(
        r#"
        let count = 0, caught = false;
        function test() { 'use strict'; unboundName = ++count; }
        try { test(); } catch (e) { caught = e instanceof ReferenceError; }
        caught && count === 1 && typeof unboundName === 'undefined';
    "#,
    );
    for statement in [
        "if (true) const x = 1;",
        "if (true) {} else class A {}",
        "'use strict'; if (false) function f() {}",
    ] {
        assert_eq!(
            Realm::default().evaluate(statement).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }
}

#[test]
fn indexed_loops_distinguish_holes_accessors_typed_views_and_proxy_receivers() {
    assert_true(
        r#"
        var seen = [];
        function scan(rows, count) {
            var total = 0;
            for (var i = 0; i < rows.length; ++i) {
                var row = rows[i];
                for (var j = 0; j < count; j++) {
                    if (j === 1) continue;
                    if (j === 4) break;
                    total += row[j] ?? 0;
                }
            }
            return total;
        }
        var a = [1, 200, 3, 4, 5];
        delete a[0];
        Object.setPrototypeOf(a, {get 0() { seen.push(this === a); return 10; }});
        Object.defineProperty(a, "2", {get() { seen.push("read"); return 7; }});
        var b = new Float32Array([0.25, 200, 1, 0.75, 20]);
        var c = new Proxy([2, 200, 1], {
            get(t,k,r) { seen.push(r === c); return t[k]; }
        });
        scan([a,b,c], 5) === 26 && seen.join() === "true,read,true,true,true";
    "#,
    );
}

#[test]
fn prepared_assignment_keeps_key_conversion_receiver_and_rhs_in_order() {
    assert_true(
        r#"
        var events = [];
        var object = { x: 1, f(v) { events.push(this === object); return v; } };
        var key = {toString() { events.push("key"); return "x"; }};
        var number = {valueOf() { events.push("number"); return 4; }};
        function write(o, key, v) {
            var old = o[key] += o.f(v);
            return old === 5 ? o.x : 0;
        }
        function update(n) { var a = n++; return a + ++n; }
        write(object, key, number) === 5 && events.join() === "key,true,number"
            && update(10n) === 22n && update("10") === 22;
    "#,
    );
}

#[test]
fn arithmetic_loops_preserve_side_effects_short_circuit_and_step_limits() {
    assert_true(
        r#"
        function step(a,b,c) { return a && b() || (a ?? c); }
        function call() { throw "unused"; }
        function small(n) {
            var i = 0, out = 0;
            while (i < n) { i++; if (i % 2) continue; out += i; }
            return out;
        }
        step(null,call,7) === 7 && step(false,call,8) === false
            && step(true,small,2) === true && small(10) === 30;
    "#,
    );
    let mut realm = Realm::new(Limits {
        steps: 300,
        ..Limits::default()
    });
    assert_eq!(
        realm
            .evaluate("function forever(){ for (;;) {} } forever()")
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
}

#[test]
fn compiled_switch_matches_once_then_falls_through_and_continues_outer_loop() {
    assert_true(
        r#"
        function route(inputs) {
            var text = "", count = 0;
            for (var i = 0; i < inputs.length; ++i) {
                end: {
                    switch (inputs[i]) {
                        case (++count, 0): text += "a";
                        case (++count, 1): text += "b"; continue;
                        default: text += "d";
                        case (++count, 2): text += "c"; break;
                        case 3: break end;
                    }
                    text += ".";
                }
                text += "!";
            }
            return text + count;
        }
        route([0, 1, 2, 3, 4]) === "abbc.!!dc.!12";
    "#,
    );
}

#[test]
fn compiled_for_in_keeps_prototype_shadowing_deletions_and_fresh_arguments() {
    assert_true(
        r#"
        function copy(src, removed) {
            "use strict";
            var dst = {count: arguments.length}, names = "";
            for (var key in src) {
                if (key === "a") removed(src);
                if (key === "stop") break;
                dst[key] = src[key];
                names += key;
            }
            return [names, dst.a, dst.b, dst.count, typeof missingName, typeof dst.a].join("/");
        }
        var src = Object.create({hidden: 5, b: 9, stop: 0, later: 0});
        Object.defineProperty(src, "hidden", {value: 3});
        src.a = 1;
        src.b = 2;
        copy(src, obj => { delete obj.b; }, 4) === "ab/1/9/3/undefined/number" &&
            copy(null, null) === "///2/undefined/undefined";
    "#,
    );
}

#[test]
fn compiled_indexed_writes_recheck_buffer_after_rhs_and_keep_bigint_conversion() {
    assert_true(
        r#"
        function set(a, i, f) { return a[i] += f(); }
        var a = new Float32Array(2);
        a[1] = 0.5;
        var first = set(a, 1, () => 2);
        var old = a[1];
        var second = set(a, 1, () => { a.buffer.transfer(); return 3; });
        var b = new BigInt64Array(1);
        first === 2.5 && old === first && second === 5.5 && a.length === 0 &&
            set(b, 0, () => 9n) === 9n && b[0] === 9n;
    "#,
    );
}

#[test]
fn deleted_function_metadata_stays_deleted() {
    assert_true(
        r#"
        const f = function named(x) {};
        const g = function named(x) {};
        delete f.name;
        delete f.length;
        const gone = !Object.hasOwn(f, "name") && !Object.hasOwn(f, "length");
        Object.defineProperty(f, "name", {value: "again", configurable: true});
        gone && f.name === "again" && g.name === "named" && g.length === 1
    "#,
    );
}

#[test]
fn regexp_property_aliases_and_ecmascript_whitespace() {
    assert_true(
        r#"
        let rejected = 0;
        for (const name of ["Letter ", "script=Greek", "Greek", "IsLatin", "gc=Emoji", "L_"]) {
            try { new RegExp("\\p{" + name + "}", "u"); }
            catch (e) { if (e instanceof SyntaxError) rejected++; }
        }
        rejected === 6 && /\p{scx=Hira}/u.test("ー") && !/\p{sc=Hira}/u.test("ー") &&
        /\p{Alphabetic}/u.test("\u088f") && /\p{gc=Lu}/u.test("Ω") &&
        /\s/.test("\ufeff") && /\S/u.test("\u0085") &&
        /[\p{Letter}&&\p{ASCII}]/v.test("A") && !/[\p{Letter}&&\p{ASCII}]/v.test("Ω")
    "#,
    );
}

#[test]
fn generator_methods_destructure_nested_rest_elements() {
    assert_true(
        r#"
        class C {
            static *entries([head, ...[a, b = 7]]) { yield head + a + b; }
            static *#first([...[x]]) { yield x; }
            static read(values) { return this.#first(values).next().value; }
        }
        const [...{length, 1: second}] = [3, 4];
        C.entries([1, 2]).next().value === 10 && C.read([9]) === 9 &&
        length === 2 && second === 4
    "#,
    );
}

#[test]
fn generator_parameter_suspension_and_set_ranges_are_early_errors() {
    for script in [
        "class A { static *items(x = yield) {} }",
        "class A { async items(await) {} }",
        "class A { async items(x = await) {} }",
        "class A { async *items(x = await 1) {} }",
        "let A = class { *items([x = yield]) {} };",
        r"/[\s-\d]/u",
        r"/[0-\w]/u",
        r"/[\P{Letter}-z]/u",
    ] {
        assert_eq!(
            Realm::default().evaluate(script).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }
    assert_true("class A { async items(x = async () => await 1) {} } true");
    assert_true(r"/[\s\-\d]/u.test('-') && /[-\s]/u.test(' ') && /[\w-]/u.test('-')");
}

#[test]
fn named_reads_recheck_positions_accessors_and_proxies() {
    assert_true(
        r#"
        function read(o) { return o.amount; }
        var a = {x: 0, amount: 1}, b = {amount: 2, x: 3}, calls = 0;
        var ok = read(a) === 1 && read(b) === 2 && read(a) === 1;
        delete a.amount;
        a.y = 4;
        ok = ok && read(a) === undefined;
        Object.defineProperty(b, 'amount', {get() { calls++; return this.x; }});
        ok && read(b) === 3 && calls === 1 && read(Object.create(b, {x:{value:5}})) === 5 &&
            read(new Proxy(a, {get() { return 6; }})) === 6
    "#,
    );
}

#[test]
fn numeric_dispatch_and_hot_loops_keep_js_number_semantics() {
    assert_true(
        r#"
        function dispatch(x) { if (x === 0) return 10; if (x === 1) return 20; return 30; }
        function divide(x) { for (var i=0;i<1000;i++) x=x/2; return x; }
        function mod(x,y) { for (var i=0;i<500;i++) x=x%y; return x; }
        function sum(x) { for(var i=0;i<5000;i++) x+=i; return x; }
        dispatch(-0)===10 && dispatch(1)===20 && dispatch("1")===30 && dispatch(NaN)===30 &&
        Object.is(divide(-0),-0) && Number.isNaN(divide(NaN)) &&
        Object.is(mod(-4,2),-0) && Number.isNaN(mod(10,0)) && mod(3.5,2)===1.5 &&
        sum(1)===12497501
    "#,
    );
}

#[test]
fn fully_bound_parameters_do_not_hide_observable_extra_arguments() {
    assert_true(
        r#"
        function f(a,b,c) {return this.x+a*100+b*10+c;}
        Object.defineProperty(f,'length',{value:0});
        const g=f.bind({x:5},1).bind(null,2,3,4).bind(null,5).bind(null,6);
        function rest(a,...tail){return tail.join();}
        function all(a){return arguments.length;}
        const apply=new Proxy(f,{apply(t,r,args){return args.length;}});
        g(7)===128 && rest.bind(null,1,2).bind(null,3)(4)==='2,3,4' &&
        all.bind(null,1,2).bind(null,3)(4)===4 &&
        apply.bind(null,1,2,3).bind(null,4)(5)===5
    "#,
    );
}

#[test]
fn scans_resume_at_the_first_non_numeric_element_without_replaying_getters() {
    assert_true(
        r#"
        function scan(a,n){var x=0; for(var i=0;i<n;i++) x+=a[i]; return x;}
        function dot(a,b){var x=0; for(var i=0;i<a.length;i++) x+=a[i]*b[i]; return x;}
        function smooth(a,k){var x=0; for(var i=0;i<a.length;i++) x=x*k+a[i]; return x;}
        var hits=0, a=[1,2,3,4,5];
        if (scan(a,3.25)!==10 || dot(a,a)!==55 || smooth(a,0.5)!==8.0625) throw 'numbers';
        if (scan([1,2,3,'x',4],5)!=='6x4') throw 'string';
        var obj={valueOf(){hits++; a[4]=9; return 2;}};
        a[3]=obj;
        if(scan(a,5)!==17 || hits!==1) throw 'coercion';
        Object.defineProperty(a,1,{get(){hits++;return 8;}});
        if(scan(a,3)!==12 || hits!==2) throw 'accessor';
        var b=[2,3]; Object.setPrototypeOf(b,{2:7});
        var p=new Proxy([2,3,4],{get(t,k){hits++;return t[k];}});
        dot([1,2,3],b)===29 && scan(p,3)===9 && hits===5
    "#,
    );
}

#[test]
fn numeric_tables_respect_fractional_keys_and_replaced_functions() {
    assert_true(
        r#"
        function f(x) {
            if(x===1)return 10; if(x===2)return 20;
            if(x===3)return 30; if(x===4)return 40; return -1;
        }
        function use(){var s=0;for(var i=0;i<1000;i++)s+=f(i%5);return s;}
        if(use()!==19800 || f('1')!==-1 || f(1.25)!==-1 || f(NaN)!==-1) throw 'table';
        var hits=0;
        f=function(x){hits++;return x;};
        use()===2000 && hits===1000
    "#,
    );
}

#[test]
fn conditional_loops_and_scans_keep_progress_across_watchdog_polls() {
    let mut realm = Realm::new(Limits {
        wall_clock: Some(std::time::Duration::from_secs(10)),
        steps: 10_000_000,
        ..Limits::default()
    });
    let result = realm
        .evaluate(
            r#"
        function f(n) {
            var x=0;
            for(var i=0;i<n;i++) { if(x<100) x+=2; else x-=1; }
            return x;
        }
        function sum(a) { var x=0; for(var i=0;i<a.length;i++) x+=a[i]; return x; }
        var data=[];
        for(var k=0;k<2048;k++) data.push(k);
        f(100001)===100 && sum(data)===2096128
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
