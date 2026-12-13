use hayate::js::{Realm, Value};

#[test]
fn regexp_lookahead_and_backreferences_work_through_string_methods() {
    let result = Realm::default()
        .evaluate(
            r#"
            const brand = /chrome(?!frame)|crios/;
            !brand.test('chromeframe') && brand.test('crios') &&
                'added added'.match(/(\w+) \1/)[1] === 'added' &&
                /(?<=q=)\w+/.exec('q=word')[0] === 'word' &&
                '10000'.replace(/\d(?=(\d{3})+$)/g, '$&,') === '10,000' &&
                'a-b-c'.split(/-(?=c)/).join('/') === 'a-b/c'
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn trim_removes_ecmascript_whitespace_without_losing_utf16_units() {
    let result = Realm::default()
        .evaluate(
            r#"
        '\uFEFF\u00A0 x\u2029'.trim() === 'x' &&
        ' \uD800 '.trimStart() === '\uD800 ' && ' \uD800 '.trimEnd() === ' \uD800' &&
        ' \r\n'.trim() === '' && '\u0085'.trim() === '\u0085' &&
        String.prototype.trimLeft === String.prototype.trimStart &&
        String.prototype.trimRight === String.prototype.trimEnd
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn replace_handles_substitutions_callbacks_and_regex_capture_groups() {
    let result = Realm::default()
        .evaluate(
            r#"
        const pair = /(?<word>[a-z]+)(\d)?/g;
        pair.lastIndex = 4;
        let calls = [];
        const replaced = 'x1 y'.replace(pair, (whole, word, digit, index, input, groups) => {
            calls.push(whole + ':' + index + ':' + groups.word + ':' + input.length);
            return word.toUpperCase() + (digit || '');
        });
        const hook = { [Symbol.replace](input, replacement) { return input + replacement; } };
        'abcabc'.replace('b', "$`-$&-$'-$1-$$") === 'aa-b-cabc-$1-$cabc' &&
            'abc'.replace('missing', 'x') === 'abc' &&
            'x1 y'.replace(pair, '$<word>[$2]') === 'x[1] y[]' &&
            'a'.replace(/a|(?:)/g, '-') === '--' &&
            '🚀'.replace(/(?:)/gu, '-') === '-🚀-' &&
            replaced === 'X1 Y' && pair.lastIndex === 0 &&
            calls.join('|') === 'x1:0:x:4|y:3:y:4' && 'a'.replace(hook, 'b') === 'ab'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn split_respects_limits_captures_and_the_symbol_protocol() {
    let value = Realm::default()
        .evaluate(
            r#"
            const pair = /([,;])(\d)?/g;
            pair.lastIndex = 2;
            const captured = 'a,b;3c'.split(pair);
            const separator = {
                [Symbol.split](input, limit) { return input + ':' + limit; }
            };
            'ababa'.split('aba').join('|') === '|ba' &&
            'a,,b,'.split(',').join('|') === 'a||b|' &&
            'a,b'.split(',', 1).join('|') === 'a' &&
            'a,b'.split(',', 4294967296).length === 0 &&
            '🚀'.split('').length === 2 && '🚀'.split('')[0] === '\uD83D' &&
            'abc'.split()[0] === 'abc' && ''.split(',').length === 1 &&
            ''.split(/(?:)/).length === 0 && 'abc'.split(/(?:)/).join('|') === 'a|b|c' &&
            '🚀a'.split(/(?:)/u).join('|') === '🚀|a' &&
            captured.length === 7 && captured[0] === 'a' && captured[1] === ',' &&
            captured[2] === undefined && captured[3] === 'b' && captured[5] === '3' &&
            captured[6] === 'c' && pair.lastIndex === 2 &&
            'input'.split(separator, 3) === 'input:3'
            "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn string_code_units_and_case_conversion_preserve_utf16() {
    let value = Realm::default()
        .evaluate(
            r#"
            const text = String.fromCharCode(0xD83D, 0xDE80);
            let range = false;
            try { String.fromCodePoint(0x110000); } catch (error) { range = error instanceof RangeError; }
            text === '🚀' && text.charAt(0) === '\uD83D' &&
            text.charCodeAt(1) === 0xDE80 && text.charAt(-1) === '' &&
            text.charAt(NaN) === '\uD83D' && Number.isNaN(text.charCodeAt(Infinity)) &&
            String.fromCharCode(65537, NaN) === '\u0001\u0000' &&
            String.fromCodePoint(0x1F680, 0xD800) === '🚀\uD800' &&
            'straße\uD800'.toUpperCase() === 'STRASSE\uD800' &&
            'ΟΣ\uDFFFİ'.toLowerCase() === 'ος\uDFFFi\u0307' && range &&
            text.substring(1, 0) === '\uD83D' && text.slice(-1) === '\uDE80' &&
            'abcd'.slice(3, 1) === '' && 'abcd'.substring(3, 1) === 'bc'
            "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn search_positions_are_utf16_offsets_and_concat_preserves_holes() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const text = '😀xyxy';
        const inherited = [];
        inherited[1] = 'prototype';
        const sparse = [, , 3];
        Object.setPrototypeOf(sparse, inherited);
        const merged = [1].concat(sparse, 'tail');
        text.indexOf('xy', 3) === 4 &&
          text.indexOf('\uDE00') === 1 &&
          text.includes('😀', 1) === false &&
          text.startsWith('xy', 2) && text.endsWith('😀', 2) &&
          text.indexOf('', Infinity) === 6 &&
          merged.length === 5 && !(1 in merged) &&
          merged[2] === 'prototype' && merged[3] === 3 && merged[4] === 'tail'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
#[test]
fn string_match_uses_regexp_captures_global_matches_and_symbol_dispatch() {
    let result = hayate::js::Realm::default()
        .evaluate(
            r#"
        const single = 'abc'.match('(b)');
        const global = /a/g;
        global.lastIndex = 100;
        const matches = 'ab a'.match(global);
        const custom = { [Symbol.match](input) { return input + '!'; } };
        single[0] === 'b' && single[1] === 'b' && single.index === 1 &&
            matches.join(',') === 'a,a' && global.lastIndex === 0 &&
            '🙂'.match(/(?:)/gu).length === 2 && '🙂'.match(/(?:)/g).length === 3 &&
            'a'.match(/b/g) === null && 'a'.match(custom) === 'a!' &&
            String.prototype.concat.call(42, '🙂', null) === '42🙂null' &&
            'a🙂b'.substr(-3, 2) === '🙂' && 'abc'.substr(1, -1) === ''
    "#,
        )
        .unwrap();
    assert_eq!(result, hayate::js::Value::Boolean(true));
}

#[test]
fn well_formed_strings_and_relative_utf16_indexing() {
    let result = Realm::default()
        .evaluate(
            r#"
        const pair = '🚀', broken='\ud800A\udfff';
        pair.isWellFormed() && !broken.isWellFormed() &&
        broken.toWellFormed()==='\ufffdA\ufffd' && pair.toWellFormed()===pair &&
        pair.at(-1)==='\ude80' && pair.at(0)==='\ud83d' &&
        pair.at(Infinity)===undefined && pair.at(-Infinity)===undefined &&
        String.prototype.toWellFormed.call(123)==='123'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
