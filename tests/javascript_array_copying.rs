//! ECMA-262 change-array-by-copy algorithms:
//! https://tc39.es/ecma262/2026/multipage/indexed-collections.html
use hayate::js::{Realm, Value};

fn check(source: &str) {
    assert_eq!(
        Realm::default().evaluate(source).unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn to_reversed_preserves_sparse_positions_and_creates_dense_properties() {
    check(
        r#"
        const source = [0, , 2, ,];
        const result = source.toReversed();
        result.length === 4 && result.join('|') === '|2||0' &&
        Object.keys(result).join(',') === '0,1,2,3' &&
        !(1 in source) && !(3 in source) && source[0] === 0
    "#,
    );
}

#[test]
fn with_preserves_sparse_positions_except_the_replacement() {
    check(
        r#"
        const source = [0, , 2, ,];
        const result = source.with(1, 9);
        result.join('|') === '0|9|2|' && result.length === 4 &&
        Object.keys(result).join(',') === '0,1,2,3' && !(1 in source)
    "#,
    );
}

#[test]
fn to_spliced_does_not_slice_a_compressed_sparse_array() {
    check(
        r#"
        const source = [, 1, , 3];
        const result = source.toSpliced(3, 0, 9);
        result.length === 5 && result.join('|') === '|1||9|3' &&
        Object.keys(result).join(',') === '0,1,2,3,4' && !(0 in source)
    "#,
    );
}

#[test]
fn to_spliced_distinguishes_omitted_arguments_from_explicit_undefined() {
    check(
        r#"
        const source = [1, 2, 3];
        source.toSpliced().join(',') === '1,2,3' &&
        source.toSpliced(undefined).length === 0 &&
        source.toSpliced(1).join(',') === '1' &&
        source.toSpliced(1, undefined, 9).join(',') === '1,9,2,3' &&
        source.toSpliced(1, NaN, 9).join(',') === '1,9,2,3'
    "#,
    );
}

#[test]
fn with_rejects_out_of_range_indices_before_reading_elements() {
    check(
        r#"
        let reads = 0, errors = 0;
        const source = { length: 3, get 0() { reads++; return 0; } };
        for (const index of [-4, -Infinity, 3, Infinity]) {
            try { Array.prototype.with.call(source, index, 9); }
            catch (error) { if (error instanceof RangeError) errors++; }
        }
        errors === 4 && reads === 0
    "#,
    );
}

#[test]
fn with_coerces_the_index_before_reading_and_skips_the_replaced_getter() {
    check(
        r#"
        const log = [];
        const source = {
            get length() { log.push('length'); return 3; },
            get 0() { log.push('get0'); return 'a'; },
            get 1() { throw 'replaced element must not be read'; },
            get 2() { log.push('get2'); return 'c'; }
        };
        const index = { valueOf() { log.push('index'); return -2; } };
        const result = Array.prototype.with.call(source, index, 'b');
        result.join('') === 'abc' && log.join(',') === 'length,index,get0,get2'
    "#,
    );
}

#[test]
fn to_spliced_coerces_arguments_before_reading_and_skips_deleted_getters() {
    check(
        r#"
        const log = [];
        const source = {
            get length() { log.push('length'); return 3; },
            get 0() { log.push('get0'); return 'a'; },
            get 1() { throw 'deleted element must not be read'; },
            get 2() { log.push('get2'); return 'c'; }
        };
        const start = { valueOf() { log.push('start'); return 1; } };
        const count = { valueOf() { log.push('count'); return 1; } };
        const result = Array.prototype.toSpliced.call(source, start, count, 'b');
        result.join('') === 'abc' && log.join(',') === 'length,start,count,get0,get2'
    "#,
    );
}

#[test]
fn to_reversed_reads_source_properties_in_descending_order() {
    check(
        r#"
        let log = '';
        const source = {
            length: 3,
            get 0() { log += '0'; return 'a'; },
            get 1() { log += '1'; return 'b'; },
            get 2() { log += '2'; return 'c'; }
        };
        const result = Array.prototype.toReversed.call(source);
        result.join('') === 'cba' && log === '210'
    "#,
    );
}

#[test]
fn to_sorted_checks_its_comparator_before_observing_the_receiver() {
    check(
        r#"
        let read = false, caught = false;
        const source = { get length() { read = true; throw 'length'; } };
        try { Array.prototype.toSorted.call(source, 42); }
        catch (error) { caught = error instanceof TypeError; }
        caught && !read
    "#,
    );
}

#[test]
fn copying_methods_get_every_surviving_index_without_has_property_queries() {
    check(
        r#"
        let gets = '';
        const source = new Proxy({0: 3, 2: 1, length: 3}, {
            has() { throw 'HasProperty is not part of copying'; },
            get(target, key) {
                if (key !== 'length') gets += key;
                return Reflect.get(target, key);
            }
        });
        const reversed = Array.prototype.toReversed.call(source);
        const a = gets; gets = '';
        const sorted = Array.prototype.toSorted.call(source);
        const b = gets; gets = '';
        const replaced = Array.prototype.with.call(source, 1, 2);
        const c = gets; gets = '';
        const spliced = Array.prototype.toSpliced.call(source, 1, 1, 2);
        a === '210' && b === '012' && c === '02' && gets === '02' &&
        reversed.join(',') === '1,,3' && sorted.join(',') === '1,3,' &&
        replaced.join(',') === '3,2,1' && spliced.join(',') === '3,2,1'
    "#,
    );
}

#[test]
fn copying_methods_validate_array_length_before_index_access() {
    check(
        r#"
        let reads = 0, errors = 0;
        const source = { length: 4294967296, get 0() { reads++; return 1; } };
        for (const method of ['toReversed', 'toSorted', 'toSpliced', 'with']) {
            try {
                if (method === 'with') Array.prototype.with.call(source, 0, 1);
                else Array.prototype[method].call(source);
            }
            catch (error) { if (error instanceof RangeError) errors++; }
        }
        errors === 4 && reads === 0
    "#,
    );
}

#[test]
fn to_spliced_can_remove_a_huge_range_without_materializing_it() {
    check(
        r#"
        const source = { length: 4294967296, 4294967295: 'last' };
        const result = Array.prototype.toSpliced.call(source, 0, 4294967295);
        result.length === 1 && result[0] === 'last'
    "#,
    );
}

#[test]
fn copying_methods_ignore_species_and_keep_the_required_function_lengths() {
    check(
        r#"
        const source = [3, 1, 2];
        Object.defineProperty(source, 'constructor', { get() { throw 'species'; } });
        const results = [source.toReversed(), source.toSorted(), source.toSpliced(1, 1), source.with(1, 9)];
        results.every(result => Object.getPrototypeOf(result) === Array.prototype) &&
        Array.prototype.toReversed.length === 0 && Array.prototype.toSorted.length === 1 &&
        Array.prototype.toSpliced.length === 2 && Array.prototype.with.length === 2
    "#,
    );
}

#[test]
fn packed_copies_keep_default_attributes_and_recheck_after_coercion() {
    check(
        r#"
        const a = [1,2,3];
        const b = a.toSpliced(1,1,4,5);
        const c = b.toReversed();
        const d = Object.getOwnPropertyDescriptor(c, '0');
        const changed = a.toSpliced({valueOf() {
            Object.defineProperty(a, '2', {get(){return 9;}});
            return 1;
        }},1);
        d.enumerable && d.writable && d.configurable && d.value === 3 &&
        b.join() === '1,4,5,3' && c.join() === '3,5,4,1' && changed.join() === '1,9'
    "#,
    );
}

#[test]
fn projected_copies_preserve_observable_reads_and_argument_order() {
    check(
        r#"
        function rev(a,k) { return a.toReversed()[k]; }
        function edit(a,k,start,del) { return a.toSpliced(start,del,7,8)[k]; }
        const a = [1,2,3,4];
        if (rev(a,1)!==3 || edit(a,0,-3,2)!==1 || edit(a,1,-3,2)!==7 ||
            edit(a,2,-3,2)!==8 || edit(a,3,-3,2)!==4) throw 'position';
        let calls = 0;
        const change = { valueOf(){ calls++; a[3]=9; return 1; } };
        if (edit(a,3,change,2)!==9 || calls!==1) throw 'coercion';
        Object.defineProperty(a,'1',{get(){calls++;return 99;}});
        if (rev(a,0)!==9 || calls!==2) throw 'getter';
        const b = [1,2];
        b.toReversed = function(){return [this.length+7];};
        if (rev(b,0)!==9) throw 'override';
        Object.defineProperty(Array.prototype,'6',{get(){return this.length;}});
        rev([3,4],6)===2
    "#,
    );
}

#[test]
fn large_dense_arrays_enumerate_copy_and_preserve_hole_semantics() {
    check(
        r#"
        const a = [];
        for (let i = 0; i < 4100; i++) a.push(i);
        a[4096] = { x: 12 };
        const keys = Object.keys(a);
        const b = a.toReversed();
        const c = a.toSpliced(4097, 1, 42);
        const d = [...a];
        delete a[4097];
        Array.prototype[4097] = 75;
        keys.length === 4100 && keys[4096] === '4096' && keys[4099] === '4099' &&
        b[3].x === 12 && b[4099] === 0 && c[4097] === 42 && d[4097] === 4097 &&
        !Object.hasOwn(a, '4097') && a[4097] === 75 && a.toReversed()[2] === 75
    "#,
    );
}

#[test]
fn gc_traces_objects_beyond_cached_indices() {
    let mut realm = Realm::default();
    realm
        .evaluate("var a = []; for (var i = 0; i < 4096; i++) a.push(i); a.push({x: 42});")
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm.evaluate("a[4096].x + a['4096'].x").unwrap(),
        Value::Number(84.0)
    );
}
