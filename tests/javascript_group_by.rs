use hayate::js::{Realm, Value};

fn assert_script(source: &str) {
    assert_eq!(
        Realm::default().evaluate(source).unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn group_by_consumes_sets_strings_generators_and_custom_iterators() {
    assert_script(
        r#"
        const set = Object.groupBy(new Set([1, 2, 3, 4]), x => x % 2);
        const text = Object.groupBy("😀a😀", x => x);
        function* source() { yield 4; yield 5; yield 6; }
        const generated = Map.groupBy(source(), x => x % 2);
        const custom = {
            length: 99,
            *[Symbol.iterator]() { yield "a"; yield "b"; }
        };
        const iterable = Object.groupBy(custom, (value, index) => index);
        set[0].join(",") === "2,4" && set[1].join(",") === "1,3" &&
        text["😀"].length === 2 && text.a[0] === "a" &&
        generated.get(0).join(",") === "4,6" && generated.get(1)[0] === 5 &&
        Object.keys(iterable).join(",") === "0,1" && iterable[1][0] === "b"
        "#,
    );
}

#[test]
fn group_by_observes_mutation_between_iterator_steps() {
    assert_script(
        r#"
        const values = [1, 2];
        let calls = "";
        const groups = Object.groupBy(values, function(value, index) {
            calls += index + ":" + value + ";";
            if (index === 0) { values[1] = 7; values.push(9); }
            return "all";
        });
        calls === "0:1;1:7;2:9;" && groups.all.join(",") === "1,7,9"
        "#,
    );
}

#[test]
fn object_group_by_has_null_prototype_and_own_data_properties() {
    assert_script(
        r#"
        const symbol = Symbol("group");
        const groups = Object.groupBy(["__proto__", "constructor", symbol], x => x);
        const property = Object.getOwnPropertyDescriptor(groups, "__proto__");
        const method = Object.getOwnPropertyDescriptor(Object, "groupBy");
        Object.getPrototypeOf(groups) === null &&
        Object.getPrototypeOf(Object.groupBy([], x => x)) === null &&
        groups.__proto__[0] === "__proto__" && groups.constructor[0] === "constructor" &&
        groups[symbol][0] === symbol && property.writable && property.enumerable &&
        property.configurable && !method.enumerable && method.writable && method.configurable
        "#,
    );
}

#[test]
fn object_group_by_coerces_each_key_once_in_iteration_order() {
    assert_script(
        r#"
        let conversions = 0;
        const key = { [Symbol.toPrimitive](hint) {
            if (hint !== "string") throw "wrong hint";
            conversions++;
            return conversions % 2 ? "odd" : "even";
        }};
        const groups = Object.groupBy([10, 20, 30], () => key);
        conversions === 3 && groups.odd.join(",") === "10,30" &&
        groups.even[0] === 20 && Object.keys(groups).join(",") === "odd,even"
        "#,
    );
}

#[test]
fn map_group_by_preserves_order_identity_nan_and_all_zero_values() {
    assert_script(
        r#"
        const first = {}, second = {}, symbol = Symbol("key");
        const groups = Map.groupBy([-0, 0, NaN, NaN, first, second, first, symbol], x => x);
        const keys = [...groups.keys()];
        const method = Object.getOwnPropertyDescriptor(Map, "groupBy");
        groups.size === 5 && groups.get(0).length === 2 &&
        Object.is(groups.get(0)[0], -0) && Object.is(keys[0], 0) &&
        groups.get(NaN).length === 2 && groups.get(first).length === 2 &&
        groups.get(second)[0] === second && groups.get(symbol)[0] === symbol &&
        keys[2] === first && keys[3] === second && keys[4] === symbol &&
        !method.enumerable && method.writable && method.configurable
        "#,
    );
}

#[test]
fn map_group_by_uses_intrinsics_without_observable_map_set_calls() {
    assert_script(
        r#"
        const OriginalMap = Map;
        const groupBy = Map.groupBy;
        const prototype = Map.prototype;
        Map.prototype.set = function() { throw "set must not be called"; };
        globalThis.Map = function() { throw "global constructor must not be called"; };
        const groups = groupBy.call(function() { throw "receiver"; }, [1, 2, 3], x => x % 2);
        Object.getPrototypeOf(groups) === prototype && groups instanceof OriginalMap &&
        groups.get(1).join(",") === "1,3" && groups.get(0)[0] === 2
        "#,
    );
}

#[test]
fn saved_map_group_by_keeps_its_intrinsic_prototype_alive_after_collection() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
            var savedGroupBy = Map.groupBy;
            globalThis.Map = undefined;
            "#,
        )
        .unwrap();

    // The saved native function is the only root for the intrinsic prototype.
    // Keeping the original Map or its prototype in a JS variable would mask a
    // missing GC edge from the function's embedded ObjectId.
    realm.collect_garbage();

    assert_eq!(
        realm
            .evaluate(
                r#"
                const groups = savedGroupBy([1, 2, 3], x => x % 2);
                groups.size === 2 && groups.get(1).join(",") === "1,3" &&
                groups.get(0)[0] === 2 && Object.prototype.toString.call(groups) === "[object Map]"
                "#,
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn group_by_closes_iterators_on_callback_and_key_coercion_errors() {
    assert_script(
        r#"
        let closed = 0;
        const original = {};
        function items() {
            return { [Symbol.iterator]() { return {
                next() { return { value: 1, done: false }; },
                return() { closed++; throw "secondary error"; }
            }; }};
        }
        let callbackError = false, coercionError = false, mapError = false;
        try { Object.groupBy(items(), () => { throw original; }); }
        catch (error) { callbackError = error === original; }
        try { Object.groupBy(items(), () => ({ toString() { throw original; } })); }
        catch (error) { coercionError = error === original; }
        try { Map.groupBy(items(), () => { throw original; }); }
        catch (error) { mapError = error === original; }
        closed === 3 && callbackError && coercionError && mapError
        "#,
    );
}

#[test]
fn group_by_does_not_close_after_iterator_next_throws() {
    assert_script(
        r#"
        let closed = false, caught = false;
        const original = {};
        const items = { [Symbol.iterator]() { return {
            next() { throw original; },
            return() { closed = true; return {}; }
        }; }};
        try { Object.groupBy(items, x => x); }
        catch (error) { caught = error === original; }
        caught && !closed
        "#,
    );
}

#[test]
fn group_by_rejects_non_iterables_and_checks_callback_before_iterator() {
    assert_script(
        r#"
        let errors = 0, touched = false;
        for (const input of [null, undefined, 42, {0: 1, length: 1}]) {
            try { Object.groupBy(input, x => x); }
            catch (error) { if (error instanceof TypeError) errors++; }
            try { Map.groupBy(input, x => x); }
            catch (error) { if (error instanceof TypeError) errors++; }
        }
        const items = { get [Symbol.iterator]() { touched = true; throw "iterator"; } };
        try { Object.groupBy(items, null); }
        catch (error) { if (error instanceof TypeError) errors++; }
        errors === 9 && !touched
        "#,
    );
}
