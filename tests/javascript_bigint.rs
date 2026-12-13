use hayate::js::{Limits, ScriptPage, Value};

fn check(source: &str) -> Value {
    let mut realm = hayate::js::Realm::new(Limits::default());
    realm.evaluate(source).unwrap()
}

#[test]
fn bigint_literals_and_arithmetic_follow_the_language() {
    assert_eq!(
        check(
            r#"
        typeof 1n === 'bigint' && 1n + 2n === 3n && 10n - 3n === 7n && 6n * 7n === 42n &&
            7n / 2n === 3n && -7n / 2n === -3n && 7n % 2n === 1n && -7n % 2n === -1n &&
            2n ** 100n === 1267650600228229401496703205376n &&
            0x1fn === 31n && 0b101n === 5n && 0o17n === 15n &&
            (1n < 2) && (2n >= 2) && (1n == 1) && !(1n === 1) && ('2' == 2n)
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn bigint_bitwise_conversions_and_errors_match_the_language() {
    assert_eq!(
        check(
            r#"
        const names = [];
        for (const use of [
            () => 1n + 1,
            () => 1n / 0n,
            () => JSON.stringify({a: 1n}),
            () => BigInt(1.5),
            () => BigInt('x'),
        ]) {
            try { use(); names.push('none'); } catch (error) { names.push(error.name); }
        }
        (5n & 3n) === 1n && (5n | 2n) === 7n && (5n ^ 1n) === 4n && ~1n === -2n &&
            (-8n >> 2n) === -2n && (1n << 63n) === 9223372036854775808n &&
            BigInt(42) === 42n && BigInt('0x10') === 16n && BigInt(true) === 1n &&
            String(123n) === '123' && (456n).toString(16) === '1c8' &&
            BigInt.asUintN(8, -1n) === 255n && BigInt.asIntN(8, 255n) === -1n &&
            Object.prototype.toString.call(1n) === '[object BigInt]' &&
            Object(1n) instanceof BigInt && typeof Object(1n) === 'object' &&
            names.join(',') === 'TypeError,RangeError,TypeError,RangeError,SyntaxError'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn bigint_keys_are_distinct_from_numbers_and_strings() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const map = new Map();
        map.set(1n, 'big');
        map.set(1, 'number');
        map.set('1', 'string');
        const set = new Set([1n, 1n, 2n]);
        map.size === 3 && map.get(1n) === 'big' && map.get(1) === 'number' &&
            set.size === 2 && [...map.keys()].map(k => typeof k).join(',') === 'bigint,number,string'
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn bigint_order_keeps_integer_precision_and_converts_other_primitives() {
    assert_eq!(
        check(
            r#"
        let symbolError = false;
        try { 3n > Symbol('2'); } catch (e) { symbolError = e instanceof TypeError; }
        symbolError && -2n < -1.5 && -1.5 > -2n && !(-2n >= -1.5) &&
        0n < true && 0n >= null && !(0n <= undefined) &&
        9007199254740993n > '9007199254740992' && '0x10' >= 16n &&
        0n <= '\uFEFF' && !(0n <= '\u0085') && !(0n <= '0.5') && !(0n > '0.5')
    "#
        ),
        Value::Boolean(true)
    );
}
