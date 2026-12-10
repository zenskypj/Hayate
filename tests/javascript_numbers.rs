use hayate::js::{Realm, Value};

#[test]
fn prefix_parsers_share_identity_and_obey_coercion_and_rounding() {
    let result = Realm::default()
        .evaluate(
            r#"
        let conversions = '';
        const text = {toString() { conversions += 's'; return '\ufeff-0x21end'; }};
        const radix = {valueOf() { conversions += 'r'; return 16; }};
        const int = parseInt(text, radix);
        int === -542 && conversions === 'sr' &&
        parseInt === Number.parseInt && parseFloat === Number.parseFloat &&
        parseInt('0b11') === 0 && parseInt('  +0x10', 32) === 0 &&
        parseInt('10100', 2 ** 32 + 2) === 20 &&
        parseInt('20000000000001', 16) === 9007199254740992 &&
        parseInt('20000000000003', 16) === 9007199254740996 &&
        Object.is(parseInt('-0'), -0) && Object.is(parseFloat('-.0garbage'), -0) &&
        parseFloat('1.25e+2tail') === 125 && parseFloat('1e-') === 1 &&
        parseFloat('2.e2') === 200 && parseFloat('Infinityetc') === Infinity &&
        Number.isNaN(parseInt('Z', 35)) && Number.isNaN(parseFloat('inf')) &&
        Number.isFinite(-0) && !Number.isFinite('0') && !Number.isNaN('NaN') &&
        Number.isInteger(-0) && !Number.isInteger(new Number(2)) &&
        Number.isSafeInteger(2 ** 53 - 1) && !Number.isSafeInteger(2 ** 53) &&
        !globalThis.propertyIsEnumerable('parseInt') &&
        !globalThis.propertyIsEnumerable('parseFloat') &&
        !Object.getOwnPropertyDescriptor(Number, 'EPSILON').writable
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    let deleted = Realm::default().evaluate(
        "delete globalThis.parseInt && !Object.hasOwn(globalThis, 'parseInt') && typeof parseInt === 'undefined'",
    ).unwrap();
    assert_eq!(deleted, Value::Boolean(true));
}
