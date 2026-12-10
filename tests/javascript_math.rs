use hayate::js::{Realm, Value};

#[test]
fn math_handles_signed_zero_and_coerces_all_variadic_arguments() {
    let actual = Realm::default()
        .evaluate(
            r#"
        let conversions = '';
        const input = {
            valueOf() {
                conversions += 'converted';
                return 5;
            }
        };
        const nan = Math.max(NaN, input);
        const random = Math.random();
        Number.MAX_SAFE_INTEGER === 9007199254740991 &&
        Math.PI > 3 && Math.hypot(3, 4) === 5 &&
        Math.hypot(Infinity, NaN) === Infinity &&
        Math.hypot(3e200, 4e200) / 5e200 > 0.9999 &&
        Object.is(Math.round(-0.5), -0) && Math.round(0.49999999999999994) === 0 &&
        Math.round(-1.5) === -1 && Math.round(4503599627370495) === 4503599627370495 &&
        Object.is(Math.sign(-0), -0) &&
        Object.is(Math.min(0, -0), -0) && Object.is(Math.max(-0, 0), 0) &&
        Math.min() === Infinity && Math.max() === -Infinity &&
        Object.is(nan, NaN) && conversions === 'converted' &&
        Object.is(Math.pow(1, NaN), NaN) && Object.is((-1) ** Infinity, NaN) &&
        Math.f16round(1.00048828125) === 1 &&
        Math.f16round(1.0004882812500002) === 1.0009765625 &&
        Object.is(Math.f16round(-(2 ** -25)), -0) &&
        Math.f16round(65520) === Infinity &&
        Math.clz32(1) === 31 && Math.imul(0xffffffff, 2) === -2 &&
        random >= 0 && random < 1 && Math.sqrt.length === 1 &&
        Object.keys(Math).length === 0 &&
        Object.prototype.toString.call(Math) === '[object Math]'
    "#,
        )
        .unwrap();
    assert_eq!(actual, Value::Boolean(true));
}
