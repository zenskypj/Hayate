use hayate::js::{Limits, ScriptPage, Value};

fn check(html: &str, js: &str) {
    let mut page = ScriptPage::parse(
        &format!("<!doctype html><body><div id=box contenteditable=true>{html}</div>"),
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let result = page.evaluate(&format!(
        r#"(() => {{
            const box = document.getElementById('box'), s = getSelection(), d = document;
            const exec = (name, value) => d.execCommand(name, false, value);
            box.focus();
            {js}
        }})()"#
    ));
    assert_eq!(result.unwrap(), Value::Boolean(true), "{js}");
}

#[test]
fn partial_formatting_keeps_selection_and_unselected_siblings() {
    check(
        "<b>abcd</b>",
        r#"
        const n = box.firstChild.firstChild;
        s.setBaseAndExtent(n,3,n,1);
        if (!d.queryCommandState('bold') || !exec('BOLD')) return false;
        if (box.innerHTML !== '<b>a</b>bc<b>d</b>' || String(s) !== 'bc') return false;
        s.selectAllChildren(box);
        return d.queryCommandIndeterm('bold') && exec('bold') && box.innerHTML === '<b>abcd</b>';
    "#,
    );
}

#[test]
fn css_formatting_and_decoration_lines() {
    check(
        "abcd",
        r#"
        s.setBaseAndExtent(box.firstChild,1,box.firstChild,3);
        exec('styleWithCSS','true');
        if (!exec('strikeThrough') || !d.queryCommandState('strikeThrough')) return false;
        const span = box.querySelector('span');
        span.style.setProperty('text-decoration-line','underline line-through');
        return getComputedStyle(span).getPropertyValue('text-decoration-line') === 'underline line-through'
            && !CSS.supports('text-decoration-line','underline underline');
    "#,
    );
}

#[test]
fn input_event_cannot_recursively_execute_an_edit() {
    check(
        "a😀d",
        r#"
        s.collapse(box.firstChild,3);
        const events = [];
        box.oninput = e => events.push(e.inputType,exec('insertText','bad'));
        return exec('delete') && exec('insertText','b') && box.textContent === 'abd'
            && events.join() === 'deleteContentBackward,false,insertText,false';
    "#,
    );
}

#[test]
fn editing_respects_host_boundaries() {
    check(
        "a<span contenteditable=false>protected</span>d",
        r#"
        s.collapse(box.children[0].firstChild,1);
        if (d.queryCommandEnabled('bold') || exec('insertText','bad')) return false;
        s.selectAllChildren(box);
        return !exec('delete') && box.textContent === 'aprotectedd'
            && !d.queryCommandSupported('unknown') && !exec('unknown');
    "#,
    );
}

#[test]
fn plaintext_host_inserts_text_without_markup() {
    check(
        "abc",
        r#"
        box.contentEditable='plaintext-only';
        s.setBaseAndExtent(box.firstChild,1,box.firstChild,2);
        return !exec('italic') && exec('insertHTML','<b>X&amp;Y</b>')
            && box.innerHTML === 'aX&amp;Yc';
    "#,
    );
}

#[test]
fn design_mode_updates_document_editability() {
    check(
        "",
        r#"
        const other = d.implementation.createHTMLDocument('');
        d.designMode='ON';
        if (!d.body.matches(':read-write') || !d.body.isContentEditable || other.designMode !== 'off') return false;
        d.designMode='invalid';
        if (d.designMode !== 'on') return false;
        d.designMode='off';
        return !d.body.isContentEditable && box.isContentEditable;
    "#,
    );
}

#[test]
fn range_text_uses_utf16_and_preserves_selection() {
    check(
        "",
        r#"
        for (const tag of ['input','textarea']) {
            const el = d.createElement(tag);
            d.body.append(el);
            el.value='a😀bc';
            el.setSelectionRange(3,5);
            el.setRangeText('x',1,3);
            if (el.value !== 'axbc' || el.selectionStart !== 1 || el.selectionEnd !== 4) return false;
            el.setRangeText('YZ',1,2,'select');
            if (el.selectionStart !== 1 || el.selectionEnd !== 3) return false;
            try { el.setRangeText('!',2,1); return false; }
            catch (e) { if (e.name !== 'IndexSizeError') return false; }
        }
        return true;
    "#,
    );
}

#[test]
fn toggling_inline_style_keeps_the_link_and_other_decorations() {
    check(
        "<a href='/path' style='font-weight:bold;text-decoration-line:underline line-through'>abc</a>",
        r#"
        const link = box.firstChild;
        s.selectAllChildren(link);
        return exec('bold') && exec('strikeThrough') && link.parentNode === box
            && link.getAttribute('href') === '/path' && !link.style.fontWeight
            && link.style.getPropertyValue('text-decoration-line') === 'underline';
    "#,
    );
}

#[test]
fn deletion_at_the_start_does_not_emit_input() {
    check(
        "abc",
        r#"
        let events = 0;
        box.oninput = () => events++;
        s.collapse(box.firstChild,0);
        if (!exec('delete') || events || box.textContent !== 'abc') return false;
        const input = d.createElement('input');
        d.body.append(input);
        input.focus();
        input.oninput = () => events++;
        return exec('forwardDelete') && !events;
    "#,
    );
}
