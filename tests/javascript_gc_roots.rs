use hayate::js::{Realm, Value};

#[test]
fn pending_stream_start_handlers_keep_the_stream_alive() {
    for reject in [false, true] {
        let mut realm = Realm::default();
        realm
            .evaluate(&format!(
                r#"
                var settleStart;
                var started = new Promise((resolve, reject) => {{
                    settleStart = {reject} ? reject : resolve;
                }});
                var pulls = 0;
                (function() {{
                    new ReadableStream({{
                        start() {{ return started; }},
                        pull(controller) {{ pulls++; controller.close(); }}
                    }});
                }})();
                "#,
            ))
            .unwrap();

        // Only the pending start reaction retains this discarded stream.
        realm.collect_garbage();
        realm.evaluate("settleStart();").unwrap();
        assert_eq!(
            realm.evaluate("pulls").unwrap(),
            Value::Number(if reject { 0.0 } else { 1.0 })
        );
    }
}

#[test]
fn saved_collator_compare_keeps_its_collator_alive() {
    let mut realm = Realm::default();
    realm
        .evaluate("var compare = new Intl.Collator('en', { numeric: true }).compare;")
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate("compare('10', '2') > 0 && compare('same', 'same') === 0")
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn reachable_collator_keeps_its_cached_compare_alive() {
    let mut realm = Realm::default();
    realm
        .evaluate("var collator = new Intl.Collator('en'); void collator.compare;")
        .unwrap();
    realm.collect_garbage();
    assert_eq!(
        realm
            .evaluate("collator.compare('a', 'b') < 0 && collator.compare === collator.compare")
            .unwrap(),
        Value::Boolean(true)
    );
}
