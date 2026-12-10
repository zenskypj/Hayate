use hayate::js::{ErrorKind, Realm, Value};

#[test]
fn for_of_reads_live_values_and_creates_per_iteration_bindings() {
    let mut realm = Realm::default();
    let output = realm
        .evaluate(
            r#"
        const closures = [];
        const input = [0, , 2];
        for (const value of input) {
            if (value === undefined) continue;
            if (value === 2) input.push(3);
            closures.push(() => value);
        }
        let codePoints = 0;
        for (const char of "😀X") codePoints++;
        let found;
        for (found of "😀X") break;
        [closures.length, closures[0](), closures[1](), closures[2](), codePoints, found].join(":")
    "#,
        )
        .unwrap();
    assert_eq!(output, Value::String("3:0:2:3:2:😀".into()));
    assert_eq!(
        realm
            .evaluate("for (const item of item) {}")
            .unwrap_err()
            .kind,
        ErrorKind::Reference
    );
    assert_eq!(
        realm
            .evaluate("for (const item of null) {}")
            .unwrap_err()
            .kind,
        ErrorKind::Type
    );
    assert_eq!(
        realm
            .evaluate("for (var item = 1 of []) {}")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        realm
            .evaluate("for (var item of [], []) {}")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
}
