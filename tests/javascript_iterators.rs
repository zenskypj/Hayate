use hayate::js::{Limits, Realm, Value};

fn check(source: &str) -> Value {
    Realm::new(Limits::default()).evaluate(source).unwrap()
}

#[test]
fn iterator_helpers_are_lazy_and_composable() {
    assert_eq!(
        check(
            r#"
        const doubled = [1, 2, 3].values().map((value) => value * 2).toArray();
        const evens = [1, 2, 3, 4, 5].values().filter((value) => value % 2 === 0).toArray();
        const taken = [1, 2, 3, 4, 5].values().take(2).toArray();
        const dropped = [1, 2, 3, 4, 5].values().drop(3).toArray();
        const flat = [1, 2].values().flatMap((value) => [value, value * 10]).toArray();
        const sum = [1, 2, 3].values().reduce((total, value) => total + value);
        const seeded = [1, 2, 3].values().reduce((total, value) => total + value, 10);
        const some = [1, 2, 3].values().some((value) => value === 2);
        const every = [1, 2, 3].values().every((value) => value > 0);
        const found = [1, 2, 3].values().find((value) => value > 1);
        const visited = [];
        [4, 5].values().forEach((value, index) => visited.push(index + ':' + value));
        doubled.join(',') === '2,4,6' && evens.join(',') === '2,4' &&
            taken.join(',') === '1,2' && dropped.join(',') === '4,5' &&
            flat.join(',') === '1,10,2,20' && sum === 6 && seeded === 16 &&
            some && every && found === 2 && visited.join(' ') === '0:4 1:5'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn iterator_from_concat_and_prototype_identity_match_the_language() {
    assert_eq!(
        check(
            r#"
        const fromIterable = Iterator.from([1, 2]).map((value) => value + 1).toArray();
        const fromIterator = Iterator.from([1, 2].values()).toArray();
        const concatenated = Iterator.concat([1, 2], Object('ab'), [3]).toArray();
        const errors = [];
        for (const use of [
            () => [1].values().map(),
            () => [1].values().take(-1),
            () => [].values().reduce((total, value) => total + value),
            () => Iterator.from(null),
            () => Iterator.concat('ab'),
        ]) {
            try { use(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        const object = [1, 2].values().map((value) => value);
        fromIterable.join(',') === '2,3' && fromIterator.join(',') === '1,2' &&
            concatenated.join(',') === '1,2,a,b,3' &&
            object instanceof Iterator && typeof Iterator === 'function' &&
            Object.prototype.toString.call(object) === '[object Iterator Helper]' &&
            object.next().value === 1 &&
            errors.join(',') === 'TypeError,RangeError,TypeError,TypeError,TypeError'
        "#,
        ),
        Value::Boolean(true)
    );
}
#[test]
fn iterator_join_includes_chunks_and_windows() {
    assert_eq!(
        check(
            r#"
        const joined = [1, 2, 3].values().join('-');
        const empty = [].values().join();
        const skipped = [1, 2, 3].values().includes(1, 1);
        const found = [1, 2, 3].values().includes(2, 1);
        const chunks = [1, 2, 3, 4, 5].values().chunks(2).toArray().map((chunk) => chunk.join(''));
        const windows = [1, 2, 3, 4].values().windows(2).toArray().map((chunk) => chunk.join(''));
        const partial = [1, 2, 3].values().windows(2, 'allow-partial')
            .toArray().map((chunk) => chunk.join(''));
        const errors = [];
        for (const use of [
            () => [1].values().chunks(0),
            () => [1].values().chunks('2'),
            () => [1].values().windows(2, 'bad'),
            () => [1].values().includes(1, -1),
            () => [1].values().includes(1, 1.5),
        ]) {
            try { use(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        joined === '1-2-3' && empty === '' && skipped === false && found === true &&
            chunks.join('|') === '12|34|5' && windows.join('|') === '12|23|34' &&
            partial.join('|') === '12|23|3' &&
            errors.join(',') === 'RangeError,TypeError,TypeError,RangeError,TypeError'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn iterator_subclasses_can_call_super() {
    assert_eq!(
        check(
            r#"
        class Numbers extends Iterator {
            constructor() { super(); this.value = 0; }
            next() { return this.value < 3 ? {done: false, value: this.value++} : {done: true}; }
        }
        const numbers = new Numbers();
        let throws = false;
        try { new Iterator(); } catch (error) { throws = error.name === 'TypeError'; }
        numbers instanceof Iterator && numbers instanceof Numbers &&
            numbers.map((value) => value * 2).toArray().join(',') === '0,2,4' &&
            throws
        "#,
        ),
        Value::Boolean(true)
    );
}
