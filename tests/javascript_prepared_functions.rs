use hayate::js::{Limits, Realm, Value};

/// Declarations, an expression calling them often enough to use the prepared
/// form, and the string every ECMAScript engine produces for it.
const CASES: &[(&str, &str, &str, &str)] = &[
    (
        r#"finally replaces a pending return"#,
        r#"function f(n) { try { return 'try' + n; } finally { if (n > 1) return 'finally' + n; } }"#,
        r#"f(1) + f(2) + f(3)"#,
        r#"try1finally2finally3"#,
    ),
    (
        r#"finally runs before break and continue leave a loop"#,
        r#"function f(n) { var log = []; for (var i = 0; i < 5; i++) { try { if (i === 1) continue; if (i === n) break; log.push(i); } finally { log.push('f' + i); } } return log.join(); }"#,
        r#"[f(2), f(3), f(9)].join(';')"#,
        r#"0,f0,f1,f2;0,f0,f1,2,f2,f3;0,f0,f1,2,f2,3,f3,4,f4"#,
    ),
    (
        r#"the returned value is read before finally changes it"#,
        r#"function f(n) { let x = n; try { return x; } finally { x = 99; } }"#,
        r#"[f(1), f(2), f(3)].join()"#,
        r#"1,2,3"#,
    ),
    (
        r#"nested finally blocks unwind inside out"#,
        r#"function f(n) { var log = []; outer: for (;;) { try { try { if (n) break outer; throw 'x'; } finally { log.push('a'); } } catch (e) { log.push(e); break; } finally { log.push('b'); } } return log.join(''); }"#,
        r#"[f(0), f(1), f(0)].join()"#,
        r#"axb,ab,axb"#,
    ),
    (
        r#"a throw inside catch still runs finally"#,
        r#"function f(n) { var log = ''; try { try { throw n; } catch (e) { throw e + 1; } finally { log += 'f'; } } catch (e) { log += e; } return log; }"#,
        r#"f(1) + f(2) + f(3)"#,
        r#"f2f3f4"#,
    ),
    (
        r#"catch without a binding"#,
        r#"function f(n) { try { null.x; } catch { return 'caught' + n; } }"#,
        r#"f(1) + f(2) + f(3)"#,
        r#"caught1caught2caught3"#,
    ),
    (
        r#"catch destructures its value"#,
        r#"function f(n) { try { throw { a: n, b: [n + 1] }; } catch ({ a, b: [c] }) { return a * 10 + c; } }"#,
        r#"[f(1), f(2), f(3)].join()"#,
        r#"12,23,34"#,
    ),
    (
        r#"reading a let binding before its declaration"#,
        r#"function f(n) { try { if (n) x; let x = 1; return x; } catch (e) { return e.name; } }"#,
        r#"[f(0), f(1), f(0), f(1)].join()"#,
        r#"1,ReferenceError,1,ReferenceError"#,
    ),
    (
        r#"typeof a binding in its dead zone throws"#,
        r#"function f() { try { typeof x; } catch (e) { return e.name; } let x; }"#,
        r#"f() + f() + f()"#,
        r#"ReferenceErrorReferenceErrorReferenceError"#,
    ),
    (
        r#"a shadowing let has a dead zone of its own"#,
        r#"function f(x) { try { { x; let y = x; { let x = y + 1; return x + (() => x)(); } } } catch (e) { return e.name; } }"#,
        r#"[f(1), f(2), f(3)].join()"#,
        r#"4,6,8"#,
    ),
    (
        r#"writing a const throws after evaluating the value"#,
        r#"function f(n) { const c = n; var hit = 0; try { c = (hit = 1); } catch (e) { return [c, hit, e.name].join(); } }"#,
        r#"[f(1), f(2), f(3)].join(';')"#,
        r#"1,1,TypeError;2,1,TypeError;3,1,TypeError"#,
    ),
    (
        r#"updating a const throws"#,
        r#"function f(n) { const c = n; try { c++; } catch (e) { return c + e.name; } }"#,
        r#"f(1) + f(2) + f(3)"#,
        r#"1TypeError2TypeError3TypeError"#,
    ),
    (
        r#"each iteration has its own let binding"#,
        r#"function f(n) { var fs = []; for (let i = 0; i < n; i++) { fs.push(() => i); } return fs.map(g => g()).join(); }"#,
        r#"[f(2), f(3), f(4)].join(';')"#,
        r#"0,1;0,1,2;0,1,2,3"#,
    ),
    (
        r#"closures see updates in the same iteration"#,
        r#"function f(n) { var fs = []; for (let i = 0; i < n; i++) { fs.push(() => i); i++; } return fs.map(g => g()).join(); }"#,
        r#"[f(2), f(5), f(6)].join(';')"#,
        r#"1;1,3,5;1,3,5"#,
    ),
    (
        r#"a block binding captured in a while loop is fresh"#,
        r#"function f(n) { var fs = []; while (n--) { let v = n * 2; fs.push(() => v++); } return fs.map(g => g() + g()).join(); }"#,
        r#"[f(2), f(3), f(4)].join(';')"#,
        r#"5,1;9,5,1;13,9,5,1"#,
    ),
    (
        r#"var bindings are shared by closures"#,
        r#"function f(n) { var fs = []; for (var i = 0; i < n; i++) fs.push(() => i); return fs.map(g => g()).join(); }"#,
        r#"[f(2), f(3), f(1)].join(';')"#,
        r#"2,2;3,3,3;1"#,
    ),
    (
        r#"labelled continue updates the outer loop"#,
        r#"function f(n) { var s = ''; outer: for (var i = 0; i < n; i++) { for (var j = 0; j < n; j++) { if (j > i) continue outer; if (i === 3) break outer; s += i + '' + j + ' '; } } return s; }"#,
        r#"[f(2), f(3), f(5)].join(';')"#,
        r#"00 10 11 ;00 10 11 20 21 22 ;00 10 11 20 21 22 "#,
    ),
    (
        r#"continue in do-while tests the condition"#,
        r#"function f(n) { var c = 0; do { c++; if (c < n) continue; c += 10; } while (c < n); return c; }"#,
        r#"[f(1), f(3), f(20)].join()"#,
        r#"11,13,30"#,
    ),
    (
        r#"defaults see earlier parameters and undefined only"#,
        r#"function f(a, b = a + 1, c = () => a + b) { a = 10; return [a, b, c()].join(); }"#,
        r#"[f(1), f(1, null), f(1, undefined), f(2, 3)].join(';')"#,
        r#"10,2,12;10,,10;10,2,12;10,3,13"#,
    ),
    (
        r#"rest parameters copy the remaining arguments"#,
        r#"function f(a, ...rest) { rest.push(a); return rest.length + ':' + rest.join(); }"#,
        r#"[f(), f(1), f(1, 2, 3)].join(';')"#,
        r#"1:;1:1;3:2,3,1"#,
    ),
    (
        r#"destructuring reads getters once and in order"#,
        r#"var log; function f(o) { log = []; const { a, b = a + 1, c: { d } = { d: 4 } } = o; return [a, b, d, log.join('')].join(); }"#,
        r#"[0,1,2].map(i => f({ get a() { log.push('a'); return i; }, get b() { log.push('b'); return undefined; } })).join(';')"#,
        r#"0,1,4,ab;1,2,4,ab;2,3,4,ab"#,
    ),
    (
        r#"destructuring null throws"#,
        r#"function f(v) { try { const { a } = v; return a; } catch (e) { return e.name; } }"#,
        r#"[f({ a: 1 }), f(null), f(undefined), f(5)].join()"#,
        r#"1,TypeError,TypeError,"#,
    ),
    (
        r#"array patterns close an unfinished iterator"#,
        r#"var closed = 0; function f(it) { const [a, , b] = it; return a + b; }"#,
        r#"[0,1,2].map(() => { var i = 0; return f({ [Symbol.iterator]() { return { next: () => ({ value: ++i, done: false }), return() { closed++; return {}; } }; } }); }).join() + closed"#,
        r#"4,4,43"#,
    ),
    (
        r#"optional chains short circuit the whole chain"#,
        r#"var hits = 0; function f(o) { return [o?.a.b.c, o?.[hits++], o?.m?.(hits++), delete o?.x].join(); }"#,
        r#"[f(null), f({ a: { b: { c: 1 } }, 0: 'z' }), f({ a: { b: {} }, m(v) { return this.a.b === undefined ? 'no' : v; } })].join(';') + hits"#,
        r#",,,true;1,z,,true;,,2,true3"#,
    ),
    (
        r#"an optional call keeps its receiver"#,
        r#"var o = { v: 3, m() { return this && this.v; } }; function f(o) { return [o.m?.(), o?.m(), (o?.m)(), o['m']?.()].join(); }"#,
        r#"[f(o), f(o), f(o)].join(';')"#,
        r#"3,3,3,3;3,3,3,3;3,3,3,3"#,
    ),
    (
        r#"logical assignment evaluates the target once"#,
        r#"var n = 0, o = { a: 0, b: null, c: 1 }; function f(k) { o[(n++, k)] ||= 5; o[(n++, k)] &&= 6; o[(n++, k)] ??= 7; return o[k]; }"#,
        r#"[f('a'), f('b'), f('c'), f('d'), n].join()"#,
        r#"6,6,6,6,12"#,
    ),
    (
        r#"outer bindings are assigned and updated"#,
        r#"var x = 1; let y = 10; function f(n) { x += n; y++; --x; return (y *= 2) + x; }"#,
        r#"[f(1), f(2), f(3), x, y].join()"#,
        r#"23,48,98,4,94"#,
    ),
    (
        r#"undeclared strict assignment throws"#,
        r#"function f() { 'use strict'; try { missingName = 1; } catch (e) { return e.name; } }"#,
        r#"f() + f() + f()"#,
        r#"ReferenceErrorReferenceErrorReferenceError"#,
    ),
    (
        r#"spread arguments keep evaluation order"#,
        r#"var log = ''; const t = v => (log += v, v); function f(a) { return Math.max(t(1), ...a, t(9), ...[t(4)]); }"#,
        r#"[f([2]), f([20]), f([]), log].join()"#,
        r#"9,20,9,194194194"#,
    ),
    (
        r#"object literals order keys, spread and accessors"#,
        r#"function f(o, k) { const v = { a: 1, ...o, [k]: 3, get g() { return this.a; }, m() { return this.g + 1; }, __proto__: { p: 8 } }; return [Object.keys(v), v.g, v.m(), v.p].join(); }"#,
        r#"[f({ a: 5, z: 1 }, 'q'), f(null, 'a'), f({ 2: 0 }, 1)].join(';')"#,
        r#"a,z,q,g,m,5,6,8;a,g,m,3,4,8;1,2,a,g,m,1,2,8"#,
    ),
    (
        r#"templates convert values with ToString"#,
        r#"function f(v) { return `<${v}|${[v, 1]}|${{ toString: () => 's', valueOf: () => 'v' }}>`; }"#,
        r#"f(1) + f(null) + f('x')"#,
        r#"<1|1,1|s><null|,1|s><x|x,1|s>"#,
    ),
    (
        r#"named function expressions keep their own binding"#,
        r#"var g = function self(n) { try { self = 1; } catch (e) {} return n ? self(n - 1) + 1 : typeof self; };"#,
        r#"[g(0), g(1), g(2)].join()"#,
        r#"function,function1,function11"#,
    ),
    (
        r#"function declarations hoist within blocks"#,
        r#"function f(n) { 'use strict'; { var r = g(); function g() { return n; } } return r + typeof g; }"#,
        r#"f(1) + f(2) + f(3)"#,
        r#"1undefined2undefined3undefined"#,
    ),
    (
        r#"arrows inherit this, arguments and new.target"#,
        r#"function F(a) { return { r: [this instanceof F, (() => arguments[0])(), (() => new.target === F)()].join() }; }"#,
        r#"[new F(1).r, new F(2).r, new F(3).r].join(';')"#,
        r#"true,1,true;true,2,true;true,3,true"#,
    ),
    (
        r#"BigInt updates and mixed types"#,
        r#"function f(n) { let b = n; b++; b *= 2n; try { b + 1; } catch (e) { return b + e.name; } }"#,
        r#"f(1n) + f(2n) + f(3n)"#,
        r#"4TypeError6TypeError8TypeError"#,
    ),
    (
        r#"regular expression literals are fresh objects"#,
        r#"function f() { const r = /a/g; r.test('aa'); return r.lastIndex; }"#,
        r#"[f(), f(), f()].join()"#,
        r#"1,1,1"#,
    ),
    (
        r#"switch cases share one lexical scope"#,
        r#"function f(n) { switch (n) { case 0: let a = 1; return a; case 1: try { a; } catch (e) { return e.name; } default: a = 3; return a; } }"#,
        r#"[0, 1, 0, 1].map(f).join()"#,
        r#"1,ReferenceError,1,ReferenceError"#,
    ),
    (
        r#"compound member assignment reads before the value"#,
        r#"var o = { v: 1 }; function f(n) { return o.v += (o.v = 100, n); }"#,
        r#"[f(1), f(2), f(3)].join()"#,
        r#"2,4,7"#,
    ),
    (
        r#"for-in inside try leaves cleanly"#,
        r#"function f(o) { for (var k in o) { try { if (k === 'b') return k; } finally { o.seen = (o.seen || 0) + 1; } } return 'none' + o.seen; }"#,
        r#"[f({ a: 1, b: 2 }), f({ a: 1 }), f({ c: 1, a: 1 })].join()"#,
        r#"b,none1,none2"#,
    ),
    (
        r#"for-of closes its iterator on return through finally"#,
        r#"var log = ''; function f(n) { try { for (const v of { [Symbol.iterator]() { let i = 0; return { next: () => ({ value: i++, done: false }), return() { log += 'c'; return {}; } }; } }) if (v === n) return v; } finally { log += 'f'; } }"#,
        r#"[f(1), f(2), f(3), log].join()"#,
        r#"1,2,3,cfcfcf"#,
    ),
];

fn check(mut realm: impl FnMut() -> Realm) {
    let mut failures = Vec::new();
    for (name, declarations, expression, expected) in CASES {
        match realm().evaluate(&format!("{declarations}\n;{expression}")) {
            Ok(Value::String(value)) if value == (*expected).into() => {}
            other => failures.push(format!("{name}: {other:?}, expected {expected:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn prepared_functions_match_ecmascript() {
    check(Realm::default);
}

#[test]
fn prepared_functions_match_ecmascript_while_loops_collect() {
    // The smallest budgets collect at almost every loop back edge.
    check(|| {
        Realm::new(Limits {
            allocations: 4_096,
            ..Limits::default()
        })
    });
}

#[test]
fn prepared_loops_reclaim_garbage_and_keep_operands_alive() {
    let mut realm = Realm::new(Limits {
        allocations: 20_000,
        ..Limits::default()
    });
    let value = realm
        .evaluate(
            r#"
            function churn(n) {
                let kept = { n: 0 };
                const first = [{ tag: "first" }];
                for (let i = 0; i < n; i++) {
                    const next = { n: kept.n + 1, junk: [i, { i }] };
                    kept = next;
                }
                return first[0].tag + kept.n;
            }
            function nested(n) {
                return [{ tag: "operand" }, churn(n), { tag: "last" }]
                    .map(v => v.tag || v).join();
            }
            churn(2) + churn(3) + nested(30000);
            "#,
        )
        .unwrap();
    assert_eq!(
        value,
        Value::String("first2first3operand,first30000,last".into())
    );
}

#[test]
fn preparing_deeply_nested_syntax_does_not_exhaust_a_small_native_stack() {
    let run = || {
        let nested = format!("{}n{}", "(1 + ".repeat(90), ")".repeat(90));
        let blocks = format!("{}r = {nested};{}", "if (n) { ".repeat(60), " }".repeat(60));
        let source = format!(
            "function f(n) {{ let r = 0; {blocks} return (() => r)() + {nested}; }}
             f(1) + f(2) + f(3);"
        );
        assert_eq!(
            Realm::default().evaluate(&source).unwrap(),
            Value::Number(552.0)
        );
    };
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}
