use hayate::js::{Limits, ScriptPage, Value};

fn check(source: &str) -> Value {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    page.evaluate(source).unwrap()
}

#[test]
fn document_title_tracks_its_html_title_element() {
    assert_eq!(
        check(
            r#"
            const initial = document.title === '' && 'title' in document;
            document.title = '  Search\t results\n ';
            const element = document.head.querySelector('title');
            const created = element.textContent === '  Search\t results\n ' &&
                document.title === 'Search results';
            element.textContent = 'changed';
            const secondary = document.implementation.createHTMLDocument('Separate document');
            secondary.title = '  Secondary\t title ';
            const read = Object.getOwnPropertyDescriptor(Document.prototype, 'title').get;
            initial && created && read.call(document) === 'changed' &&
                secondary.title === 'Secondary title' &&
                document.title === 'changed'
        "#
        ),
        Value::Boolean(true),
    );
}

#[test]
fn html_element_lang_reflects_its_local_language_attribute() {
    let mut page = ScriptPage::parse(
        "<!doctype html><html lang=ja-JP><body><span></span>",
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
            const root = document.documentElement;
            const span = document.querySelector('span');
            const property = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'lang');
            const startup = root.lang === 'ja-JP' && span.lang === '' &&
                property.get.call(root) === 'ja-JP';
            property.set.call(span, 'en-US');
            const reflected = span.getAttribute('lang') === 'en-US' && span.lang === 'en-US';
            span.removeAttribute('lang');
            root.lang = 'zh-TW';
            startup && reflected && span.lang === '' && root.getAttribute('lang') === 'zh-TW'
        "#
        )
        .unwrap(),
        Value::Boolean(true),
    );
}

#[test]
fn node_equality_compares_attributes_unordered_and_children_in_order() {
    assert_eq!(
        check(
            r#"
            const first = document.createElement('div');
            const second = document.createElement('div');
            first.innerHTML = '<i id="a" class="b">one</i><!--two-->';
            second.innerHTML = '<i class="b" id="a">one</i><!--two-->';
            const equal = first.isEqualNode(second) &&
                first.firstChild.attributes.id.isEqualNode(second.firstChild.attributes.id);
            second.prepend(second.lastChild);
            let invalid = false;
            try { first.isEqualNode({}); } catch (error) { invalid = error.name === 'TypeError'; }
            equal && invalid && !first.isEqualNode(second) &&
                !first.isEqualNode(null) && first.isEqualNode(first.cloneNode(true))
        "#
        ),
        Value::Boolean(true),
    );
}

#[test]
fn document_and_window_expose_input_event_handlers() {
    assert_eq!(
        check(
            r#"
            const names = ['onbeforeinput', 'oninput', 'onchange'];
            const supported = names.every(name =>
                name in document && name in window &&
                document[name] === null && window[name] === null);
            const input = document.body.appendChild(document.createElement('input'));
            const calls = [];
            document.oninput = event => calls.push(event.currentTarget === document);
            window.oninput = event => calls.push(event.currentTarget === window);
            input.dispatchEvent(new Event('input', {bubbles: true}));
            supported && calls.join() === 'true,true'
        "#
        ),
        Value::Boolean(true),
    );
}

#[test]
fn input_type_and_name_reflect_attributes_and_hidden_inputs_leave_layout() {
    assert_eq!(
        check(
            r#"
            const input = document.body.appendChild(document.createElement('input'));
            const initial = input.type === 'text' && input.name === '' &&
                input.getBoundingClientRect().width > 0;
            input.value = 'payload';
            input.name = 'q';
            input.type = 'HIDDEN';
            const hidden = input.getAttribute('type') === 'HIDDEN' && input.type === 'hidden' &&
                input.getAttribute('name') === 'q' && input.name === 'q' &&
                input.getAttribute('value') === 'payload' &&
                input.getBoundingClientRect().width === 0;
            input.value = 'updated';
            input.type = 'unrecognized-type';
            initial && hidden && input.type === 'text' && input.value === 'updated' &&
                input.getBoundingClientRect().width > 0
        "#
        ),
        Value::Boolean(true),
    );
}

#[test]
fn text_and_comment_are_constructible_character_data() {
    assert_eq!(
        check(
            r#"
        const text = new Text('hello');
        const comment = new Comment('note');
        text instanceof Text && text instanceof CharacterData && text instanceof Node &&
            text.nodeType === 3 && text.data === 'hello' && text.length === 5 &&
            comment instanceof Comment && comment instanceof CharacterData &&
            !(comment instanceof Text) && comment.nodeType === 8 && comment.data === 'note' &&
            new Text().data === '' && new Text(12).data === '12' &&
            document.createTextNode('x') instanceof Text &&
            document.createComment('x') instanceof Comment
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn character_data_methods_mutate_and_split_text_nodes() {
    assert_eq!(
        check(
            r#"
        const container = document.createElement('p');
        const text = container.appendChild(document.createTextNode('hello world'));
        const tail = text.splitText(5);
        const split = container.textContent === 'hello world' && container.childNodes.length === 2 &&
            text.data === 'hello' && tail.data === ' world' && tail instanceof Text;
        text.appendData('!');
        text.insertData(5, ',');
        const edited = text.data === 'hello,!' && text.length === 7 && text.substringData(0, 5) === 'hello';
        text.replaceData(6, 1, '?');
        const replaced = text.data === 'hello,?';
        text.deleteData(0, 6);
        const deleted = text.data === '?' && tail.wholeText === '? world';
        let range = false;
        try { text.substringData(9, 1); } catch (error) { range = error.name === 'IndexSizeError'; }
        split && edited && replaced && deleted && range
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn element_interfaces_identify_their_tags() {
    assert_eq!(
        check(
            r#"
        document.createElement('div') instanceof HTMLDivElement &&
            document.createElement('a') instanceof HTMLAnchorElement &&
            document.createElement('template') instanceof HTMLTemplateElement &&
            document.createElement('td') instanceof HTMLTableCellElement &&
            document.createElement('h4') instanceof HTMLHeadingElement &&
            document.createElement('li') instanceof HTMLLIElement &&
            document.createElement('form') instanceof HTMLFormElement &&
            document.createElement('form') instanceof HTMLElement &&
            document.createElement('input') instanceof HTMLInputElement &&
            document.createElement('canvas') instanceof HTMLCanvasElement &&
            document.createElement('img') instanceof HTMLImageElement &&
            !(document.createElement('div') instanceof HTMLSpanElement) &&
            !(document.createElement('form') instanceof HTMLDivElement) &&
            document.createElement('template').content.nodeType === 11 &&
            'HTMLTemplateElement' in window && 'HTMLAnchorElement' in window &&
            document.createElement('div').constructor === HTMLDivElement &&
            document.createElement('textarea').constructor === HTMLTextAreaElement &&
            document.createElement('div').constructor.name === 'HTMLDivElement' &&
            HTMLElement.name === 'HTMLElement'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn move_before_keeps_identity_and_runs_one_move_reaction() {
    assert_eq!(
        check(
            r#"
            const events = [];
            class MovingElement extends HTMLElement {
                connectedCallback() { events.push('connected'); }
                disconnectedCallback() { events.push('disconnected'); }
                connectedMoveCallback() { events.push('moved'); }
            }
            customElements.define('moving-element', MovingElement);
            const first = document.createElement('div');
            const second = document.createElement('div');
            document.body.append(first, second);
            const element = document.createElement('moving-element');
            const input = document.createElement('input');
            element.append(input);
            first.append(element);
            input.value = 'kept';
            second.moveBefore(element, null);
            const detached = document.createDocumentFragment();
            detached.append(first);
            const child = document.createElement('span');
            first.append(child);
            detached.moveBefore(child, first);
            const children = detached.childNodes;
            const descriptor = Object.getOwnPropertyDescriptor(children, '0');
            children.hasOwnProperty(0) && Object.keys(children).join(',') === '0,1' &&
                descriptor.value === child && descriptor.enumerable &&
                child.nextSibling === first && second.firstChild === element &&
                element.firstChild === input && input.value === 'kept' &&
                events.join(',') === 'connected,moved'
        "#,
        ),
        Value::Boolean(true),
    );
}

#[test]
fn option_constructor_keeps_live_selectedness_separate_from_default() {
    assert_eq!(
        check(
            r#"
            const option = new Option('display', 'value', true, false);
            const startsUnselected = option.defaultSelected && !option.selected;
            option.defaultSelected = false;
            option.defaultSelected = true;
            const tracksAttribute = option.selected;
            option.selected = false;
            option.removeAttribute('selected');
            option.setAttribute('selected', '');
            const select = document.createElement('select');
            select.multiple = true;
            select.append(option, new Option('selected', '', false, true));
            startsUnselected && tracksAttribute && !option.selected &&
                option instanceof HTMLOptionElement && option.value === 'value' &&
                select.selectedOptions.length === 1 &&
                select.selectedOptions[0] === select.options[1]
        "#,
        ),
        Value::Boolean(true),
    );
}

#[test]
fn cdata_sections_belong_to_xml_documents_and_clone_as_text() {
    assert_eq!(
        check(
            r#"
        const xml = new Document();
        const other = document.implementation.createDocument(null, 'root', null);
        const node = xml.createCDATASection('a<b');
        const copy = node.cloneNode(true);
        let errors = '';
        try { document.createCDATASection('a') } catch (e) { errors += e.name }
        try { other.createCDATASection(']]>') } catch (e) { errors += e.name }
        node instanceof Text && node instanceof CDATASection &&
            copy.nodeType === Node.CDATA_SECTION_NODE && copy.nodeName === '#cdata-section' &&
            copy.ownerDocument === xml && copy.data === 'a<b' &&
            other.createCDATASection('').nodeType === 4 &&
            errors === 'NotSupportedErrorInvalidCharacterError'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn select_text_uses_utf16_and_does_not_focus_an_unrelated_control() {
    assert_eq!(
        check(
            r#"
            const input = document.createElement('input');
            const area = document.createElement('textarea');
            document.body.append(input, area);
            input.type = 'checkbox';
            area.value = '月🌙';
            input.focus();
            area.select();
            input.selectionStart === null && input.selectionEnd === null &&
            document.activeElement === input && area.selectionStart === 0 && area.selectionEnd === 3
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn selection_ranges_survive_other_controls_and_keep_utf16_offsets() {
    assert_eq!(
        check(
            r#"
        const a=document.createElement('input'), b=document.createElement('textarea');
        a.value='a😀b'; b.value='hello';
        a.setSelectionRange(1,3,'backward'); b.select();
        if(a.selectionDirection!=='backward'||a.selectionStart!==1||a.selectionEnd!==3)throw Error('range');
        a.selectionEnd=2;
        if(a.selectionEnd!==2)throw Error('surrogate');
        a.selectionStart=99;
        if(a.selectionStart!==4||a.selectionEnd!==4)throw Error('clamp');
        a.selectionDirection='forward';
        b.selectionEnd=2;
        b.selectionStart=1;
        a.selectionDirection==='forward' && b.selectionStart===1 && b.selectionEnd===2
    "#
        ),
        Value::Boolean(true)
    );
}
