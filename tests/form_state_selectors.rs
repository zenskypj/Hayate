use hayate::js::{Limits, ScriptPage, Value};

#[test]
fn editability_and_placeholder_follow_live_form_state() {
    let mut page = ScriptPage::parse(
        include_str!("fixtures/form-state-selectors.html"),
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.evaluate("document.body.getAttribute('data-result')")
            .unwrap(),
        Value::String("pass".into()),
    );
}
