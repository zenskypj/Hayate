use hayate::js::{Realm, Value};

#[test]
fn keyed_collections_use_same_value_zero_and_object_identity() {
    let result = Realm::default()
        .evaluate(
            r#"
            const ref = {};
            const set = new Set([NaN, NaN, -0, 0, ref, {}, ref]);
            const map = new Map([[NaN, 1], [NaN, 2], [ref, 3], [0, 4]]);
            const size = Object.getOwnPropertyDescriptor(Set.prototype, "size");
            set.size === 4 && set.has(NaN) && set.has(-0) && !set.has({}) &&
            set.add(ref) === set && map.size === 3 && map.get(NaN) === 2 &&
            map.get(ref) === 3 && map.get(-0) === 4 && map.set(ref, 5) === map &&
            map.get(ref) === 5 && !size.enumerable && size.get.call(set) === 4 &&
            Set.prototype.keys === Set.prototype.values
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn iterators_and_callbacks_observe_mutations_in_insertion_order() {
    let result = Realm::default()
        .evaluate(
            r#"
            const set = new Set([1, 2, 3]);
            const iterator = set.values();
            const first = iterator.next();
            set.delete(2);
            set.add(4);
            const rest = [...iterator];
            set.add(5);
            const done = iterator.next();
            const map = new Map([[1, "a"], [2, "b"]]);
            let order = "";
            const context = {prefix: "*"};
            map.forEach(function(value, key, owner) {
                order += this.prefix + key + value;
                if (key === 1) {
                    owner.clear();
                    owner.set(3, "c");
                }
            }, context);
            let joined = "";
            for (const entry of map) joined += entry[0] + entry[1];
            first.value === 1 && !first.done && rest.join(",") === "3,4" &&
            done.done && done.value === undefined && order === "*1a*3c" &&
            joined === "3c" && new Set("😀😀").size === 1
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
