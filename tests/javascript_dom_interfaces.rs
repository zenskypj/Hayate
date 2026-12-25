use hayate::js::{Limits, ScriptPage, Value};

fn check(source: &str) -> Value {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    page.evaluate(source).unwrap()
}

#[test]
fn dom_exception_constants_and_getters_are_shared_and_brand_checked() {
    assert_eq!(
        check(
            r#"
            const error = new DOMException("bad", "InUseAttributeError");
            const proto = DOMException.prototype;
            const constants = Object.keys(DOMException);
            const immutable = constants.every((key, i) =>
                [DOMException, proto].every(owner => {
                    const d = Object.getOwnPropertyDescriptor(owner, key);
                    return d.value === i + 1 && d.enumerable && !d.writable && !d.configurable;
                }));
            const inherited = ["name", "message", "code"].every(key => {
                const d = Object.getOwnPropertyDescriptor(proto, key);
                if (!d.enumerable || !d.configurable || d.set || Object.hasOwn(error, key)) return false;
                try { d.get.call(Object.create(proto)); } catch (e) { return e instanceof TypeError; }
                return false;
            });
            const initial = String(error);
            Object.defineProperty(error, "name", {value:"AbortError"});
            constants.length === 25 && immutable && inherited &&
                error instanceof Error && Error.isError(error) &&
                error.code === DOMException.INUSE_ATTRIBUTE_ERR && error.code === 10 &&
                new DOMException("", "DOMStringSizeError").code === 0 &&
                new DOMException("", "").code === 0 && new DOMException().name === "Error" &&
                initial === "InUseAttributeError: bad" && String(error) === "AbortError: bad" &&
                Object.prototype.toString.call(error) === "[object DOMException]" &&
                new URLSearchParams(DOMException).get("INVALID_STATE_ERR") === "11";
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn dom_exception_clone_uses_the_original_data_and_preserves_identity() {
    assert_eq!(
        check(
            r#"
            const e = new DOMException("message\uD800", "SyntaxError");
            const stack = e.stack;
            for (const key of ["stack", "name", "message", "code"]) {
                Object.defineProperty(e, key, {enumerable: true, get(){ throw 1; }});
            }
            const [copy, again] = structuredClone([e, e]);
            const abort = structuredClone(AbortSignal.abort().reason);
            copy !== e && copy === again && copy instanceof DOMException &&
                copy.name === "SyntaxError" && copy.message === "message\uD800" &&
                copy.code === DOMException.SYNTAX_ERR && copy.stack === stack &&
                Object.keys(copy).length === 0 && abort instanceof DOMException &&
                abort.name === "AbortError" && abort.code === DOMException.ABORT_ERR;
        "#
        ),
        Value::Boolean(true)
    );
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
fn select_text_uses_utf16_and_focuses_the_selected_textarea() {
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
            document.activeElement === area && area.selectionStart === 0 && area.selectionEnd === 3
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

#[test]
fn tables_keep_live_collections_and_section_order_when_edited() {
    assert_eq!(
        check(
            r#"
        const table = document.createElement('table');
        document.body.append(table);
        const rows = table.rows, bodies = table.tBodies;
        function eq(a,b) { if (a !== b) throw Error(a + ' != ' + b) }
        const first = table.insertRow();
        eq(bodies.length,1);
        eq(first.parentNode,bodies[0]);
        const foot = table.createTFoot(), head = table.createTHead();
        const footer = foot.insertRow(-1);
        const heading = head.insertRow(0);
        const next = table.insertRow(1);
        const appended = table.insertRow(-1);
        eq(appended.parentNode,foot);
        eq(heading.rowIndex,0);
        eq(first.rowIndex,2);
        eq(next.sectionRowIndex,0);
        eq(footer.rowIndex,3);
        eq(rows.length,5);
        eq(rows[1],next);
        eq(rows,table.rows);
        eq(bodies,table.tBodies);
        eq(bodies[0].rows[1],first);
        eq(table.createTHead(),head);
        eq(table.createCaption(),table.caption);
        eq(table.firstChild,table.caption);
        const cells = first.cells;
        const td = first.insertCell(-1);
        const nested = document.createElement('table');
        td.append(nested);
        nested.insertRow().insertCell();
        eq(rows.length,5);
        eq(cells.length,1);
        first.insertCell(0);
        eq(cells[1],td);
        eq(td.cellIndex,1);
        first.deleteCell(0);
        eq(td.cellIndex,0);
        td.rowSpan=0; td.colSpan=5000; td.noWrap=true;
        eq(td.rowSpan,0); eq(td.colSpan,1000); eq(td.hasAttribute('nowrap'),true);
        table.border = '1';
        eq(getComputedStyle(td).borderTopStyle,'inset');
        table.rules = 'cols';
        eq(getComputedStyle(td).borderLeftStyle,'solid');
        eq(getComputedStyle(td).borderTopStyle,'none');
        table.deleteRow(-1);
        eq(appended.rowIndex,-1);
        table.deleteTFoot();
        eq(footer.rowIndex,-1);
        eq(footer.sectionRowIndex,0);
        eq(rows.length,3);
        let errors = '';
        try { table.insertRow(-2) } catch(e) { errors += e.name }
        try { head.deleteRow(3) } catch(e) { errors += e.name }
        try { first.insertCell(5) } catch(e) { errors += e.name }
        eq(errors,'IndexSizeError'.repeat(3));
        table.tHead = null;
        table.tFoot = foot;
        table.deleteCaption();
        table.caption === null && table.tHead === null && table.tFoot === foot &&
        rows instanceof HTMLCollection && cells === first.cells
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn blank_frame_media_and_visual_viewport_follow_the_content_box() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><iframe srcdoc="" width=200 height=150 style="padding:5px;border:3px solid"></iframe>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        const frame = document.querySelector('iframe'), view = frame.contentWindow;
        const vv = view.visualViewport, query = view.matchMedia('(width <= 200px)');
        const events = [];
        view.addEventListener('resize', () => events.push('window'));
        vv.addEventListener('resize', () => events.push('visual'));
        query.addEventListener('change', e => events.push(e.matches));
        if (view.document !== frame.contentDocument || view.frameElement !== frame ||
            frame.width !== '200' || frame.height !== '150' || view.innerWidth !== 200 ||
            !query.matches || vv.width !== 200 || vv.height !== 150 ||
            vv === visualViewport || vv !== view.visualViewport || vv.scale !== 1)
            throw 'initial view';
        frame.width = '250';
        frame.style.height = '80px';
        !query.matches && view.innerWidth === 250 && vv.width === 250 &&
            vv.height === 80 && vv.pageTop === 0 && events.length === 0
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
    page.poll_timer();
    page.poll_timer();
    assert_eq!(
        page.evaluate("events.join()").unwrap(),
        Value::String("window,visual,false".into())
    );
    assert_eq!(page.evaluate(r#"
        frame.setAttribute('sandbox','');
        frame.contentDocument===null && view.matchMedia===undefined && view.visualViewport===undefined &&
            view.getComputedStyle===undefined
    "#).unwrap(), Value::Boolean(true));
}

#[test]
fn blank_document_streams_use_separate_parsers_cascades_and_quirks_modes() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><style>div{width:999px!important}</style>
        <iframe id=q width=180 height=120></iframe>
        <iframe id=s width=320 height=120></iframe>
        <script>
        const qFrame = document.getElementById('q'), sFrame = document.getElementById('s');
        const quirks = qFrame.contentDocument, standard = sFrame.contentDocument;
        if (standard.open() !== standard || standard.readyState !== "loading") throw "open";
        standard.write("<!doctype html><style>body{margin:0}div{width:50vw;height:30px}");
        standard.write("@media (max-width:200px){div{height:10px}}</style><div id='item'>one</div>");
        const original = standard.querySelector('#item');
        standard.writeln("<p>next</p>");
        quirks.open();
        quirks.write("<body style='margin:0'><div id='item' style='width:95;height:25'>old</div>");
        quirks.close();
        standard.close();
        document.write('<em id=outside>outer</em>');
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.evaluate(
            r#"
        const box = standard.getElementById('item'), old = quirks.getElementById('item');
        [document.getElementById('outside').textContent,document.getElementById('item')===null,
         standard.readyState,standard.compatMode,quirks.compatMode,original===box,
         box.ownerDocument===standard,standard.documentElement.clientWidth,box.offsetWidth,
         sFrame.contentWindow.getComputedStyle(box).height,
         old.getBoundingClientRect().width,getComputedStyle(old).height].join()
    "#
        )
        .unwrap(),
        Value::String(
            "outer,true,complete,CSS1Compat,BackCompat,true,true,320,160,30px,95,25px".into()
        )
    );
    assert_eq!(
        page.evaluate(
            r#"
        sFrame.style.width='160px';
        [standard.documentElement.clientWidth,box.offsetWidth,getComputedStyle(box).height,
         standard.createElement('span').offsetWidth].join()
    "#
        )
        .unwrap(),
        Value::String("160,80,10px,0".into())
    );
}

#[test]
fn event_content_attributes_receive_this_and_event_and_cancel_default_actions() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><div id="outer" onclick="log.push(this.id + ':' + event.target.id)">
            <button id="go" onclick="log.push(event.type);return false">Go</button>
            <img id="logo" onclick="log.push(this.id)">
        </div>"#,
        Limits::default(),
    );
    assert_eq!(page.evaluate(r#"
        const log = [], button = document.querySelector('button');
        const fire = () => button.dispatchEvent(new MouseEvent('click',{bubbles:true, cancelable:true}));
        const cancelled = !fire();
        button.onclick = () => log.push('assigned');
        const allowed = fire();
        button.setAttribute('onclick',"log.push('changed')");
        fire();
        button.removeAttribute('onclick');
        button.click();
        document.querySelector('img').click();
        [cancelled,allowed,button.onclick === null,log.join()].join('|')
    "#).unwrap(),Value::String("true|true|true|click,outer:go,assigned,outer:go,changed,outer:go,outer:go,logo,outer:logo".into()));
}

#[test]
fn script_src_attr_policy_applies_to_markup_and_mutations_only() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><meta http-equiv="Content-Security-Policy" content="script-src-attr 'none'">
        <button onclick="++count">Go</button>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        let count = 0;
        const button = document.querySelector('button');
        button.click();
        button.setAttributeNS(null,'onclick','count+=2');
        button.click();
        button.onclick = () => count+=4;
        button.click();
        count
    "#
        )
        .unwrap(),
        Value::Number(4.0)
    );
}

#[test]
fn viewport_scroll_clamps_both_axes_and_keeps_fixed_controls_hittable() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
        body {margin:0}
        main {width:980px;height:1400px}
        #corner {position:absolute;left:930px;top:1360px;width:50px;height:40px}
        #fixed {position:fixed;right:0;top:0;width:40px;height:32px;z-index:3}
        </style><main><div id=corner></div></main><div id=fixed></div>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 360.,
            height: 640.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const de = document.documentElement;
        const fixed = document.getElementById('fixed');
        const corner = document.getElementById('corner');
        window.scrollTo(12000, 12000);
        [de.scrollWidth, de.scrollHeight, de.scrollLeft, de.scrollTop,
         scrollX, scrollY, document.body.scrollLeft, document.body.scrollTop,
         fixed.getBoundingClientRect().left, fixed.getBoundingClientRect().top,
         document.elementFromPoint(350, 12) === fixed,
         document.elementFromPoint(350, 634) === corner].join()
    "#
        )
        .unwrap(),
        Value::String("980,1400,620,760,620,760,0,0,320,0,true,true".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        window.scrollBy({left:-20});
        de.scrollTop = 100;
        const moved = [scrollX, scrollY, visualViewport.pageLeft, visualViewport.pageTop];
        window.scroll(0,0);
        corner.scrollIntoView({block:'end',inline:'nearest'});
        moved.concat([scrollX,scrollY]).join()
    "#
        )
        .unwrap(),
        Value::String("600,100,600,100,620,760".into())
    );
}

#[test]
fn quirks_viewport_scroll_uses_body_except_for_an_independent_scrollport() {
    let mut page = ScriptPage::parse_at_viewport(
        "<style>body{margin:0}main{width:600px;height:900px}</style><main></main>",
        Limits::default(),
        hayate::css::Viewport {
            width: 320.,
            height: 480.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const de = document.documentElement, b = document.body;
        b.scrollLeft = 300;
        b.scrollTop = 200;
        de.scrollTop = 10;
        [document.compatMode, document.scrollingElement === b, b.clientWidth, b.clientHeight,
         de.scrollLeft, de.scrollTop, b.scrollLeft, b.scrollTop, scrollX, scrollY].join()
    "#
        )
        .unwrap(),
        Value::String("BackCompat,true,320,480,0,0,280,200,280,200".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        window.scrollTo(0,0);
        de.style.overflow = 'hidden';
        b.style.cssText = 'height:200px;overflow:auto;margin:0';
        b.scrollTop = 100;
        const independent = [document.scrollingElement === null, b.scrollTop, scrollY,
            document.querySelector('main').getBoundingClientRect().top];
        b.style.overflow = 'visible';
        independent.concat([document.scrollingElement === b]).join()
    "#
        )
        .unwrap(),
        Value::String("true,100,0,-100,true".into())
    );
}

#[test]
fn hidden_scrollports_allow_scripts_and_clip_scrollports_do_not() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
            body{margin:0}section{width:160px;height:80px;overflow:hidden}
            div{width:460px;height:180px}
        </style><section><div></div></section>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 320.,
            height: 480.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const de = document.documentElement, box = document.querySelector('section');
        const inner = document.querySelector('div');
        box.scrollTo(1000,1000);
        window.scrollTo(5000,5000);
        const hidden = [box.scrollLeft,box.scrollTop,inner.getBoundingClientRect().x,
            de.scrollWidth,de.scrollHeight,scrollX,scrollY];
        box.style.overflow = 'clip';
        box.scrollTo(80,80);
        hidden.concat([box.scrollLeft, box.scrollTop, inner.getBoundingClientRect().x]).join()
    "#
        )
        .unwrap(),
        Value::String("300,100,-300,320,480,0,0,0,0,0".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        inner.innerHTML = '<span style="position:absolute;left:10px">x</span>';
        ['hidden clip','clip hidden'].map(value => {
            box.style.overflow = value;
            box.scrollTo(50,60);
            return [getComputedStyle(box).overflowX, getComputedStyle(box).overflowY,
                box.scrollLeft, box.scrollTop].join();
        }).join('|')
    "#
        )
        .unwrap(),
        Value::String("hidden,clip,50,0|clip,hidden,0,60".into())
    );
}

#[test]
fn stable_scrollbar_gutters_adjust_the_containing_block_and_nested_clients() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
        html{scrollbar-gutter:stable both-edges}body{margin:0}
        main{width:100%;height:1200px}aside{position:fixed;inset:0}
        div{width:200px;height:90px;border:2px solid;padding:5px;scrollbar-gutter:stable both-edges;overflow:hidden}
        section{width:100%;height:100px}
        @media(max-width:390px){main{display:none}}
        </style><main></main><aside></aside><div><section></section></div>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 400.,
            height: 600.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const r=document.documentElement,d=document.querySelector('div');
        const measure=()=>[innerWidth,r.scrollWidth,document.querySelector('main').offsetWidth,
            document.querySelector('aside').getBoundingClientRect().x,
            document.querySelector('aside').offsetWidth,d.clientLeft,d.clientWidth,d.scrollWidth,
            d.firstElementChild.offsetWidth].join();
        measure()
    "#
        )
        .unwrap(),
        Value::String("400,370,370,15,370,17,180,180,170".into())
    );
    for (style, expected) in [
        (
            "r.style.scrollbarGutter=d.style.scrollbarGutter='stable'",
            "400,385,385,0,385,2,195,195,185",
        ),
        (
            "r.style.scrollbarWidth=d.style.scrollbarWidth='thin'",
            "400,390,390,0,390,2,200,200,190",
        ),
        (
            "r.style.scrollbarWidth=d.style.scrollbarWidth='none'",
            "400,400,400,0,400,2,210,210,200",
        ),
        (
            "r.style.cssText='scrollbar-gutter:auto';document.body.style.scrollbarGutter='stable'",
            "400,400,400,0,400,2,210,210,200",
        ),
    ] {
        assert_eq!(
            page.evaluate(&format!("{style};measure()")).unwrap(),
            Value::String(expected.into()),
            "{style}"
        );
    }
}

#[test]
fn sticky_geometry_tracks_its_scrollport_without_altering_normal_flow() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
        body{margin:0}main{width:960px;height:1000px}
        nav{position:sticky;left:4px;top:5px;width:150px;height:35px}
        span{display:block;width:100%;height:100%}
        #panel{overflow:auto;width:240px;height:200px}
        #panel div{height:600px}header{position:sticky;top:0;height:20px}
        </style><main><nav><span></span></nav>
        <section id=panel><div><header></header></div></section></main>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 360.,
            height: 480.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const nav=document.querySelector('nav'),inner=document.querySelector('span'),
            h=document.querySelector('header'),p=document.getElementById('panel');
        const sample=()=>[nav.getBoundingClientRect().x,inner.getBoundingClientRect().top,
          document.elementFromPoint(10,10) === inner,nav.offsetTop,nav.offsetLeft].join();
        window.scrollTo(320,300);
        sample()
    "#
        )
        .unwrap(),
        Value::String("4,5,true,0,0".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        window.scrollTo(0,0); p.scrollTop=140;
        [sample(),h.getBoundingClientRect().top,p.getBoundingClientRect().top,
            document.elementFromPoint(50,50)===h].join()
    "#
        )
        .unwrap(),
        Value::String("4,5,true,0,0,35,35,true".into())
    );
}

#[test]
fn overflow_clip_only_clips_its_own_axis_and_clears_stale_offsets() {
    let mut page = ScriptPage::parse_at_viewport(
        "<!doctype html><style>body{margin:0}section{width:100px;height:70px;overflow:clip visible}div{width:500px;height:650px}</style><section><div></div></section>",
        Limits::default(),
        hayate::css::Viewport {
            width: 320.,
            height: 480.,
        },
    );
    assert_eq!(page.evaluate(r#"
        const inner=document.querySelector('div'),wrap=document.querySelector('section');
        const sizes=()=>[document.documentElement.scrollWidth,document.documentElement.scrollHeight,
            document.elementFromPoint(40,180)===inner,document.elementFromPoint(180,40)===inner].join();
        sizes()
    "#).unwrap(),Value::String("320,650,true,false".into()));
    assert_eq!(
        page.evaluate("wrap.style.overflow='visible clip';sizes()")
            .unwrap(),
        Value::String("500,480,false,true".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        wrap.style.overflow='auto'; wrap.scrollTop=100;
        const top=inner.getBoundingClientRect().top;
        wrap.style.overflow='clip';
        [top,inner.getBoundingClientRect().top,wrap.scrollTop].join()
    "#
        )
        .unwrap(),
        Value::String("-100,0,0".into())
    );
}

#[test]
fn clip_margins_affect_paint_hits_and_ancestor_overflow_without_resizing_the_box() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
            body { margin:0 }
            section { width:100px; height:70px; border:5px solid; padding:5px;
                      overflow:clip; overflow-clip-margin:20px }
            div { width:400px; height:80px }
        </style><section><div></div></section>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 240.,
            height: 250.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const wrap = document.querySelector('section'), child = document.querySelector('div');
        const at = x => document.elementFromPoint(x,30) === child;
        const check = x => [getComputedStyle(wrap).overflowClipMargin, wrap.offsetWidth,
            wrap.clientWidth, at(x - 1), at(x)].join();
        check(135)
    "#
        )
        .unwrap(),
        Value::String("20px,120,110,true,false".into())
    );
    for (rule, right, computed) in [
        ("10px content-box", 120, "content-box 10px"),
        ("border-box", 120, "border-box"),
        ("padding-box -15px", 100, "-15px"),
        ("content-box calc(1em - 6px)", 120, "content-box 10px"),
        ("padding-box 0px", 115, "0px"),
    ] {
        assert_eq!(
            page.evaluate(&format!(
                "wrap.style.overflowClipMargin='{rule}';check({right})"
            ))
            .unwrap(),
            Value::String(format!("{computed},120,110,true,false").as_str().into()),
            "{rule}"
        );
    }
    assert_eq!(
        page.evaluate(
            r#"
        wrap.style.overflowClipMargin='150px';
        const width = document.documentElement.scrollWidth;
        wrap.style.overflow='hidden';
        [width, document.documentElement.scrollWidth, at(116), wrap.scrollWidth].join()
    "#
        )
        .unwrap(),
        Value::String("265,240,false,410".into())
    );
}

#[test]
fn long_image_descriptions_stay_in_their_responsive_grid_track_before_loading() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
            body {margin:0;overflow-wrap:break-word}
            section {display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:26px;margin:0 14px}
            div {max-width:100%;width:250px}
            img {display:block;max-width:100%;height:auto}
        </style><section><div></div><div><img loading=lazy width=250 height=350
          alt="幅の狭い画面でも長い書籍タイトルや著者の情報を画像の幅に合わせて折り返す。"></div></section>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 390.,
            height: 844.,
        },
    );
    assert_eq!(
        page.evaluate(
            r#"
        const img=document.querySelector('img'), style=getComputedStyle(img);
        const widths=()=>[document.documentElement.scrollWidth,document.body.scrollWidth,
            img.parentNode.scrollWidth,img.offsetWidth,img.offsetHeight].join();
        [style.overflow,style.overflowClipMargin,widths()].join()
    "#
        )
        .unwrap(),
        Value::String("clip,content-box,390,390,168,168,235".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        img.style.whiteSpace='nowrap';
        img.alt = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.repeat(10);
        widths()
    "#
        )
        .unwrap(),
        Value::String("390,390,168,168,235".into())
    );
}

#[test]
fn scrollable_overflow_uses_transformed_and_reachable_bounds() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
        body{margin:0}section{width:100px;height:100px;overflow:auto;border:5px solid;scrollbar-width:none}
        #box{width:200px;height:200px}
        </style><section><div id=box></div></section>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 320.,
            height: 480.,
        },
    );
    page.evaluate(r#"
        const box=document.getElementById('box'),container=document.querySelector('section');
        function size(transform){
          box.style.transform=transform;
          container.scrollTo(10000,10000);
          return [container.scrollWidth,container.scrollHeight,Math.round(container.scrollLeft),Math.round(container.scrollTop)].join()
        }
    "#).unwrap();
    for (transform, expected) in [
        ("translate(200px,300px)", "400,500,300,400"),
        ("rotate(45deg)", "241,241,141,141"),
        ("scale(2)", "300,300,200,200"),
        ("translate(300px,-300px)", "100,100,0,0"),
        ("translate(-25%,-25%)", "150,150,50,50"),
    ] {
        assert_eq!(
            page.evaluate(&format!("size('{transform}')")).unwrap(),
            Value::String(expected.into()),
            "{transform}"
        );
    }
    assert_eq!(
        page.evaluate(
            r#"
        box.innerHTML='<div style="width:200px;height:200px;transform:scale(3)"></div>';
        size('scale(.5)')
    "#
        )
        .unwrap(),
        Value::String("250,250,150,150".into())
    );
    assert_eq!(
        page.evaluate(
            r#"
        container.style.overflow="visible"; box.innerHTML='';
        box.style.transform="translate(300px,400px)";
        window.scrollTo(9000,9000);
        [document.documentElement.scrollWidth,document.documentElement.scrollHeight,
            scrollX,scrollY,document.elementFromPoint(310,470)===box].join()
    "#
        )
        .unwrap(),
        Value::String("505,605,185,125,true".into())
    );
}

#[test]
fn scroll_parent_and_scroll_into_view_follow_containing_blocks() {
    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html><style>
        body{margin:0}#outer{height:200px;overflow:auto}#block{height:980px;position:relative}
        #inner{height:100px;overflow:hidden}#target{height:50px}
        #out{position:absolute;top:550px;width:200px;height:60px}
        #pin{position:fixed;left:0;top:0;width:80px;height:20px}
        </style><section id=outer><div id=block><div id=inner>
        <div style="height:400px"></div><div id=target></div><div id=out></div>
        <div id=pin><div id=fixedChild style="height:200px"></div></div>
        </div></div></section>"#,
        Limits::default(),
        hayate::css::Viewport {
            width: 360.,
            height: 480.,
        },
    );
    assert_eq!(page.evaluate(r#"
        const el=id=>document.getElementById(id);
        [el('target').scrollParent===el('inner'),el('out').scrollParent===el('outer'),
         el('pin').scrollParent===null,el('fixedChild').scrollParent===null,
         el('outer').scrollParent===document.documentElement,document.documentElement.scrollParent===null].join()
    "#).unwrap(),Value::String("true,true,true,true,true,true".into()));
    assert_eq!(
        page.evaluate(
            r#"
        el('target').scrollIntoView({container:'nearest',block:'end'});
        const result=[el('inner').scrollTop,el('outer').scrollTop];
        el('out').scrollIntoView({block:'start'});
        result.concat([el('inner').scrollTop,el('outer').scrollTop,scrollY]).join()
    "#
        )
        .unwrap(),
        Value::String("350,0,350,550,0".into())
    );
}

#[test]
fn aria_and_html_reflection_use_the_element_prototypes_and_live_attributes() {
    assert_eq!(
        check(
            r#"
        const el = document.createElement('div');
        const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
        for (const node of [el,svg]) {
            if (node.ariaExpanded !== null || node.role !== null) throw 'absent';
            node.ariaExpanded = false;
            node.ariaValueNow = 0;
            node.role = 'button';
            if (!node.matches('[aria-expanded=false][aria-valuenow="0"][role=button]')) throw 'reflect';
            node.setAttribute('aria-expanded','true');
            if (node.ariaExpanded !== 'true') throw 'reverse';
            node.ariaExpanded = null;
            if (node.hasAttribute('aria-expanded')) throw 'remove';
        }
        const d = Object.getOwnPropertyDescriptor(Element.prototype, 'ariaLabel');
        let branded = false;
        try { d.get.call(document); } catch(e) { branded = e instanceof TypeError; }
        d.set.call(el, 'Menu');
        el.title = 'Details';
        el.inert = 'false';
        el.inputMode = 'NUMERIC';
        branded && d.enumerable && d.configurable && el.ariaLabel === 'Menu' &&
            el.getAttribute('title') === 'Details' && el.hasAttribute('inert') &&
            el.inputMode === 'numeric' && el.getAttribute('inputmode') === 'NUMERIC'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn reflected_keywords_numbers_and_editing_states_follow_content_attributes() {
    assert_eq!(
        check(
            r#"
        const parent = document.createElement('div'), child = document.createElement('span');
        document.body.append(parent); parent.append(child);
        parent.contentEditable = 'PLAINTEXT-ONLY';
        parent.translate = false;
        if (!child.isContentEditable || child.contentEditable !== 'inherit' || child.translate) throw 'inherit';
        child.contentEditable = 'false';
        if (child.isContentEditable || !child.matches(':read-only')) throw 'false';
        let caught = false;
        try { child.contentEditable = ''; } catch(e) { caught = e.name === 'SyntaxError'; }
        child.contentEditable = 'inherit';
        const t = document.createElement('textarea'), form = document.createElement('form');
        t.setAttribute('rows',' +12px');
        t.cols = 0;
        form.method = 'PoSt';
        form.encoding = 'TEXT/PLAIN';
        const link = document.createElement('link');
        link.crossOrigin = '';
        caught && child.isContentEditable && t.rows === 12 && t.cols === 20 &&
            form.method === 'post' && form.getAttribute('method') === 'PoSt' &&
            form.enctype === 'text/plain' && link.crossOrigin === 'anonymous' &&
            link.fetchPriority === 'auto'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn value_as_number_converts_between_html_units_and_epoch_milliseconds() {
    assert_eq!(
        check(
            r#"
        const input = document.createElement('input');
        for (const [kind,text,n] of [
            ['date','1969-12-31',-86400000],['week','1970-W01',-259200000],
            ['month','1969-12',-1],['time','01:02:03.004',3723004],
            ['datetime-local','1970-01-01T00:00:01',1000],['number','-3.5',-3.5]
        ]) {
            input.type = kind;
            input.value = text;
            if (input.valueAsNumber !== n) throw 'read ' + kind;
            input.valueAsNumber = NaN;
            if (input.value !== '') throw 'clear';
            input.valueAsNumber = n;
            if (input.value !== text) throw 'write ' + kind;
        }
        input.type = 'date'; input.value = '2023-02-29';
        if (input.value || !Number.isNaN(input.valueAsNumber)) throw 'leap';
        input.type = 'range'; input.min = '2'; input.max = '10'; input.step = '2';
        input.value = '7';
        if (input.valueAsNumber !== 8 || input.defaultValue !== '') throw 'step';
        input.type = 'email'; input.multiple = true; input.value = ' a@b.c , d@e.f ';
        let caught = false;
        try { input.valueAsNumber = 3; } catch (e) { caught = e.name === 'InvalidStateError'; }
        caught && input.value === 'a@b.c,d@e.f'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn date_objects_and_step_methods_share_input_constraints() {
    assert_eq!(
        check(
            r#"
        const e = document.createElement('input');
        e.type = 'date';
        e.valueAsDate = new Date(Date.UTC(2024,1,29,12));
        if (e.value !== '2024-02-29' || e.valueAsDate.getUTCHours() !== 0) throw 'UTC';
        e.stepUp();
        if (e.value !== '2024-03-01') throw 'leap';
        e.type = 'month';
        e.valueAsDate = new Date(-1);
        if (e.value !== '1969-12' || e.valueAsDate.getTime() !== -2678400000) throw 'month';
        e.type = 'time';
        e.valueAsNumber = -1;
        if (e.value !== '23:59:59.999') throw 'wrap';
        e.type = 'number'; e.min = '0.1'; e.step = '0.2'; e.value = '0.2';
        e.stepUp(2);
        if (e.value !== '0.5') throw 'align';
        e.stepDown();
        if (e.value !== '0.3') throw 'decimal';
        e.step = 'any';
        let caught = false;
        try {e.stepUp()} catch(err) {caught = err.name === 'InvalidStateError'}
        e.type = 'color'; e.value = 'invalid';
        caught && e.valueAsDate === null && e.value === '#000000'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn html_collection_tracks_named_properties_and_submitters() {
    assert_eq!(
        check(
            r#"
        document.body.innerHTML = '<form><input id="one" name="a" value="1"><button name="send" value="go">send</button></form>';
        const form = document.querySelector('form'), list = form.children;
        const desc = Object.getOwnPropertyDescriptor(list, 'a');
        if (!desc || desc.writable || desc.enumerable || desc.value!==list[0] ||
            list.namedItem('')!==null || Reflect.deleteProperty(list,'one') ||
            Reflect.set(list,'0',null)) throw Error('collection descriptors');
        const data = new FormData(form,list.send);
        list[0].id = 'changed';
        list.one === undefined && list.changed === list.a &&
            Object.getOwnPropertyNames(list).join()==='0,1,changed,a,send' &&
            Object.keys(list).join()==='0,1' && data.get('send')==='go'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn attribute_and_dataset_names_track_mutations() {
    assert_eq!(
        check(
            r#"
        const el=document.createElement('div');
        el.id='target';
        el.setAttribute('data-user-id','a');
        el.dataset.sessionKey='b';
        if(Object.getOwnPropertyNames(el.attributes).join()!=='0,1,2,id,data-user-id,data-session-key') throw 'attributes';
        if(Object.keys(el.dataset).join()!=='userId,sessionKey') throw 'keys';
        delete el.dataset.userId;
        !el.hasAttribute('data-user-id') && Object.keys(el.dataset).join()==='sessionKey'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn token_lists_track_independent_attributes() {
    assert_eq!(
        check(
            r#"
        const el = document.createElement('link');
        const rel = el.relList, sizes = el.sizes;
        el.setAttribute('rel', 'alternate alternate');
        rel.add('stylesheet');
        sizes.value = '16x16 32x32';
        el.classList.add('example');
        rel === el.relList && rel.values === Array.prototype.values &&
            [...rel].join(' ') === 'alternate stylesheet' &&
            el.getAttribute('sizes') === '16x16 32x32' && el.className === 'example'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn shared_encoding_preserves_offset_tail_and_memory_aliases() {
    assert_eq!(
        check(
            r#"
        const memory = new WebAssembly.Memory({initial:1, maximum:2, shared:true});
        const old = new Uint8Array(memory.buffer);
        old.fill(33, 0, 8);
        memory.grow(1);
        const view = new Uint8Array(memory.buffer, 1, 4);
        const result = new TextEncoder().encodeInto('日月', view);
        old.length === 65536 && memory.buffer.byteLength === 131072 &&
            result.read === 1 && result.written === 3 &&
            new TextDecoder().decode(old.subarray(0, 6)) === '!日!!'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn image_submitter_uses_local_coords_and_respects_cancellation() {
    assert_eq!(
        check(
            r#"
        const form = document.createElement('form');
        const image = document.createElement('input');
        image.type = 'image';
        image.name = 'point';
        image.style.cssText = 'width:80px;height:60px';
        form.appendChild(image);
        document.body.appendChild(form);
        let coords = '';
        form.onsubmit = e => {
            e.preventDefault();
            const data = new FormData(form, e.submitter);
            coords += data.get('point.x') + ',' + data.get('point.y');
        };
        const rect = image.getBoundingClientRect();
        const click = () => image.dispatchEvent(new MouseEvent('click', {
            cancelable:true, clientX:rect.left + 7, clientY:rect.top + 9
        }));
        click();
        image.onclick = e => e.preventDefault();
        click();
        coords === '7,9'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn repeated_queries_follow_id_changes_reorders_and_fragment_moves() {
    let mut page = ScriptPage::parse(
        &format!(
            "<!doctype html><main><b id=x></b><b id=x></b>{}</main>",
            "<i></i>".repeat(70)
        ),
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        const host = document.querySelector('main');
        const kids = host.children, tags = host.getElementsByTagName('B');
        const snapshot = host.querySelectorAll('#x');
        const a = snapshot[0], b = snapshot[1];
        function first(node) {
            return document.getElementById('x') === node && document.getElementById('x') === node &&
                host.querySelector('#x') === node && host.querySelector('#x') === node;
        }
        const initial = first(a) && kids.length === 72 && tags[0] === a;
        host.insertBefore(b,a);
        const moved = tags[0] === b && kids[0] === b && first(b);
        b.id = 'y';
        const renamed = first(a);
        a.removeAttribute('id');
        const removed = first(null);
        const f = document.createDocumentFragment();
        f.appendChild(a);
        a.id = 'x';
        const detached = first(null) && tags.length === 1 && kids.length === 71;
        const last = host.lastChild;
        const observer = new MutationObserver(()=>{});
        observer.observe(host,{childList:true});
        host.appendChild(f);
        const record = observer.takeRecords()[0];
        initial && moved && renamed && removed && detached && first(a) &&
            tags[1] === a && kids[71] === a && snapshot[0] === a && snapshot[1] === b &&
            record.previousSibling === last && record.nextSibling === null &&
            record.addedNodes[0] === a && f.childNodes.length === 0
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn html_attribute_deduplication_keeps_first_value_across_threshold() {
    let mut page = ScriptPage::parse(
        "<!doctype html><p A=1 a=2 b c d e f g h A=3 i=4 I=5>",
        Limits::default(),
    );
    assert_eq!(
        page.evaluate("const p=document.querySelector('p'); p.attributes.length===9 && p.getAttribute('a')==='1' && p.getAttribute('i')==='4'").unwrap(),
        Value::Boolean(true),
    );
}

#[test]
fn qualified_names_survive_cloning_adoption_and_namespace_lookups() {
    assert_eq!(
        check(
            r#"
        const ns = "urn:example";
        const xmlns = "http://www.w3.org/2000/xmlns/";
        const html = "http://www.w3.org/1999/xhtml";
        const doc = document.implementation.createDocument(ns, "p:root");
        const root = doc.documentElement;
        root.setAttributeNS(xmlns,"xmlns:q","urn:inner");
        const item = root.appendChild(doc.createElementNS(html, "h:span"));
        const clone = item.cloneNode(true);
        const detached = clone.isEqualNode(item) && item.tagName === "h:span" &&
            item.lookupPrefix(ns) === "p" && item.lookupNamespaceURI("q") === "urn:inner" &&
            item.lookupNamespaceURI("xml") === "http://www.w3.org/XML/1998/namespace";
        document.body.appendChild(clone);
        const alt = document.createElementNS(html, "k:span");
        const plain = doc.createElement("Node");
        root.appendChild(plain);
        detached && root.namespaceURI === ns && root.prefix === "p" && root.localName === "root" &&
            root.tagName === "p:root" && doc.contentType === "application/xml" && doc.location === null &&
            clone.tagName === "H:SPAN" && clone.localName === "span" &&
            clone instanceof HTMLSpanElement && !clone.isEqualNode(alt) &&
            document.getElementsByTagName("H:SPAN")[0] === clone &&
            doc.getElementsByTagNameNS(null, "Node")[0] === plain &&
            doc.getElementsByTagNameNS(html,"span")[0] === item &&
            doc.getElementsByTagName("h:span")[0] === item &&
            document.createElement("A:b").prefix === null &&
            document.createElement("a:b").localName === "a:b" &&
            plain.prefix === null && plain.namespaceURI === null;
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn document_factories_validate_before_mutating_and_keep_their_owner_document() {
    assert_eq!(
        check(
            r#"
        const other = document.implementation.createHTMLDocument();
        const api = other.implementation;
        const d = api.createDocumentType("root", "", "");
        other.replaceChild(d, other.doctype);
        const order = [];
        let failures = [];
        const pair = x => ({toString() {order.push(x); return x;}});
        document.createElementNS(pair("urn:q"), pair("q:tag"));
        for (const make of [
            () => api.createDocument(null, "p:tag", d),
            () => other.createElementNS("urn:test","xml:entry"),
            () => other.createElementNS("urn:test", "p:"),
            () => other.createElement("1tag"),
            () => other.createAttribute("a=b"),
            () => other.body.setAttribute("x y", ""),
            () => document.createElementNS("urn:test"),
        ]) {
            try { make(); } catch(e) {failures.push(e.name);}
        }
        d.ownerDocument === other && d.parentNode === other && other.doctype === d &&
            api === other.implementation && api !== document.implementation &&
            api.hasFeature() && order.join() === "urn:q,q:tag" &&
            failures.join() === "NamespaceError,NamespaceError,InvalidCharacterError,InvalidCharacterError,InvalidCharacterError,InvalidCharacterError,TypeError" &&
            other.body.webkitMatchesSelector("body") && other.createElement("Étage").tagName === "ÉTAGE";
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn xml_parser_preserves_actual_prefix_and_declarations_with_shared_uris() {
    assert_eq!(
        check(
            r#"
        const doc = new DOMParser().parseFromString(
            '<a:r xmlns:a="urn:1" xmlns:b="urn:1" xmlns:c="urn:3"><b:m x="1"/></a:r>', "application/xml");
        const node = doc.documentElement.firstChild;
        node.prefix === "b" && node.lookupNamespaceURI("c") === "urn:3" &&
            node.nodeName === "b:m" && node.lookupPrefix("urn:1") === "b" &&
            node.getAttributeNode("x").lookupNamespaceURI("a") === "urn:1" &&
            doc.documentElement.getAttributeNS("http://www.w3.org/2000/xmlns/", "b") === "urn:1";
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn processing_instruction_attributes_parse_strictly_and_react_to_data_edits() {
    assert_eq!(
        check(
            r#"
        const pi = new ProcessingInstruction("xml-stylesheet", "x='&amp;#65;'   å=\"&#x1f600;\"");
        const initial = pi.ownerDocument === document && pi.target === "xml-stylesheet" &&
            pi.getAttribute("x") === "&#65;" && pi.getAttribute("å") === "😀" &&
            pi.getAttributeNames().join() === "x,å";
        const observer = new MutationObserver(()=>{});
        observer.observe(pi,{attributes:true,characterData:true, characterDataOldValue:true});
        const original = pi.data;
        pi.removeAttribute("absent");
        pi.toggleAttribute("absent",false);
        pi.setAttribute("x", "<a>&\"");
        const records = observer.takeRecords();
        const serialized = pi.data === 'x="&lt;a&gt;&amp;&quot;" å="😀"' &&
            records.length === 1 && records[0].type === "characterData" && records[0].oldValue === original;
        const clone = pi.cloneNode(true);
        pi.replaceData(0,pi.length,'name="1" name="2"');
        const invalid = !pi.hasAttributes();
        pi.data = 'ok="1" broken=unquoted';
        const malformed = !pi.hasAttributes();
        let errors = 0;
        for (const [key,value] of [["a","\u0000"],["0foo","a"],["name","\ud800"],["a","?>"]]) {
            try {pi.setAttribute(key,value);} catch(e) {if(e.name === "InvalidCharacterError") errors++;}
        }
        initial && serialized && invalid && malformed && clone.getAttribute("x") === "<a>&\"" &&
            pi.getAttribute("a") === "?>" && pi.data === 'a="?&gt;"' && errors === 3;
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn named_node_map_tracks_live_attributes_without_hiding_methods() {
    assert_eq!(
        check(
            r#"
        const element = document.createElement("div");
        const map = element.attributes;
        const item = document.createAttribute("ITEM");
        const data = document.createAttributeNS("urn:test", "t:key");
        const previous = map.setNamedItem(item);
        map.setNamedItemNS(data);
        const keys = [];
        for (const key in map) if (Object.hasOwn(map,key)) keys.push(key);
        const prototype = map.item === NamedNodeMap.prototype.item && map.item(0) === item;
        const same = map.getNamedItem("ITEM") === element.getAttributeNode("item") &&
            map.getNamedItemNS("urn:test","key") === data && data.ownerElement === element;
        const third = document.createAttribute("item");
        const replaced = element.setAttributeNode(third);
        const removed = map.removeNamedItemNS("urn:test","key");
        let missing = false;
        try {map.removeNamedItem("nope");} catch(e) {missing = e.name === "NotFoundError";}
        keys.join() === "0,1" && previous === null && prototype && same && missing &&
            replaced === item && replaced.ownerElement === null && removed === data &&
            map.length === 1 && map[0] === third && map[1] === undefined && map.item(1) === null;
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn dataset_and_reflected_content_ignore_unrelated_namespaces() {
    assert_eq!(
        check(
            r#"
        const el = document.createElement("div");
        el.setAttributeNS("urn:other", "style", "color:red");
        el.setAttributeNS(null, "style", "color:green");
        el.setAttributeNS("urn:other", "data-leak", "1");
        el.setAttribute("data-user-id", "a");
        const data = el.dataset;
        const keys = [];
        for(const key in data) keys.push(key);
        Object.defineProperty(DOMStringMap.prototype,"foo",{get(){return "inherited"}});
        const inherited = data.foo;
        data.foo = 5;
        let error;
        try { data["bad key"] = 1; } catch (e) {error = e.name;}
        const frame = document.createElement("iframe");
        frame.setAttributeNS("urn:other","src","https://example.com/");
        el.getAttribute("style") === "color:red" && el.style.color === "green" &&
            data["user-id"] === undefined && keys.join() === "userId" && data.userId === "a" &&
            data.leak === undefined && inherited === "inherited" && data.foo === "5" &&
            error === "InvalidCharacterError" && frame.src === "";
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn slot_assignment_uses_only_reflected_name_and_slot_attributes() {
    assert_eq!(
        check(
            r#"
        const host = document.createElement('div');
        const slot = document.createElement('slot');
        slot.name = 'target';
        host.attachShadow({mode:'open'}).append(slot);
        const child = host.appendChild(document.createElement('span'));
        child.setAttributeNS('urn:other', 'slot', 'target');
        const empty = child.slot === '' && child.assignedSlot === null &&
            slot.getAttribute('name') === 'target' && !slot.assignedNodes().length;
        child.slot = 'target';
        const assigned = child.assignedSlot === slot && slot.assignedNodes()[0] === child;
        slot.name = '';
        empty && assigned && child.assignedSlot === null
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn manual_slot_assignment_is_ordered_exclusive_and_survives_detachment() {
    assert_eq!(
        check(
            r#"
        const host = document.createElement('section');
        const root = host.attachShadow({mode:'open', slotAssignment:'manual'});
        const one = document.createElement('slot'), two = document.createElement('slot');
        const a = document.createElement('div'), b = document.createTextNode('b');
        root.append(one,two);
        one.append("fallback");
        host.append(a,b);
        if (root.slotAssignment !== 'manual' || one.matches(':has-slotted') ||
            one.assignedNodes({flatten:true})[0].data !== 'fallback') throw 'default';
        one.assign(b,a,b);
        if (one.assignedNodes().length !== 2 || one.assignedNodes()[0] !== b ||
            one.assignedElements()[0] !== a || !one.matches(':has-slotted(div)')) throw 'order';
        let invalid = false;
        try {one.assign(b, document.createComment('c'));} catch(e) {invalid = e instanceof TypeError;}
        if (!invalid || a.assignedSlot !== one) throw 'atomic';
        two.assign(a);
        if (one.assignedNodes().length !== 1 || !one.matches(':has-slotted') ||
            one.matches(':has-slotted(*)') || a.assignedSlot !== two) throw 'exclusive';
        two.remove();
        if (a.assignedSlot || two.assignedNodes().length) throw 'detached';
        root.append(two);
        if (a.assignedSlot !== two) throw 'reattach';
        two.assign();
        !a.assignedSlot && !two.matches(':has-slotted')
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn part_tokens_and_shadow_state_are_reflected_without_affecting_light_children() {
    assert_eq!(
        check(
            r#"
        const host = document.createElement("div");
        const root = host.attachShadow({mode:"open"});
        root.innerHTML = '<style>:host:has(.active) { color: green }</style><button part="action" disabled></button>';
        document.body.appendChild(host);
        host.innerHTML = '<span class="active"></span>';
        const style = document.head.appendChild(document.createElement("style"));
        style.textContent = "div::part(control):disabled { opacity: 0.3 }";
        const button = root.firstChild.nextSibling;
        if (getComputedStyle(host).color === 'rgb(0, 128, 0)') throw "outside";
        button.part.add("control");
        button.classList.add('active');
        button.part === button.part && button.getAttribute('part') === 'action control' &&
            getComputedStyle(host).color === 'rgb(0, 128, 0)' &&
            getComputedStyle(button).opacity === '0.3'
    "#
        ),
        Value::Boolean(true)
    );
}
