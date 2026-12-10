use hayate::js::{Realm, Value};

#[test]
fn symbols_have_identity_and_are_not_string_keys() {
    let result = Realm::default()
        .evaluate(
            r#"
            const a = Symbol('key');
            const b = Symbol('key');
            const registered = Symbol.for('key');
            const object = { 2: 'numeric', 'Symbol(key)': 'string', [a]: 'symbol' };
            Object.defineProperty(object, b, { get() { return this[a] + '!'; } });
            const child = Object.create(object);
            const own = Object.getOwnPropertySymbols(object);
            const all = Reflect.ownKeys(object);
            const strings = [];
            for (const key in object) strings.push(key);
            const map = new Map([[a, 1], [b, 2]]);
            let constructionThrows = false;
            let coercionThrows = false;
            try { new Symbol(); } catch (error) { constructionThrows = error instanceof TypeError; }
            try { '' + a; } catch (error) { coercionThrows = error instanceof TypeError; }
            typeof a === 'symbol' && a !== b && Boolean(a) &&
                a.description === 'key' && Symbol().description === undefined &&
                Symbol('').description === '' && Symbol.keyFor(a) === undefined &&
                registered === Symbol.for('key') && Symbol.keyFor(registered) === 'key' &&
                Symbol.iterator !== Symbol.for('Symbol.iterator') &&
                Symbol.iterator.description === 'Symbol.iterator' &&
                Object(a).valueOf() === a && Object(a) == a && a != 'Symbol(key)' &&
                String(a) === 'Symbol(key)' && constructionThrows && coercionThrows &&
                object[Object(a)] === 'symbol' && object['Symbol(key)'] === 'string' &&
                b in child && child[b] === 'symbol!' && Object.hasOwn(object, a) &&
                object.propertyIsEnumerable(a) && !object.propertyIsEnumerable(b) &&
                Object.getOwnPropertyDescriptor(object, a).value === 'symbol' &&
                own.length === 2 && own[0] === a && own[1] === b &&
                all.length === 4 && all[0] === '2' && all[1] === 'Symbol(key)' &&
                all[2] === a && all[3] === b &&
                Object.keys(object).join(',') === strings.join(',') &&
                JSON.stringify([a]) === '[null]' && JSON.stringify({ a, [a]: 1 }) === '{}' &&
                JSON.stringify(a) === undefined && map.get(a) === 1 && map.get(b) === 2 &&
                delete object[a] && !(a in object) && !delete object[b]
            "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn symbolic_protocols_work_with_builtins_and_user_objects() {
    let result = Realm::default()
        .evaluate(
            r#"
            let closed = 0;
            const iterable = {
                [Symbol.iterator]() {
                    let index = 0;
                    return {
                        next() { return { value: ++index, done: index > 3 }; },
                        return() { closed++; return {}; }
                    };
                }
            };
            const spread = [...iterable];
            for (const value of iterable) { if (value === 2) break; }
            const native = ['a', 'b'].entries();
            const nativeFirst = native.next().value;
            const nativeRest = [...native][0];
            const object = {
                [Symbol.toPrimitive](hint) { return hint === 'number' ? 5 : 'five'; },
                [Symbol.toStringTag]: 'Example'
            };
            const accepts = { [Symbol.hasInstance](value) { return value === 12; } };
            const disabled = [1];
            disabled[Symbol.iterator] = undefined;
            let disabledThrows = false;
            try { [...disabled]; } catch (error) { disabledThrows = error instanceof TypeError; }
            spread.join(',') === '1,2,3' && closed === 1 &&
                Array.prototype[Symbol.iterator] === Array.prototype.values &&
                native[Symbol.iterator]() === native && native.next().done &&
                nativeFirst.join(',') === '0,a' && nativeRest.join(',') === '1,b' &&
                [...'a🚀'].length === 2 && [...new Set(iterable)].join(',') === '1,2,3' &&
                Map.prototype[Symbol.iterator] === Map.prototype.entries &&
                +object === 5 && String(object) === 'five' && object + '!' === 'five!' &&
                Object.prototype.toString.call(object) === '[object Example]' &&
                12 instanceof accepts && !(13 instanceof accepts) &&
                disabledThrows
            "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn registered_symbols_are_shared_by_realms_on_the_same_thread() {
    let mut page = Realm::default();
    let mut extension = Realm::default();
    assert_eq!(
        page.evaluate("Symbol.for('shared')").unwrap(),
        extension.evaluate("Symbol.for('shared')").unwrap()
    );
    assert_ne!(
        page.evaluate("Symbol('shared')").unwrap(),
        extension.evaluate("Symbol('shared')").unwrap()
    );
}

#[test]
fn promises_can_use_symbol_species_and_custom_iterables() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const promise = Promise.resolve(2);
        let constructed = 0;
        function Species(executor) {
            constructed++;
            return new Promise(executor);
        }
        promise.constructor = { [Symbol.species]: Species };
        const next = promise.then(value => value + 1);
        const iterable = { [Symbol.iterator]() { return [next, 4].values(); } };
        let resolved;
        Promise.all(iterable).then(values => { resolved = values.join(','); });
        Promise[Symbol.species] === Promise && constructed === 1
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    assert_eq!(
        realm.evaluate("resolved").unwrap(),
        Value::String("3,4".into())
    );
}
