use hayate::js::{Realm, Value};

#[test]
fn locale_uses_canonical_tags_likely_subtags_and_script_direction() {
    let result = Realm::default()
        .evaluate(
            r#"
        const locale = new Intl.Locale('IW-il-u-nu-latn', {calendar: 'gregory', numeric: true});
        const expanded = locale.maximize();
        const copy = new Intl.Locale(locale, {language: 'en', region: 'gb'});
        const ltr = new Intl.Locale('az-Latn');
        const rtl = new Intl.Locale('az-Arab');
        const withVariants = new Intl.Locale('en', {variants: 'fonipa-1901'});
        let errors = [];
        for (const use of [
            () => Intl.Locale('en'),
            () => new Intl.Locale('en_US'),
            () => new Intl.Locale('en', {hourCycle: 'bad'}),
            () => new Intl.Locale('en', {calendar: 'ab'}),
            () => new Intl.Locale('en', {variants: 'fonipa-FONIPA'}),
            () => Intl.Locale.prototype.getTextInfo.call({})
        ]) {
            try { use(); } catch (error) { errors.push(error.name); }
        }
        locale.language === 'he' && locale.region === 'IL' && locale.script === undefined &&
            locale.baseName === 'he-IL' && locale.calendar === 'gregory' && locale.numeric &&
            expanded instanceof Intl.Locale && expanded !== locale &&
            String(expanded) === 'he-Hebr-IL-u-ca-gregory-kn-nu-latn' &&
            expanded.minimize().baseName === 'he' &&
            copy.baseName === 'en-GB' && copy.numberingSystem === 'latn' &&
            withVariants.variants === '1901-fonipa' &&
            new Intl.Locale('und-Armn-SU', {language: 'ru'}).region === 'AM' &&
            expanded.getTextInfo().direction === 'rtl' &&
            ltr.getTextInfo().direction === 'ltr' && rtl.getTextInfo().direction === 'rtl' &&
            Object.prototype.toString.call(locale) === '[object Intl.Locale]' &&
            errors.join(',') === 'TypeError,RangeError,RangeError,RangeError,RangeError,TypeError'
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn intl_formatters_cover_number_date_and_list_fallbacks_used_by_sites() {
    let result = Realm::default()
        .evaluate(
            r#"
        const number = new Intl.NumberFormat('en-US');
        const compact = new Intl.NumberFormat('en-US', {notation: 'compact'});
        const percent = new Intl.NumberFormat('en-US', {style: 'percent'});
        const date = new Intl.DateTimeFormat('en-US');
        const list = new Intl.ListFormat('en-US', {type: 'conjunction'});
        number.format(1234.5) === '1,234.5' &&
            compact.format(1234) === '1.2K' &&
            percent.format(0.25) === '25%' &&
            date.format(0) === '1/1/1970' &&
            list.format(['one', 'two', 'three']) === 'one, two, and three'
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn relative_time_formats_feed_timestamps() {
    let result = Realm::default()
        .evaluate(
            r#"
        const ja = new Intl.RelativeTimeFormat('ja-JP', {numeric: 'auto'});
        const en = new Intl.RelativeTimeFormat(['en-US']);
        let errors = 0;
        for (const args of [[Infinity, 'hour'], [2, 'invalid']]) {
            try { en.format(...args); } catch(e) { if (e instanceof RangeError) errors++; }
        }
        ja instanceof Intl.RelativeTimeFormat && ja.format(-1, 'day') === '昨日'
          && ja.format(-3, 'minutes') === '3 分前'
          && en.format(-1, 'hour') === '1 hour ago'
          && en.format(2, 'weeks') === 'in 2 weeks' && errors === 2
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn narrow_weekdays_preserve_multibyte_characters() {
    let result = Realm::default()
        .evaluate(
            r#"
        const fmt = new Intl.DateTimeFormat('ja-JP', {weekday:'narrow', timeZone:'UTC'});
        fmt.format(0).includes('木')
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn number_formatter_options_and_parts_use_the_same_number() {
    let result = Realm::default().evaluate(r#"
        const f = Intl.NumberFormat('ja-JP', {style: 'percent', maximumFractionDigits: 1});
        const parts = f.formatToParts(-12.345);
        const options = f.resolvedOptions();
        options.style = 'decimal';
        f instanceof Intl.NumberFormat && f.resolvedOptions().style === 'percent' &&
        options.locale === 'ja-JP' &&
        parts.map(p => p.type).join() === 'minusSign,integer,group,integer,decimal,fraction,percentSign' &&
        parts.map(p => p.value).join('') === f.format(-12.345) &&
        f.format(-12.345) === '-1,234.5%' &&
        Intl.NumberFormat('en-US', {style: 'percent'}).format(-12.345) === '-1,235%' &&
        Intl.NumberFormat('en-US', {minimumFractionDigits: 2}).format(2) === '2.00' &&
        new Intl.NumberFormat('en-US', {useGrouping:false}).format(1234) === '1234' &&
        (1234567).toLocaleString('ja-JP') === '1,234,567' &&
        Intl.NumberFormat().formatToParts(Infinity)[0].type === 'infinity'
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn localized_case_conversion_validates_locales_and_preserves_lone_surrogates() {
    let result = Realm::default()
        .evaluate(
            r#"
            let errors = [];
            for (const call of [
                () => "x".toLocaleLowerCase(["ja", "en_US"]),
                () => "x".toLocaleUpperCase([1]),
                () => String.prototype.toLocaleLowerCase.call(null)
            ]) {
                try { call(); } catch (e) { errors.push(e.name); }
            }
            [
                "Iİ".toLocaleLowerCase([, "tr", "en"]),
                "iı".toLocaleUpperCase(new Intl.Locale("tr")),
                "Straße".toLocaleUpperCase("de"),
                "A\ud800B".toLocaleLowerCase("ja") === "a\ud800b",
                String.prototype.toLocaleLowerCase.call({toString(){return "VIDEO"}},"en"),
                String.prototype.toLocaleUpperCase.length,
                ...errors
            ].join("|")
            "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String("ıi|İI|STRASSE|true|video|0|RangeError|TypeError|TypeError".into())
    );
}

#[test]
fn canonical_locales_skip_holes_and_list_format_closes_bad_iterators() {
    let result = Realm::default()
        .evaluate(
            r#"
        const tags = Intl.getCanonicalLocales(['EN-us', , new Intl.Locale('en-US'), 'ja']);
        const list = new Intl.ListFormat(tags, {type:'disjunction'});
        const parts = list.formatToParts(new Set(['a','b']));
        let closed = false;
        function* bad() { try { yield 42; } finally { closed = true; } }
        let type = false;
        try { list.format(bad()); } catch (e) { type = e instanceof TypeError; }
        tags.join() === 'en-US,ja' && list instanceof Intl.ListFormat &&
            list.resolvedOptions().type === 'disjunction' &&
            parts.map(p => p.type).join() === 'element,literal,element' &&
            parts.map(p => p.value).join('') === 'a or b' && list.format() === '' &&
            type && closed
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
