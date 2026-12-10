use hayate::js::{Limits, ScriptPage, Value};

fn page() -> ScriptPage {
    ScriptPage::parse("<!doctype html><body></body>", Limits::default())
}

#[test]
fn beacon_does_not_report_a_request_that_was_never_queued() {
    let mut page = page();
    assert_eq!(
        page.evaluate(
            r#"
            let conversions = 0;
            const url = {toString() { conversions++; return "https://example.test/event"; }};
            navigator.sendBeacon(url, "payload") === false && conversions === 1 &&
                navigator.sendBeacon("http://example.test/event") === false
            "#,
        )
        .unwrap(),
        Value::Boolean(true),
    );
}

#[test]
fn beacon_validates_the_url_before_reporting_no_queue_capacity() {
    let mut page = page();
    assert_eq!(
        page.evaluate(
            r#"
            let errors = 0;
            for (const value of ["https://[", "file:///etc/passwd", "data:text/plain,a", "ftp://example.test/"]) {
                try { navigator.sendBeacon(value); }
                catch (error) { if (error instanceof TypeError) errors++; }
            }
            try { navigator.sendBeacon(); }
            catch (error) { if (error instanceof TypeError) errors++; }
            errors === 5
            "#,
        )
        .unwrap(),
        Value::Boolean(true),
    );
}

#[test]
fn beacon_resolves_relative_urls_against_the_document_base() {
    let mut page = ScriptPage::parse(
        "<!doctype html><base href='https://example.test/path/'>",
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            "navigator.sendBeacon('../event') === false && navigator.sendBeacon('') === false"
        )
        .unwrap(),
        Value::Boolean(true),
    );
}

#[test]
fn persistent_storage_requests_do_not_claim_an_unimplemented_grant() {
    let mut page = page();
    page.evaluate(
        r#"
        let result = false;
        Promise.all([navigator.storage.persisted(), navigator.storage.persist()])
            .then(values => navigator.storage.persisted().then(after => {
                result = values[0] === false && values[1] === false && after === false;
            }));
        "#,
    )
    .unwrap();
    assert_eq!(page.evaluate("result").unwrap(), Value::Boolean(true));
}

#[test]
fn clipboard_methods_reject_instead_of_fabricating_system_clipboard_results() {
    let mut page = page();
    page.evaluate(
        r#"
        let result = false, converted = false;
        const item = new ClipboardItem({"text/plain": new Blob(["copy me"])});
        const text = {toString() { converted = true; return "copy me"; }};
        Promise.all([
            navigator.clipboard.readText(), navigator.clipboard.read(),
            navigator.clipboard.writeText(text), navigator.clipboard.write([item])
        ].map(promise => promise.then(
            () => false, error => error instanceof DOMException && error.name === "NotAllowedError"
        ))).then(values => { result = converted && values.every(value => value); });
        "#,
    )
    .unwrap();
    assert_eq!(page.evaluate("result").unwrap(), Value::Boolean(true));
}
