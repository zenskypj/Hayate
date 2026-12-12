use hayate::js::{Realm, Value};

fn assert_script(source: &str) {
    assert_eq!(
        Realm::default().evaluate(source).unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn set_algebra_preserves_specified_order_and_same_value_zero() {
    assert_script(
        r#"
        const left = new Set([1, 2, 3]);
        const right = new Set([3, 2, 4]);
        const object = {};
        const union = new Set([NaN, -0, object]).union(new Set([NaN, 0, object, 7]));
        [...left.union(right)].join() === "1,2,3,4" &&
        [...left.intersection(right)].join() === "2,3" &&
        [...left.intersection(new Set([3, 2]))].join() === "3,2" &&
        [...left.difference(right)].join() === "1" &&
        [...left.symmetricDifference(right)].join() === "1,4" &&
        new Set([2, 3]).isSubsetOf(left) && !left.isSubsetOf(new Set([1])) &&
        left.isSupersetOf(new Set([1, 3])) && !left.isSupersetOf(right) &&
        left.isDisjointFrom(new Set([4, 5])) && !left.isDisjointFrom(right) &&
        union.size === 4 && union.has(NaN) && union.has(object) &&
        Object.is([...union][1], 0) &&
        [...left.intersection(new Map([[3, "a"], [1, "b"]]))].join() === "3,1"
    "#,
    );
}

#[test]
fn set_records_read_protocol_once_and_snapshot_after_getting_iterator() {
    assert_script(
        r#"
        let order = "";
        const set = new Set([1]);
        const other = {
            get size() { order += "s"; return {valueOf() { order += "n"; return 1; }}; },
            get has() { order += "h"; return function() { throw "unused has"; }; },
            get keys() {
                order += "k";
                return function() {
                    if (this !== other) throw "keys receiver";
                    order += "i"; set.add(2);
                    let done = false;
                    return {
                        get next() {
                            order += "g"; set.add(3);
                            return function() { if (done) return {done: true}; done = true; return {value: 4}; };
                        },
                        [Symbol.iterator]() { throw "unused iterator method"; }
                    };
                };
            }
        };
        const result = set.union(other);
        order === "snhkig" && [...result].join() === "1,2,3,4"
    "#,
    );
}

#[test]
fn set_operations_distinguish_live_iteration_from_copied_difference_data() {
    assert_script(
        r#"
        const live = new Set([1, 2]);
        let visited = "";
        const other = {
            size: 10,
            has(value) { visited += value; if (value === 1) { live.delete(2); live.add(3); } return true; },
            keys() { throw "unused keys"; }
        };
        const intersection = live.intersection(other);
        const copy = new Set([1, 2]);
        let copiedVisits = "";
        const difference = copy.difference({
            size: Infinity,
            has(value) { copiedVisits += value; copy.clear(); copy.add(9); return false; },
            keys() { throw "unused keys"; }
        });
        const growing = new Set([1]);
        const subset = growing.isSubsetOf({
            size: 5,
            has(value) { growing.add(2); return value === 1; },
            keys() { throw "unused keys"; }
        });
        visited === "13" && [...intersection].join() === "1,3" &&
        copiedVisits === "12" && [...difference].join() === "1,2" && !subset
    "#,
    );
}

#[test]
fn set_keys_may_repeat_and_results_use_the_intrinsic_prototype() {
    assert_script(
        r#"
        const OriginalSet = Set;
        const set = new Set([1, 2, 3]);
        const source = {size: 0, has() { return false; }, keys() { return [2, 2, 4, 4].values(); }};
        const intersection = set.intersection(source);
        const symmetric = set.symmetricDifference(source);
        Object.defineProperty(set, "constructor", {get() { throw "constructor read"; }});
        OriginalSet.prototype.add = function() { throw "add called"; };
        globalThis.Set = function() { throw "global constructor called"; };
        const result = set.union(source);
        [...intersection].join() === "2" && [...symmetric].join() === "1,3,4" &&
        [...result].join() === "1,2,3,4" && Object.getPrototypeOf(result) === OriginalSet.prototype
    "#,
    );
}

#[test]
fn set_operations_validate_brand_and_full_set_like_record_in_order() {
    assert_script(
        r#"
        function throwsType(callback) { try { callback(); return false; } catch (e) { return e instanceof TypeError; } }
        const methods = ["union", "intersection", "difference", "symmetricDifference", "isSubsetOf", "isSupersetOf", "isDisjointFrom"];
        const set = new Set([1]);
        let checks = 0;
        for (const name of methods) {
            checks += throwsType(() => Set.prototype[name].call({}, set));
            checks += throwsType(() => Set.prototype[name].call(new Proxy(set, {}), set));
            checks += throwsType(() => set[name]([]));
            checks += throwsType(() => set[name]({size: 0, has() {}, keys: 1}));
            checks += throwsType(() => set[name]({size: NaN, has() {}, keys() {}}));
        }
        let order = "";
        try { set.union({get size() { order += "s"; return -1; }, get has() { order += "h"; }}); }
        catch (e) { if (e instanceof RangeError) order += "r"; }
        const fractional = set.isSupersetOf({size: -0.5, has() {}, keys() { return [].values(); }});
        checks === 35 && order === "sr" && fractional
    "#,
    );
}

#[test]
fn set_predicates_close_iterators_on_short_circuit_and_propagate_close_errors() {
    assert_script(
        r#"
        let closed = 0;
        function other(value, failure) {
            return {size: 0, has() {}, keys() { return {
                next() { return {done: false, value}; },
                return() { closed++; if (failure) throw failure; return {}; }
            }; }};
        }
        const set = new Set([1, 2]);
        const superset = set.isSupersetOf(other(3));
        const disjoint = set.isDisjointFrom(other(1));
        const failure = {};
        let propagated = false;
        try { set.isDisjointFrom(other(1, failure)); } catch (e) { propagated = e === failure; }
        let closedOnThrow = false;
        let stepped = false;
        try {
            set.union({size: 0, has() {}, keys() { return {
                next() { throw failure; }, return() { closedOnThrow = true; return {}; }
            }; }});
        } catch (e) { stepped = e === failure; }
        !superset && !disjoint && closed === 3 && propagated && stepped && !closedOnThrow
    "#,
    );
}

#[test]
fn map_insert_helpers_preserve_existing_values_and_canonicalize_keys() {
    assert_script(
        r#"
        const key = {};
        const map = new Map([["missing", undefined], [NaN, 4]]);
        let callbackKey;
        let calls = 0;
        const empty = map.getOrInsert("missing", 7);
        const nan = map.getOrInsert(NaN, 9);
        const zero = map.getOrInsertComputed(-0, value => { callbackKey = value; calls++; return 8; });
        const present = map.getOrInsertComputed(0, () => { calls++; return 9; });
        const object = map.getOrInsert(key, 10);
        empty === undefined && nan === 4 && zero === 8 && present === 8 && object === 10 &&
        Object.is(callbackKey, 0) && calls === 1 && map.size === 4 &&
        [...map.keys()][3] === key && map.get(key) === 10
    "#,
    );
}

#[test]
fn computed_map_insertions_handle_reentrancy_validation_and_exceptions() {
    assert_script(
        r#"
        const map = new Map([["existing", 1]]);
        let invalid = false;
        try { map.getOrInsertComputed("existing", null); } catch (e) { invalid = e instanceof TypeError; }
        let receiver;
        let argumentCount;
        const callback = new Proxy(function(key) {
            map.clear(); map.set("during", 4); map.set(key, 99); map.set("after", 5);
            return 7;
        }, {
            apply(target, thisArgument, argumentsList) {
                receiver = thisArgument; argumentCount = argumentsList.length;
                return Reflect.apply(target, thisArgument, argumentsList);
            }
        });
        const value = map.getOrInsertComputed("new", callback);
        const error = {};
        let propagated = false;
        try { map.getOrInsertComputed("failed", () => { map.set("side", 6); throw error; }); }
        catch (e) { propagated = e === error; }
        invalid && receiver === undefined && argumentCount === 1 && value === 7 &&
        map.get("new") === 7 && [...map.keys()].join() === "during,new,after,side" &&
        propagated && !map.has("failed")
    "#,
    );
}

#[test]
fn weak_map_insert_helpers_support_weak_keys_and_callback_reentrancy() {
    assert_script(
        r#"
        const map = new WeakMap();
        const key = {};
        const symbol = Symbol("local");
        let calls = 0;
        const first = map.getOrInsert(key, undefined);
        const second = map.getOrInsertComputed(key, () => { calls++; return 8; });
        const computed = map.getOrInsertComputed(symbol, value => { map.set(value, 9); return 10; });
        let invalid = 0;
        for (const key of [null, 1, "x", Symbol.for("registered")]) {
            for (const name of ["getOrInsert", "getOrInsertComputed"]) {
                try { map[name](key, () => 1); } catch (e) { if (e instanceof TypeError) invalid++; }
            }
        }
        first === undefined && second === undefined && calls === 0 && computed === 10 &&
        map.get(symbol) === 10 && invalid === 8
    "#,
    );
}

#[test]
fn regexp_escape_handles_ascii_context_whitespace_and_utf16_surrogates() {
    assert_script(
        r#"
        const punctuation = "^$\\.*+?()[]{}|/";
        const text = "foo.bar [a-z] (a/b)!\n";
        RegExp.escape("foo.bar") === "\\x66oo\\.bar" &&
        RegExp.escape("1abc") === "\\x31abc" &&
        RegExp.escape("-,=&!#%:;@~'`\"") === "\\x2d\\x2c\\x3d\\x26\\x21\\x23\\x25\\x3a\\x3b\\x40\\x7e\\x27\\x60\\x22" &&
        RegExp.escape("\t\n\v\f\r ") === "\\t\\n\\v\\f\\r\\x20" &&
        RegExp.escape("\u00a0\u2028\u2029\ufeff") === "\\xa0\\u2028\\u2029\\ufeff" &&
        RegExp.escape("\ud800x\udc00") === "\\ud800x\\udc00" &&
        RegExp.escape("😀") === "😀" && RegExp.escape("\u0085") === "\u0085" &&
        RegExp.escape("\0") === "\0" && RegExp.escape("") === "" &&
        new RegExp("^(?:" + RegExp.escape(text) + ")$", "u").test(text) &&
        new RegExp("^(?:" + RegExp.escape(punctuation) + ")$", "u").test(punctuation)
    "#,
    );
}

#[test]
fn regexp_escape_rejects_coercion_and_has_standard_method_metadata() {
    assert_script(
        r#"
        let invalid = 0;
        let coerced = false;
        for (const value of [undefined, null, 1, Symbol(), new String("x"), {toString() { coerced = true; return "x"; }}]) {
            try { RegExp.escape(value); } catch (e) { if (e instanceof TypeError) invalid++; }
        }
        const descriptor = Object.getOwnPropertyDescriptor(RegExp, "escape");
        invalid === 6 && !coerced && RegExp.escape.name === "escape" && RegExp.escape.length === 1 &&
        !descriptor.enumerable && descriptor.writable && descriptor.configurable
    "#,
    );
}

#[test]
fn uint8_codecs_round_trip_bytes_subviews_and_url_alphabet() {
    assert_script(
        r#"
        const bytes = [];
        for (let i = 0; i < 256; i++) bytes.push(i);
        const all = new Uint8Array(bytes);
        const view = new Uint8Array([11, 0, 251, 255, 16, 22]).subarray(1, 5);
        const url = view.toBase64({alphabet: "base64url", omitPadding: true});
        Uint8Array.fromHex(all.toHex()).toHex() === all.toHex() &&
        Uint8Array.fromBase64(all.toBase64()).toHex() === all.toHex() &&
        view.toHex() === "00fbff10" && view.toBase64() === "APv/EA==" &&
        view.toBase64({alphabet: "base64url"}) === "APv_EA==" && url === "APv_EA" &&
        Uint8Array.fromBase64(url, {alphabet: "base64url"}).toHex() === "00fbff10" &&
        Uint8Array.fromHex("aBcD01").toHex() === "abcd01" &&
        Uint8Array.fromBase64.call(null, "Zg==").toHex() === "66" &&
        Object.getPrototypeOf(Uint8Array.fromHex.call({}, "00")) === Uint8Array.prototype
    "#,
    );
}

#[test]
fn base64_decoding_obeys_strict_loose_and_streaming_final_chunk_rules() {
    assert_script(
        r#"
        function invalid(text, options) { try { Uint8Array.fromBase64(text, options); return false; } catch (e) { return e instanceof SyntaxError; } }
        let rejected = 0;
        for (const text of ["Z", "=", "Zg=", "Zm9v=", "Zg==x", "Zg===", "Zm8==", "Zg==\u00a0", "Z\vg=="]) rejected += invalid(text);
        Uint8Array.fromBase64("\t Z m 9v\nY g = = \r").toHex() === "666f6f62" &&
        Uint8Array.fromBase64("Zm8").toHex() === "666f" &&
        Uint8Array.fromBase64("Zh==").toHex() === "66" &&
        Uint8Array.fromBase64("Zm9v", {lastChunkHandling: "strict"}).toHex() === "666f6f" &&
        Uint8Array.fromBase64("Zm9vZ", {lastChunkHandling: "stop-before-partial"}).toHex() === "666f6f" &&
        Uint8Array.fromBase64("Zg=", {lastChunkHandling: "stop-before-partial"}).length === 0 &&
        Uint8Array.fromBase64("Z", {lastChunkHandling: "stop-before-partial"}).length === 0 &&
        invalid("Zh==", {lastChunkHandling: "strict"}) && invalid("Zm9=", {lastChunkHandling: "strict"}) &&
        invalid("Zg", {lastChunkHandling: "strict"}) && invalid("Z%", {lastChunkHandling: "stop-before-partial"}) &&
        invalid("/w==", {alphabet: "base64url"}) && invalid("_w==") && rejected === 9
    "#,
    );
}

#[test]
fn byte_decoders_report_consumed_input_and_preserve_outside_view_bytes() {
    assert_script(
        r#"
        const buffer = new Uint8Array([9, 9, 9, 9, 9, 9, 9]);
        const read = buffer.subarray(2, 5).setFromBase64("Zm9vYmFy");
        const short = new Uint8Array([9]);
        const stopped = short.setFromBase64("Zm9v");
        const padded = short.setFromBase64(" Zg== ");
        const partial = new Uint8Array(9).setFromBase64("Zm9v Zg", {lastChunkHandling: "stop-before-partial"});
        const hex = new Uint8Array(2);
        const hexRead = hex.setFromHex("aabbcc");
        const zero = new Uint8Array(0).setFromBase64("!invalid");
        read.read === 4 && read.written === 3 && buffer.toHex() === "0909666f6f0909" &&
        stopped.read === 0 && stopped.written === 0 && short[0] === 102 &&
        padded.read === 6 && padded.written === 1 &&
        partial.read === 4 && partial.written === 3 &&
        hexRead.read === 4 && hexRead.written === 2 && hex.toHex() === "aabb" &&
        zero.read === 0 && zero.written === 0
    "#,
    );
}

#[test]
fn byte_decoders_write_complete_chunks_before_syntax_errors() {
    assert_script(
        r#"
        const base64 = new Uint8Array(7).fill(9);
        const strict = new Uint8Array(7).fill(9);
        const hex = new Uint8Array(4).fill(9);
        const odd = new Uint8Array(3).fill(9);
        let errors = 0;
        try { base64.setFromBase64("Zm9v!!!!"); } catch (e) { if (e instanceof SyntaxError) errors++; }
        try { strict.setFromBase64("Zm9vZh==", {lastChunkHandling: "strict"}); } catch (e) { if (e instanceof SyntaxError) errors++; }
        try { hex.setFromHex("ff00zz"); } catch (e) { if (e instanceof SyntaxError) errors++; }
        try { odd.setFromHex("ff0"); } catch (e) { if (e instanceof SyntaxError) errors++; }
        try { new Uint8Array(0).setFromHex("a"); } catch (e) { if (e instanceof SyntaxError) errors++; }
        errors === 5 && base64.toHex() === "666f6f09090909" && strict.toHex() === "666f6f09090909" &&
        hex.toHex() === "ff000909" && odd.toHex() === "090909"
    "#,
    );
}

#[test]
fn byte_codec_validation_rechecks_detachment_after_options_and_rejects_coercion() {
    assert_script(
        r#"
        function typeError(callback) { try { callback(); return false; } catch (e) { return e instanceof TypeError; } }
        let coerced = false;
        let rejected = 0;
        for (const value of [null, 5, new String("ff"), {toString() { coerced = true; return "ff"; }}]) {
            rejected += typeError(() => Uint8Array.fromHex(value));
        }
        for (const options of [null, true, "base64", 7]) rejected += typeError(() => Uint8Array.fromBase64("", options));
        rejected += typeError(() => Uint8Array.prototype.toHex.call(new Uint8ClampedArray(0)));
        rejected += typeError(() => Uint8Array.prototype.toHex.call(new Proxy(new Uint8Array(0), {})));
        rejected += typeError(() => Uint8Array.fromBase64("", {alphabet: {toString() { coerced = true; return "base64"; }}}));
        const source = new Uint8Array([1]);
        let order = "";
        const detached = typeError(() => source.toBase64({
            get alphabet() { order += "a"; structuredClone(source.buffer, {transfer: [source.buffer]}); return "base64"; },
            get omitPadding() { order += "p"; return true; }
        }));
        const target = new Uint8Array([2]);
        const writeDetached = typeError(() => target.setFromBase64("AA==", {
            get alphabet() { order += "b"; return "base64"; },
            get lastChunkHandling() { order += "c"; structuredClone(target.buffer, {transfer: [target.buffer]}); return "loose"; }
        }));
        rejected === 11 && !coerced && detached && writeDetached && order === "apbc"
    "#,
    );
}

#[test]
fn precise_sum_accumulates_exactly_before_one_rounding() {
    assert_script(
        r#"
        const max = Number.MAX_VALUE;
        const tiny = Number.MIN_VALUE;
        Math.sumPrecise([1e16, 1, -1e16]) === 1 &&
        Math.sumPrecise([max, max, -max]) === max &&
        Math.sumPrecise([max, max, -max, -max, tiny]) === tiny &&
        Math.sumPrecise([max, max]) === Infinity &&
        Math.sumPrecise([-max, -max]) === -Infinity &&
        Math.sumPrecise([1, 2 ** -53]) === 1 &&
        Math.sumPrecise([1, 2 ** -53, tiny]) === 1 + 2 ** -52 &&
        Math.sumPrecise([1, 2 ** -53, -tiny]) === 1 &&
        Math.sumPrecise([-1, -(2 ** -53), -tiny]) === -1 - 2 ** -52 &&
        Math.sumPrecise([max, 2 ** 970]) === Infinity &&
        Math.sumPrecise([max, 2 ** 970, -tiny]) === max &&
        Math.sumPrecise(new Set([1, 2, 3])) === 6
    "#,
    );
}

#[test]
fn precise_sum_preserves_zero_rules_and_validates_all_elements_after_nan() {
    assert_script(
        r#"
        let closed = 0;
        let errors = 0;
        function* values(first) { try { yield first; yield "1"; } finally { closed++; } }
        for (const first of [NaN, Infinity, 0]) {
            try { Math.sumPrecise(values(first)); } catch (e) { if (e instanceof TypeError) errors++; }
        }
        for (const value of [1n, new Number(1), undefined, null]) {
            try { Math.sumPrecise([value]); } catch (e) { if (e instanceof TypeError) errors++; }
        }
        let closedOnThrow = false;
        const failure = {};
        let propagated = false;
        try { Math.sumPrecise({[Symbol.iterator]() { return {
            next() { throw failure; }, return() { closedOnThrow = true; return {}; }
        }; }}); } catch (e) { propagated = e === failure; }
        Object.is(Math.sumPrecise([]), -0) && Object.is(Math.sumPrecise([-0, -0]), -0) &&
        Object.is(Math.sumPrecise([-0, 0]), 0) && Object.is(Math.sumPrecise([-1, 1]), 0) &&
        Number.isNaN(Math.sumPrecise([Infinity, -Infinity])) && Number.isNaN(Math.sumPrecise([NaN])) &&
        Math.sumPrecise([Infinity, 1]) === Infinity && Math.sumPrecise([-Infinity, -1]) === -Infinity &&
        closed === 3 && errors === 7 && propagated && !closedOnThrow
    "#,
    );
}

#[test]
fn added_ecmascript_methods_have_standard_names_lengths_and_descriptors() {
    assert_script(
        r#"
        const entries = [
            [Set.prototype, "union", 1], [Set.prototype, "intersection", 1],
            [Set.prototype, "difference", 1], [Set.prototype, "symmetricDifference", 1],
            [Set.prototype, "isSubsetOf", 1], [Set.prototype, "isSupersetOf", 1],
            [Set.prototype, "isDisjointFrom", 1], [Map.prototype, "getOrInsert", 2],
            [Map.prototype, "getOrInsertComputed", 2], [WeakMap.prototype, "getOrInsert", 2],
            [WeakMap.prototype, "getOrInsertComputed", 2], [RegExp, "escape", 1],
            [Uint8Array, "fromBase64", 1], [Uint8Array, "fromHex", 1],
            [Uint8Array.prototype, "toBase64", 0], [Uint8Array.prototype, "toHex", 0],
            [Uint8Array.prototype, "setFromBase64", 1], [Uint8Array.prototype, "setFromHex", 1],
            [Math, "sumPrecise", 1]
        ];
        entries.every(entry => {
            const object = entry[0], name = entry[1], length = entry[2];
            const property = Object.getOwnPropertyDescriptor(object, name);
            const fn = property.value;
            const arity = Object.getOwnPropertyDescriptor(fn, "length");
            return fn.name === name && fn.length === length && !property.enumerable && property.writable &&
                property.configurable && !arity.writable && !arity.enumerable && arity.configurable;
        })
    "#,
    );
}

#[test]
fn buffer_transfer_detaches_views_and_preserves_the_wasm_memory_buffer() {
    let mut page = hayate::js::ScriptPage::parse("", hayate::js::Limits::default());
    let value = page
        .evaluate(
            r#"
            const source = new Uint8Array([5, 12]);
            const destination = new Uint8Array(source.buffer.transfer(3));
            const memory = new WebAssembly.Memory({initial: 1});
            let protectedBuffer = false;
            try { memory.buffer.transfer(); } catch (error) {
                protectedBuffer = error instanceof TypeError;
            }
            const input = new Uint8Array([65]);
            const decoded = new TextDecoder().decode(input, {
                get stream() { input.buffer.transfer(0); return false; }
            });
            protectedBuffer && memory.buffer.byteLength === 65536 &&
                source.byteLength === 0 && destination.join() === '5,12,0' && decoded === ''
        "#,
        )
        .unwrap();
    assert_eq!(value, hayate::js::Value::Boolean(true));
}
