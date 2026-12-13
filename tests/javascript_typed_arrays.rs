use hayate::js::{Realm, Value};

fn check(expression: &str) {
    assert_eq!(
        Realm::default().evaluate(expression).unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn bigint_views_preserve_low_bits_and_data_view_byte_order() {
    check(
        r#"
        const a = new BigInt64Array([2n ** 128n - 1n, -(2n ** 63n), true, "9007199254740993"]);
        const u = new BigUint64Array(a.buffer);
        const v = new DataView(a.buffer);
        v.setBigUint64(16, 0x0123456789abcdefn, true);
        let errors = 0;
        try { u[0] = 1; } catch (e) { if (e instanceof TypeError) ++errors; }
        try { a.set(new Int32Array(0)); } catch (e) { if (e instanceof TypeError) ++errors; }
        try { new Uint8Array(new BigInt64Array(0)); } catch (e) { if (e instanceof TypeError) ++errors; }
        errors === 3 && a[0] === -1n && u[0] === 2n ** 64n - 1n &&
        u[1] === 2n ** 63n && a[3] === 9007199254740993n &&
        v.getBigInt64(16, false) === -0x1032547698badcffn && v.getBigUint64(16, true) === 0x0123456789abcdefn;
    "#,
    );
}

#[test]
fn typed_callbacks_use_intrinsic_length_species_and_numeric_sort() {
    check(
        r#"
        const a = Uint8Array.from(new Set([10, 2, 3]));
        Object.defineProperty(a, 'length', {value:1});
        a.constructor = { [Symbol.species]: Uint16Array };
        const mapped = a.map(v => v * 100);
        const kept = a.filter(v => v > 2);
        const reversed = a.toReversed();
        const nums = new Float64Array([NaN, 10, -0, 0, 2]).sort();
        mapped instanceof Uint16Array && mapped.join() === '1000,200,300' &&
        kept instanceof Uint16Array && kept.join() === '10,3' &&
        reversed instanceof Uint8Array && reversed.join() === '3,2,10' &&
        Object.is(nums[0], -0) && Object.is(nums[1], 0) && nums[2] === 2 && nums[3] === 10 &&
        Number.isNaN(nums[4]) && a.with(-1, 9).join() === '10,2,9';
    "#,
    );
}

#[test]
fn copy_within_handles_holes_overlap_and_raw_float_bits() {
    check(
        r#"
        const sparse = [1, , 3, 4];
        sparse.copyWithin(1,0,3);
        const bits = Uint32Array.of(0x7fc12345, 0x80000000, 3);
        const floats = new Float32Array(bits.buffer);
        floats.copyWithin(1, 0, 2);
        const a = Uint8Array.of(0,1,2,3,4);
        a.subarray(2).set(a.subarray(1,4));
        sparse[1] === 1 && !(2 in sparse) && sparse[3] === 3 &&
        bits[1] === 0x7fc12345 && bits[2] === 0x80000000 && a.join() === '0,1,1,2,3';
    "#,
    );
}

#[test]
fn typed_set_observes_partial_writes_and_iterator_errors() {
    check(
        r#"
        const target = new Uint8Array(3);
        let caught = false;
        try {
            target.set({length: 2, 0: 17, get 1() { throw target[0]; }});
        } catch (e) { caught = e === 17; }
        let invalid = false;
        try { Uint8Array.prototype.map.call([], x => x); } catch (e) { invalid = e instanceof TypeError; }
        let iter = false;
        try { new Uint8Array({ [Symbol.iterator]() { throw 42; } }); } catch (e) { iter = e === 42; }
        invalid && caught && iter && target[0] === 17;
    "#,
    );
}

#[test]
fn resizing_updates_tracking_views_and_recovers_fixed_views() {
    check(
        r#"
        const b = new ArrayBuffer(8, {maxByteLength:16});
        const tail = new Uint16Array(b, 2);
        const fixed = new Uint16Array(b, 2, 3);
        const bytes = new DataView(b, 2);
        fixed.set([1,2,3]);
        const sub = tail.subarray(1);
        const it = fixed.values();
        b.resize(5);
        let invalid = false;
        try { it.next(); } catch (e) { invalid = e instanceof TypeError; }
        const shrunk = tail.length === 1 && fixed.length === 0 && fixed.byteOffset === 0 &&
            fixed[0] === undefined && bytes.byteLength === 3 && sub.length === 0;
        b.resize(12);
        invalid && shrunk && b.resizable && b.maxByteLength === 16 && tail.length === 5 &&
            sub.length === 4 && bytes.byteLength === 10 && fixed.length === 3 &&
            fixed[0] === 1 && fixed[2] === 0 && tail[4] === 0;
    "#,
    );
}

#[test]
fn conversion_can_resize_a_buffer_before_the_write() {
    check(
        r#"
        const b = new ArrayBuffer(4, {maxByteLength:8});
        const v = new Uint8Array(b);
        v.set([1,2,3,4]);
        const result = v.with(0, {valueOf(){ b.resize(1); return 5; }});
        b.resize(4);
        v.copyWithin(1, {valueOf(){ b.resize(2); return 0; }});
        const clone = structuredClone(v);
        clone.buffer.resize(5);
        const fixed = b.transferToFixedLength();
        result.join() === '5,0,0,0' && fixed.byteLength === 2 && !fixed.resizable &&
            b.detached && clone.length === 5 && clone.join() === '1,1,0,0,0';
    "#,
    );
}

#[test]
fn numeric_keys_do_not_fall_back_to_inherited_properties() {
    check(
        r#"
        const v = Uint8Array.of(1,2);
        Uint8Array.prototype['-1'] = 123;
        let conversions = 0;
        v['-1'] = {valueOf(){ conversions++; return 42; }};
        v['01'] = 'ordinary';
        Object.defineProperty(v,'1',{value:260});
        v[1] === 4 && !('-1' in v) && v['-1'] === undefined && conversions === 1 &&
            v['01'] === 'ordinary' && !Reflect.defineProperty(v, '-0', {value:2}) &&
            !Reflect.defineProperty(v, '1.5', {value:2}) && !Reflect.defineProperty(v, '1', {writable:false});
    "#,
    );
}

#[test]
fn array_buffer_slice_rechecks_the_source_after_species_construction() {
    check(
        r#"
        const b = new ArrayBuffer(4, {maxByteLength:8});
        new Uint8Array(b).set([1,2,3,4]);
        const copy = b.slice(-3,-1);
        b.constructor = { [Symbol.species]: function(n){ b.resize(2); return new ArrayBuffer(n); } };
        const shrunk = b.slice(1);
        !copy.resizable && new Uint8Array(copy).join() === '2,3' &&
            new Uint8Array(shrunk).join() === '2,0,0';
    "#,
    );
}
