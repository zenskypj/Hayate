use hayate::js::{ErrorKind, Realm, Value};

#[test]
fn enumerates_existing_string_keys_in_order_across_prototypes() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const proto = {hidden: 0, duplicate: 0, inherited: 0};
        const input = Object.create(proto);
        input[9] = 0;
        input[2] = 0;
        input.duplicate = 0;
        input.deleted = 0;
        Object.defineProperty(input, 'hidden', {value: 0});
        Object.defineProperty(input, 'accessor', {
            enumerable: true,
            get() { throw 'enumeration read a value'; }
        });
        const keys = [];
        for (const key in input) {
            if (key === '2') delete input.deleted;
            keys.push(key);
        }
        keys.join(',') + ':' + (() => {
            let count = 0;
            const keys = [];
            for (keys[count++] in "ab") {}
            for (let unused in null) count++;
            for (let unused in undefined) count++;
            return keys.join(',') + ':' + count;
        })()
    "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String("2,9,duplicate,accessor,inherited:0,1:2".into())
    );
}

#[test]
fn keeps_for_in_bindings_and_classic_for_headers_distinct() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const closures = [];
        for (let key in {"first": 0, "second": 0, "third": 0}) {
            if (key === 'second') continue;
            closures.push(() => key);
        }
        const state = {};
        for (state.key in {yes: true}) break;
        for (var found in {last: 1}) {}
        let count = 0;
        for (let run = ('last' in {last: 1}); run; run = false) count++;
        closures[0]() + ':' + closures[1]() + ':' + state.key + ':' + found + ':' + count
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::String("first:third:yes:last:1".into()));
    assert_eq!(
        realm.evaluate("for (let key in key) {}").unwrap_err().kind,
        ErrorKind::Reference
    );
    assert_eq!(
        realm
            .evaluate("for (const key = 0 in {}) {}")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        realm.evaluate("for (let a, b in {}) {}").unwrap_err().kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        realm.evaluate("for (1 in {}) {}").unwrap_err().kind,
        ErrorKind::Syntax
    );
}

#[test]
fn deleted_names_reappear_on_ancestor_through_empty_prototype() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const base = {removed: 1, kept: 1, hidden: 1};
        const obj = Object.create(Object.create(base));
        obj.first = 2;
        obj.removed = 2;
        obj.kept = 2;
        obj.hidden = 2;
        const seen = [];
        for (const name in obj) {
            if (name === 'first') {
                delete obj.removed;
                Object.defineProperty(obj, 'hidden', {enumerable: false});
            }
            seen.push(name);
        }
        seen.join(',') + ':' + Object.hasOwn(obj, 'removed') + ':' + obj.hasOwnProperty('hidden');
    "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String("first,kept,removed:false:true".into())
    );
}
