use hayate::js::{Realm, Value};

#[test]
fn sort_is_stable_and_keeps_undefined_before_holes() {
    let value = Realm::default()
        .evaluate(
            r#"
        const items = [{id:'a', n:2}, {id:'b', n:1}, {id:'c', n:2}, , undefined];
        const returned = items.sort((a, b) => a.n - b.n);
        const numbers = [12, 5, 1].sort();
        const generic = {0:'z', 2:'a', length:3};
        Array.prototype.sort.call(generic);
        const locked = [2, 1];
        Object.defineProperty(locked, '0', {writable:false});
        let rejection = false;
        try { locked.sort(); } catch (error) { rejection = error instanceof TypeError; }
        returned === items && items[0].id === 'b' && items[1].id === 'a' &&
            items[2].id === 'c' && 3 in items && items[3] === undefined && !(4 in items) &&
            numbers.join(',') === '1,12,5' &&
            generic[0] === 'a' && generic[1] === 'z' && !(2 in generic) && rejection
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn array_methods_handle_holes_inherited_values_and_mutation() {
    let result = Realm::default()
        .evaluate(r#"
            const sparse = [, 2, , 4];
            const inherited = {2: 3};
            Object.setPrototypeOf(inherited, Array.prototype);
            Object.setPrototypeOf(sparse, inherited);
            const receiver = {factor: 10};
            const mapped = sparse.map(function (value, index, source) {
                if (source !== sparse) throw Error('source');
                if (index === 1) sparse.push(9);
                return this.factor * value;
            }, receiver);
            const visited = [];
            sparse.forEach((value, index) => visited.push(index));
            const result = sparse.reduceRight((total, value) => total + value, '');
            let failed = false;
            try { [,].reduce((a, b) => a + b); } catch (error) { failed = error instanceof TypeError; }
            mapped.length === 4 && !(0 in mapped) && mapped[1] === 20 && mapped[2] === 30 &&
            sparse.filter(n => n >= 4).join(',') === '4,9' &&
            sparse.findIndex(n => n === undefined) === 0 &&
            sparse.findLastIndex(n => n < 4) === 2 &&
            sparse.findLast(n => n < 4) === 3 && sparse.find(n => n > 9) === undefined &&
            sparse.some(n => n === 3) && sparse.every(n => n > 0) &&
            sparse.at(-1) === 9 && sparse.at(Infinity) === undefined &&
            sparse.includes(undefined) && !sparse.includes(undefined, -2) &&
            [NaN].includes(NaN) && [NaN].indexOf(NaN) === -1 &&
            sparse.indexOf(undefined) === -1 && sparse.indexOf(3, -3) === 2 &&
            visited.join(',') === '1,2,3,4' && result === '9432' && failed &&
            Array.prototype.map.call('ab', x => x + x).join(',') === 'aa,bb' &&
            Array.prototype.reduce.call({0: 2, 2: 4, length: 3}, (a,b) => a + b) === 6
        "#)
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
#[test]
fn array_mutators_accept_array_like_receivers_and_splice_preserves_holes() {
    let result = hayate::js::Realm::default()
        .evaluate(
            r#"
            const object = { 0: 'first', length: 1 };
            const size = Array.prototype.push.call(object, 'second');
            const joined = Array.prototype.join.call(object, '/');
            const popped = Array.prototype.pop.call(object);
            const array = [0, , 2, 3];
            const removed = array.splice(1, 2, 'a', 'b', 'c');
            const tail = array.splice(-2);
            const empty = array.splice();
            const generic = Array.prototype.splice.call(object, 0, 1, 'new');
            const queue = ['head', , 'tail'];
            const first = queue.shift();
            const copy = queue.slice();
            const queueSize = queue.unshift('next');
            const reversed = {0: 'left', 2: 'right', length: 4};
            const receiver = Array.prototype.reverse.call(reversed);
            size === 2 && joined === 'first/second' && popped === 'second' &&
                object.length === 1 && !('1' in object) && object[0] === 'new' &&
                generic[0] === 'first' && empty.length === 0 &&
                removed.length === 2 && !(0 in removed) && removed[1] === 2 &&
                tail.join(',') === 'c,3' && array.join(',') === '0,a,b' &&
                first === 'head' && !(0 in copy) && copy[1] === 'tail' &&
                queueSize === 3 && queue[0] === 'next' && !(1 in queue) && queue[2] === 'tail' &&
                receiver === reversed && !(0 in reversed) && reversed[1] === 'right' &&
                !(2 in reversed) && reversed[3] === 'left'
        "#,
        )
        .unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
}
#[test]
fn array_from_supports_iterables_and_closes_on_mapper_failure() {
    let result = hayate::js::Realm::default()
        .evaluate(
            r#"
        let closed = false;
        const input = {
            [Symbol.iterator]() {
                return {
                    next() { return { value: 2, done: false }; },
                    return() { closed = true; return {}; }
                };
            }
        };
        try { Array.from(input, () => { throw 42; }); } catch (error) {}
        class List extends Array {}
        const items = List.from({0: 'a', 1: 'b', length: 2}, (item, index) => item + index);
        closed && items instanceof List && items.join(',') === 'a0,b1' &&
            Array.from('🙂').length === 1
    "#,
        )
        .unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
}
