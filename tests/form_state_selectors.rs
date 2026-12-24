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

#[test]
fn reset_restores_live_controls_including_external_owners_and_obeys_cancellation() {
    let mut page = ScriptPage::parse(
        r#"<form id=f><input value=initial id=t><input type=checkbox id=c checked>
        <select id=s><option selected>A<option>B</select><button type=reset id=r>Reset</button></form>
        <input id=other form=f value=external>"#,
        Limits::default(),
    );
    assert_eq!(page.evaluate(r#"
        const [f,t,c,s,r,other] = ['f','t','c','s','r','other'].map(id=>document.getElementById(id));
        let resets = 0;
        f.addEventListener('reset', e => {
            resets++; f.reset();
            if (resets === 1) e.preventDefault();
        });
        t.value='changed'; t.defaultValue='updated'; other.value='changed';
        c.checked=false; s.selectedIndex=1;
        f.reset();
        if (resets !== 1 || t.value !== 'changed' || c.checked || s.selectedIndex !== 1) throw 'cancel';
        r.click();
        resets === 2 && t.value === 'updated' && c.checked && s.selectedIndex === 0 && other.value === 'external'
    "#).unwrap(), Value::Boolean(true));
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn form_pseudo_classes_observe_groups_constraints_and_cancelled_activation() {
    let mut page = ScriptPage::parse(
        r#"<form><fieldset><input id=a type=radio name=x required><input id=b type=radio name=x>
        <input id=n type=number min=2 max=8><input id=c type=checkbox checked>
        <button>Send</button></fieldset></form><progress></progress><details open></details>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        const q = s=>document.querySelector(s);
        if (!q('fieldset:invalid') || !q('button:default') || !q('details:open') ||
            document.querySelectorAll(':indeterminate').length !== 3) throw 'initial';
        q('#b').checked = true;
        if (!q('fieldset:valid') || q('input:indeterminate')) throw 'radio';
        const n=q('#n'), c=q('#c');
        n.value = '10';
        if (!n.matches(':out-of-range')) throw 'max';
        n.value = '3'; n.focus();
        if (!n.matches(':in-range:focus-visible')) throw 'range';
        c.indeterminate = true;
        let seen = false;
        c.addEventListener('click', e=>{seen = !c.indeterminate && !c.checked; e.preventDefault()});
        c.click();
        seen && c.matches(':default:indeterminate:checked')
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn html_attribute_matching_honors_value_defaults_and_explicit_case_flags() {
    let mut page = ScriptPage::parse(
        r#"<input type="ChEcKbOx" data-test="ABC"><svg type="TEST"></svg>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        const el = document.querySelector('input'), svg = document.querySelector('svg');
        svg.tabIndex = 4;
        el.matches('[TYPE=checkbox]') && el.matches('[type^=check]') &&
        !el.matches('[type=checkbox s]') && !el.matches('[data-test=abc]') &&
        el.matches('[data-test=abc i]') && !svg.matches('[type=test]') &&
        svg.matches('[type=test i]') && svg.getAttribute('tabindex') === '4'
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}
