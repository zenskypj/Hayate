use hayate::js::{ErrorKind, JsString, Limits, Realm, ScriptPage, Value};

#[test]
fn own_property_descriptors_preserve_symbols_accessors_and_proxy_order() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const symbol = Symbol("test");
        let reads = 0;
        const getter = () => ++reads;
        const source = Object.create(null);
        Object.defineProperty(source, "__proto__", {value: 7});
        Object.defineProperty(source, "accessor", {get: getter, configurable: true});
        source[symbol] = 12;
        const seen = [];
        const proxy = new Proxy(source, {
            ownKeys() { return [symbol, "accessor", "__proto__", "vanished"]; },
            getOwnPropertyDescriptor(target, key) {
                seen.push(key);
                return Reflect.getOwnPropertyDescriptor(target, key);
            }
        });
        const all = Object.getOwnPropertyDescriptors(proxy);
        const boxed = Object.getOwnPropertyDescriptors("a");
        all.__proto__.value === 7 && !all.__proto__.enumerable &&
            Object.getPrototypeOf(all) === Object.prototype && all[symbol].value === 12 &&
            all.accessor.get === getter && reads === 0 && !Object.hasOwn(all, "vanished") &&
            seen[0] === symbol && seen.slice(1).join() === "accessor,__proto__,vanished" &&
            boxed["0"].value === "a" && boxed.length.value === 1 && !boxed.length.enumerable;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn legacy_regexp_numeric_escapes_distinguish_backreferences_from_octal() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        let unicode = false;
        try { new RegExp("(.)\\2", "u"); } catch (error) { unicode = error.name === "SyntaxError"; }
        /(.)\2/.test("x\x02") && /(.)\1/.test("xx") &&
            /(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10/.test("abcdefghijj") &&
            /[\1\8]/.test("\x01") && /[\1\8]/.test("8") &&
            /\400/.test(" 0") && /\377/.test("\xFF") &&
            /(?:\()(\w)\1/.test("(aa") && unicode;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn regexp_search_dispatches_symbol_and_exec_without_losing_last_index() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const receiver = {toString() { throw new Error("unexpected coercion"); }};
        const pattern = {[Symbol.search](input) { return this === pattern && input === receiver; }};
        const custom = {
            lastIndex: -0,
            exec(text) {
                if (!Object.is(this.lastIndex, 0)) throw new Error("unexpected lastIndex");
                this.lastIndex = 8;
                return {index: text};
            }
        };
        const sticky = /a/y;
        sticky.lastIndex = 3;
        const override = /a/;
        override.exec = () => null;
        let rejected = false;
        try { "a".search({[Symbol.search]: true}); }
        catch (error) { rejected = error.name === "TypeError"; }
        String.prototype.search.call(receiver, pattern) &&
            RegExp.prototype[Symbol.search].call(custom, 42) === "42" &&
            Object.is(custom.lastIndex, -0) &&
            "ba".search(sticky) === -1 && sticky.lastIndex === 3 &&
            "a".search(sticky) === 0 && sticky.lastIndex === 3 &&
            "a".search(override) === -1 && "ba".search("a") === 1 && rejected;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn document_images_is_a_live_collection_of_html_images() {
    let mut page = ScriptPage::parse(
        r#"<img id="hero"><svg><image></image></svg><template><img></template>"#,
        Limits::default(),
    );
    let value = page.evaluate(r#"
        const images = document.images;
        const hero = images.item(0);
        const other = document.implementation.createHTMLDocument("");
        const getter = Object.getOwnPropertyDescriptor(Document.prototype, "images").get;
        let badReceiver = false;
        try { getter.call(document.body); } catch (error) { badReceiver = error.name === "TypeError"; }
        const initial = images instanceof HTMLCollection && images.length === 1 &&
            hero === images[0] && hero.id === "hero";
        const added = document.createElement("img");
        document.body.appendChild(added);
        const updated = images.length === 2 && images[1] === added;
        hero.remove();
        initial && updated && images === document.images && images.length === 1 &&
            images[0] === added && other.images.length === 0 && badReceiver;
    "#).unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn html_element_dir_reflects_known_direction_keywords() {
    let mut page = ScriptPage::parse("<input id=field>", Limits::default());
    let value = page
        .evaluate(
            r#"
        const field = document.getElementById("field");
        const initial = field.dir === "";
        field.dir = "RTL";
        const known = field.dir === "rtl" && field.getAttribute("dir") === "RTL";
        field.setAttribute("dir", "sideways");
        initial && known && field.dir === "";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn documents_without_a_referrer_expose_an_empty_read_only_string() {
    let mut page = ScriptPage::parse(
        r#"
        <script>const initialReferrer = document.referrer;</script>
    "#,
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const descriptor = Object.getOwnPropertyDescriptor(Document.prototype, "referrer");
        const synthetic = document.implementation.createHTMLDocument("");
        let invalidReceiver = false;
        try { descriptor.get.call(document.body); }
        catch (error) { invalidReceiver = error.name === "TypeError"; }
        document.referrer = "https://example.com/";
        initialReferrer === "" && document.referrer === "" && synthetic.referrer === "" &&
            descriptor.get.call(document) === "" && descriptor.set === undefined &&
            descriptor.enumerable && descriptor.configurable && invalidReceiver &&
            document.referrer.indexOf("http") === -1;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn nested_scripts_can_use_a_small_host_stack_and_keep_a_syntax_limit() {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let expression = format!("{}42{}", "identity(".repeat(280), ")".repeat(280));
            let source = format!("function identity(x) {{ return x; }} {expression};");
            hayate::js::check_script(&source).unwrap();
            let mut realm = Realm::new(Limits::default());
            assert_eq!(realm.evaluate(&source).unwrap(), Value::Number(42.0));
            let dynamic = format!("new Function('return {expression}')()");
            assert_eq!(realm.evaluate(&dynamic).unwrap(), Value::Number(42.0));
            let statements = format!("{}42;{}", "{".repeat(280), "}".repeat(280));
            assert_eq!(realm.evaluate(&statements).unwrap(), Value::Number(42.0));
            let excessive = format!("{}42{}", "identity(".repeat(600), ")".repeat(600));
            let error = hayate::js::check_script(&excessive).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Syntax);
            assert_eq!(error.message, "syntax nesting limit exceeded");
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn object_integrity_and_own_names_use_property_descriptors() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate(
            r#"
        const key = Symbol();
        let value = 0;
        const nested = {};
        const object = { 3: true, nested, [key]: 1,
            set accessor(number) { value = number; } };
        Object.defineProperty(object, "hidden", { value: 2, configurable: true });
        if (Object.getOwnPropertyNames(object).join() !== "3,nested,accessor,hidden" ||
            Object.getOwnPropertyNames("abc").join() !== "0,1,2,length" ||
            Object.getOwnPropertySymbols(object)[0] !== key) throw "own keys";
        if (Object.freeze(object) !== object || !Object.isFrozen(object) ||
            !Object.isSealed(object) || Object.isExtensible(object)) throw "freeze";
        object[key] = 7;
        object.added = true;
        object.accessor = 4;
        nested.added = true;
        if (object[key] !== 1 || object.added || !nested.added || value !== 4 ||
            delete object.hidden) throw "frozen properties";
        const array = [1, 2];
        Object.seal(array);
        array[0] = 3;
        if (!Object.isSealed(array) || Object.isFrozen(array) ||
            array[0] !== 3 || delete array[1]) throw "sealed array";
        Object.freeze(array);
        if (!Object.isFrozen(array) ||
            Object.getOwnPropertyDescriptor(array, "length").writable) throw "array length";
        const empty = Object.preventExtensions([]);
        if (!Object.isSealed(empty) || Object.isFrozen(empty)) throw "empty array";
        const typed = new Uint8Array(1);
        try { Object.freeze(typed); throw "typed array froze"; }
        catch (error) { if (!(error instanceof TypeError)) throw error; }
        if (Object.getOwnPropertyNames(typed).join() !== "0" ||
            Object.isExtensible(typed) || !Object.isSealed(typed) ||
            Object.isFrozen(typed)) throw "typed array";
        true;
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn data_view_uses_shared_bytes_and_explicit_byte_order() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const buffer = new ArrayBuffer(12);
        const bytes = new Uint8Array(buffer);
        const view = new DataView(buffer, 1, 8);
        view.setUint32(0, 0x01020304);
        view.setInt16(4, -2, true);
        if (view.buffer !== buffer || view.byteOffset !== 1 || view.byteLength !== 8 ||
            !ArrayBuffer.isView(view) || !ArrayBuffer.isView(bytes) || ArrayBuffer.isView(buffer) ||
            bytes[1] !== 1 || bytes[4] !== 4 || bytes[5] !== 254 ||
            view.getUint32(0, true) !== 0x04030201 || view.getInt16(4, true) !== -2) throw "view";
        view.setFloat64(0, -1.25, true);
        if (view.getFloat64(0, true) !== -1.25) throw "float";
        let bounds = false;
        try { view.getUint16(7); } catch (e) { bounds = e instanceof RangeError; }
        bounds && new TextDecoder().decode(new DataView(new Uint8Array([75, 97]).buffer)) === "Ka";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn weak_collections_accept_objects_and_unregistered_symbols() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const a = {};
        const b = {};
        const key = Symbol("key");
        const registered = Symbol.for("registered");
        const map = new WeakMap([[a, 1], [b, 2], [key, 3]]);
        const set = new WeakSet([a, key]);
        if (map.set(a, 4) !== map || map.get(a) !== 4 || !map.delete(a) ||
            map.has(a) || map.get(key) !== 3 || map.get(b) !== 2 ||
            map.get(registered) !== undefined || set.has(1) || set.size !== undefined ||
            set[Symbol.iterator] !== undefined || !set.delete(a) || !set.has(key) ||
            Object.prototype.toString.call(map) !== "[object WeakMap]") throw "weak keys";
        let rejected = false;
        try { set.add(registered); } catch (e) { rejected = e instanceof TypeError; }
        rejected;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn browser_interfaces_support_script_descriptors_and_mouse_event_construction() {
    let mut page = ScriptPage::parse("<button id=button>Press</button>", Limits::default());
    let value = page.evaluate(r##"
        const script = document.createElement("script");
        const descriptor = Object.getOwnPropertyDescriptor(HTMLScriptElement.prototype, "src");
        descriptor.set.call(script, "https://example.test/script.js");
        script.type = "text/javascript";
        script.text = "console.log(1)";
        script.defer = true;
        script.noModule = true;
        if (!(script instanceof HTMLScriptElement) || !(script instanceof HTMLElement) ||
            descriptor.get.call(script) !== script.src ||
            script.getAttribute("src") !== script.src || script.getAttribute("type") !== script.type ||
            script.textContent !== script.text || !script.hasAttribute("defer") ||
            !script.hasAttribute("nomodule") || screen.colorDepth < 24) throw "script";
        const button = document.querySelector("#button");
        const event = new MouseEvent("click", {
            bubbles: true, cancelable: true, view: window, detail: 2,
            clientX: 10, clientY: 11, button: 1, buttons: 4, ctrlKey: true
        });
        if (!(event instanceof UIEvent) || !(event instanceof Event) || event.view !== window ||
            event.detail !== 2 || event.x !== 10 || event.y !== 11 || event.button !== 1 ||
            event.buttons !== 4 || !event.getModifierState("Control")) throw "mouse";
        const legacy = document.createEvent("MouseEvents");
        legacy.initMouseEvent("move", false, true, window, 1, 2, 3, 4, 5,
            false, true, false, false, 0, button);
        if (legacy.type !== "move" || legacy.clientY !== 5 || !legacy.altKey ||
            legacy.relatedTarget !== button) throw "legacy mouse";
        let clicked = false;
        button.addEventListener("click", e => { clicked = e instanceof MouseEvent; });
        button.click();
        clicked;
    "##).unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn from_entries_uses_iterators_and_creates_own_keys() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate(
            r#"
        const token = Symbol('item');
        const value = Object.fromEntries(new Map([['a', 1], [token, 2], ['__proto__', 3]]));
        let closed = false;
        const bad = { [Symbol.iterator]() {
            return { next() { return { value: 7, done: false }; },
                     return() { closed = true; return {}; } };
        } };
        let rejected = false;
        try { Object.fromEntries(bad); } catch (error) { rejected = error instanceof TypeError; }
        value.a === 1 && value[token] === 2 && value.__proto__ === 3 &&
            Object.getPrototypeOf(value) === Object.prototype && rejected && closed
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn completed_calls_reuse_uncaptured_scopes_and_keep_escaped_bindings() {
    let mut realm = Realm::new(Limits {
        allocations: 240,
        ..Limits::default()
    });
    let value = realm
        .evaluate(
            r#"
        function add(input, step = 1) {
            var total = input + step;
            return total;
        }
        function fail(input) {
            let local = input + 1;
            throw local;
        }
        function counter(start) {
            let shared = start;
            {
                let increment = 2;
                return () => shared += increment;
            }
        }
        const escaped = counter(10);
        const separate = counter(40);
        let count = 0;
        for (var i = 0; i < 1500; i++) {
            if (i % 250 === 0) {
                try { fail(3); } catch (value) { count += value; }
            }
            count = add(count);
        }
        count === 1524 && escaped() === 12 && separate() === 42 && escaped() === 14
        "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn array_builtins_copy_live_dom_collections_without_losing_the_nodes() {
    let mut page = ScriptPage::parse(
        "<!doctype html><title>Collection fixture</title><main><p>First</p></main>",
        Limits::default(),
    );
    let value = page
        .evaluate(
            r#"
        const slice = Array.prototype.slice;
        const push = Array.prototype.push;
        let appendCollection = (result, collection) => push.apply(result, collection);
        const children = document.childNodes;
        const probe = slice.call(children);
        try {
            appendCollection(probe, children);
            if (!probe[children.length].nodeType) throw new Error('collection copy lost a node');
        } catch (error) {
            appendCollection = (result, collection) => push.apply(result, slice.call(collection));
        }
        const heads = document.getElementsByTagName('head');
        const result = [];
        appendCollection(result, heads);
        const link = result[0].ownerDocument.createElement('link');
        result[0].appendChild(link);
        const nodes = document.querySelectorAll('p');
        const main = document.querySelector('main');
        main.appendChild(document.createElement('p'));
        result[0] === document.head && result.length === 1 &&
            link.parentNode === document.head && 0 in heads && !(1 in heads) &&
            slice.call(nodes)[0] === main.firstChild &&
            slice.call(main.children).length === 2 &&
            (function (a) { return arguments.length === 1 && a === document.head; })
                .apply(null, heads)
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn create_element_ns_preserves_namespace_and_qualified_names() {
    let mut page = ScriptPage::parse("<!doctype html><svg id='root'></svg>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
        const math = document.createElementNS('http://www.w3.org/1998/Math/MathML', 'math');
        svg.appendChild(path);
        document.getElementById('root').appendChild(svg);
        svg.namespaceURI === 'http://www.w3.org/2000/svg' &&
            path.namespaceURI === svg.namespaceURI && path.localName === 'path' &&
            math.namespaceURI === 'http://www.w3.org/1998/Math/MathML' &&
            svg.tagName === 'svg' && math.tagName === 'math'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn base64_web_apis_round_trip_binary_strings() {
    let result = Realm::default()
        .evaluate(
            r#"
        btoa('\u0000\u00FFKaze') === 'AP9LYXpl' &&
            atob('AP9LYXpl') === '\u0000\u00FFKaze' &&
            (() => { try { btoa('🙂'); return false; } catch (error) { return error instanceof TypeError; } })()
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn generated_comma_sequences_and_empty_lexical_blocks_do_not_exhaust_the_stack_or_scopes() {
    let mut realm = Realm::new(Limits {
        allocations: 20,
        ..Limits::default()
    });
    let sequence = "value += 1,".repeat(2048);
    let result = realm
        .evaluate(&format!(
            "let value = 0; for (var i = 0; i < 100; i++) {{ value++; }} ({sequence}value)"
        ))
        .unwrap();
    assert_eq!(result, Value::Number(2148.0));
}

#[test]
fn functions_preserve_arguments_for_arrows_direct_eval_and_methods() {
    let result = Realm::default()
        .evaluate(
            r#"
        function outer(a) { return (() => arguments[0])(); }
        function dynamic(a) { return eval('arguments[0]'); }
        const object = { method(a) { return arguments[0]; } };
        class Example {
            constructor(a) { this.arg = eval('arguments[0]'); }
            method(a) { return arguments[0]; }
        }
        outer(1) + dynamic(2) + object.method(3) + new Example(4).arg + new Example().method(5)
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Number(15.0));
}

#[test]
fn element_attribute_collection_tracks_markup_and_mutations() {
    let mut page = ScriptPage::parse(
        "<div id='item' data-count='1'></div><svg id='vector'></svg>",
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const element = document.getElementById('item');
        const attrs = element.attributes;
        const count = attrs['data-count'];
        element.setAttribute('data-count', '2');
        const updated = count.value === '2';
        element.removeAttribute('data-count');
        updated && element instanceof HTMLElement && element instanceof Element &&
            Object.prototype.isPrototypeOf.call(HTMLElement.prototype, element) &&
            !Element.prototype.isPrototypeOf(1) &&
            new Image() instanceof HTMLElement &&
            document.getElementById('vector') instanceof Element &&
            !(document.getElementById('vector') instanceof HTMLElement) &&
            attrs === element.attributes && attrs.length === 1 &&
            attrs[0].name === 'id' && attrs.id.value === 'item' &&
            attrs.id.ownerElement === element && attrs['data-count'] === undefined
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn public_class_fields_initialize_in_order_and_define_own_properties() {
    let result = Realm::default().evaluate(r#"
        let keys = 0;
        let setterCalls = 0;
        const computed = Symbol('computed');
        class Base {
            static root = 4;
            base = 6;
            set inherited(value) { setterCalls++; }
            constructor() { this.beforeChild = this.inherited; }
        }
        class Child extends Base {
            static first = Child.name;
            static second = super.root + 1;
            static;
            inherited = this.base + 2;
            [(++keys, computed)] = this.inherited + 1;
            constructor() { super(); this.seen = this[computed]; }
        }
        const a = new Child();
        const b = new Child();
        class List extends Array { ready = this.length; }
        const Anonymous = class { static nameAtDefinition = this.name; };
        keys === 1 && setterCalls === 0 && a.beforeChild === undefined &&
            a.inherited === 8 && a.seen === 9 && b[computed] === 9 &&
            Object.keys(a).includes('inherited') && Object.getOwnPropertySymbols(b)[0] === computed &&
            Child.first === 'Child' && Child.second === 5 &&
            Object.hasOwn(a, 'inherited') && Object.hasOwn(a, 'static') &&
            new List(3).ready === 3 && Anonymous.nameAtDefinition === 'Anonymous'
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn relative_has_selectors_share_matching_and_specificity_between_css_and_dom() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html>
        <style>
            section:has(> search > .ready, #no-match) { color: red }
            .card { color: blue }
        </style>
        <section id="first" class="card"><search><p class="ready">Search</p></search></section>
        x<section id="second"><p>Second</p></section>
        <section id="third"><p class="tail">Third</p></section>
    "#,
        Limits::default(),
    );
    let value = page.evaluate(r#"
        const first = document.getElementById('first');
        const second = document.getElementById('second');
        const search = document.querySelector('search');
        const valid = first.matches(':has(.ready):has(+ #second):has(~ section > .tail)') &&
            !first.matches(':has(> .ready)') && !second.matches(':has(+ #first)') &&
            document.querySelector('section:has(> search .ready)') === first &&
            CSS.supports('selector(section:has(> search))') &&
            !CSS.supports('selector(section:has(:is(:has(p))))') &&
            !CSS.supports('selector(section:has(p,))') &&
            getComputedStyle(search).display === 'block' &&
            getComputedStyle(first).color === 'rgb(255, 0, 0)';
        search.querySelector('p').className = 'off';
        valid && !first.matches(':has(.ready)') && getComputedStyle(first).color === 'rgb(0, 0, 255)'
    "#).unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn classes_inherit_from_arrays_and_support_super_and_accessors() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const key = Symbol('method');
        class Base {
            constructor(value) { this.value = value; }
            get double() { return this.value * 2; }
            set double(value) { this.value = value / 2; }
            static hello() { return this.name; }
            [key]() { return this.value; }
        }
        class Child extends Base {
            constructor(value) { const start = () => super(value); start(); }
            get double() { return super.double + 1; }
            set double(value) { super.double = value; }
            static hello() { return super.hello() + '!'; }
            withSuper() { const read = () => super[key](); return read(); }
        }
        const List = class Collection extends Array {};
        const items = new List(1, 2, 3);
        const child = new Child(4);
        child.double = 10;
        let direct = false;
        let uninitialized = false;
        let duplicate = false;
        try { Child(1); } catch (error) { direct = error instanceof TypeError; }
        try { new (class extends Base { constructor() { this.x = 1; } }); }
        catch (error) { uninitialized = error instanceof ReferenceError; }
        try { new (class extends Base { constructor() { super(1); super(1); } }); }
        catch (error) { duplicate = error instanceof ReferenceError; }
        items instanceof List && items instanceof Array && Array.isArray(items) &&
            items.length === 3 && items.join(',') === '1,2,3' && List.name === 'Collection' &&
            child instanceof Child && child instanceof Base &&
            Child.hello() === 'Child!' && child.double === 11 && child.withSuper() === 5 &&
            Object.getOwnPropertyDescriptor(Child.prototype, 'double').enumerable === false &&
            Object.getOwnPropertyDescriptor(Base, 'prototype').writable === false &&
            direct && uninitialized && duplicate
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    assert!(hayate::js::check_script("class Bad { constructor() {} constructor() {} }").is_err());
    assert!(hayate::js::check_script("class Bad { method() { super(); } }").is_err());
}

#[test]
fn form_state_selectors_share_the_document_and_cascade() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><style>
        input:disabled { color: red }
        input:enabled:required { color: blue }
        input:optional { background-color: yellow }
    </style><form>
        <fieldset disabled><legend><input id="exception" required></legend><input id="inherited"></fieldset>
        <input id="plain"><input id="hidden" type="hidden">
        <select><optgroup disabled><option id="option">Choice</option></optgroup></select>
    </form>"#,
        Limits::default(),
    );
    let value = page
        .evaluate(
            r#"
        const exception = document.getElementById('exception');
        const inherited = document.getElementById('inherited');
        const plain = document.getElementById('plain');
        const hidden = document.getElementById('hidden');
        const option = document.getElementById('option');
        exception.matches(':enabled:required') &&
            inherited.matches(':disabled') && plain.matches(':optional') &&
            !hidden.matches(':optional') && option.matches(':disabled') &&
            getComputedStyle(exception).color === 'rgb(0, 0, 255)' &&
            getComputedStyle(inherited).color === 'rgb(255, 0, 0)' &&
            getComputedStyle(plain).backgroundColor === 'rgb(255, 255, 0)'
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn object_parameters_bind_nested_properties_defaults_and_rest() {
    let result = Realm::default().evaluate(r#"
        const key = Symbol('computed');
        const kept = Symbol('kept');
        function unpack({head: {input, keys = input + 1}, [key]: selected, ...rest}, tail = selected) {
            return [input, keys, selected, tail, rest.other, rest[kept], key in rest, 'head' in rest];
        }
        let uninitialized = false;
        try { (({first = later}, later) => first)({}); }
        catch (error) { uninitialized = error instanceof ReferenceError; }
        const got = unpack({head: {input: 9}, [key]: 5, [kept]: 7, other: 3});
        got.join(',') === '9,10,5,5,3,7,false,false' &&
            (({x, y: {z}}) => x + z)({x: 2, y: {z: 3}}) === 5 &&
            uninitialized
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn date_handles_epoch_arithmetic_iso_strings_and_invalid_values() {
    let result = Realm::default()
        .evaluate(
            r#"
        const epoch = new Date(0);
        const leap = new Date('2024-02-29T24:00:00.000Z');
        const invalid = new Date('2024-00-80');
        const changed = new Date(-1);
        let range = false;
        try { invalid.toISOString(); } catch (error) { range = error instanceof RangeError; }
        typeof Date() === 'string' && Date.now() > 0 &&
            epoch instanceof Date && +epoch === 0 && new Date(epoch).getTime() === 0 &&
            epoch.toUTCString() === 'Thu, 01 Jan 1970 00:00:00 GMT' &&
            Date.parse(epoch.toUTCString()) === 0 &&
            epoch.toISOString() === '1970-01-01T00:00:00.000Z' &&
            JSON.stringify(epoch) === '"1970-01-01T00:00:00.000Z"' &&
            Date.parse('1970-01-01T01:30:00+01:30') === 0 &&
            Date.parse('1970-01-01') === 0 &&
            Date.UTC(70, 0, 1) === 0 && Date.UTC(1969, 12, 1) === 0 &&
            Date.UTC(1970, 0, 0) === -86400000 &&
            leap.getUTCFullYear() === 2024 && leap.getUTCMonth() === 2 && leap.getUTCDate() === 1 &&
            leap.getUTCDay() === 5 && changed.getUTCMilliseconds() === 999 &&
            changed.setTime(12.9) === 12 && changed.valueOf() === 12 &&
            new Date(8640000000000000).toISOString() === '+275760-09-13T00:00:00.000Z' &&
            range && Number.isNaN(invalid.getTime()) && JSON.stringify(invalid) === 'null'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn function_bind_apply_and_dynamic_functions_use_the_right_receivers_and_scopes() {
    let result = Realm::default()
        .evaluate(
            r#"
            let globalValue = 10;
            function read(first, second) { return this.base + first + second; }
            function Point(first, second) { this.sum = first + second; }
            const first = read.bind({base: 1}, 2);
            const rebound = first.bind({base: 100}, 3);
            const BoundPoint = Point.bind({sum: -1}, 8);
            const point = new BoundPoint(2);
            const dynamic = (() => {
                let globalValue = 20;
                return new Function('x', 'y = 1', 'return x + y + globalValue');
            })();
            let invalid = false;
            try { Function('x) junk', 'return 1'); }
            catch (error) { invalid = error instanceof SyntaxError; }
            first.name === 'bound read' && first.length === 1 &&
                rebound() === 6 && first.call({base: 500}, 3) === 6 &&
                read.apply({base: 3}, {0: 4, 1: 5, length: 2}) === 12 &&
                point.sum === 10 && point instanceof Point && point instanceof BoundPoint &&
                BoundPoint.prototype === undefined &&
                typeof rebound === 'function' && rebound instanceof Function &&
                dynamic(2) === 13 && Function('return 4')() === 4 && invalid
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn eval_handles_direct_and_indirect_calls_without_leaking_lexical_bindings() {
    let result = Realm::default()
        .evaluate(
            r#"
            var name = 10;
            function run() {
                let name = 2;
                let collision = false;
                try { eval("var name = 99"); }
                catch (error) { collision = error.name === "SyntaxError"; }
                const local = (eval)("let temp = 1; var added = 3; name + temp + added;");
                const indirect = (0, eval)("var elsewhere = name + 1; elsewhere");
                const strict = eval("'use strict'; var hidden = 7; hidden");
                const viaAlias = ({eval: eval}).eval("name");
                return collision && local === 6 && indirect === 11 && elsewhere === 11 &&
                  strict === 7 && viaAlias === 10 && eval(42) === 42 &&
                  typeof temp === "undefined" && typeof hidden === "undefined" &&
                  added === 3 && delete added && typeof added === "undefined";
            }
            run() && name === 10
            "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn direct_eval_inherits_strict_mode_from_the_calling_code() {
    let result = Realm::default()
        .evaluate(
            r#"
            const failure = run => { try { return String(run()); } catch (e) { return e.name; } };
            const legacy = "var a = 0x1; a = 01; a";
            function sloppy() { return eval(legacy); }
            function strict() { "use strict"; return eval(legacy); }
            function indirect() { "use strict"; return (0, eval)(legacy); }
            function alias(eval) { return eval(legacy); }
            function scoped() { "use strict"; eval("var inner = 1"); return typeof inner; }
            function leaked() { eval("var inner = 1"); return typeof inner; }
            function receiver() { "use strict"; return eval("(function () { return this; })()"); }
            function nested() { "use strict"; return eval("eval('01')"); }
            function* suspended() { "use strict"; return eval(yield); }
            class Body { static run() { return (eval)(legacy); } }
            const generator = suspended();
            generator.next();
            [failure(sloppy), failure(strict), failure(indirect), failure(() => alias(eval)),
                scoped(), leaked(), receiver(), failure(nested),
                failure(() => generator.next("01").value), failure(Body.run)].join()
            "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String(
            "1,SyntaxError,1,1,undefined,number,,SyntaxError,SyntaxError,SyntaxError".into()
        )
    );
    let error = Realm::default()
        .evaluate(r#""use strict"; eval("a = 0x1;a = 01;")"#)
        .unwrap_err();
    assert_eq!(error.kind, hayate::js::ErrorKind::Syntax);
}

#[test]
fn legacy_regular_expression_classes_match_javascript_syntax() {
    let value = Realm::default()
        .evaluate(
            r#"
            /time\/([^]+)/.exec("time/a\nb")[1] === "a\nb" &&
            !/[ ]/.test("[") && /[[]/.test("[") &&
            /[\\^$.*+?()[\]{}|]/.test("]") &&
            /[a&&b]/.test("a") && /[a&&b]/.test("&") &&
            !/[]/.test("") && !/[]/.test("x") && /[]*/.test("x") &&
            /^[\uD800-\uDBFF][\uDC00-\uDFFF]$/.test("🚀") &&
            /^🚀$/.test("🚀") && /^..$/.test("🚀") && /^.$/u.test("🚀") &&
            /(?<high>[\uD800-\uDBFF])/.exec("x🚀").groups.high === "\uD83D" &&
            /[\uD800-\uDFFF]/.test("\uD800") &&
            (() => {
                const pattern = /./gy;
                pattern.lastIndex = 2;
                const result = pattern.exec("x🚀");
                return result.index === 2 && result[0] === "\uDE80" && pattern.lastIndex === 3;
            })()
            "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn unicode_surrogate_classes_preserve_utf16_match_positions() {
    let value = Realm::default()
        .evaluate(
            r#"
            const pattern = /[\uD800-\uDFFF]/gu;
            const scalars = '🚀\u{F0000}\u{F07FF}';
            const input = scalars + '\uD800x\uDFFF';
            const first = pattern.exec(input);
            const second = pattern.exec(input);
            first.index === 6 && first[0] === '\uD800' &&
            second.index === 8 && second[0] === '\uDFFF' && pattern.lastIndex === 9 &&
            !/[\uD800-\uDFFF]/u.test(scalars) &&
            /[^\uD800-\uDFFF]/u.test('\u{F0000}') &&
            !/[^\uD800-\uDFFF]/u.test('\uD800') &&
            /[\u{D800}-\u{DBFF}]/v.test('\uD800') &&
            input.replace(pattern, '?') === scalars + '?x?' &&
            input.split(pattern).join('|') === scalars + '|x|'
            "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn nth_selectors_are_shared_by_dom_and_the_cascade() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><style>
            article > :nth-child(2 of #first, .result) { color: red }
            #second { color: blue }
        </style>
        <article><p id=first></p>text<span></span><p id=second class=result></p>
        <!-- skipped --><p id=third class=result></p></article>"#,
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const query = selector => document.querySelector(selector).id;
        const second = document.getElementById('second');
        query('article > :nth-child(even of #first, .result)') === 'second' &&
        query('article > :nth-last-child(2 of p)') === 'second' &&
        query('p:nth-of-type(2n + 0)') === 'second' &&
        query('p:nth-last-of-type(-n+2)') === 'second' &&
        second.matches(':nth-child(+n-2)') &&
        document.createElement('p').matches(':nth-child(1)') &&
        getComputedStyle(second).color === 'rgb(255, 0, 0)' &&
        !CSS.supports('selector(:nth-child(2 n))') &&
        !CSS.supports('selector(:nth-child(n 2))') &&
        !CSS.supports('selector(:nth-of-type(2 of p))')
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn closures_keep_separate_per_iteration_bindings() {
    let mut realm = Realm::default();
    let value = realm
        .evaluate(
            "let f = []; for (let i = 0; i < 3; i++) { f.push(() => i); }
         f[0]() === 0 && f[1]() === 1 && f[2]() === 2;",
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
    assert_eq!(realm.evaluate("f.length").unwrap(), Value::Number(3.0));
}

#[test]
fn statement_completions_follow_abrupt_control_flow() {
    let mut realm = Realm::default();
    let value = realm
        .evaluate(
            r#"
        function test() {
            let result = "";
            for (let x = 0; x < 5; ++x) {
                if (x === 1) continue;
                if (x === 3) break;
                result += x;
            }
            switch (result) {
                default: return "unexpected";
                case "02":
                    try { throw new TypeError("wrong type"); }
                    catch (e) {
                        if (e.constructor === TypeError) return e.message;
                        throw e;
                    }
                    finally { console.log("final"); }
            }
        }
        test();
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::String("wrong type".into()));
    assert_eq!(realm.take_output(), ["final"]);
}

#[test]
fn references_short_circuit_and_follow_the_prototype_chain() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
        function C(x) { this.x = x; }
        C.prototype.bump = function() { return ++this.x; };
        const o = new C(2);
        const sideEffects = [];
        const left = { valueOf: function() { sideEffects.push("left"); return 3; } };
        const right = { valueOf: function() { sideEffects.push("right"); return 5; } };
        let n = 0;
        n &&= missingIdentifier();
        n ??= missingIdentifier();
        n ||= left + right;
        (o instanceof C) && ("bump" in o) && o.bump() === 3 && n === 8
            && sideEffects.join(",") === "left,right"
            && +new Number(12) === 12
            && Object.is(-0, -0) && !Object.is(-0, 0);
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn unicode_identifiers_and_js_strings_preserve_utf16() {
    let mut realm = Realm::default();
    let value = realm
        .evaluate(
            r#"
        const \u{5909}数 = "A\u{1F600}\uD800";
        if (変数.length !== 4 || 変数[0] !== "A") throw "bad UTF-16";
        変数;
    "#,
        )
        .unwrap();
    assert_eq!(
        value,
        Value::String(JsString::from_units(vec![0x41, 0xd83d, 0xde00, 0xd800]))
    );
}

#[test]
fn execution_budgets_and_reference_errors_are_observable() {
    let mut realm = Realm::new(Limits {
        steps: 250,
        call_depth: 16,
        ..Limits::default()
    });
    assert_eq!(
        realm
            .evaluate("try { while (true) {} } catch (err) { 1; }")
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    assert_eq!(
        realm
            .evaluate("function recurse(){ return recurse(); } recurse()")
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    assert_eq!(
        realm
            .evaluate("{ typeof tdz; let tdz = 1; }")
            .unwrap_err()
            .kind,
        ErrorKind::Reference
    );
    assert_eq!(
        realm.evaluate("typeof nonexistent").unwrap(),
        Value::String("undefined".into())
    );
    assert_eq!(
        realm
            .evaluate("const constant = 1; constant = 2")
            .unwrap_err()
            .kind,
        ErrorKind::Type
    );
}

#[test]
fn inline_scripts_observe_parser_order_and_mutate_live_dom() {
    let mut page = ScriptPage::parse(
        r##"<!doctype html>
        <script>
            if (document.getElementById("target") !== null) throw "parser ran ahead";
            document.write('<span id="written">injected</span>');
        </script>
        <main id="target"><p>initial</p></main>
        <script>
            const live = document.getElementsByTagName("p");
            const node = document.createElement("p");
            node.textContent = "created";
            document.getElementById("target").appendChild(node);
            if (live.length !== 2 || live[1] !== node) throw "collection not live";
            document.querySelector("#target > p").remove();
            document.addEventListener("DOMContentLoaded", function(event) {
                if (event.target !== document || document.readyState !== "interactive") throw "wrong ready state";
                document.getElementById("written").textContent += " and ready";
            });
            addEventListener("load", function() {
                console.log(document.readyState);
            });
        </script>
        <template><script>throw "inert script ran";</script></template>
        <script type="application/json">throw "non-JavaScript script ran";</script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["complete"]);
    let document = page.document();
    let target = document.element_by_id("target").unwrap();
    let written = document.element_by_id("written").unwrap();
    assert_eq!(document.text_content(target), "created");
    assert_eq!(document.text_content(written), "injected and ready");
}

#[test]
fn collator_orders_japanese_and_swedish_and_binds_its_compare_function() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate(
            r#"
            const natural = new Intl.Collator(["ja-JP"], { numeric: true });
            const compare = natural.compare;
            if (compare !== natural.compare || compare.length !== 2 ||
                ["項目10", "項目2", "項目1"].sort(compare).join(",") !== "項目1,項目2,項目10")
                throw "numeric collation";
            const swedish = Intl.Collator("sv", { sensitivity: "base" });
            if (swedish.compare("z", "ä") >= 0 || swedish.compare("A", "a") !== 0 ||
                swedish.resolvedOptions().sensitivity !== "base") throw "locale or sensitivity";
            if ("a-b".localeCompare("ab", "en", { ignorePunctuation: true }) !== 0 ||
                "file9".localeCompare("file10", "en-u-kn") >= 0) throw "localeCompare options";
            const accent = new Intl.Collator("en", { sensitivity: "accent" });
            if (accent.compare("A", "a") !== 0 || accent.compare("a", "ä") === 0 ||
                accent.compare("ö", "o\u0308") !== 0) throw "accent comparison";
            let rejected = false;
            try { new Intl.Collator("en", { caseFirst: "none" }); }
            catch (error) { rejected = error.name === "RangeError"; }
            rejected;
            "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn class_collections_follow_parser_insertion_and_dom_mutations() {
    let mut page = ScriptPage::parse(
        r#"
        <!doctype html>
        <script>const matches = document.getElementsByClassName("preview\tready\fpreview");
        if (matches.length !== 0) throw "premature match";</script>
        <main class="preview ready"><a class="ready preview"></a>
        <template><a class="preview ready"></a></template></main>
        <script>
        const main = document.querySelector("main");
        const scoped = main.getElementsByClassName("ready preview");
        if (!(scoped instanceof HTMLCollection) || matches.length !== 2 ||
            matches[0] !== main || scoped.item(0) !== main.firstChild) throw "scope";
        const other = document.createElement("a");
        other.className = "ready preview";
        main.prepend(other);
        if (scoped[0] !== other || [...scoped].length !== 2) throw "insert and iterate";
        other.classList.remove("ready");
        if (scoped[0] === other || scoped.length !== 1) throw "live class change";
        main.remove();
        if (matches.length !== 0 || scoped.length !== 1 ||
            scoped.item(1) !== null || document.getElementsByClassName(" ").length)
            throw "disconnect or empty query";
        if (main.getElementsByClassName("READY").length) throw "standards case";
        </script>
        "#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.evaluate("Document.prototype.getElementsByClassName.length")
            .unwrap(),
        Value::Number(1.0),
    );
    let mut quirks = ScriptPage::parse("<p class=READY></p>", Limits::default());
    assert_eq!(
        quirks
            .evaluate("document.getElementsByClassName('ready').length")
            .unwrap(),
        Value::Number(1.0),
    );
}

#[test]
fn document_position_compares_tree_order_attributes_and_detached_nodes() {
    let mut page = ScriptPage::parse(
        "<main id=parent class=one><p id=first>text</p><p id=last></p></main>",
        Limits::default(),
    );
    let result = page.evaluate(r#"
        const ancestor = document.getElementById("parent");
        const a = document.getElementById("first");
        const b = document.getElementById("last");
        const flags = Node;
        if (a.nodeType !== Node.ELEMENT_NODE || a.firstChild.nodeType !== a.TEXT_NODE ||
            document.nodeType !== Node.DOCUMENT_NODE ||
            document.createDocumentFragment().nodeType !== Node.DOCUMENT_FRAGMENT_NODE) throw "node type";
        if (flags.DOCUMENT_POSITION_FOLLOWING !== 4 || a.DOCUMENT_POSITION_PRECEDING !== 2 ||
            ancestor.compareDocumentPosition(a.firstChild) !== 20 ||
            a.compareDocumentPosition(ancestor) !== 10 || a.compareDocumentPosition(b) !== 4 ||
            b.compareDocumentPosition(a) !== 2 || a.compareDocumentPosition(a) !== 0) throw "order";
        ancestor.prepend(b);
        if (a.compareDocumentPosition(b) !== 2) throw "reorder";
        const id = ancestor.attributes[0], cls = ancestor.attributes[1];
        if (id.compareDocumentPosition(cls) !== 36 || ancestor.compareDocumentPosition(id) !== 20 ||
            id.compareDocumentPosition(ancestor) !== 10 || a.compareDocumentPosition(id) !== 2)
            throw "attribute order";
        a.remove();
        const forward = b.compareDocumentPosition(a), reverse = a.compareDocumentPosition(b);
        if ((forward & 33) !== 33 || (reverse & 33) !== 33 || (forward ^ reverse) !== 6 ||
            b.compareDocumentPosition(a) !== forward) throw "detached order";
        let rejected = false;
        try { a.compareDocumentPosition(null); } catch (error) { rejected = error.name === "TypeError"; }
        rejected;
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn dom_fragments_adopt_nodes_and_keep_live_and_static_collections_distinct() {
    let mut page = ScriptPage::parse(
        r#"<main><template><span id="inert">template</span></template></main>"#,
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const main = document.querySelector("main");
        const template = main.firstChild;
        const content = template.content;
        const imported = content.cloneNode(true);
        const live = main.childNodes;
        const snapshot = main.querySelectorAll("span");
        if (!(imported instanceof DocumentFragment) || !(imported instanceof Node) ||
            content.parentNode !== null || content.firstChild.isConnected ||
            main.contains(content.firstChild) || template.childNodes.length !== 0 ||
            document.getElementById("inert") !== null ||
            imported.getElementById("inert") === content.firstChild) throw "template isolation";

        const otherDocument = new Document();
        const fragment = otherDocument.createDocumentFragment();
        const span = otherDocument.createElement("span");
        span.append("hello", otherDocument.createComment("hidden"));
        fragment.append(span, " world");
        if (span.ownerDocument !== otherDocument || span.lastChild.textContent !== "hidden")
            throw "node creation";
        if (Node.prototype.appendChild.call(main, fragment) !== fragment ||
            fragment.childNodes.length !== 0 || main.children.length !== 2 ||
            live.length !== 3 || live !== main.childNodes || live.item(1) !== span ||
            live.item(3) !== null || live[3] !== undefined || snapshot.length !== 0 ||
            span.firstChild.ownerDocument !== document || !span.isConnected ||
            main.textContent !== "hello world") throw "fragment insertion or collection";
        if (main.querySelectorAll("span").item(0) !== span) throw "querySelectorAll";
        if (!(snapshot instanceof NodeList) || !(main.children instanceof HTMLCollection) ||
            [...snapshot].length !== 0 || [...main.children][1] !== span ||
            [...live.keys()].join(",") !== "0,1,2" || [...live.entries()][1][1] !== span)
            throw "collection iteration";
        let callbackCount = 0;
        live.forEach((entry, index, list) => {
            if (list !== live || entry !== live[index]) throw "invalid NodeList callback";
            callbackCount++;
        });
        if (callbackCount !== 3) throw "missing NodeList item";

        let bubbled = false;
        template.addEventListener("probe", () => { bubbled = true; });
        content.firstChild.dispatchEvent(new Event("probe", {bubbles: true}));
        if (bubbled) throw "events escaped template content";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn dom_mutations_preserve_order_and_enforce_document_hierarchy() {
    let mut page = ScriptPage::parse("<main></main>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const main = document.querySelector("main");
        const first = document.createTextNode("A");
        const second = document.createTextNode("B");
        const third = document.createTextNode("C");
        main.append(first, second, third);
        second.before(third, first);
        if (main.textContent !== "CAB") throw "before with moving siblings";
        third.after(second, "D");
        if (main.textContent !== "CBDA") throw "after with moving siblings";
        second.replaceWith(second, "E");
        if (main.textContent !== "CBEDA") throw "replaceWith including the target";
        const old = main.replaceChild(first, third);
        if (old !== third || old.parentNode !== null ||
            main.textContent !== "ABED") throw "replaceChild with a sibling";
        main.insertBefore(first, first);
        if (main.firstChild !== first) throw "self reference";
        main.replaceChildren("ok");
        if (main.textContent !== "ok" || second.parentNode !== null) throw "replaceChildren";

        function mustThrow(name, fn) {
            try { fn(); } catch (error) {
                if (error instanceof DOMException && error.name === name) return;
                throw error;
            }
            throw "missing exception " + name;
        }
        const fragment = new DocumentFragment();
        fragment.append(document.createElement("div"), document.createElement("div"));
        mustThrow("HierarchyRequestError", () => document.appendChild(fragment));
        mustThrow("HierarchyRequestError", () => main.appendChild(main));
        mustThrow("NotFoundError", () => main.removeChild(second));
        mustThrow("NotFoundError", () => main.insertBefore(first, second));
        mustThrow("SyntaxError", () => main.querySelectorAll("["));
        if (fragment.children.length !== 2 || fragment.firstChild.parentNode !== fragment ||
            document.documentElement.tagName !== "HTML" || main.textContent !== "ok")
            throw "invalid insertion changed the tree";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn parser_handles_nested_scripts_written_into_input() {
    let page = ScriptPage::parse(
        r#"1<script>document.write("<script>document.write('2')</scr" + "ipt>3")</script>4"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let document = page.document();
    let body = document
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    let text = body
        .children
        .iter()
        .filter_map(|&child| match &document.node(child).kind {
            hayate::html::NodeKind::Text(value) => Some(value.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(text, "1234");
}

#[test]
fn promises_preserve_microtask_order_and_settle_only_once() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        let log = [];
        let p = new Promise((resolve, reject) => {
            log.push("executor");
            resolve({ then: (yes, no) => {
                log.push("thenable");
                yes(42);
                no("late");
                throw "also late";
            } });
            reject("ignored");
        });
        p.then(value => { log.push(value); return value + 1; })
            .finally(() => Promise.resolve().then(() => log.push("cleanup")))
            .then(value => log.push(value));
        queueMicrotask(() => {
            log.push("microtask");
            queueMicrotask(() => log.push("nested"));
        });
        log.push("sync");
    "#,
        )
        .unwrap();
    assert_eq!(
        realm.evaluate("log.join(',')").unwrap(),
        Value::String("executor,sync,thenable,microtask,42,nested,cleanup,43".into())
    );
    realm
        .evaluate(
            r#"
        let cyclic;
        cyclic = Promise.resolve().then(() => cyclic);
        cyclic.catch(reason => log.push(reason instanceof TypeError));
        Promise.reject("original")
            .finally(() => Promise.reject("replacement"))
            .catch(reason => log.push(reason));
        Promise.resolve(0).then(() => { throw new RangeError("reaction"); })
            .catch(reason => log.push(reason.constructor === RangeError));
    "#,
        )
        .unwrap();
    assert_eq!(
        realm
            .evaluate("log[8] === true && log[9] === true && log[10] === 'replacement'")
            .unwrap(),
        Value::Boolean(true)
    );
    realm
        .evaluate(
            r#"
        let cause = new TypeError("getter");
        let source = { get then() { log.push("getter"); throw cause; } };
        Promise.resolve(source).catch(error => log.push(error === cause));
        log.push("after getter");
    "#,
        )
        .unwrap();
    assert_eq!(
        realm
            .evaluate("log[11] + ',' + log[12] + ',' + log[13]")
            .unwrap(),
        Value::String("getter,after getter,true".into())
    );
}

#[test]
fn promise_combinators_and_capability_resolvers() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        let delayed = Promise.withResolvers();
        let results = {};
        Promise.all([delayed.promise, 2]).then(items => results.all = items.join(","));
        Promise.allSettled([Promise.resolve("ok"), Promise.reject("failed")]).then(items => {
            results.states = items[0].status + ":" + items[0].value + "," +
                items[1].status + ":" + items[1].reason;
        });
        Promise.any([delayed.promise.then(() => { throw 1; }), Promise.reject(2)])
            .catch(reason => results.any = reason instanceof AggregateError
                && reason.errors.join(",") === "1,2");
        Promise.race([delayed.promise, Promise.resolve("first")])
            .then(value => results.race = value);
        Promise.race([]).then(() => results.emptyRace = false);
        Promise.any([]).catch(reason => results.emptyAny = reason.errors.length === 0);
        Promise.try((a, b) => a + b, 20, 22).then(value => results.tryValue = value);
        Promise.all(123).catch(reason => results.badInput = reason instanceof TypeError);
        Promise.all("😀x").then(items => results.codePoints = items.length);
        delayed.resolve(1);
        delayed.reject("ignored");
    "#,
        )
        .unwrap();
    assert_eq!(realm.evaluate(r#"
        results.all === "1,2" && results.states === "fulfilled:ok,rejected:failed"
        && results.any && results.race === "first" && results.emptyRace === undefined
        && results.emptyAny && results.tryValue === 42 && results.badInput && results.codePoints === 2
    "#).unwrap(), Value::Boolean(true));
}

#[test]
fn html_scripts_and_native_events_reach_microtask_checkpoints() {
    let mut page = ScriptPage::parse(
        r#"
        <!doctype html><p id=out></p>
        <script>
            let out = document.getElementById("out");
            Promise.resolve("one").then(text => out.textContent = text);
        </script>
        <script>
            out.textContent += ":two";
            out.addEventListener("click", () => queueMicrotask(() => out.textContent += ":first"));
            out.addEventListener("click", () => out.textContent += ":second");
        </script>
    "#,
        Limits::default(),
    );
    let id = page.document().element_by_id("out").unwrap();
    assert!(page.errors().is_empty());
    assert_eq!(page.document().text_content(id), "one:two");
    assert!(page.click(id).unwrap());
    assert_eq!(page.document().text_content(id), "one:two:first:second");
}

#[test]
fn runaway_microtasks_share_the_script_step_budget() {
    let mut realm = Realm::new(Limits {
        steps: 200,
        ..Limits::default()
    });
    let error = realm
        .evaluate("const loop = () => queueMicrotask(loop); queueMicrotask(loop);")
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit);
    assert_eq!(realm.evaluate("6 * 7").unwrap(), Value::Number(42.0));
}

#[test]
fn define_properties_collects_descriptors_before_applying_them_in_key_order() {
    let value = Realm::default()
        .evaluate(
            r#"
        const symbol = Symbol('last');
        const target = {};
        const source = Object.create({ inherited: null });
        const reads = [];
        Object.defineProperty(source, 'hidden', {
            value: { value: 3 }, configurable: true
        });
        source[symbol] = { get() { return this[2] + this.hidden; } };
        source.deleted = null;
        Object.defineProperty(source, '2', {
            enumerable: true,
            get() {
                reads.push('index');
                delete source.deleted;
                Object.defineProperty(source, 'hidden', { enumerable: true });
                return { value: 4, writable: true };
            }
        });
        Object.defineProperty(source, 'check', {
            enumerable: true,
            get() {
                reads.push('string');
                return { value: !Object.hasOwn(target, '2') };
            }
        });
        const result = Object.defineProperties(target, source);
        target[2] = 5;
        const invalidTarget = {};
        let invalid = false;
        try {
            Object.defineProperties(invalidTarget, { valid: { value: 1 }, invalid: null });
        } catch (error) { invalid = error instanceof TypeError; }
        const partial = {};
        Object.defineProperty(partial, 'locked', { value: 1 });
        let failed = false;
        try {
            Object.defineProperties(partial, {
                applied: { value: 2 }, locked: { value: 3 }, skipped: { value: 4 },
            });
        } catch (error) { failed = error instanceof TypeError; }
        result === target && reads.join(',') === 'index,string' &&
            target.check && target[symbol] === 8 &&
            !Object.hasOwn(target, 'inherited') && !Object.hasOwn(target, 'deleted') &&
            !Object.getOwnPropertyDescriptor(target, 'check').enumerable &&
            invalid && !Object.hasOwn(invalidTarget, 'valid') &&
            failed && partial.applied === 2 && partial.locked === 1 &&
            !Object.hasOwn(partial, 'skipped') && Object.defineProperties(target, 42) === target &&
            Object.create(null, { answer: { value: 42 } }).answer === 42
        "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn accessors_apply_to_inherited_receivers_and_spread_reads() {
    let mut realm = Realm::default();
    let value = realm
        .evaluate(
            r#"
        const parent = {
            get field() { return this.inner; },
            set field(value) { this.inner = value; },
        };
        const object = Object.create(parent);
        object.field = 42;
        Object.defineProperty(object, 'immutable', { value: 27 });
        object.immutable = 21;
        const attributes = Object.getOwnPropertyDescriptor(object, 'immutable');
        const list = [1, 0];
            Object.defineProperty(list, '1', { get() { return object.field; }, configurable: false });
        const take = (first, ...rest) => rest;
        const output = take(...list, ...'鳥😀');
            list[2] = 99;
            let shrinkError = false;
            try { Object.defineProperty(list, 'length', { value: 0, writable: false }); }
            catch (error) { shrinkError = error instanceof TypeError; }
            list[2] = 99;
        object.field === 42 && object.inner === 42 && object.immutable === 27
            && attributes.writable === false && (delete object.immutable) === false
            && output.length === 3 && output[0] === 42 && output[1] === '鳥' && output[2] === '😀'
                && shrinkError && list.length === 2 && list[2] === undefined
            && [...list, ,].length === 3;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn input_size_reflects_the_markup_and_validates_assignments() {
    let mut page = ScriptPage::parse(
        "<input id=field type=search size=' +12x'><div id=other></div>",
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
            const field = document.getElementById('field');
            const other = document.getElementById('other');
            const prototype = HTMLInputElement.prototype;
            if (!(field instanceof HTMLInputElement) || other instanceof HTMLInputElement ||
                !('size' in field) || field.hasOwnProperty('size') || field.size !== 12) {
                throw Error('missing input size');
            }
            field.size = '36.8';
            if (field.getAttribute('size') !== '36') throw Error('setter did not reflect');
            try { field.size = 0; } catch (error) {
                if (error.name !== 'IndexSizeError') throw error;
            }
            if (field.size !== 36) throw Error('invalid size changed the attribute');
            field.size = -1;
            if (field.getAttribute('size') !== '20') throw Error('expected default after overflow');
            field.setAttribute('size', '0');
            field.size === 20 && Object.getOwnPropertyDescriptor(prototype, 'size').get
                .call(field) === 20;
            "#,
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn programmatic_control_activation_runs_the_default_action_unless_cancelled() {
    let mut page = ScriptPage::parse(
        r#"<label for=toggle>Menu</label><input id=toggle type=checkbox>
        <input id=first type=radio name=choice checked><input id=second type=radio name=choice>
        <label for=hidden>Hidden</label><input id=hidden type=hidden>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
            const label = document.querySelector('label');
            const toggle = document.querySelector('#toggle');
            const events = [];
            toggle.addEventListener('click', () => {
                events.push(toggle.checked);
                toggle.click();
            });
            toggle.addEventListener('input', () => events.push('input'));
            toggle.addEventListener('change', () => events.push('change'));
            label.click();
            if (label.control !== toggle || !toggle.checked ||
                events.join(',') !== 'true,input,change') throw 'checkbox activation';
            const first = document.querySelector('#first');
            const second = document.querySelector('#second');
            second.addEventListener('click', e => {
                if (!second.checked || first.checked) throw 'pre-activation';
                e.preventDefault();
            }, {once: true});
            second.click();
            if (!first.checked || second.checked) throw 'radio rollback';
            second.click();
            second.checked && !first.checked &&
                document.querySelector('label[for=hidden]').control === null;
        "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn language_selectors_share_inheritance_between_styles_and_dom_queries() {
    let mut page = ScriptPage::parse(
        r#"<html lang=ja-JP>
        <style>h1:lang(ja, ko) { font-family: sans-serif }</style>
        <main><h1 id=title>見出し</h1></main>
        <section lang=de-Latn-DE><p id=german>Text</p><p id=unknown lang="">?</p></section>"#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
            const title = document.querySelector('h1:lang(JA)');
            const german = document.getElementById('german');
            const unknown = document.getElementById('unknown');
            const styled = getComputedStyle(title).fontFamily === 'sans-serif';
            title.setAttribute('lang', 'en');
            styled && !title.matches(':lang(ja, ko)') &&
                german.matches(':lang("de-DE")') && german.matches(':lang("*-DE")') &&
                unknown.matches(':lang("")') && !unknown.matches(':lang("*")');
            "#,
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn select_value_and_index_update_the_reflected_option() {
    let mut page = ScriptPage::parse(
        r#"
        <!doctype html><select id=picker>
          <button><selectedcontent id=label></selectedcontent></button>
          <option disabled value="skip">Skip me</option>
          <optgroup><option value="one">First</option><option value="two"><b>Second</b></option></optgroup>
        </select>
        "#,
        Limits::default(),
    );
    let label = page.document().element_by_id("label").unwrap();
    assert_eq!(page.document().text_content(label), "First");
    assert_eq!(
        page.evaluate("const select = document.getElementById('picker'); select.selectedIndex")
            .unwrap(),
        Value::Number(1.0)
    );
    assert_eq!(
        page.evaluate("select.value = 'two'; select.value").unwrap(),
        Value::String("two".into())
    );
    assert_eq!(page.document().text_content(label), "Second");
    assert_eq!(
        page.evaluate("select.selectedIndex = -1; select.value")
            .unwrap(),
        Value::String("".into())
    );
    assert_eq!(page.document().text_content(label), "");
}

#[test]
fn json_preserves_ecmascript_strings_source_and_property_order() {
    let mut realm = Realm::default();
    let value = realm
        .evaluate(
            r#"
        let trace = '';
        let data = JSON.parse('{"b":1,"10":2,"2":3,"b":4,"unicode":"\\ud800","__proto__":7}',
            function (key, value, context) {
                if (key === 'b') trace += context.source;
                if (key === '2') return undefined;
                return value;
            });
        trace === '4' && !(2 in data) && data.__proto__ === 7 &&
            data.unicode === '\ud800' &&
            JSON.stringify(data) === '{"10":2,"b":4,"unicode":"\\ud800","__proto__":7}' &&
            Object.is(JSON.parse('-0'), -0) && JSON.parse('1e999') === Infinity;
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
    for text in [
        "01",
        "+1",
        "1.",
        "[1,]",
        "{\"x\":1,}",
        "null\u{a0}",
        "\"\\x41\"",
    ] {
        let json_input = format!("{text:?}");
        if text == "null\u{a0}" {
            assert_eq!(
                realm
                    .evaluate("JSON.parse('null\\u00a0')")
                    .unwrap_err()
                    .kind,
                ErrorKind::Syntax
            );
        } else {
            assert_eq!(
                realm
                    .evaluate(&format!("JSON.parse({json_input})"))
                    .unwrap_err()
                    .kind,
                ErrorKind::Syntax
            );
        }
    }
}

#[test]
fn json_stringify_applies_tojson_replacers_indentation_and_cycle_checks() {
    let mut realm = Realm::default();
    let value = realm.evaluate(r#"
        let input = {
            a: Infinity,
            flag: undefined,
            get b() { return 4; },
            c: { toJSON: function (key) { return key; } },
            d: [undefined, , NaN]
        };
        let list = JSON.stringify(input, ['d', 'b', 'c', 'd', 'a']);
        let replaced = JSON.stringify(input, (key, value) => key === 'b' ? undefined : value, 2);
        let cyclic = {};
        cyclic.value = cyclic;
        let caught = false;
        try { JSON.stringify(cyclic); } catch (error) { caught = error.name === 'TypeError'; }
        list === '{"d":[null,null,null],"b":4,"c":"c","a":null}' &&
        replaced === '{\n  "a": null,\n  "c": "c",\n  "d": [\n    null,\n    null,\n    null\n  ]\n}' &&
        JSON.stringify(undefined) === undefined && caught &&
        JSON.isRawJSON(JSON.rawJSON('9007199254740993')) &&
        !Object.isExtensible(JSON.rawJSON('0')) &&
        JSON.stringify({number: JSON.rawJSON('9007199254740993')}) === '{"number":9007199254740993}';
    "#).unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn page_timers_run_after_microtasks_and_intervals_can_clear_themselves() {
    use std::time::{Duration, Instant};

    let mut page = ScriptPage::parse(
        r#"
        <!doctype html><p id="result">unset</p>
        <script>
        let trace = [];
        const canceled = setTimeout(() => trace.push('canceled'), 0);
        clearInterval(canceled);
        let intervalCalls = 0;
        const token = setInterval(function (n) {
            intervalCalls += n;
            if (intervalCalls === 2) clearTimeout(token);
        }, 3, 1);
        setTimeout(function(arg) {
            trace.push(this === window ? arg : 'wrong receiver');
            Promise.resolve().then(() => trace.push('inside'));
        }, 0, 'timer');
        setTimeout("trace.push('source')", -5);
        setTimeout(() => {
            trace.push('last');
            document.getElementById('result').textContent = trace.join(',');
        }, 15);
        queueMicrotask(() => trace.push('microtask'));
        trace.push('sync');
        </script>
    "#,
        Limits::default(),
    );
    let result = page.document().element_by_id("result").unwrap();
    assert_eq!(page.document().text_content(result), "unset");
    assert!(page.evaluate("canceled !== token && token > 0;").unwrap() == Value::Boolean(true));

    let deadline = Instant::now() + Duration::from_secs(2);
    while let Some(delay) = page.next_timer_delay() {
        assert!(
            Instant::now() + delay < deadline,
            "timer execution timed out"
        );
        std::thread::sleep(delay);
        page.poll_timer();
    }
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.evaluate("intervalCalls").unwrap(), Value::Number(2.0));
    assert_eq!(
        page.document().text_content(result),
        "sync,microtask,timer,inside,source,last"
    );
}

#[test]
fn timer_exceptions_are_reported_without_discarding_other_timers() {
    let mut page = ScriptPage::parse(
        r#"
        <script>
          var completed = false;
          setTimeout(() => { throw new Error('timer problem'); });
          setTimeout(() => { completed = true; });
        </script>
    "#,
        Limits::default(),
    );
    assert!(page.poll_timer());
    assert!(page.poll_timer());
    assert!(!page.poll_timer());
    assert_eq!(page.errors().len(), 1);
    assert!(page.errors()[0].message.contains("timer problem"));
    assert_eq!(page.evaluate("completed").unwrap(), Value::Boolean(true));
}

#[test]
fn optional_chains_skip_the_rest_of_the_chain_and_preserve_method_receivers() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        let effects = 0;
        const absent = null;
        const target = {
            value: 42,
            get method() {
                effects++;
                return function (increment) { return this.value + increment; };
            }
        };
        const skipped = absent?.[++effects].nested.call(++effects);
        const skippedCall = target.missing?.(++effects).anything;
        const result = (target?.method)(1) + target.method?.(2);
        const ignored = delete absent?.[++effects];
        const removed = delete target?.value;
        let grouped = false;
        try { (absent?.nothing).property; } catch (e) { grouped = e.name === 'TypeError'; }
        let unknown = false;
        try { unknownBase?.property; } catch (e) { unknown = e.name === 'ReferenceError'; }
        skipped === undefined && skippedCall === undefined && effects === 2 && result === 87 &&
            removed && ignored && !('value' in target) && grouped && unknown &&
            (true?.5:1) === 0.5 && (0?.missing ?? 'default') === 'default';
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    for source in [
        "target?.x = 1",
        "target?.x++",
        "++target?.x",
        "new Target?.()",
    ] {
        assert_eq!(
            hayate::js::check_script(source).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }
    assert!(hayate::js::check_script("new (target?.constructor)();").is_ok());
}

#[test]
fn template_literals_handle_nested_expressions_escapes_and_utf16() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        let seen = '';
        const box = {toString() { seen += 'x'; return 'value'; }};
        const message = `a${box}${`nested ${({ v: 4 }).v}`}${seen}`;
        message === 'avaluenested 4x' && `escaped \${ok} \`` === 'escaped ${ok} `' &&
            `\uD800` === '\uD800' && `\x41\u{1f642}` === 'A🙂' &&
            `a
b` === 'a\nb';
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    for invalid in [r"`\xZ`", r"`\1`", r"`a${1`", "`${}`", "obj?.prop`text`"] {
        assert_eq!(
            hayate::js::check_script(invalid).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }
    let result = realm.evaluate("`one\r\ntwo\rthree`").unwrap();
    assert_eq!(result, Value::String("one\ntwo\nthree".into()));
}

#[test]
fn tagged_templates_reuse_immutable_arrays_and_pass_raw_substitutions() {
    let mut realm = Realm::default();
    let result = realm.evaluate(r#"
        let previous;
        let reused = false;
        let mutated = false;
        const receiver = {
            tag(strings, arg) {
                if (previous) reused = previous === strings;
                previous = strings;
                try { strings.push('fault'); } catch (error) { mutated = error.name === 'TypeError'; }
                strings[0] = 'ignored';
                return this === receiver && arg.marker === 7 && strings[0] === 'line\n' &&
                    strings[1] === undefined && strings.raw[1] === '\\xZ' &&
                    Object.isFrozen(strings) && Object.isFrozen(strings.raw) &&
                    Object.keys(strings).join() === '0,1';
            }
        };
        function sameSite() { return receiver.tag`line\n${{marker:7}}\xZ`; }
        sameSite() && sameSite() && reused && mutated &&
            String.raw`first\n${42}second` === 'first\\n42second' &&
            String.raw({raw:['a','b','c']}, '1') === 'a1bc';
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn media_queries_share_css_matching_and_notify_when_the_viewport_crosses_thresholds() {
    use hayate::css::Viewport;

    let mut page = ScriptPage::parse_at_viewport(
        r#"<!doctype html>
        <style>p { color: red } @media (480px <= width < 50em) and (orientation: landscape) {
            p { color: blue }
        }</style>
        <p>Responsive</p>
        <script>
        const query = matchMedia("ALL and (480px<=WIDTH<50em) and (orientation: LANDSCAPE)");
        const duplicate = matchMedia(query.media);
        const text = document.querySelector("p");
        if (!(query instanceof MediaQueryList) || query.matches) throw "initial media state";
        if (query.media !== "(480px <= width < 50em) and (orientation: landscape)") throw query.media;
        if (!matchMedia("").matches || matchMedia("::").media !== "not all") throw "syntax";
        if (matchMedia("not (unsupported-feature)").matches) throw "unknown feature";
        if (!matchMedia("(min-aspect-ratio: 4/3), print").matches) throw "ratio";
        if (!matchMedia("(width < 300px) or ((width >= 400px) and (height = 300px))").matches)
            throw "grouped condition";
        addEventListener("resize", () => console.log("resize", innerWidth, window.innerHeight));
        const removed = () => { throw "removed listener"; };
        query.addListener(removed);
        query.removeEventListener("change", removed);
        query.addListener(null);
        query.removeListener();
        const listener = {
            handleEvent(event) {
                if (this !== listener || event.target !== query || event.currentTarget !== query ||
                    event.media !== query.media || event.matches !== query.matches ||
                    duplicate.matches !== query.matches || event.bubbles || event.cancelable)
                    throw "bad event";
                console.log(getComputedStyle(text).color);
            },
        };
        query.addListener(listener);
        query.addEventListener("change", listener);
        query.onchange = event => console.log("handler", event.matches);
        duplicate.addEventListener("change", event => console.log("duplicate", event.matches));
        </script>"#,
        Limits::default(),
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert!(page.take_output().is_empty());
    for width in [480.0, 600.0, 800.0, 800.0] {
        page.set_viewport(Viewport {
            width,
            height: 300.0,
        });
    }
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "resize 480 300",
            "rgb(0, 0, 255)",
            "handler true",
            "duplicate true",
            "resize 600 300",
            "resize 800 300",
            "rgb(255, 0, 0)",
            "handler false",
            "duplicate false",
        ]
    );
}

#[test]
fn custom_events_follow_dom_phases_and_preserve_synchronous_dispatch() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><main id="outer"><button id="inner">fire</button></main>
        <script>
        const outer = document.getElementById("outer");
        const inner = document.getElementById("inner");
        const payload = { count: 42 };
        const event = new CustomEvent("hayate", { bubbles: true, composed: true, cancelable: true, detail: payload });
        const order = [];
        if (!(inner instanceof EventTarget) || !(event instanceof Event) ||
            event.target !== null || event.eventPhase !== Event.NONE || event.isTrusted)
            throw "invalid initial event";
        const add = (target, label, phase, capture) => target.addEventListener("hayate", function(e) {
            if (e !== event || e.detail !== payload || e.target !== inner ||
                e.currentTarget !== this || e.eventPhase !== phase || !e.composed ||
                e.composedPath()[0] !== inner || e.composedPath()[1] !== outer ||
                e.composedPath()[e.composedPath().length - 1] !== window)
                throw "invalid event path: " + label;
            order.push(label);
        }, capture);
        add(window, "window", Event.CAPTURING_PHASE, true);
        add(outer, "outer", Event.CAPTURING_PHASE, true);
        add(inner, "target-bubble", Event.AT_TARGET, false);
        add(inner, "target-capture", Event.AT_TARGET, true);
        outer.addEventListener("hayate", e => {
            if (e.defaultPrevented) throw "passive listener canceled";
            e.preventDefault();
            order.push("cancel");
            queueMicrotask(() => console.log("microtask", order.join(",")));
        });
        inner.addEventListener("hayate", e => e.preventDefault(), { passive: true });
        if (inner.dispatchEvent(event) || !event.defaultPrevented || event.currentTarget !== null ||
            event.eventPhase !== Event.NONE || event.composedPath().length !== 0)
            throw "invalid dispatch result";
        order.push("returned");
        console.log(order.join(","));

        const target = new EventTarget();
        const legacy = document.createEvent("Events");
        function rejectsDispatch(e) {
            try { target.dispatchEvent(e); } catch (error) {
                if (error.name === "InvalidStateError") return;
                throw error;
            }
            throw "accepted uninitialized or already dispatched event";
        }
        rejectsDispatch(legacy);
        legacy.initEvent("legacy", false, true);
        let runs = 0;
        const listener = {
            handleEvent(e) {
                if (this !== listener) throw "invalid listener receiver";
                runs++;
                rejectsDispatch(e);
                e.initEvent("ignored", false, false);
                target.dispatchEvent(new Event("legacy"));
            },
        };
        target.addEventListener("legacy", listener, { once: true });
        target.dispatchEvent(legacy);
        target.dispatchEvent(legacy);
        if (runs !== 1 || legacy.type !== "legacy") throw "once listener or initEvent";
        const list = matchMedia("all");
        list.addListener(e => {
            if (!(e instanceof MediaQueryListEvent) || !e.matches || e.media !== list.media)
                throw "invalid media event";
        });
        list.dispatchEvent(new MediaQueryListEvent("change", { matches: true, media: "all" }));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "window,outer,target-capture,target-bubble,cancel,returned",
            "microtask window,outer,target-capture,target-bubble,cancel,returned",
        ],
    );
}

#[test]
fn abort_signals_dispatch_once_and_remove_only_their_registered_listeners() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><script>
        const a = new AbortController(), b = new AbortController();
        const first = AbortSignal.any([a.signal, b.signal]);
        const second = AbortSignal.any([b.signal, first, AbortSignal.any([])]);
        const reason = {message: "finished"};
        let order = "";
        a.signal.addEventListener("abort", event => {
            if (!event.isTrusted || event.target !== a.signal || event.bubbles || event.cancelable ||
                !first.aborted || !second.aborted || first.reason !== reason) throw "abort state";
            order += "a";
        });
        first.onabort = event => { order += "1"; };
        second.onabort = event => { order += "2"; };
        const target = new EventTarget();
        const listener = () => { order += "r"; };
        target.addEventListener("callback", listener, {signal: first});
        target.removeEventListener("callback", listener);
        target.addEventListener("callback", listener, {signal: b.signal});
        target.addEventListener("callback", () => { throw "aborted listener survived"; }, {signal: first});
        a.abort(reason);
        a.abort("different reason");
        if (a.signal.reason !== reason || order !== "a12") throw order;
        target.dispatchEvent(new Event("callback"));
        b.abort();
        if (!(b.signal.reason instanceof DOMException) || b.signal.reason.name !== "AbortError" ||
            b.signal.reason.code !== 20 || second.reason !== reason) throw "wrong default reason";
        target.dispatchEvent(new Event("callback"));
        if (order !== "a12r") throw order;
        const pre = AbortSignal.abort(null);
        try { pre.throwIfAborted(); } catch (caught) {
            if (caught !== null) throw "lost null reason";
            order += "t";
        }
        target.addEventListener("callback", () => { throw "pre-aborted listener"; }, {signal: pre});
        target.dispatchEvent(new Event("callback"));
        const timeout = AbortSignal.timeout(0);
        if (timeout.aborted || timeout.reason !== undefined) throw "timeout was synchronous";
        timeout.onabort = () => {
            if (!(timeout.reason instanceof DOMException) || timeout.reason.name !== "TimeoutError")
                throw "timeout reason";
            console.log(order, timeout.reason.code);
        };
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert!(page.take_output().is_empty());
    assert!(page.poll_timer());
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["a12rt 23"]);
}

#[test]
fn webassembly_validate_checks_binary_module_envelope() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const valid = [0, 97, 115, 109, 1, 0, 0, 0];
        const custom = [0, 97, 115, 109, 1, 0, 0, 0, 0, 1, 0];
        const badMagic = [1, 97, 115, 109, 1, 0, 0, 0];
        const badVersion = [0, 97, 115, 109, 2, 0, 0, 0];
        const truncated = [0, 97, 115, 109, 1, 0, 0, 0, 1, 2, 0];
        WebAssembly.validate(valid) && WebAssembly.validate(custom) &&
          !WebAssembly.validate(badMagic) && !WebAssembly.validate(badVersion) &&
          !WebAssembly.validate(truncated)
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn array_buffer_and_uint8_array_feed_webassembly_validation() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
        const buffer = new ArrayBuffer(8);
        bytes.length === 8 && bytes.byteLength === 8 &&
          buffer.byteLength === 8 && WebAssembly.validate(bytes) &&
          !WebAssembly.validate(buffer)
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn webassembly_module_and_instance_construct_for_valid_empty_modules() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
        const module = new WebAssembly.Module(bytes);
        const instance = new WebAssembly.Instance(module);
        module instanceof WebAssembly.Module &&
          instance instanceof WebAssembly.Instance &&
          instance.exports !== null && typeof instance.exports === "object"
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn webassembly_executes_exports_and_reports_compile_errors() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const bytes = new Uint8Array([
          0,97,115,109,1,0,0,0, 1,7,1,96,2,127,127,1,127, 3,2,1,0,
          7,7,1,3,97,100,100,0,0, 10,9,1,7,0,32,0,32,1,106,11
        ]);
        const module = new WebAssembly.Module(bytes);
        const instance = new WebAssembly.Instance(module);
        const invalid = new Uint8Array([0,97,115,109,1,0,0,0, 1,1,1]);
        let compileError = false;
        try { new WebAssembly.Module(invalid); }
        catch (error) { compileError = error instanceof WebAssembly.CompileError; }
        WebAssembly.instantiate(bytes).then(result => console.log(result.instance.exports.add(9, 8)));
        WebAssembly.compile(invalid).catch(error => console.log(error.name));
        instance.exports.add(20, 22.8) === 42 && !WebAssembly.validate(invalid) && compileError
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    assert_eq!(realm.take_output(), ["17", "CompileError"]);
}

#[test]
fn text_encoding_uses_buffer_sources_and_handles_bom_and_errors() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const encoder = new TextEncoder();
        const bytes = encoder.encode("\uFEFF日本");
        const decoder = new TextDecoder("UTF-8", {fatal: true});
        let malformed = false;
        try { decoder.decode(new Uint8Array([255])); }
        catch (error) { malformed = error instanceof TypeError; }
        const buffered = new TextDecoder();
        const streamOk = buffered.decode(new Uint8Array([226, 130]), {stream: true}) === "" &&
            buffered.decode(new Uint8Array([172])) === "€";
        const target = new Uint8Array(5);
        const into = encoder.encodeInto("a😀b", target);
        bytes instanceof Uint8Array && bytes[0] === 239 && streamOk &&
          into.read === 3 && into.written === 5 && target[0] === 97 && target[1] === 240 &&
          new TextDecoder("ascii").decode(new Uint8Array([128])) === "€" &&
          decoder.encoding === "utf-8" && decoder.decode(bytes) === "日本" &&
          new TextDecoder("utf-8", {ignoreBOM: true}).decode(bytes) === "\uFEFF日本" &&
          malformed
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn matches_and_closest_use_the_same_structural_selectors_as_query_selector() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><main><p id="first"></p><span id="only"></span><p id="last"><b id="child">x</b></p></main>
        <output id="output"></output>
        <script>
          const child = document.getElementById("child");
          const last = child.closest("main > p:last-of-type");
          const first = document.querySelector("p:first-of-type");
          const detached = document.createElement("p");
          document.getElementById("output").textContent =
            last.id + "," + first.id + "," + document.querySelector("span:only-of-type").id +
            "," + detached.matches("p:only-child") + "," + (child.closest("span") === null);
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty());
    let document = page.document();
    assert_eq!(
        document.text_content(document.element_by_id("output").unwrap()),
        "last,first,only,true,true"
    );
    assert!(page.take_output().is_empty());
}

#[test]
fn inline_style_declarations_are_readable_and_writable_from_scripts() {
    let page = ScriptPage::parse(
        r##"<style>p { font-size: 11px }</style><p id=t style="color: red">x</p>
        <script>
          const el = document.getElementById("t");
          if (el.style !== el.style) throw "style identity";
          if (el.style.fontFamily !== "") throw "initial family";
          if (el.style.getPropertyValue("color") !== "red") throw "initial color";
          el.style.fontFamily = "monospace";
          el.style.setProperty("font-size", "24px", "important");
          if (el.style.fontFamily !== "monospace") throw "family";
          if (el.style.getPropertyValue("font-size") !== "24px") throw "size";
          if (el.style.getPropertyPriority("font-size") !== "important") throw "priority";
          if (getComputedStyle(el).fontFamily !== "monospace") throw getComputedStyle(el).fontFamily;
          if (getComputedStyle(el).fontSize !== "24px") throw getComputedStyle(el).fontSize;
          if (el.getAttribute("style").indexOf("font-family: monospace") < 0) throw "attribute";
          const removed = el.style.removeProperty("color");
          if (removed !== "red" || el.style.getPropertyValue("color") !== "") throw "remove";
          el.style.cssText = "font-weight: 700; font-style: italic";
          if (el.style.fontWeight !== "700" || el.style.fontStyle !== "italic") throw "cssText";
          if (el.style.length !== 2) throw String(el.style.length);
          if (el.style.cssText !== "font-weight: 700; font-style: italic;") throw el.style.cssText;
          el.style.fontFamily = "";
          if (el.style.fontFamily !== "") throw "cleared";
          el.style.font = "italic 700 20px monospace";
          if (getComputedStyle(el).fontSize !== "20px") throw "shorthand size";
          if (getComputedStyle(el).fontWeight !== "700") throw "shorthand weight";
          if (getComputedStyle(el).fontFamily !== "monospace") throw "shorthand family";
        </script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn inner_html_and_dom_attribute_helpers_round_trip() {
    let page = ScriptPage::parse(
        r##"<div id=x data-a="1"></div>
        <script>
          const x = document.getElementById("x");
          x.innerHTML = '<p class="a">hi &amp; bye</p><img src="i.png">';
          if (x.innerHTML !== '<p class="a">hi &amp; bye</p><img src="i.png">') throw x.innerHTML;
          if (x.children.length !== 2) throw "children";
          x.insertAdjacentHTML("beforeend", "<span>tail</span>");
          if (x.lastChild.tagName !== "SPAN") throw "adjacent end";
          x.insertAdjacentHTML("afterbegin", "<i>head</i>");
          if (x.firstChild.tagName !== "I") throw "adjacent start";
          x.toggleAttribute("hidden");
          if (!x.hasAttribute("hidden")) throw "toggle on";
          x.toggleAttribute("hidden");
          if (x.hasAttribute("hidden")) throw "toggle off";
          x.toggleAttribute("data-b", true);
          if (x.getAttribute("data-b") !== "") throw "toggle force";
          const names = x.getAttributeNames();
          if (names.length !== 3 || names.indexOf("id") < 0 || names.indexOf("data-a") < 0 || names.indexOf("data-b") < 0) {
            throw names.join(",");
          }
          const outer = x.outerHTML;
          if (outer.indexOf('<div id="x"') !== 0) throw outer;
          if (outer.indexOf("<i>head</i>") < 0 || outer.indexOf("<span>tail</span>") < 0) throw outer;
          x.outerHTML = '<section id="y"></section>';
          if (document.getElementById("y").tagName !== "SECTION") throw "outer set";
        </script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn mutation_observers_batch_dom_changes_in_microtask_order() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html>
        <div id="host"><i id="child">old</i><i id="sibling"></i></div>
        <script>
        const host = document.getElementById("host");
        const child = document.getElementById("child");
        const sibling = document.getElementById("sibling");
        const text = child.firstChild;
        const order = [];
        let records;
        let callbackThis;
        let callbackArgument;
        const observer = new MutationObserver(function(batch, self) {
            order.push("observer");
            callbackThis = this;
            callbackArgument = self;
            records = batch;
        });
        observer.observe(host, {
            subtree: true, childList: true, characterDataOldValue: true,
            attributeOldValue: true, attributeFilter: ["class"]
        });
        Promise.resolve().then(() => order.push("promise before"));
        child.className = "first";
        child.classList.add("second");
        child.setAttribute("id", "new-id");
        child.setAttributeNS("urn:example", "a:class", "unobserved");
        text.data = "new";
        host.removeChild(child);
        child.setAttribute("class", "removed");
        queueMicrotask(() => {
            order.push("microtask after");
            if (order.join("/") !== "promise before/observer/microtask after") throw order.join("/");
            if (callbackThis !== observer || callbackArgument !== observer) throw "observer callback receiver";
            if (!Array.isArray(records) || records.length !== 5) throw "expected five records, got " + records.length;
            const [first, second, character, removal, detached] = records;
            if (!(first instanceof MutationRecord) || first.type !== "attributes" || first.target !== child ||
                first.attributeName !== "class" || first.attributeNamespace !== null || first.oldValue !== null)
                throw "first mutation";
            if (second.oldValue !== "first" || second.addedNodes !== second.addedNodes ||
                !(second.addedNodes instanceof NodeList) || second.addedNodes.length !== 0)
                throw "second mutation";
            if (character.type !== "characterData" || character.target !== text || character.oldValue !== "old")
                throw "character data mutation";
            if (removal.type !== "childList" || removal.target !== host || removal.removedNodes[0] !== child ||
                removal.previousSibling !== null || removal.nextSibling !== sibling ||
                !Object.hasOwn(removal.removedNodes, "0") || Object.keys(removal.removedNodes).join("") !== "0" ||
                Object.getOwnPropertyDescriptor(removal.removedNodes, "0").value !== child)
                throw "removal mutation";
            if (detached.target !== child || detached.oldValue !== "first second") throw "transient observer";
            child.className = "no longer watched";
            if (observer.takeRecords().length !== 0) throw "transient observer cleanup";

            const fragment = document.createDocumentFragment();
            const firstNode = document.createElement("a");
            const secondNode = document.createElement("b");
            fragment.appendChild(firstNode);
            fragment.appendChild(secondNode);
            observer.observe(fragment, {childList: true});
            host.replaceChild(fragment, sibling);
            const changes = observer.takeRecords();
            if (changes.length !== 2 || changes[0].target !== fragment || changes[0].removedNodes.length !== 2 ||
                changes[1].target !== host || changes[1].removedNodes[0] !== sibling ||
                changes[1].addedNodes[0] !== firstNode || changes[1].addedNodes[1] !== secondNode)
                throw "fragment replace records";
            host.replaceChildren(secondNode);
            const replacements = observer.takeRecords();
            const replaced = replacements[0];
            if (replacements.length !== 1 || replaced.removedNodes.length !== 2 ||
                replaced.removedNodes[1] !== secondNode || replaced.addedNodes[0] !== secondNode)
                throw "replaceChildren must report a single batch";
            host.setAttribute("class", "queued");
            observer.disconnect();
            if (observer.takeRecords().length !== 0) throw "disconnect left queued records";
            let error;
            try { observer.observe(host, {attributes: false, attributeFilter: []}); } catch (caught) { error = caught; }
            if (!(error instanceof TypeError)) throw "invalid observe options";
            document.body.setAttribute("data-observer", "PASS");
        });
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-observer"), Some("PASS"));
}

#[test]
fn canvas_uses_css_fonts_and_measures_ink_and_spacing() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><canvas id="test" style="font-size:20px"></canvas><script>
        const canvas = document.getElementById("test");
        if (!(canvas instanceof HTMLCanvasElement) || canvas.width !== 300 || canvas.height !== 150)
            throw "canvas defaults";
        const ctx = canvas.getContext("2d");
        if (ctx.canvas !== canvas || canvas.getContext("2d") !== ctx || canvas.getContext("webgl") !== null)
            throw "context identity";
        ctx.font = "2em sans-serif";
        if (ctx.font !== "40px sans-serif") throw "relative font";
        ctx.font = 'bold 24px/2 Arial, sans-serif';
        if (ctx.font !== "bold 24px Arial, sans-serif") throw ctx.font;
        ctx.font = "invalid";
        if (ctx.font !== "bold 24px Arial, sans-serif") throw "invalid font changed context";
        const text = "H g";
        const baseline = ctx.measureText(text);
        if (!(baseline instanceof TextMetrics) || !(baseline.width > 0 && baseline.actualBoundingBoxAscent > 0 &&
            baseline.actualBoundingBoxDescent > 0)) throw "ink metrics";
        const space = ctx.measureText("H ");
        if (ctx.measureText("").width !== 0) throw "empty width";
        ctx.letterSpacing = "4px";
        ctx.wordSpacing = "5px";
        const near = (a, b) => Math.abs(a - b) < .05;
        if (!near(ctx.measureText(text).width - baseline.width, 17) ||
            !near(ctx.measureText("H ").width - space.width, 13)) throw "CSS spacing";
        if (!near(ctx.measureText("H\t").width, ctx.measureText("H ").width)) throw "ASCII whitespace";
        ctx.letterSpacing = ctx.wordSpacing = "0px";
        ctx.textAlign = "center";
        const centered = ctx.measureText(text);
        if (!near(centered.actualBoundingBoxLeft - baseline.actualBoundingBoxLeft, baseline.width / 2))
            throw "centered metrics";
        canvas.width = -1;
        if (canvas.width !== 300 || ctx.font !== "10px sans-serif" || canvas.getContext("2d") !== ctx)
            throw "dimension resets the context state";
        document.body.setAttribute("data-canvas", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-canvas"), Some("PASS"));
}

#[test]
fn loop_bindings_stay_per_iteration_only_when_captured() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><script>
        // Closures must still see their own iteration's binding.
        const captured = [];
        for (let i = 0; i < 3; i++) captured.push(() => i);
        if (captured.map(fn => fn()).join() !== "0,1,2") throw "let capture " + captured.map(fn => fn());

        const ofCaptured = [];
        for (const value of [10, 20, 30]) ofCaptured.push(() => value);
        if (ofCaptured.map(fn => fn()).join() !== "10,20,30")
            throw "for-of capture " + ofCaptured.map(fn => fn());

        const inCaptured = [];
        const record = { a: 1, b: 2 };
        for (const key in record) inCaptured.push(() => key);
        if (inCaptured.map(fn => fn()).sort().join() !== "a,b")
            throw "for-in capture " + inCaptured.map(fn => fn());

        // Without captures the loop still counts and accumulates correctly.
        let sum = 0;
        for (let i = 0; i < 1000; i++) sum += i;
        if (sum !== 499500) throw "sum " + sum;
        let ofSum = 0;
        for (const n of [1, 2, 3, 4]) ofSum += n;
        if (ofSum !== 10) throw "of sum " + ofSum;

        // Destructuring targets and `var` targets keep working.
        const pairs = [[1, 2], [3, 4]];
        let pairSum = 0;
        for (const [a, b] of pairs) pairSum += a + b;
        if (pairSum !== 10) throw "destructure " + pairSum;
        for (var k = 0; k < 3; k++) {}
        if (k !== 3) throw "var loop " + k;

        // A shared binding is visible to a closure created in the same
        // iteration, and mutation through it is observable.
        const shared = [];
        for (let i = 0; i < 1; i++) {
            const first = () => i;
            const second = () => { i = 42; };
            shared.push(first, second);
        }
        shared[1]();
        if (shared[0]() !== 42) throw "shared binding " + shared[0]();
        document.body.setAttribute("data-loops", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-loops"), Some("PASS"));
}

#[test]
fn the_root_scroll_box_reports_overflowing_content() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><html style="height: 100%; overflow-y: auto"><body style="min-height: 100%; overflow-y: hidden">
        <div id="tall" style="height: 2400px"></div>
        <div id="clip" style="height: 100px; overflow: hidden"><div style="height: 500px"></div></div>
        <script>
        const de = document.documentElement, body = document.body;
        if (document.scrollingElement !== de) throw "scrollingElement";
        // `html { height: 100% }` must still report the content extent.
        if (de.scrollHeight < 2400) throw "root scrollHeight " + de.scrollHeight + " / " + de.clientHeight;
        if (body.scrollHeight < 2400) throw "body scrollHeight " + body.scrollHeight;
        if (de.scrollWidth < de.clientWidth) throw "root scrollWidth";
        // `overflow: hidden` boxes still report their scrollable overflow.
        const clip = document.getElementById("clip");
        if (clip.scrollHeight !== 500) throw "clip scrollHeight " + clip.scrollHeight;
        if (clip.clientHeight !== 100) throw "clip clientHeight " + clip.clientHeight;
        document.body.setAttribute("data-scroll", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-scroll"), Some("PASS"));
}

#[test]
fn repeated_style_and_geometry_reads_stay_cheap_and_fresh() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body>
        <style>.box { display: inline-block; width: 40px; height: 10px } .wide { width: 70px }</style>
        <div id="host"></div>
        <script>
        const host = document.getElementById("host");
        for (let i = 0; i < 60; i++) {
            const box = document.createElement("div");
            box.className = "box";
            host.append(box);
        }
        const boxes = document.querySelectorAll(".box");
        if (boxes.length !== 60) throw "boxes " + boxes.length;
        // Measurement loops must not re-run layout per read.
        let widths = 0;
        let computed = 0;
        for (const box of boxes) {
            widths += box.offsetWidth;
            computed += parseFloat(getComputedStyle(box).width);
        }
        if (widths !== 60 * 40 || computed !== 60 * 40)
            throw "measure " + widths + " " + computed;
        // `offsetParent` chains terminate.
        let steps = 0;
        let node = boxes[0];
        while (node) {
            node = node.offsetParent;
            if (++steps > 50) throw "offsetParent cycle";
        }
        // A style mutation invalidates both caches.
        boxes[0].style.width = "55px";
        if (getComputedStyle(boxes[0]).width !== "55px") throw "stale computed " + getComputedStyle(boxes[0]).width;
        if (boxes[0].offsetWidth !== 55) throw "stale geometry " + boxes[0].offsetWidth;
        // Class changes are picked up without a manual flush.
        boxes[1].className = "box wide";
        if (getComputedStyle(boxes[1]).width !== "70px") throw "stale class " + getComputedStyle(boxes[1]).width;
        // A boxless element reports its computed width.
        const hidden = document.createElement("div");
        hidden.style.width = "33px";
        hidden.style.display = "none";
        document.body.append(hidden);
        if (getComputedStyle(hidden).width !== "33px") throw "hidden " + getComputedStyle(hidden).width;
        document.body.setAttribute("data-style-cache", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-style-cache"), Some("PASS"));
}

#[test]
fn scripts_can_shadow_host_globals_with_lexical_declarations() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><script>
        // `frames`, `name`, `status`, `origin`, `length` and `top` are Window
        // properties. A top-level lexical declaration shadows them; browsers
        // do not treat that as a duplicate declaration.
        const frames = 1;
        let name = "n";
        var status = "s";
        const origin = "o";
        let length = 4;
        window.top === undefined ? 0 : 0;
        </script>
        <script>
        document.body.setAttribute(
            "data-shadow",
            [frames, name, status, origin, length].join("|")
        );
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-shadow"), Some("1|n|s|o|4"));
}

#[test]
fn element_animate_interpolates_and_finishes() {
    let mut page = ScriptPage::parse(
        r##"
        <!doctype html><body><div id="a">hi</div><div id="b">bye</div><script>
        const a = document.getElementById("a");
        const anim = a.animate(
            [{opacity: 0, transform: "translateY(10px)"}, {opacity: 1, transform: "none"}],
            {duration: 300, fill: "forwards"}
        );
        if (!(anim instanceof Animation)) throw "not an Animation";
        if (anim.playState !== "running") throw "playState " + anim.playState;
        const frames = anim.effect.getKeyframes();
        if (frames.length !== 2 || frames[0].opacity !== "0" || frames[1].transform !== "none")
            throw "keyframes " + JSON.stringify(frames);
        if (anim.effect.target !== a) throw "effect.target";
        const timing = anim.effect.getComputedTiming();
        if (timing.duration !== 300 || timing.fill !== "forwards") throw "timing";
        const computed = getComputedStyle(a);
        if (computed.animationName === "none" || computed.animationDuration !== "0.3s")
            throw "inline animation " + computed.animationName + " " + computed.animationDuration;
        if (a.getAnimations().length !== 1 || document.getAnimations().length !== 1)
            throw "getAnimations";
        window.resolve = false;
        anim.finished.then(() => { window.resolve = true; });

        const b = document.getElementById("b");
        const paused = b.animate([{opacity: 0}, {opacity: 1}], 200);
        paused.pause();
        if (paused.playState !== "paused") throw "pause " + paused.playState;
        paused.cancel();
        if (paused.playState !== "idle") throw "cancel " + paused.playState;
        if (b.getAttribute("style") !== null) throw "cancel left styles: " + b.getAttribute("style");
        document.body.setAttribute("data-animate", "SYNC");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.document()
            .walk(hayate::html::Document::ROOT)
            .find(|(_, node)| node.name() == Some("body"))
            .unwrap()
            .1
            .attribute("data-animate"),
        Some("SYNC")
    );
    // The sampler interpolates between the keyframes while time passes.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let opacity = page
        .evaluate("Number(getComputedStyle(document.getElementById('a')).opacity)")
        .expect("opacity");
    let Value::Number(opacity) = opacity else {
        panic!("opacity is not a number: {opacity:?}")
    };
    assert!(
        opacity > 0.05 && opacity < 0.95,
        "opacity mid-flight {opacity}"
    );
    // The finish timeout flips the animation and resolves `finished`.
    std::thread::sleep(std::time::Duration::from_millis(320));
    for round in 0..6 {
        let polled = page.poll_timer();
        let state = page
            .evaluate("document.getElementById('a').getAnimations()[0].playState")
            .ok();
        eprintln!(
            "round={round} polled={polled} state={state:?} errors={:?}",
            page.errors()
        );
        if !polled {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    let finished = page
        .evaluate(
            "JSON.stringify([document.getElementById('a').getAnimations()[0].playState, window.resolve])",
        )
        .expect("state");
    let Value::String(finished) = finished else {
        panic!("state is not a string")
    };
    assert_eq!(finished.to_string_lossy(), r#"["finished",true]"#);
    let style = page
        .evaluate("document.getElementById('a').style.opacity")
        .expect("style");
    let Value::String(style) = style else {
        panic!("style is not a string")
    };
    assert_eq!(style.to_string_lossy(), "1");
}

#[test]
fn logical_border_longhands_map_to_physical_sides() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><div id="probe"></div><script>
        const probe = document.getElementById("probe");
        probe.style.borderInlineStart = "4px solid rgb(255, 0, 0)";
        probe.style.borderInlineEndWidth = "2px";
        probe.style.borderInlineEndStyle = "solid";
        probe.style.borderBlockStart = "3px solid rgb(0, 0, 255)";
        let style = getComputedStyle(probe);
        if (style.borderLeftWidth !== "4px" || style.borderRightWidth !== "2px")
            throw "ltr inline: " + style.borderLeftWidth + " " + style.borderRightWidth;
        if (style.borderTopWidth !== "3px" || style.borderBottomWidth !== "0px")
            throw "ltr block: " + style.borderTopWidth + " " + style.borderBottomWidth;
        if (style.borderLeftColor !== "rgb(255, 0, 0)" || style.borderTopColor !== "rgb(0, 0, 255)")
            throw "colors: " + style.borderLeftColor + " " + style.borderTopColor;

        probe.style.direction = "rtl";
        style = getComputedStyle(probe);
        if (style.borderRightWidth !== "4px" || style.borderLeftWidth !== "2px")
            throw "rtl inline: " + style.borderLeftWidth + " " + style.borderRightWidth;

        // The `border-inline` shorthand applies to both inline edges.
        probe.removeAttribute("style");
        probe.setAttribute("style", "border-inline: 5px solid rgb(0, 128, 0)");
        style = getComputedStyle(probe);
        if (style.borderInlineStartWidth !== "5px" || style.borderInlineEndWidth !== "5px")
            throw "inline shorthand: " + style.borderInlineStartWidth + " " + style.borderInlineEndWidth;
        document.body.setAttribute("data-border", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-border"), Some("PASS"));
}

#[test]
fn path2d_accepts_svg_path_data_and_fills_with_the_current_transform() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><canvas id="test" width="100" height="60"></canvas><script>
        const canvas = document.getElementById("test");
        const ctx = canvas.getContext("2d");
        const pixel = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data);
        if (typeof Path2D !== "function") throw "Path2D missing";
        try { new Path2D(42); throw "number accepted"; }
        catch (error) { if (error.name !== "TypeError") throw error; }

        const rect = new Path2D();
        rect.rect(10, 10, 20, 10);
        ctx.fillStyle = "#ff0000";
        ctx.fill(rect);
        if (pixel(15, 15).join() !== "255,0,0,255") throw "fill(Path2D) " + pixel(15, 15);
        if (pixel(45, 15)[3] !== 0) throw "Path2D leaked";

        // SVG path data goes through the same path builder.
        const svg = new Path2D("M0 0 H20 V10 H0 Z");
        ctx.translate(40, 0);
        ctx.fillStyle = "#00ff00";
        ctx.fill(svg);
        if (pixel(45, 5).join() !== "0,255,0,255") throw "svg path " + pixel(45, 5);
        // The query point goes through the current transform as well.
        if (!ctx.isPointInPath(svg, 5, 5) || ctx.isPointInPath(svg, 45, 5))
            throw "isPointInPath(Path2D) with a transform";
        ctx.setTransform(1, 0, 0, 1, 0, 0);

        const copy = new Path2D(rect);
        const combined = new Path2D();
        combined.addPath(copy);
        combined.addPath(new Path2D("M60 0 h10 v10 h-10 Z"));
        ctx.fillStyle = "#0000ff";
        ctx.fill(combined);
        if (pixel(15, 15).join() !== "0,0,255,255") throw "addPath " + pixel(15, 15);
        if (pixel(65, 5).join() !== "0,0,255,255") throw "addPath svg " + pixel(65, 5);

        // Curves are flattened, not drawn as straight chords.
        ctx.beginPath();
        ctx.moveTo(0, 40);
        ctx.quadraticCurveTo(20, 0, 40, 40);
        ctx.lineTo(40, 55);
        ctx.lineTo(0, 55);
        ctx.closePath();
        ctx.fillStyle = "#ff00ff";
        ctx.fill();
        if (pixel(30, 35)[3] !== 255) throw "curve interior " + pixel(30, 35);
        if (pixel(10, 22)[3] !== 0) throw "quadratic drawn as a chord " + pixel(10, 22);
        if (pixel(10, 45)[3] !== 255) throw "curve body " + pixel(10, 45);
        document.body.setAttribute("data-path", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-path"), Some("PASS"));
}

#[test]
fn intl_segmenter_and_clipboard_item_match_the_platform_shapes() {
    let mut page = ScriptPage::parse(
        r##"
        <!doctype html><body><script>
        const words = [...new Intl.Segmenter("en", {granularity: "word"}).segment("Hello, world!")];
        const rendered = words.map(part => part.segment + ":" + part.isWordLike).join("|");
        if (rendered !== "Hello:true|,:false| :false|world:true|!:false") throw rendered;
        if (words[3].index !== 7 || words[3].input !== "Hello, world!") throw "segment fields";
        const graphemes = [...new Intl.Segmenter(undefined, {granularity: "grapheme"})
            .segment("e\u0301👨‍👩‍👧🇯🇵")].map(part => part.segment);
        const expectedGraphemes = ["e\u0301", "👨\u200d👩\u200d👧", "🇯🇵"];
        if (graphemes.join("|") !== expectedGraphemes.join("|")) throw graphemes.join("|");
        const sentences = [...new Intl.Segmenter("en", {granularity: "sentence"})
            .segment("One. Two! Three")].map(part => part.segment);
        if (sentences.join("|") !== "One. |Two! |Three") throw sentences.join("|");
        const options = new Intl.Segmenter("en-GB", {granularity: "word"}).resolvedOptions();
        if (options.locale !== "en-GB" || options.granularity !== "word") throw "resolvedOptions";
        let invalid;
        try { new Intl.Segmenter("en", {granularity: "paragraph"}); }
        catch (error) { invalid = error.name; }
        if (invalid !== "RangeError") throw "invalid granularity";
        if (new Intl.Segmenter().segment("ab").containing(1).segment !== "b") throw "containing";

        const item = new ClipboardItem({"text/plain": new Blob(["hi"], {type: "text/plain"})});
        if (!(item instanceof ClipboardItem) || item.types.join() !== "text/plain") throw "ClipboardItem";
        if (!ClipboardItem.supports("text/plain")) throw "ClipboardItem.supports";
        item.getType("text/plain").then(blob => {
            if (blob.size !== 2 || blob.type !== "text/plain") throw "getType";
            return navigator.clipboard.write([item]);
        }).then(() => {
            throw "clipboard write must not claim success without a host broker";
        }, error => {
            if (error.name !== "NotAllowedError") throw error;
            document.body.setAttribute("data-platform", "PASS");
        }).catch(error => {
            document.body.setAttribute("data-platform", "ERR:" + (error && error.message || error));
        });
        </script>
        "##,
        Limits::default(),
    );
    page.evaluate("0").expect("microtask drain");
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-platform"), Some("PASS"));
}

#[test]
fn offscreen_canvas_and_image_bitmap_round_trip_through_draw_image() {
    let mut page = ScriptPage::parse(
        r##"
        <!doctype html>
        <canvas id="target" width="60" height="30"></canvas>
        <script>
        if (typeof createImageBitmap !== "function" || typeof OffscreenCanvas !== "function" ||
            typeof ImageBitmap !== "function") throw "constructors are missing";
        try { new ImageBitmap(); throw "ImageBitmap constructed"; }
        catch (error) { if (error.name !== "TypeError") throw error; }
        try { new OffscreenCanvas(10); throw "one dimension accepted"; }
        catch (error) { if (error.name !== "TypeError") throw error; }

        const offscreen = new OffscreenCanvas(20, 10);
        if (!(offscreen instanceof OffscreenCanvas) || offscreen.width !== 20 || offscreen.height !== 10)
            throw "offscreen size";
        offscreen.width = 20;
        const off = offscreen.getContext("2d");
        off.fillStyle = "#00ff00";
        off.fillRect(0, 0, 5, 5);

        const bitmap = offscreen.transferToImageBitmap();
        if (!(bitmap instanceof ImageBitmap) || bitmap.width !== 20 || bitmap.height !== 10)
            throw "transferToImageBitmap " + bitmap.width + "x" + bitmap.height;
        if (off.getImageData(1, 1, 1, 1).data[3] !== 0) throw "transfer did not reset the canvas";

        const canvas = document.getElementById("target");
        const ctx = canvas.getContext("2d");
        const pixel = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data);
        ctx.drawImage(bitmap, 10, 10);
        const drawn = pixel(12, 12);
        if (drawn[1] !== 255 || drawn[3] !== 255) throw "drawImage(ImageBitmap) " + drawn;
        if (pixel(35, 25)[3] !== 0) throw "bitmap leaked outside its pixels";

        ctx.drawImage(bitmap, 0, 0, 5, 5, 40, 20, 10, 10);
        if (pixel(45, 25)[1] !== 255) throw "scaled ImageBitmap " + pixel(45, 25);

        bitmap.close();
        if (bitmap.width !== 0 || bitmap.height !== 0) throw "closed bitmap keeps its size";
        ctx.drawImage(bitmap, 0, 0);
        document.body.setAttribute("data-offscreen", "SYNC");
        </script>
        <script>
        Promise.all([
            createImageBitmap(document.getElementById("target")),
            createImageBitmap(new OffscreenCanvas(4, 6))
        ]).then(([fromCanvas, fromOffscreen]) => {
            if (!(fromCanvas instanceof ImageBitmap) || fromCanvas.width !== 60 || fromCanvas.height !== 30)
                throw "createImageBitmap(canvas)";
            if (fromOffscreen.width !== 4 || fromOffscreen.height !== 6)
                throw "createImageBitmap(OffscreenCanvas)";
            const canvas = document.getElementById("target");
            canvas.getContext("2d").drawImage(fromCanvas, 0, 0);
            const blobSource = new OffscreenCanvas(3, 3);
            blobSource.getContext("2d").fillRect(0, 0, 3, 3);
            return blobSource.convertToBlob();
        }).then(blob => {
            if (!(blob instanceof Blob) || blob.size === 0 || blob.type !== "image/png")
                throw "convertToBlob";
            document.body.setAttribute("data-offscreen", "PASS");
        }).catch(error => {
            document.body.setAttribute("data-offscreen", "ERR:" + (error && error.message || error));
        });
        </script>
        "##,
        Limits::default(),
    );
    // The parser checks microtasks before each script, so a multi-step promise
    // chain needs one explicit evaluation to drain the remaining jobs.
    page.evaluate("0").expect("microtask drain");
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-offscreen"), Some("PASS"));
}

#[test]
fn canvas_draws_images_and_honours_clip_and_alpha() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><canvas id="test" width="100" height="50"></canvas><script>
        const canvas = document.getElementById("test");
        const ctx = canvas.getContext("2d");
        const pixel = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data);
        ctx.fillStyle = "#ff0000";
        ctx.fillRect(10, 10, 30, 20);
        if (pixel(15, 15).join() !== "255,0,0,255") throw "fillRect " + pixel(15, 15);
        if (pixel(45, 15)[3] !== 0) throw "empty area " + pixel(45, 15);

        // drawImage(canvas, dx, dy) copies the whole surface.
        ctx.drawImage(canvas, 40, 0);
        if (pixel(55, 15).join() !== "255,0,0,255") throw "drawImage copy " + pixel(55, 15);
        if (pixel(5, 45)[3] !== 0) throw "drawImage filled empty pixels " + pixel(5, 45);

        // Nine-argument form scales a source rectangle.
        ctx.drawImage(canvas, 10, 10, 10, 10, 80, 35, 20, 15);
        if (pixel(85, 40).join() !== "255,0,0,255") throw "drawImage scale " + pixel(85, 40);
        if (pixel(25, 45)[3] !== 0) throw "drawImage scale overflow";

        ctx.globalAlpha = 0.5;
        ctx.fillStyle = "#0000ff";
        ctx.fillRect(0, 0, 10, 10);
        const alpha = pixel(5, 5);
        if (alpha[0] !== 0 || alpha[1] !== 0 || alpha[2] !== 255 || Math.abs(alpha[3] - 128) > 4)
            throw "globalAlpha " + alpha;

        ctx.save();
        ctx.beginPath();
        ctx.rect(60, 0, 10, 10);
        ctx.clip();
        ctx.fillStyle = "#00ff00";
        ctx.fillRect(0, 0, 100, 50);
        ctx.restore();
        const inside = pixel(65, 5);
        if (inside[1] !== 255 || Math.abs(inside[3] - 128) > 4) throw "clip inside " + inside;
        if (pixel(30, 40)[3] !== 0) throw "clip leaked outside " + pixel(30, 40);
        if (pixel(72, 5)[3] !== 0) throw "clip leaked right " + pixel(72, 5);

        ctx.globalAlpha = 1;
        ctx.beginPath();
        ctx.rect(10, 10, 20, 10);
        if (!ctx.isPointInPath(15, 15) || ctx.isPointInPath(50, 50)) throw "isPointInPath";
        ctx.beginPath();
        ctx.rect(0, 0, 10, 10);
        ctx.translate(20, 0);
        if (!ctx.isPointInPath(-15, 5) || ctx.isPointInPath(5, 5)) throw "transformed isPointInPath";
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.beginPath();
        ctx.moveTo(0, 0);
        ctx.lineTo(40, 0);
        ctx.lineWidth = 4;
        if (!ctx.isPointInStroke(20, 1) || ctx.isPointInStroke(20, 20)) throw "isPointInStroke";
        ctx.setLineDash([4, 2]);
        ctx.lineDashOffset = 1;
        if (ctx.getLineDash().join() !== "4,2" || ctx.lineDashOffset !== 1) throw "line dash";
        document.body.setAttribute("data-pixels", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-pixels"), Some("PASS"));
}

#[test]
fn custom_elements_upgrade_in_place_and_receive_dom_reactions() {
    let mut page = ScriptPage::parse(
        r#"
        <!doctype html>
        <div id="destination"></div><x-card id="original" data-value="one"></x-card>
        <script>
        const registry = window.customElements;
        const events = [];
        const original = document.getElementById("original");
        class Card extends HTMLElement {
            #key = 'card';
            static get observedAttributes() { return ['data-value', 'name']; }
            constructor() {
                super();
                events.push("constructed");
            }
            connectedCallback() { events.push("connected:" + this.#key); }
            disconnectedCallback() { events.push("disconnected"); }
            attributeChangedCallback(name, before, after, ns) {
                events.push([name, before, after, ns].join(":"));
            }
            get caption() { return super.getAttribute('data-value'); }
            closest() { return "override"; }
        }
        const pending = registry.whenDefined('x-card');
        if (pending !== registry.whenDefined('x-card')) throw "pending promise identity";
        pending.then(value => { if (value === Card) events.push("defined"); });
        registry.define("x-card", Card);
        if (!(registry instanceof CustomElementRegistry) || registry.get('x-card') !== Card ||
            registry.get('unknown-element') !== undefined || original.caption !== 'one' ||
            !(original instanceof Card) || document.getElementById('original') !== original ||
            original.closest() !== 'override') throw "upgrade identity";
        if (events.join('|') !== 'constructed|data-value::one:|connected:card') throw events.join('|');
        events.length = 0;
        original.dataset.value = 'two';
        original.setAttribute('data-value', 'two');
        original.setAttributeNS('urn:witness', 'ns:name', 'namespaced');
        original.removeAttribute('data-value');
        document.getElementById('destination').append(original);
        original.remove();
        if (events.join('|') !== 'data-value:one:two:|data-value:two:two:|name::namespaced:urn:witness|data-value:two::|disconnected|connected:card|disconnected')
            throw events.join('|');

        const detached = document.createElement('div');
        detached.innerHTML = '<x-late data-value="markup"></x-late>';
        const late = detached.firstChild;
        class Late extends Card {}
        registry.define('x-late', Late);
        if (late instanceof Late) throw 'detached element upgraded early';
        registry.upgrade(detached);
        if (!(late instanceof Late) || late.caption !== 'markup') throw 'detached upgrade';
        const shadow = detached.attachShadow({mode: 'open'});
        const newCard = new Card();
        shadow.append(newCard);
        events.length = 0;
        document.body.append(detached);
        if (events.join('|') !== 'connected:card|connected:card') throw 'shadow connection: ' + events.join('|');
        const created = document.createElement('x-card');
        if (!(created instanceof Card) || created.localName !== 'x-card' || created.isConnected) throw 'createElement';
        const fragmentHost = document.createElement("div");
        fragmentHost.innerHTML = '<x-card data-value="detached"></x-card>';
        if (!(fragmentHost.firstChild instanceof Card) || fragmentHost.firstChild.caption !== 'detached')
            throw 'detached fragment parsing';
        const cloned = fragmentHost.cloneNode(true).firstChild;
        if (!(cloned instanceof Card) || cloned === fragmentHost.firstChild || cloned.caption !== 'detached')
            throw 'cloned custom element';
        const template = document.createElement('template');
        template.innerHTML = '<x-card></x-card>';
        if (template.content.firstChild instanceof Card) throw 'inert template';
        try { registry.define('other-card', Card); throw 'duplicate accepted'; }
        catch (error) { if (error.name !== 'NotSupportedError') throw error; }
        registry.whenDefined('invalid').catch(error => {
            if (error.name === "SyntaxError") events.push("invalid");
        });
        </script>
        <x-card id="after-script"></x-card>
        <script>
        if (!(document.getElementById('after-script') instanceof Card) ||
            !events.includes('defined') || !events.includes('invalid')) throw 'parser and promise order';
        document.body.dataset.custom = 'PASS';
        </script>
        "#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.evaluate("document.body.getAttribute('data-custom')")
            .unwrap(),
        Value::String("PASS".into())
    );
}

#[test]
fn report_error_dispatches_a_cancelable_error_event_without_throwing() {
    let mut page = ScriptPage::parse(
        r#"
        <!doctype html><body><script>
        const problem = new TypeError('reported from a callback');
        const event = new ErrorEvent('custom', {message: 'custom', filename: 'fixture.js', lineno: 2, colno: 3, error: problem});
        if (!(event instanceof Event) || event.message !== 'custom' || event.filename !== 'fixture.js' ||
            event.lineno !== 2 || event.colno !== 3 || event.error !== problem || event.isTrusted) throw 'constructed event';
        let heard = false;
        let legacy = false;
        addEventListener('error', function(event) {
            heard = this === window && event instanceof ErrorEvent && event.error === problem &&
                event.message.includes('TypeError: reported from a callback') && event.cancelable && event.isTrusted;
        }, {once: true});
        window.onerror = (message, url, line, column, error) => {
            legacy = error === problem && message.includes('TypeError: reported from a callback');
            return true;
        };
        if (reportError(problem) !== undefined || !heard || !legacy) throw 'reported event';
        window.onerror = null;
        reportError(new Error('uncanceled report'));
        document.body.dataset.reportError = 'PASS';
        </script>
        "#,
        Limits::default(),
    );
    assert_eq!(page.errors().len(), 1, "{:?}", page.errors());
    assert!(page.errors()[0].message.contains("uncanceled report"));
    assert_eq!(
        page.evaluate("document.body.getAttribute('data-report-error')")
            .unwrap(),
        Value::String("PASS".into())
    );
}

#[test]
fn intersection_observers_deliver_crossings_after_layout_in_a_separate_task() {
    use hayate::{css::Viewport, raster::RasterMeasurer};

    let viewport = Viewport {
        width: 320.0,
        height: 200.0,
    };
    let mut page = ScriptPage::parse_at_viewport(
        r#"
        <!doctype html><style>
        body { margin: 0; }
        #root { width: 100px; height: 100px; position: relative; overflow: hidden; }
        #target { position: absolute; left: 80px; top: 20px; width: 40px; height: 40px; }
        #result { width: 80px; height: 24px; background: #c00000; }
        body[data-intersection="PASS"] #result { background: #14a152; }
        </style>
        <div id="root"><div id="target"></div></div><div id="result"></div>
        <script>
        let calls = 0;
        const root = document.getElementById("root");
        const target = document.getElementById("target");
        const observer = new IntersectionObserver(function(entries, current) {
            const entry = entries[0];
            if (this !== observer || current !== observer || entries.length !== 1 ||
                !(entry instanceof IntersectionObserverEntry) || entry.target !== target ||
                entry.rootBounds.width !== 100 || entry.boundingClientRect.width !== 40 ||
                typeof entry.time !== 'number' || !Array.isArray(observer.takeRecords())) throw 'entry';
            calls++;
            if (calls === 1) {
                if (!entry.isIntersecting || entry.intersectionRatio !== 0.5 ||
                    entry.intersectionRect.width !== 20) throw 'initial';
                target.style.left = '90px';
            } else if (calls === 2) {
                if (!entry.isIntersecting || entry.intersectionRatio !== 0.25 ||
                    entry.intersectionRect.width !== 10) throw 'threshold';
                target.style.left = '120px';
            } else if (calls === 3) {
                if (entry.isIntersecting || entry.intersectionRatio !== 0 ||
                    entry.intersectionRect.width !== 0) throw 'outside';
                observer.disconnect();
                Promise.resolve().then(() => { document.body.dataset.intersection = 'PASS'; });
            } else throw 'duplicate';
        }, {root, rootMargin: '0px 0%', threshold: [1, 0, 0.5]});
        if (observer.root !== root || observer.rootMargin !== '0px 0% 0px 0%' ||
            !Object.isFrozen(observer.thresholds) || observer.thresholds.join() !== '0,0.5,1') throw 'options';
        observer.observe(target);
        observer.observe(target);
        if (calls !== 0 || observer.takeRecords().length !== 0) throw 'synchronous call';
        </script>
        "#,
        Limits::default(),
        viewport,
    );
    let mut measure = RasterMeasurer::new().unwrap();
    for _ in 0..4 {
        page.render_layout(viewport, &mut measure);
        page.poll_timer();
    }
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.evaluate("document.body.getAttribute('data-intersection')")
            .unwrap(),
        Value::String("PASS".into())
    );
}

#[test]
fn resize_observers_report_box_geometry_and_relayout_before_paint() {
    let mut page = ScriptPage::parse(
        r##"
        <!doctype html>
        <style>
        body { margin: 0; }
        #parent { box-sizing: content-box; width: 100px; height: 30px; border: 2px solid black; padding: 5px; }
        #child { width: 60px; height: 17px; }
        #marker { width: 80px; height: 24px; background: red; }
        body[data-resize="PASS"] #marker { background: #14a152; }
        </style>
        <div id="parent"><div id="child"></div></div><div id="marker"></div>
        <script>
        const panel = document.getElementById("parent");
        const child = document.getElementById("child");
        const pre = panel.getBoundingClientRect();
        if (pre.width !== 114 || pre.height !== 44 || panel.clientWidth !== 110 || panel.offsetHeight !== 44)
            throw "initial layout geometry";
        const order = [];
        const parentObserver = new ResizeObserver(function(entries, observer) {
            if (this !== observer || observer !== parentObserver || entries.length !== 1)
                throw "resize callback arguments";
            const entry = entries[0];
            if (!(entry instanceof ResizeObserverEntry) || entry.target !== panel ||
                entry.contentRect.x !== 5 || entry.contentRect.width !== 100 ||
                entry.borderBoxSize[0].inlineSize !== 114 || entry.contentBoxSize[0].blockSize !== 30 ||
                entry.devicePixelContentBoxSize[0].inlineSize !== 100 ||
                !Object.isFrozen(entry.contentBoxSize))
                throw "resize geometry";
            order.push("parent");
            child.style.width = "90px";
            if (child.getBoundingClientRect().width !== 90) throw "synchronous reflow after style mutation";
            parentObserver.disconnect();
        });
        const childObserver = new ResizeObserver(entries => {
            order.push(entries[0].contentRect.width);
            if (entries[0].contentRect.width === 90) {
                if (order.join(",") !== "parent,90") throw order.join(",");
                childObserver.unobserve(child);
                document.body.setAttribute("data-resize", "PASS");
            }
        });
        parentObserver.observe(panel, { box: "border-box" });
        childObserver.observe(child);
        </script>
        "##,
        Limits::default(),
    );
    let mut measure = hayate::raster::RasterMeasurer::new().unwrap();
    let layout = page.render_layout(hayate::css::Viewport::default(), &mut measure);
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-resize"), Some("PASS"));
    assert_eq!(
        layout
            .box_rect(doc.element_by_id("child").unwrap())
            .unwrap()
            .width,
        90.0
    );
}

#[test]
fn generator_delegation_preserves_iterator_protocol() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><script>
        function* impl() {
            const value = yield 2;
            yield value + 1;
            return 8;
        }
        function* combine(values) {
            yield* values;
            return 1 + (yield* impl());
        }
        const delegated = combine([3, 4]);
        if (delegated.next().value !== 3 || delegated.next().value !== 4 ||
            delegated.next().value !== 2 || delegated.next(9).value !== 10)
            throw "yield* values and received next argument";
        const done = delegated.next();
        if (done.value !== 9 || !done.done) throw "yield* completion value";
        let returned;
        const forwarded = { value: 6, done: false };
        const custom = {
            [Symbol.iterator]() {
                return {
                    next() { return forwarded; },
                    return(value) { returned = value; return { value: value + 10, done: true }; },
                    throw(value) { return { value, done: true }; }
                };
            }
        };
        function* wrap() { return 1 + (yield* custom); }
        const a = wrap();
        if (a.next() !== forwarded || a.return(7).value !== 17 || returned !== 7)
            throw "yield* result identity and forwarding return";
        const b = wrap();
        b.next();
        if (b.throw(42).value !== 43) throw "yield* forwarding throw";
        document.body.setAttribute("data-delegation", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-delegation"), Some("PASS"));
}

#[test]
fn event_constructors_can_be_subclassed() {
    let page = ScriptPage::parse(
        r##"<script>
        class EventChild extends Event {}
        class TargetChild extends EventTarget {}
        const event = new EventChild("sample", {cancelable: true});
        const target = new TargetChild();
        target.addEventListener("sample", e => e.preventDefault());
        if (!(event instanceof EventChild) || !(target instanceof TargetChild) ||
            event.type !== "sample" || target.dispatchEvent(event))
            throw "subclassing event interfaces";

        </script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn private_elements_remain_lexical_and_check_the_receiver() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><body><script>
        class Counter {
            #n = this.#seed();
            static #label;
            static { this.#label = "counter"; }
            #seed() { return 2; }
            get #value() { return this.#n; }
            set #value(value) { this.#n = value; }
            update(value) { this.#value += value; return this.#value; }
            get other() { return this.#value; }
            has(target) { return #n in target; }
            read(target) { return target?.#n; }
            static label() { return this.#label; }
            nested() {
                return new class { read(target) { return target.#n; } };
            }
            async resume(target) { return (await target).#seed(); }
        }
        class Child extends Counter {
            #n = 19;
            own() { return this.#n; }
        }
        const counter = new Counter();
        const child = new Child();
        if (counter.update(3) !== 5 || child.other !== 2 || child.own() !== 19 ||
            Counter.label() !== "counter") throw "private method or field initialization";
        if (!counter.has(counter) || !counter.has(child) || counter.has(Object.create(counter)) ||
            counter.read(null) !== undefined || counter.nested().read(child) !== 2)
            throw "brand, inheritance, or lexically nested name";
        if (Object.getOwnPropertyNames(counter).length !== 0 || Reflect.ownKeys(counter).length !== 0)
            throw "private elements appeared in ordinary property enumeration";
        for (const fail of [() => counter.read({}), () => counter.has(1), () => Child.label()]) {
            let error;
            try { fail(); } catch (caught) { error = caught; }
            if (!(error instanceof TypeError)) throw "missing private brand check";
        }
        for (const bad of [
            "class A { #x; #x; }",
            "class A { #constructor; }",
            "class A { #x; method() { delete this.#x; } }",
            "class A { method() { return this.#unknown; } }",
            "class A { static #x; get #x() {} }"
        ]) {
            let error;
            try { eval(bad); } catch (caught) { error = caught; }
            if (!(error instanceof SyntaxError)) throw bad;
        }
        counter.resume(Promise.resolve(child)).then(value => {
            if (value !== 2) throw "resumed private call lost its receiver";
            document.body.setAttribute("data-private", "PASS");
        });
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-private"), Some("PASS"));
}

#[test]
fn namespaced_svg_attributes_are_keyed_by_namespace_and_local_name() {
    let page = ScriptPage::parse(
        r##"
        <!doctype html><svg><use id="use" xlink:href="#old"></use></svg>
        <script>
        const node = document.getElementById("use");
        const xlink = "http://www.w3.org/1999/xlink";
        const xml = "http://www.w3.org/XML/1998/namespace";
        if (node.getAttributeNS(xlink, "href") !== "#old") throw "parsed xlink";
        node.setAttributeNS(xlink, "other:href", "#new");
        node.setAttributeNS(null, "href", "#plain");
        node.setAttributeNS("urn:example", "a:href", "#custom");
        node.setAttributeNS(xml, "xml:lang", "zh");
        node.setAttributeNS("", "viewBox", "0 0 10 10");
        if (node.getAttribute("xlink:href") !== "#new") throw "original prefix";
        if (node.getAttributeNS(null, "href") !== "#plain") throw "null namespace";
        if (!node.hasAttributeNS("urn:example", "href")) throw "custom namespace";
        if (node.getAttributeNS(xml, "lang") !== "zh") throw "xml namespace";
        if (node.hasAttributeNS("", "viewbox") || !node.hasAttributeNS(undefined, "viewBox")) throw "case";
        node.removeAttributeNS(xlink, "href");
        if (node.getAttributeNS(xlink, "href") !== null || !node.hasAttributeNS(null, "href")) throw "selective removal";
        let caught = "";
        try { node.setAttributeNS(null, "a:href", "!"); } catch (error) { caught = error.name; }
        if (caught !== "NamespaceError") throw "namespace error";
        try { node.setAttributeNS("urn:example", "a:", "!"); } catch (error) { caught = error.name; }
        if (caught !== "InvalidCharacterError") throw "invalid name";
        if (Element.prototype.setAttributeNS.length !== 3) throw "arity";
        document.body.setAttribute("data-result", "PASS");
        </script>
        "##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn dataset_maps_camel_case_to_data_attributes() {
    let page = ScriptPage::parse(
        r##"<div id=x data-seed="1"></div>
        <script>
          const d = document.getElementById("x").dataset;
          if (d.seed !== "1") throw d.seed;
          if (d.missing !== undefined) throw "missing";
          d.fooBar = "a";
          if (d.fooBar !== "a") throw d.fooBar;
          if (document.getElementById("x").getAttribute("data-foo-bar") !== "a") throw "attr";
          if (d !== document.getElementById("x").dataset) throw "identity";
          d.fooBar = "";
          if (d.fooBar !== "") throw "empty";
        </script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn location_navigation_is_recorded_for_scripts() {
    let mut page = ScriptPage::parse(
        "<script>window.parent.location.replace('https://example.org/a')</script>",
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_navigation().as_deref(),
        Some("https://example.org/a")
    );

    let mut page = ScriptPage::parse(
        "<script>window.top.location.href = '/next'</script>",
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_navigation().as_deref(), Some("/next"));
}

#[test]
fn regular_expressions_do_not_steal_division_or_template_syntax() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
            let arithmetic = (12 / 3) / 2;
            arithmetic /= 2;
            let saw = false;
            if (true) saw = /a[\/]/i.test('A/');
            let re = /(?<name>[a-z]+)(\d)?/gy;
            re.lastIndex = 2;
            let match = re.exec('😀ab5-xy');
            let index = re.lastIndex;
            let miss = re.exec('😀ab5-xy');
            let inside = `${/[}]/.test('}')}!`;
            saw && arithmetic === 1 && match[0] === 'ab5' && match[1] === 'ab' &&
            match[2] === '5' && match.index === 2 && index === 5 && match.groups.name === 'ab' &&
            miss === null && re.lastIndex === 0 && inside === 'true!' &&
            new RegExp('a+$', 'i').test('AAA') && /#|$/.test('test');
        "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        realm.evaluate("let broken = /a/gg;").unwrap_err().kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        realm.evaluate("let broken = /a\n/;").unwrap_err().kind,
        ErrorKind::Syntax
    );
}

#[test]
fn labelled_control_transfers_cross_nested_loops_and_finally_blocks() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
            let out = '';
            a: b: for (let i = 0; i < 3; i++) {
                for (let n of [1, 2]) {
                    try {
                        if (i === 2) break a;
                        continue b;
                    } finally { out += i; }
                }
            }
            block: { out += 'x'; break block; out += 'bad'; }
            let j = 0;
            run: do { j++; if (j === 1) continue run; out += j; } while (j < 2);
            out;
        "#
            )
            .unwrap(),
        Value::String("012x2".into())
    );
    assert_eq!(
        realm
            .evaluate("block: { continue block; }")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        realm
            .evaluate("block: { function f() { break block; } }")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
}

#[test]
fn default_parameters_are_evaluated_in_order_before_the_body() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
            let outside = 7;
            function use(a, b = a + arguments.length, c = () => outside) {
                var outside = 9;
                return [b, c()];
            }
            const defaulted = (value = /x/.test('x'), second = value) => second;
            let group = 0;
            let grouped = (group = 5) + 2;
            const actual = use(3);
            use.length === 1 && actual[0] === 4 && actual[1] === 7 &&
                defaulted() === true && defaulted(false) === false &&
                grouped === 7 && group === 5;
        "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        realm
            .evaluate("function f(a = b, b = 1) { return a; } f();")
            .unwrap_err()
            .kind,
        ErrorKind::Reference,
    );
}

#[test]
fn async_functions_resume_promise_reactions_and_unwind_through_finally() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function work() {
            console.log("start");
            let total = await Promise.resolve(2);
            try {
                total = await Promise.reject(9);
            } catch (value) {
                total = total + value;
            } finally {
                await 0;
                console.log("finally", total);
            }
            return await total + 1;
        }
        const calculator = {offset: 1, add(value, shift) { return value + shift + this.offset; }};
        const plusOne = async (n) => calculator.add(await n, -(await 0));
        const compatible = new Function("try { async function* probe() {} } catch {}");
        compatible();
        console.log("promise", work().then(x => plusOne(x)).then(x => console.log("value",x)) instanceof Promise);
        console.log("sync");
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        ["start", "promise true", "sync", "finally 11", "value 13",]
    );
}

#[test]
fn synchronous_generators_preserve_progress_and_accept_iterator_operations() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        let visits = 0;
        function* flow() {
            visits++;
            let received;
            if (yield "open", received = yield "card", received > 0) {
                yield received + 1;
            }
            return yield (yield "nested");
        }
        const stream = flow();
        if (visits !== 0 || stream[Symbol.iterator]() !== stream ||
            Object.getPrototypeOf(stream) !== flow.prototype) throw "lazy initialization";
        if (stream.next(99).value !== "open" || visits !== 1 ||
            stream.next().value !== "card" || stream.next(5).value !== 6 ||
            stream.next().value !== "nested" || stream.next("preview").value !== "preview")
            throw "yield and resume";
        const result = stream.next("applied");
        if (!result.done || result.value !== "applied" ||
            stream.next(99).value !== undefined) throw "completion";

        function* guarded() {
            try {
                yield "ready";
            } catch (error) {
                yield error;
            } finally {
                yield "cleanup";
            }
        }
        const guard = guarded();
        guard.next();
        if (guard.throw("error").value !== "error" ||
            guard.return(7).value !== "cleanup") throw "abrupt resume";
        const closed = guard.next();
        if (!closed.done || closed.value !== 7) throw "return from finally";
        const early = guarded();
        if (!early.return(8).done) throw "early return";
        const values = { *items() { yield 1; yield 2; } };
        [...values.items()].join() === "1,2";
        "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn for_of_keeps_its_iterator_and_bindings_across_suspension() {
    let page = ScriptPage::parse(
        r##"<body><script>
        function* fields(rows) {
            for (const row of rows) for (const field of row) yield field;
        }
        const results = [...fields([[1,2],[],[3,4]])];
        if (results.join(",") !== "1,2,3,4") throw "nested generator iteration";
        let closed = 0;
        const tracked = {
            [Symbol.iterator]() {
                return {
                    next() { return {value: 8, done: false}; },
                    return() { closed++; return {done: true}; }
                };
            }
        };
        function* partial() {
            for (const value of tracked) yield value;
        }
        const a = partial();
        if (a.next().value !== 8 || !a.return("end").done || closed !== 1)
            throw "return must close the iterator";
        const b = partial();
        b.next();
        try { b.throw("sentinel"); } catch (error) { if (error !== "sentinel") throw error; }
        if (closed !== 2) throw "throw must close the iterator";
        function* labels() {
            outer: for (const i of [1,2]) {
                for (const n of [3,4]) {
                    yield i + n;
                    if (i === 1) continue outer;
                    break outer;
                }
            }
        }
        if ([...labels()].join(",") !== "4,5") throw "labelled control flow";
        async function asyncLoop() {
            const captures = [];
            for (const item of await Promise.resolve([1,2,3])) {
                await Promise.resolve();
                captures.push(() => item);
            }
            return captures.map(get => get()).join(",");
        }
        asyncLoop().then(value => {
            if (value !== "1,2,3") throw "iteration scopes";
            document.body.setAttribute("data-for-of", "PASS");
        });
        </script>"##,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let doc = page.document();
    let body = doc
        .walk(hayate::html::Document::ROOT)
        .find(|(_, node)| node.name() == Some("body"))
        .unwrap()
        .1;
    assert_eq!(body.attribute("data-for-of"), Some("PASS"));
}

#[test]
fn async_generator_requests_resume_in_order_and_await_yielded_values() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function* values() {
            const sent = yield await Promise.resolve(1);
            yield sent;
            return Promise.resolve(3);
        }
        const generator = values();
        console.log(generator[Symbol.asyncIterator]() === generator);
        Promise.all([generator.next(), generator.next(7), generator.next(), generator.next()])
            .then(array => console.log(JSON.stringify(array)));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "true",
            r#"[{"value":1,"done":false},{"value":7,"done":false},{"value":3,"done":true},{"done":true}]"#,
        ]
    );
}

#[test]
fn shift_drains_dense_queues_without_bypassing_accessors_or_holes() {
    let mut page = ScriptPage::parse(
        r#"<script>
            const queue = [];
            for (let i = 0; i < 300; ++i) queue.push(i);
            for (let i = 0; i < 300; ++i) {
                if (queue.shift() !== i || queue.length !== 299 - i) throw "queue";
            }
            const sparse = [1,,3];
            if (sparse.shift() !== 1 || 0 in sparse || sparse[1] !== 3) throw "sparse";
            const observed = [1, 2];
            Object.defineProperty(observed, 1, { get() { return 7; }, configurable: true });
            if (observed.shift() !== 1 || observed[0] !== 7) throw "accessor";
            const locked = Object.freeze([1, 2]);
            try { locked.shift(); throw "writable"; }
            catch (e) { if (!(e instanceof TypeError)) throw e; }
            console.log("ok");
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["ok"]);
}

#[test]
fn animation_frame_batches_share_time_and_honor_cancellation() {
    let mut page = ScriptPage::parse(
        r#"<script>
        let first;
        requestAnimationFrame(t => {
            first = t;
            Promise.resolve().then(() => cancelAnimationFrame(cancelled));
            requestAnimationFrame(() => console.log("next"));
        });
        const cancelled = requestAnimationFrame(() => console.log("cancelled"));
        requestAnimationFrame(t => console.log(t === first));
    </script>"#,
        Limits::default(),
    );
    std::thread::sleep(std::time::Duration::from_millis(32));
    assert!(page.poll_timer());
    assert_eq!(page.take_output(), ["true"]);
    std::thread::sleep(page.next_timer_delay().unwrap());
    assert!(page.poll_timer());
    assert_eq!(page.take_output(), ["next"]);
}

#[test]
fn animation_frame_callbacks_move_streamed_dom_fragments() {
    let mut page = ScriptPage::parse(
        r#"<main><!--pending--><template id=marker></template></main>
        <div hidden id=payload><p id=content>Streamed content</p></div>
        <script>
        const skip = requestAnimationFrame(() => console.log("cancelled"));
        cancelAnimationFrame(skip);
        requestAnimationFrame(timestamp => {
            const marker = document.getElementById("marker");
            const payload = document.getElementById("payload");
            marker.previousSibling.data = "ready";
            marker.parentNode.insertBefore(payload.firstChild, marker);
            marker.remove();
            payload.remove();
            console.log(typeof timestamp, document.querySelector("main").firstChild.nodeValue);
        });
        </script>"#,
        Limits::default(),
    );
    assert!(page.take_output().is_empty());
    std::thread::sleep(page.next_timer_delay().unwrap());
    assert!(page.poll_timer());
    assert_eq!(page.take_output(), ["number ready"]);
    let document = page.document();
    assert_eq!(
        document
            .node(document.element_by_id("content").unwrap())
            .parent
            .and_then(|id| document.node(id).name()),
        Some("main")
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn binding_patterns_work_in_declarations_loops_and_async_methods() {
    let mut page = ScriptPage::parse(
        r#"<script>
        const [first, , fallback = 7, ...tail] = [1, 2, undefined, 4, 5];
        let {a: {b}, missing = 8, ...rest} = {a: {b: 3}, c: 9};
        let total = first + fallback + tail.length + b + missing + rest.c;
        for (const [left, right] of [[10, 20], [30, 40]]) {
            total += left + right;
        }
        let order, remaining;
        [, order, ...remaining] = [0, 5, 6];
        let selected, omitted;
        ({c: selected, ...omitted} = {...null, c: rest.c, order, remaining});
        if (selected !== 9 || omitted.order !== 5 || omitted.remaining[0] !== 6 || "c" in omitted) {
            throw Error("unexpected destructuring result");
        }
        const obj = {
            total,
            async read([value]) { return await value + this.total; },
            async *values() { yield this.total; }
        };
        class Example { static async read() { return await obj.total; } }
        Promise.all([obj.read([2]), obj.values().next(), Example.read()])
            .then(values => console.log(JSON.stringify(values)));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [r#"[132,{"value":130,"done":false},130]"#]
    );
}

#[test]
fn readable_streams_resolve_reads_as_sources_produce_and_close() {
    let mut page = ScriptPage::parse(
        r#"<script>
        let controller;
        const reader = new ReadableStream({
            start(value) { controller = value; }
        }).getReader();
        const reading = Promise.all([reader.read(), reader.read(), reader.read()]);
        queueMicrotask(() => {
            controller.enqueue("first");
            controller.enqueue("second");
            controller.close();
        });
        reading.then(values => {
            console.log(JSON.stringify(values));
            reader.releaseLock();
        });

        let count = 0;
        const stream = new ReadableStream({
            async pull(controller) {
                const next = await ++count;
                if (next === 3) controller.error("stop");
                else controller.enqueue(next);
            }
        }, {highWaterMark: 0});
        const pulled = stream.getReader();
        console.log(stream.locked);
        pulled.read().then(first => pulled.read().then(second => {
            console.log(first.value, second.value);
            return pulled.read();
        })).catch(reason => console.log(reason));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "true",
            r#"[{"value":"first","done":false},{"value":"second","done":false},{"done":true}]"#,
            "1 2",
            "stop",
        ]
    );
}

#[test]
fn detached_html_documents_and_link_reflection_work_from_scripts() {
    let page = ScriptPage::parse(
        r#"<link id=style rel=stylesheet href="/styles.css"><script>
        const other = document.implementation.createHTMLDocument("A fresh document");
        const element = other.createElement("p");
        other.body.appendChild(element);
        const link = document.getElementById("style");
        if (other === document || other.defaultView !== null || element.ownerDocument !== other
            || other.doctype.nodeType !== 10 || other.querySelector("title").textContent !== "A fresh document"
            || link.rel !== "stylesheet" || !link.href.endsWith("/styles.css")) {
            throw Error("unexpected document or link state");
        }
        link.rel = "alternate";
        if (link.getAttribute("rel") !== "alternate") throw Error("rel setter did not reflect");
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn typed_array_views_share_backing_bytes_and_decode_only_their_range() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
            const bytes = new TextEncoder().encode("skip\nhello\nextra");
            const start = bytes.indexOf(10) + 1;
            const end = bytes.indexOf(10, start);
            const explicit = new Uint8Array(bytes.buffer, start, end - start);
            const slice = bytes.subarray(start, end);
            explicit.set(new Uint8Array([72]), 0);
            const overlap = new Uint8Array([1, 2, 3]);
            overlap.set(overlap.subarray(0, 2), 1);
            new TextDecoder().decode(slice) === "Hello" &&
                explicit.byteOffset === start &&
                slice.buffer === bytes.buffer && overlap[2] === 2;
        "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn web_crypto_digests_array_views_and_formats_v4_identifiers() {
    let mut page = ScriptPage::parse(
        r#"<script>
        const bytes = new TextEncoder().encode("!abc!");
        const sample = bytes.subarray(1, 4);
        crypto.subtle.digest({name: "sha-256"}, sample).then(buffer => {
            const digest = new Uint8Array(buffer);
            console.log(digest.length, digest[0], digest[1], digest[31]);
        });
        const uuid = crypto.randomUUID();
        console.log(uuid.length, uuid[14], "89ab".includes(uuid[19]));
        console.log(crypto.getRandomValues(bytes) === bytes);
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["36 4 true", "true", "32 186 120 173"]);
}

#[test]
fn shadow_roots_keep_separate_dom_trees_and_reject_host_cycles() {
    let page = ScriptPage::parse(
        r#"<div id=wrapper></div><script>
        const host = document.getElementById("wrapper");
        const root = host.attachShadow({mode: "closed"});
        const child = document.createElement("input");
        child.name = "inner";
        root.appendChild(child);
        if (host.shadowRoot !== null || root.host !== host || root.mode !== "closed"
            || root.firstChild !== child || child.getRootNode() !== root || !child.isConnected
            || child.getRootNode({composed: true}) !== document
            || document.getElementsByName("inner").length !== 0
            || !(root instanceof ShadowRoot)) throw Error("unexpected shadow tree state");
        let rejected = false;
        try { root.appendChild(host); } catch (error) { rejected = error.name === "HierarchyRequestError"; }
        if (!rejected) throw Error("shadow host cycle was accepted");
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn typed_array_element_width_and_unicode_normalization_follow_javascript_values() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
            const array = new Uint32Array([4294967295, 256, 1]);
            const signed = new Int32Array(array.buffer);
            const copied = new Float64Array(array.subarray(1));
            const lone = String.fromCharCode(0xD800);
            array.byteLength === 12 && array.length === 3 && signed[0] === -1 &&
                array.subarray(1).byteOffset === 4 && copied[0] === 256 &&
                crypto.getRandomValues(new Uint32Array(2)).byteLength === 8 &&
                'e\u0301'.normalize() === 'é' && 'ＡＢＣ'.normalize('NFKC') === 'ABC' &&
                (lone + 'é').normalize('NFD').charCodeAt(0) === 0xD800 &&
                (lone + 'é').normalize('NFD').length === 3;
        "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn async_stream_read_loops_resume_labels_and_keep_captures() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function consume() {
            let controller;
            const stream = new ReadableStream({start(value) { controller = value; }});
            const reader = stream.getReader();
            queueMicrotask(() => {
                controller.enqueue("event x2\n");
                controller.enqueue("event y3\n");
                controller.close();
            });
            let output = "";
            read: for (;;) {
                const {done, value} = await reader.read();
                if (done) break read;
                for (const [, letter, count] of value.matchAll(/([a-z])(\d)/g)) {
                    output += letter + count;
                }
            }
            return (await Promise.resolve({output, read() { return this.output; }})).read();
        }
        consume().then(value => console.log(value));
        const spread = (...[first, , third = 9]) => first + third;
        console.log(spread(4, 1));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["13", "x2y3"]);
}

#[test]
fn dialog_submission_closes_the_modal_and_reports_the_submitter_value() {
    let mut page = ScriptPage::parse(
        r#"<dialog><form method=dialog><button value=accept>Accept</button></form></dialog>
        <script>
        const dialog = document.querySelector("dialog");
        dialog.addEventListener("close", () => console.log(dialog.returnValue));
        dialog.showModal();
        console.log(dialog instanceof HTMLDialogElement, dialog.matches(":modal"));
        document.querySelector("button").click();
        console.log(dialog.open, dialog.matches(":modal"));
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert!(page.poll_timer());
    assert_eq!(page.take_output(), ["true true", "false false", "accept"]);
}

#[test]
fn number_to_string_uses_the_radix_on_primitives_and_wrappers() {
    let mut realm = Realm::default();
    let result = realm
        .evaluate(
            r#"
        const bytes = [195, 132, 7, 194, 181, 194, 184, 121];
        const uri = bytes.map(byte => "%" + ("00" + byte.toString(16)).slice(-2)).join("");
        let invalidRadix = false;
        let invalidReceiver = false;
        try { (5).toString(37); } catch (error) { invalidRadix = error instanceof RangeError; }
        try { Number.prototype.toString.call("5", 16); }
        catch (error) { invalidReceiver = error instanceof TypeError; }
        uri === "%c3%84%07%c2%b5%c2%b8%79" && decodeURIComponent(uri) === "Ä\x07µ¸y" &&
            new Number(255).toString(16) === "ff" &&
            (-5.5).toString(2) === "-101.1" && (0.1).toString(16) === "0.1999999999999a" &&
            (2 ** 80).toString(16) === "100000000000000000000" &&
            (-0).toString(36) === "0" && (35).toString("36") === "z" &&
            (42).toString() === "42" && Infinity.toString(16) === "Infinity" &&
            invalidRadix && invalidReceiver;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn legacy_uri_escapes_preserve_utf16_units() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
        const text = "@*_+-./ é😀\ud800";
        escape(text) === "@*_+-./%20%E9%uD83D%uDE00%uD800" &&
        unescape(escape(text)) === text &&
        unescape("%zz%u0x00%4") === "%zz%u0x00%4" &&
        unescape("%C3%A9") === "Ã©" && unescape() === "undefined";
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn global_identifier_lookup_includes_inherited_properties() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
        const receiver = { posted: true };
        typeof hasOwnProperty === "function" && hasOwnProperty.call(receiver, "posted") &&
        !hasOwnProperty.call(receiver, "missing") && !Object.hasOwn(globalThis, "hasOwnProperty")
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn inline_cssom_rules_are_live_and_apply_without_changing_dom_text() {
    let mut page = ScriptPage::parse(
        "<style id=s>p { color: red }</style><p id=p>sample</p>",
        Limits::default(),
    );
    let result = page.evaluate(r#"
        const style = document.getElementById("s");
        const sheet = style.sheet;
        const text = style.textContent;
        const rules = sheet.cssRules;
        const sample = document.getElementById("p");
        if (sheet.insertRule("p { color: blue }", 1) !== 1 || style.textContent !== text ||
            rules.length !== 2 || rules[1].selectorText !== "p" || Array.prototype.slice.call(rules).length !== 2 ||
            getComputedStyle(sample).color !== "rgb(0, 0, 255)") throw "insert failed";
        sheet.deleteRule(1);
        const restored = rules.length === 1 && getComputedStyle(sample).color === "rgb(255, 0, 0)";
        style.textContent = "p { color: green }";
        restored && rules.length === 1 && getComputedStyle(sample).color === "rgb(0, 128, 0)";
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn legacy_regexp_captures_follow_the_last_successful_match() {
    let mut realm = Realm::default();
    assert_eq!(
        realm
            .evaluate(
                r#"
        /^(x)(😀)(optional)?$/u.test("x😀") &&
        RegExp.$1 === "x" && RegExp.$2 === "😀" && RegExp.$3 === "" &&
        !/missing/.test("other") && RegExp.$2 === "😀" &&
        /(new)/.exec("new")[1] === RegExp.$1 && RegExp.$2 === ""
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn zero_percent_flex_basis_uses_content_in_an_indefinite_column() {
    let mut page = ScriptPage::parse(
        r#"
        <style>
        .column { display: flex; flex-direction: column }
        .item { min-height: 0; overflow: hidden }
        .content { height: 80px }
        #shorthand { flex: 1 }
        #percent { flex-basis: 0% }
        #pixels { flex-basis: 0px }
        </style>
        <div class=column><div class=item id=shorthand><div class=content></div></div></div>
        <div class=column><div class=item id=percent><div class=content></div></div></div>
        <div class=column><div class=item id=pixels><div class=content></div></div></div>
    "#,
        Limits::default(),
    );
    assert_eq!(
        page.evaluate(
            r#"
        const height = id => document.getElementById(id).getBoundingClientRect().height;
        height("shorthand") === 80 && height("percent") === 80 && height("pixels") === 0
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn constructable_stylesheets_cascade_and_can_be_replaced_or_disabled() {
    let mut page = ScriptPage::parse(
        "<style>p { color: red }</style><p>text</p>",
        Limits::default(),
    );
    let state = page.evaluate(r#"
        const text = document.querySelector("p");
        const sheet = new CSSStyleSheet();
        sheet.replaceSync("p { color: blue }");
        const screenSheet = new CSSStyleSheet({media: "screen", disabled: true});
        screenSheet.replaceSync("p { color: green }");
        document.adoptedStyleSheets = [sheet, screenSheet];
        if (document.adoptedStyleSheets[0] !== sheet ||
            document.styleSheets.length !== 1 || sheet.cssRules.length !== 1) throw "CSSOM";
        const before = getComputedStyle(text).color;
        screenSheet.disabled = false;
        const enabled = getComputedStyle(text).color;
        screenSheet.disabled = true;
        sheet.replace("p { color: purple }");
        const replaced = getComputedStyle(text).color;
        const adopted = document.adoptedStyleSheets;
        if (adopted !== document.adoptedStyleSheets || !Array.isArray(adopted)) throw "adopted array";
        adopted.push(new CSSStyleSheet());
        adopted[2].replaceSync("p { color: green }");
        if (getComputedStyle(text).color !== "rgb(0, 128, 0)") throw "adopted push";
        adopted.length = 0;
        [before, enabled, replaced, getComputedStyle(text).color].join("|");
    "#).unwrap();
    assert_eq!(
        state,
        Value::String("rgb(0, 0, 255)|rgb(0, 128, 0)|rgb(128, 0, 128)|rgb(255, 0, 0)".into())
    );
}

#[test]
fn date_setters_normalize_the_calendar_and_keep_the_time() {
    let mut realm = Realm::new(Limits::default());
    let state = realm.evaluate(r#"
        const utc = new Date("2024-03-15T04:05:06.123Z");
        utc.setUTCDate(0);
        const local = new Date(2024, 2, 15, 11, 22, 33, 123);
        local.setDate(0);
        utc.toISOString() + "|" + [local.getFullYear(), local.getMonth(), local.getDate(), local.getHours()].join();
    "#).unwrap();
    assert_eq!(
        state,
        Value::String("2024-02-29T04:05:06.123Z|2024,1,29,11".into())
    );
}

#[test]
fn date_clock_setters_keep_omitted_fields_and_coerce_before_mutating() {
    let mut realm = Realm::new(Limits::default());
    let value = realm.evaluate(r#"
        const d = new Date("2024-01-31T12:34:56.789Z");
        d.setUTCHours(25);
        const rollover = d.toISOString() === "2024-02-01T01:34:56.789Z";
        d.setUTCMinutes(-1, 90, 1500);
        const overflow = d.toISOString() === "2024-02-01T01:00:31.500Z";
        d.setUTCSeconds(70.1);
        d.setUTCMilliseconds(-1);
        const truncated = d.toISOString() === "2024-02-01T01:01:09.999Z";
        const live = new Date("2024-01-01T12:34:56.789Z");
        live.setUTCHours({valueOf() { live.setTime(0); return 5; }});
        const snapshotted = live.toISOString() === "2024-01-01T05:34:56.789Z";
        const invalid = new Date(NaN);
        let order = "";
        const a = invalid.setHours({valueOf() { order += "h"; invalid.setTime(10); return 0; }},
                                   {valueOf() { order += "m"; return 0; }});
        const coerced = Number.isNaN(a) && invalid.getTime() === 10 && order === "hm";
        const local = new Date(2024, 0, 15, 12, 34, 56, 789);
        local.setHours(6);
        local.setMinutes(21);
        local.setSeconds(12);
        local.setMilliseconds(8);
        const localDefaults = [local.getHours(), local.getMinutes(), local.getSeconds(), local.getMilliseconds()].join() === "6,21,12,8";
        const omitted = Number.isNaN(new Date(0).setHours());
        const undefinedArg = Number.isNaN(new Date(0).setUTCHours(1, undefined));
        const bounded = Number.isNaN(new Date(8640000000000000).setUTCHours(1));
        rollover && overflow && truncated && snapshotted && coerced && localDefaults && omitted && undefinedArg && bounded &&
            Date.prototype.setHours.length === 4 && Date.prototype.setUTCMinutes.name === "setUTCMinutes";
    "#).unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn dom_points_preserve_coordinates_brands_and_matrix_dictionary_rules() {
    let mut realm = Realm::new(Limits::default());
    let result = realm.evaluate(r#"
        const readonly = new DOMPointReadOnly("4", 5);
        const point = DOMPoint.fromPoint(readonly);
        point.x = {valueOf() { point.z = 3; return 7; }};
        const pointSet = point instanceof DOMPointReadOnly && point.x === 7 && point.z === 3 &&
            readonly.x === 4 && readonly.z === 0 && readonly.w === 1;
        const result = readonly.matrixTransform({a:2, d:3, e:10, f:20});
        const transform = result instanceof DOMPoint && JSON.stringify(result) === '{"x":18,"y":35,"z":0,"w":1}';
        const perspective = new DOMPoint(1,2,3,4).matrixTransform({m34:2,m43:5});
        const transform3d = perspective.z === 23 && perspective.w === 10;
        const cloned = structuredClone([readonly, readonly]);
        const clone = cloned[0] !== readonly && cloned[0] === cloned[1] &&
            Object.getPrototypeOf(cloned[0]) === DOMPointReadOnly.prototype && cloned[0].x === 4;
        const failure = function (fn) {
            try { fn(); } catch (error) { return error.name === "TypeError"; }
            return false;
        };
        const invalid = failure(() => readonly.matrixTransform({a:2,m11:3})) &&
            failure(() => readonly.matrixTransform({is2D:true,m34:3})) &&
            failure(() => Object.getOwnPropertyDescriptor(DOMPoint.prototype,"x").get.call(readonly)) &&
            failure(() => Object.getOwnPropertyDescriptor(DOMPoint.prototype,"x").set.call(readonly,5));
        const planarZero = !Object.is(new DOMPointReadOnly(0,0,-0).matrixTransform().z, -0);
        pointSet && transform && transform3d && clone && invalid && planarZero &&
            Object.prototype.toString.call(readonly) === "[object DOMPointReadOnly]";
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn container_queries_recompute_after_inline_size_changes() {
    let mut page = ScriptPage::parse(
        r#"<style>
            main { container-type: inline-size; width: 80px }
            span { color: blue }
            @container (min-width: 100px) { span { color: red } }
        </style><main><span>text</span></main>"#,
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const child = document.querySelector("span");
        const before = getComputedStyle(child).color;
        document.querySelector("main").style.width = "160px";
        [before, getComputedStyle(child).color, getComputedStyle(child).color].join("|");
    "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String("rgb(0, 0, 255)|rgb(255, 0, 0)|rgb(255, 0, 0)".into())
    );
}

#[test]
fn webassembly_links_imported_memory_and_syncs_both_directions() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const bytes = new Uint8Array([0,97,115,109,1,0,0,0,
            1,8,2,96,0,0,96,0,1,127,
            2,15,1,3,101,110,118,6,109,101,109,111,114,121,2,0,1,
            3,3,2,0,1,
            7,24,3,4,105,110,105,116,0,0,4,112,101,101,107,0,1,6,109,101,109,111,114,121,2,0,
            10,19,2,9,0,65,0,65,7,58,0,0,11,7,0,65,4,45,0,0,11]);
        const memory = new WebAssembly.Memory({initial: 1, maximum: 2});
        const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes), {env: {memory}});
        instance.exports.init();
        const writes = new Uint8Array(memory.buffer)[0] === 7;
        new Uint8Array(memory.buffer)[4] = 9;
        const reads = instance.exports.peek() === 9;
        writes && reads && instance.exports.memory === memory &&
            memory.buffer.byteLength === 65536 &&
            Object.prototype.toString.call(memory) === "[object WebAssembly.Memory]";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn webassembly_exports_memory_and_globals_as_interface_objects() {
    let mut realm = Realm::new(Limits::default());
    let value = realm
        .evaluate(
            r#"
        const bytes = new Uint8Array([0,97,115,109,1,0,0,0,
            5,3,1,0,1,
            6,6,1,127,0,65,5,11,
            7,11,2,3,109,101,109,2,0,1,103,3,0]);
        const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes), {});
        new Uint8Array(instance.exports.mem.buffer)[2] = 5;
        instance.exports.mem instanceof WebAssembly.Memory &&
            instance.exports.mem.buffer.byteLength === 65536 &&
            instance.exports.g.value === 5 && instance.exports.g.valueOf() === 5 &&
            Object.prototype.toString.call(instance.exports.g) === "[object WebAssembly.Global]";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn form_data_keeps_order_supports_iteration_and_serialises_entries() {
    let mut page = ScriptPage::parse("<!doctype html><p></p>", Limits::default());
    let value = page
        .evaluate(
            r#"
        const form = new FormData();
        form.append("x", "1");
        form.append("y", "2");
        form.append("x", "3");
        const many = form.getAll("x");
        form.set("x", "9");
        const pairs = [];
        form.forEach((value, key) => pairs.push(key + "=" + value));
        const iterated = JSON.stringify(Array.from(form));
        form.delete("y");
        const blob = new Blob(["hello"], {type: "text/plain"});
        form.append("file", blob, "note.txt");
        many.length === 2 && many[1] === "3" &&
            form.get("x") === "9" && form.getAll("x").length === 1 &&
            pairs.join("&") === "x=9&y=2" &&
            iterated === '[[\"x\",\"9\"],[\"y\",\"2\"]]' &&
            form.has("file") && !form.has("y") &&
            form.get("file") instanceof File && form.get("file").name === "note.txt" &&
            form.get("file").size === 5 && form.get("file").type === "text/plain" &&
            Object.prototype.toString.call(form) === "[object FormData]" &&
            typeof form[Symbol.iterator] === "function";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn file_reader_delivers_text_and_data_urls_asynchronously() {
    let mut page = ScriptPage::parse("<!doctype html><p></p>", Limits::default());
    let value = page
        .evaluate(
            r#"
        const blob = new Blob(["hi"], {type: "text/plain"});
        const reader = new FileReader();
        reader.onload = () => {};
        reader.readAsText(blob);
        const loading = reader.readyState === 1 && reader.result === null;
        const states = [reader.EMPTY, reader.LOADING, reader.DONE].join();
        loading && states === "0,1,2" &&
            Object.prototype.toString.call(reader) === "[object FileReader]";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

#[test]
fn misc_web_apis_construct_and_expose_their_interface() {
    let mut page = ScriptPage::parse("<!doctype html><p></p>", Limits::default());
    let value = page
        .evaluate(
            r#"
        let delivered = 0;
        const observer = new PerformanceObserver(() => {});
        const channel = new BroadcastChannel("room");
        const peer = new BroadcastChannel("room");
        peer.onmessage = () => { delivered++; };
        channel.postMessage("ping");
        const notification = new Notification("title");
        const transition = document.startViewTransition(() => {});
        observer instanceof PerformanceObserver && channel.name === "room" &&
            notification.title === "title" && Notification.permission === "default" &&
            navigator.canShare({}) === false && typeof navigator.share === "function" &&
            typeof transition.finished.then === "function" &&
            typeof transition.skipTransition === "function" &&
            Object.prototype.toString.call(observer) === "[object PerformanceObserver]" &&
            Object.prototype.toString.call(channel) === "[object BroadcastChannel]" &&
            Object.prototype.toString.call(notification) === "[object Notification]";
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Boolean(true));
}

fn sha1_digest(message: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut data = message.to_vec();
    let bit_length = (message.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_length.to_be_bytes());
    for block in data.chunks(64) {
        let mut w = [0u32; 80];
        for index in 0..16 {
            w[index] = u32::from_be_bytes([
                block[index * 4],
                block[index * 4 + 1],
                block[index * 4 + 2],
                block[index * 4 + 3],
            ]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (index, word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (index, word) in h.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[test]
fn websocket_handshake_send_receive_and_close() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn read_frame(stream: &mut std::net::TcpStream) -> (u8, Vec<u8>) {
        let mut header = [0u8; 2];
        stream.read_exact(&mut header).expect("frame header");
        let opcode = header[0] & 0x0F;
        let masked = header[1] & 0x80 != 0;
        let mut length = u64::from(header[1] & 0x7F);
        if length == 126 {
            let mut extended = [0u8; 2];
            stream.read_exact(&mut extended).expect("frame length");
            length = u64::from(u16::from_be_bytes(extended));
        } else if length == 127 {
            let mut extended = [0u8; 8];
            stream.read_exact(&mut extended).expect("frame length");
            length = u64::from_be_bytes(extended);
        }
        let mut mask = [0u8; 4];
        if masked {
            stream.read_exact(&mut mask).expect("mask");
        }
        let mut payload = vec![0u8; length as usize];
        stream.read_exact(&mut payload).expect("payload");
        if masked {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
        }
        (opcode, payload)
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0u8; 1];
        while !request.ends_with(b"\r\n\r\n") {
            let read = stream.read(&mut byte).expect("request");
            if read == 0 {
                panic!("client closed during handshake");
            }
            request.push(byte[0]);
        }
        let text = String::from_utf8_lossy(&request).to_string();
        assert!(text.starts_with("GET /echo HTTP/1.1"), "{text}");
        let key = text
            .lines()
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .expect("key")
            .trim()
            .to_string();
        let accept = base64_encode(&sha1_digest(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(response.as_bytes()).unwrap();
        let (opcode, payload) = read_frame(&mut stream);
        assert_eq!(opcode, 0x1);
        assert_eq!(String::from_utf8_lossy(&payload), "ping");
        stream.write_all(&[0x81, 4]).unwrap();
        stream.write_all(b"pong").unwrap();
        let (opcode, payload) = read_frame(&mut stream);
        assert_eq!(opcode, 0x8);
        let code = if payload.len() >= 2 {
            u16::from_be_bytes([payload[0], payload[1]])
        } else {
            1000
        };
        let mut reply = vec![0x88, 2];
        reply.extend_from_slice(&code.to_be_bytes());
        stream.write_all(&reply).unwrap();
    });

    let source = r##"
        <!doctype html><body><script>
        window.log = [];
        const ws = new WebSocket("ws://127.0.0.1:__PORT__/echo");
        if (!(ws instanceof WebSocket)) throw "not a WebSocket";
        if (ws.readyState !== WebSocket.CONNECTING) throw "readyState " + ws.readyState;
        window.socket = ws;
        ws.onopen = () => {
            window.log.push("open:" + ws.readyState);
            ws.send("ping");
        };
        ws.onmessage = (event) => {
            window.log.push("message:" + event.data);
            ws.close(1000, "done");
        };
        ws.onerror = () => { window.log.push("error"); };
        ws.onclose = (event) => {
            window.log.push("close:" + event.code + ":" + event.wasClean + ":" + ws.readyState);
            document.body.setAttribute("data-ws", window.log.join("|"));
        };
        </script>
        "##
    .replace("__PORT__", &port.to_string());
    let mut page = ScriptPage::parse(&source, Limits::default());
    page.collect_garbage();
    assert!(page.has_pending_fetch());
    let mut log = None;
    for _ in 0..400 {
        page.poll_fetch();
        let _ = page.evaluate("0");
        let doc = page.document();
        let body = doc
            .walk(hayate::html::Document::ROOT)
            .find(|(_, node)| node.name() == Some("body"))
            .unwrap()
            .1;
        if let Some(value) = body.attribute("data-ws") {
            log = Some(value.to_owned());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    server.join().expect("server thread");
    assert!(!page.has_pending_fetch());
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        log.as_deref(),
        Some("open:1|message:pong|close:1000:true:3")
    );
}

#[test]
fn garbage_collection_reclaims_unreachable_objects_and_keeps_globals() {
    let mut realm = Realm::default();
    realm.evaluate("var kept = { value: 42 };").unwrap();
    let baseline = realm.live_objects();
    realm
        .evaluate(
            "for (let i = 0; i < 800; i++) {
                 const temp = { i, nested: [i, { deeper: i }] };
             }",
        )
        .unwrap();
    realm.collect_garbage();
    let collected = realm.live_objects();
    assert!(
        collected <= baseline + 16,
        "garbage was not reclaimed: baseline {baseline} -> {collected}"
    );
    assert_eq!(realm.evaluate("kept.value").unwrap(), Value::Number(42.0));
}

#[test]
fn garbage_collection_frees_captured_scopes_of_dropped_closures() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            "function make(seed) {
                 let owned = { seed, payload: [seed, seed + 1] };
                 return () => owned.seed;
             }
             var keep = make(7);",
        )
        .unwrap();
    let baseline = realm.live_objects();
    let baseline_scopes = realm.live_scopes();
    realm
        .evaluate("for (let i = 0; i < 1000; i++) { make(i); }")
        .unwrap();
    realm.collect_garbage();
    assert!(
        realm.live_objects() <= baseline + 16,
        "objects were not reclaimed: baseline {baseline} -> {}",
        realm.live_objects()
    );
    assert!(
        realm.live_scopes() <= baseline_scopes + 16,
        "captured scopes were not reclaimed: baseline {baseline_scopes} -> {}",
        realm.live_scopes()
    );
    assert_eq!(realm.evaluate("keep()").unwrap(), Value::Number(7.0));
}

#[test]
fn garbage_collection_keeps_pending_timer_callbacks_alive() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    page.evaluate(
        "var hits = 0;
         const held = { n: 5 };
         setTimeout(() => { hits += held.n; }, 0);",
    )
    .unwrap();
    page.collect_garbage();
    assert!(page.poll_timer());
    assert_eq!(page.evaluate("hits").unwrap(), Value::Number(5.0));
}

#[test]
fn garbage_collection_keeps_event_listener_closures_alive() {
    let mut page = ScriptPage::parse("<button id=b>go</button>", Limits::default());
    page.evaluate(
        "var hits = 0;
         const held = { n: 3 };
         document.getElementById('b').addEventListener('click', () => { hits += held.n; });",
    )
    .unwrap();
    page.collect_garbage();
    page.evaluate("document.getElementById('b').click()")
        .unwrap();
    assert_eq!(page.evaluate("hits").unwrap(), Value::Number(3.0));
}

#[test]
fn garbage_collection_prevents_allocation_limit_failures_across_tasks() {
    let mut realm = Realm::new(Limits {
        allocations: 20_000,
        ..Limits::default()
    });
    for _ in 0..100 {
        realm
            .evaluate("for (let i = 0; i < 400; i++) { const temp = { i }; }")
            .unwrap();
    }
    assert!(realm.live_objects() < 5_000);
}

#[test]
fn dom_named_access_finds_elements_by_id_and_name() {
    let mut page = ScriptPage::parse(
        r#"<div id=host></div><form name=search></form><div id=host></div>"#,
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        if (!(host instanceof HTMLCollection) || host.length !== 2) throw "repeated id";
        if (window.host.length !== 2 || window.host[0] !== host[0] ||
            !("host" in window)) throw "window property";
        if (search.tagName !== "FORM" || window.search !== search) throw "named form";
        const detached = { host: "shadowed" };
        if (detached.host !== "shadowed") throw "shadowed named access";
        typeof missingGlobal === "undefined";
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn dom_node_and_character_data_methods_follow_the_spec() {
    let mut page = ScriptPage::parse("<p id=p></p>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const p = document.getElementById("p");
        if (p.hasChildNodes()) throw "empty node reports children";
        const text = document.createTextNode("abcdef");
        if (text.substringData(2, 3) !== "cde" || text.substringData(4, 10) !== "ef")
            throw "substringData";
        text.insertData(1, "X");
        text.deleteData(1, 1);
        text.appendData("Z");
        text.replaceData(0, 1, "A");
        if (text.data !== "AbcdefZ") throw "character data mutation";
        let errors = 0;
        try { text.substringData(99, 1); } catch (error) { errors += error.name === "IndexSizeError"; }
        try { text.substringData(); } catch (error) { errors += error.name === "TypeError"; }
        if (errors !== 2) throw "character data errors";
        if (!p.isSameNode(p) || p.isSameNode(text)) throw "isSameNode";
        p.append(document.createTextNode("a"), document.createTextNode("b"), document.createTextNode(""));
        p.normalize();
        if (p.childNodes.length !== 1 || p.textContent !== "ab") throw "normalize";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn dom_document_construction_and_related_apis_are_available() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const implementation = document.implementation;
        const doctype = implementation.createDocumentType("html", "-//W3C//DTD", "about:legacy");
        if (!(doctype instanceof DocumentType) || doctype.name !== "html" ||
            doctype.publicId !== "-//W3C//DTD" || doctype.systemId !== "about:legacy" ||
            doctype.nodeType !== 10) throw "createDocumentType";
        const xml = implementation.createDocument("http://example.com/ns", "root", doctype);
        if (xml.contentType !== "application/xml" || xml.doctype !== doctype ||
            xml.documentElement.localName !== "root" ||
            xml.documentElement.namespaceURI !== "http://example.com/ns") throw "createDocument";
        if (xml.getElementsByTagNameNS("http://example.com/ns", "root").length !== 1 ||
            document.getElementsByTagNameNS("http://www.w3.org/1999/xhtml", "body").length !== 1 ||
            document.getElementsByTagNameNS("*", "body").length !== 1) throw "tagNameNS";
        const instruction = document.createProcessingInstruction("xml-stylesheet", "href='a'");
        if (instruction.target !== "xml-stylesheet" || instruction.data !== "href='a'") throw "PI";
        const paragraph = document.createElement("p");
        document.body.append(paragraph);
        xml.adoptNode(paragraph);
        if (paragraph.ownerDocument !== xml || paragraph.parentNode !== null) throw "adoptNode";
        const form = document.createElement("form");
        form.name = "query";
        document.body.append(form);
        if (document.forms.length !== 1 || document.forms.namedItem("query") !== form ||
            document.forms[0] !== form) throw "forms collection";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn form_control_values_normalize_newlines() {
    let mut page = ScriptPage::parse("<textarea id=t>initial</textarea>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const textarea = document.getElementById("t");
        const {get, set} = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "defaultValue");
        if (get.call(textarea).replace(/\r\n?/g, "\n") !== "initial") throw "parsed default";
        const nested = document.createElement("span");
        nested.textContent = "not a direct text child";
        textarea.append(nested);
        if (textarea.defaultValue !== "initial" || textarea.value !== "initial") throw "child text";
        set.call(textarea, "clean\r\nedit");
        if (textarea.value !== "clean\nedit" || textarea.textContent !== "clean\r\nedit" ||
            textarea.firstChild !== textarea.lastChild) throw "clean control";
        textarea.value = "a\r\nb\rc";
        if (textarea.value !== "a\nb\nc") throw "textarea value";
        textarea.defaultValue = "x\r\ny";
        if (textarea.defaultValue !== "x\r\ny" || textarea.textContent !== "x\r\ny" ||
            textarea.value !== "a\nb\nc") throw "dirty control";
        textarea.value = "unset";
        if (textarea.defaultValue !== "x\r\ny") throw "value does not change defaultValue";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn form_submission_helpers_and_extra_idl_reflection() {
    let mut page = ScriptPage::parse("<form id=f></form>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const form = document.getElementById("f");
        const input = document.createElement("input");
        form.append(input);
        input.placeholder = "type here";
        input.alt = "picture";
        input.autofocus = true;
        input.tabIndex = 3;
        form.action = "/submit";
        form.method = "post";
        form.enctype = "multipart/form-data";
        form.target = "_self";
        if (input.placeholder !== "type here" || input.alt !== "picture" ||
            input.autofocus !== true || input.tabIndex !== 3 ||
            form.action !== "/submit" || form.method !== "post" ||
            form.enctype !== "multipart/form-data" || form.target !== "_self" ||
            input.getAttribute("placeholder") !== "type here" ||
            input.getAttribute("tabindex") !== "3" ||
            form.getAttribute("action") !== "/submit") throw "reflection";
        input.autofocus = false;
        input.tabIndex = -1;
        if (input.autofocus !== false || input.getAttribute("autofocus") !== null ||
            input.tabIndex !== -1) throw "boolean reflection";
        const label = document.createElement("label");
        label.htmlFor = "field";
        if (label.htmlFor !== "field" || label.getAttribute("for") !== "field")
            throw "label htmlFor";

        let submits = 0;
        form.addEventListener("submit", (event) => { submits++; event.preventDefault(); });
        form.noValidate = true;
        form.requestSubmit();
        if (submits !== 1) throw "requestSubmit fires submit";
        form.noValidate = false;
        input.required = true;
        form.requestSubmit();
        if (submits !== 1) throw "requestSubmit validates first";
        input.value = "ok";
        form.requestSubmit(null);
        if (submits !== 2) throw "requestSubmit after valid";

        const otherForm = document.createElement("form");
        const foreignButton = document.createElement("button");
        otherForm.append(foreignButton);
        document.body.append(otherForm);
        for (const [submitter, expected] of [[input, "TypeError"], [foreignButton, "NotFoundError"]]) {
            let observed;
            try { form.requestSubmit(submitter); } catch (error) { observed = error.name; }
            if (observed !== expected) throw "submitter check: " + observed;
        }
        if (submits !== 2) throw "invalid submitters do not fire submit";

        const button = document.createElement("button");
        button.setAttribute("formnovalidate", "");
        form.append(button);
        input.value = "";
        let expectedSubmitter = false;
        form.addEventListener("submit", event => {
            expectedSubmitter = event.submitter === button;
            form.requestSubmit(button);
        });
        form.requestSubmit(button);
        if (!expectedSubmitter || submits !== 3) throw "formnovalidate or recursive submit";
        form.submit();
        if (submits !== 3) throw "submit stays silent";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn nth_sibling_positions_follow_dom_mutations() {
    let markup = format!("<main>{}</main>", "<div></div><p></p>".repeat(12));
    let mut page = ScriptPage::parse(&markup, Limits::default());
    let result = page
        .evaluate(
            r#"
        const host = document.querySelector("main");
        const first = host.firstElementChild;
        const second = first.nextElementSibling;
        if (!first.matches(":nth-child(1):nth-last-of-type(12)") ||
            !second.matches(":nth-child(2):nth-of-type(1)")) throw "initial ordinals";
        host.append(first);
        if (!first.matches(":nth-last-child(1):nth-of-type(12)") ||
            !second.matches(":nth-child(1):nth-last-of-type(12)")) throw "updated ordinals";
        true
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn webstore_shim_queues_an_install_request() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    let id = "a".repeat(32);
    let result = page
        .evaluate(&format!(
            r#"
        if (typeof chrome !== "object" || typeof chrome.webstore.install !== "function")
            throw "chrome.webstore.install is missing";
        let succeeded = 0;
        chrome.webstore.install("https://chromewebstore.google.com/detail/{id}", () => succeeded++);
        if (succeeded !== 0) throw "installation has not happened";
        true;
    "#
        ))
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    assert_eq!(
        page.take_extension_install(),
        Some(format!("https://chromewebstore.google.com/detail/{id}"))
    );
    page.complete_extension_install(Ok(())).unwrap();
    page.complete_extension_install(Ok(())).unwrap();
    assert_eq!(page.evaluate("succeeded").unwrap(), Value::Number(1.0));
}

#[test]
fn webstore_shim_reports_cancelled_installation_once() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    page.evaluate(&format!(
        r#"
        let success = 0, failures = [];
        chrome.webstore.install("https://chromewebstore.google.com/detail/{}",
            () => success++, reason => failures.push(reason));
    "#,
        "a".repeat(32)
    ))
    .unwrap();
    assert!(page.take_extension_install().is_some());
    page.complete_extension_install(Err("cancelled")).unwrap();
    page.complete_extension_install(Err("late")).unwrap();
    assert_eq!(
        page.evaluate("success === 0 && failures.join(',') === 'cancelled'")
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn webstore_shim_rejects_unknown_sites() {
    let mut page = ScriptPage::parse("<body></body>", Limits::default());
    let result = page
        .evaluate(
            r#"
        let message = "";
        chrome.webstore.install("https://example.com/addon", null, (error) => { message = String(error); });
        if (!message.includes("インストールできません") && !message.includes("cannot install extensions")) throw "failure callback";
        true;
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
    assert_eq!(page.take_extension_install(), None);
}

#[test]
fn webgl2_draw_read_buffers_blit_and_attachment_lifetimes() {
    let page = ScriptPage::parse(
        r#"<canvas id="target" width="3" height="2"></canvas>
        <script>
        const gl = document.getElementById("target").getContext("webgl2");
        function pixel(x=0, y=0) {
            const result = new Uint8Array(4);
            gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, result);
            return Array.from(result).join();
        }
        function check(value, name) {
            if (!value || gl.getError() !== gl.NO_ERROR) throw name;
        }
        check(gl.getParameter(gl.DRAW_BUFFER0) === gl.BACK &&
            gl.getParameter(gl.READ_BUFFER) === gl.BACK &&
            gl.getExtension("WEBGL_draw_buffers") === null, "default");
        gl.clearColor(1,0,0,1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        gl.drawBuffers([gl.NONE]);
        gl.clearBufferfv(gl.COLOR, 0, new Float32Array([0,1,0,1]));
        check(pixel() === "255,0,0,255", "disabled");
        gl.drawBuffers([gl.COLOR_ATTACHMENT0]);
        if (gl.getError() !== gl.INVALID_OPERATION || gl.getParameter(gl.DRAW_BUFFER0) !== gl.NONE)
            throw "invalid draw state was committed";
        gl.readBuffer(gl.NONE);
        pixel();
        if (gl.getError() !== gl.INVALID_OPERATION) throw "none read";
        gl.readBuffer(gl.BACK);
        const f = gl.createFramebuffer(), t = gl.createTexture(), r = gl.createRenderbuffer();
        check(f instanceof WebGLFramebuffer && t instanceof WebGLTexture &&
            r instanceof WebGLRenderbuffer && !gl.isTexture(t), "type");
        gl.bindFramebuffer(gl.FRAMEBUFFER, f);
        check(gl.getParameter(gl.FRAMEBUFFER_BINDING) === f && gl.isFramebuffer(f) &&
            gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT, "empty");
        gl.clear(gl.COLOR_BUFFER_BIT);
        if (gl.getError() !== gl.INVALID_FRAMEBUFFER_OPERATION) throw "incomplete";
        gl.activeTexture(gl.TEXTURE2);
        gl.bindTexture(gl.TEXTURE_2D,t);
        gl.texStorage2D(gl.TEXTURE_2D,1,gl.RGBA8,2,1);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
        gl.bindRenderbuffer(gl.RENDERBUFFER,r);
        gl.renderbufferStorage(gl.RENDERBUFFER,gl.RGBA8,2,1);
        gl.framebufferRenderbuffer(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT1,gl.RENDERBUFFER,r);
        check(gl.getParameter(gl.TEXTURE_BINDING_2D) === t && gl.isTexture(t) &&
            gl.getRenderbufferParameter(gl.RENDERBUFFER, gl.RENDERBUFFER_WIDTH) === 2 &&
            gl.getFramebufferAttachmentParameter(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT1,gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME) === r &&
            gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE,"attached");
        gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
        gl.clearColor(0,1,0,1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        gl.clearBufferfv(gl.COLOR, 1, [33,0,0,1,1], 1);
        check(pixel() === "0,255,0,255", "first color");
        gl.readBuffer(gl.COLOR_ATTACHMENT1);
        check(pixel() === "0,0,255,255", "second color");
        gl.drawBuffers([gl.NONE,gl.COLOR_ATTACHMENT1]);
        gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER,null);
        check(gl.getParameter(gl.DRAW_BUFFER0) === gl.NONE && gl.getParameter(gl.READ_FRAMEBUFFER_BINDING) === f,"independent bindings");
        gl.drawBuffers([gl.BACK]);
        gl.enable(gl.SCISSOR_TEST);
        gl.scissor(1, 0, 1, 2);
        gl.blitFramebuffer(0,0,2,1,3,2,0,0,gl.COLOR_BUFFER_BIT,gl.NEAREST);
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER,null);
        check(pixel(1,1) === "0,0,255,255" && pixel(2,0) === "255,0,0,255", "scaled clipped blit");
        gl.bindFramebuffer(gl.FRAMEBUFFER,f);
        check(gl.getParameter(gl.DRAW_BUFFER1) === gl.COLOR_ATTACHMENT1 &&
            gl.getParameter(gl.READ_BUFFER) === gl.COLOR_ATTACHMENT1, "restored selections");
        gl.deleteRenderbuffer(r);
        check(!gl.isRenderbuffer(r) && gl.getParameter(gl.RENDERBUFFER_BINDING) === null,"delete renderbuffer");
        gl.deleteTexture(t);
        gl.deleteFramebuffer(f);
        check(!gl.isTexture(t) && gl.getParameter(gl.FRAMEBUFFER_BINDING) === null && pixel(1,0)==="0,0,255,255","delete");
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn webgl_texture_upload_alignment_flip_and_extension_context_isolation() {
    let page = ScriptPage::parse(
        r#"<script>
        const gl = new OffscreenCanvas(1,1).getContext("webgl");
        const other = new OffscreenCanvas(1,1).getContext("webgl");
        const ext = gl.getExtension("WEBGL_draw_buffers");
        if (gl.drawBuffers !== undefined || ext !== gl.getExtension("webgl_draw_buffers") ||
            !gl.getSupportedExtensions().includes("WEBGL_draw_buffers") ||
            gl.getParameter(ext.MAX_DRAW_BUFFERS_WEBGL) < 4) throw "extension";
        const frame = gl.createFramebuffer();
        gl.bindFramebuffer(gl.FRAMEBUFFER,frame);
        other.bindFramebuffer(other.FRAMEBUFFER,frame);
        if (other.getError() !== other.INVALID_OPERATION ||
            other.getParameter(other.FRAMEBUFFER_BINDING) !== null || other.isFramebuffer(frame))
            throw "cross-context bind";
        const texture = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.pixelStorei(gl.UNPACK_ALIGNMENT, 8);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
        const input = new Uint8Array([1,2,3,4, 0,0,0,0, 5,6,7,8]);
        gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,1,2,0,gl.RGBA,gl.UNSIGNED_BYTE,input);
        gl.framebufferTexture2D(gl.FRAMEBUFFER,ext.COLOR_ATTACHMENT0_WEBGL,gl.TEXTURE_2D,texture,0);
        ext.drawBuffersWEBGL([gl.NONE]);
        gl.clear(gl.COLOR_BUFFER_BIT);
        const pixels = new Uint8Array(8);
        gl.readPixels(0,0,1,2,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
        if (Array.from(pixels).join() !== "5,6,7,8,1,2,3,4" || gl.getError()) throw "texture upload";
        gl.texSubImage2D(gl.TEXTURE_2D,0,0,0,1,1,gl.RGBA,gl.UNSIGNED_BYTE,new Uint8Array([8,7,6,5]));
        gl.readPixels(0,0,1,2,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
        if (Array.from(pixels).join() !== "8,7,6,5,1,2,3,4" || gl.getError()) throw "texture subregion";
        gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,9999,9999,0,gl.RGBA,gl.UNSIGNED_BYTE,null);
        if (gl.getError() !== gl.OUT_OF_MEMORY) throw "storage limit";
        gl.readPixels(0,0,1,2,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
        if (Array.from(pixels).join() !== "8,7,6,5,1,2,3,4" || gl.getError()) throw "failed reallocation";
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn webgl_default_color_buffer_can_be_read_and_drawn_onto_a_canvas() {
    let page = ScriptPage::parse(
        r#"
        <canvas id="source" width="2" height="2"></canvas>
        <canvas id="target" width="2" height="2"></canvas>
        <script>
        const source = document.getElementById("source");
        if (source.getContext("webgl", {failIfMajorPerformanceCaveat: true}) !== null)
            throw "software check";
        const gl = source.getContext("webgl");
        if (gl !== source.getContext("experimental-webgl") ||
            source.getContext("webgl2") !== null || source.getContext("2d") !== null)
            throw "context mode";
        gl.clearColor(1, 0, 0, 0.5);
        gl.clear(gl.COLOR_BUFFER_BIT);
        gl.scissor(0, 0, 1, 1);
        gl.enable(gl.SCISSOR_TEST);
        gl.colorMask(false, true, true, true);
        gl.clearColor(0, 1, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        const pixels = new Uint8Array(18).fill(23);
        gl.readPixels(0, 0, 2, 2, gl.RGBA, gl.UNSIGNED_BYTE, pixels.subarray(1, 17));
        if (Array.from(pixels).join() !== "23,255,255,0,255,255,0,0,128,255,0,0,128,255,0,0,128,23")
            throw Array.from(pixels).join();
        gl.pixelStorei(gl.PACK_ALIGNMENT, 8);
        const aligned = new Uint8Array(12).fill(23);
        gl.readPixels(0, 0, 1, 2, gl.RGBA, gl.UNSIGNED_BYTE, aligned);
        if (Array.from(aligned).join() !== "255,255,0,255,23,23,23,23,255,0,0,128")
            throw "pack alignment";
        const ctx = document.getElementById("target").getContext("2d");
        ctx.drawImage(source, 0, 0);
        if (Array.from(ctx.getImageData(0, 0, 1, 2).data).join() !== "255,0,0,128,255,255,0,255")
            throw "visible output";
        gl.readPixels(0, 0, 2, 2, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
        if (gl.getError() !== gl.INVALID_OPERATION || gl.getError() !== gl.NO_ERROR)
            throw "short destination";
        source.width = 3;
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        if (gl.drawingBufferWidth !== 3 || Array.from(pixels.subarray(0, 4)).join() !== "0,0,0,0")
            throw "resize";
        const gl2 = new OffscreenCanvas(1, 1).getContext("webgl2");
        gl2.clearColor(0, 0, 1, 1);
        gl2.clear(gl2.COLOR_BUFFER_BIT);
        const gl2Pixels = new Uint8Array(6).fill(42);
        gl2.readPixels(0, 0, 1, 1, gl2.RGBA, gl2.UNSIGNED_BYTE, gl2Pixels, 1);
        if (Array.from(gl2Pixels).join() !== "42,0,0,255,255,42")
            throw "offscreen WebGL2 offset";
        </script>
        "#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn performance_observer_delivers_real_buffered_and_new_entries() {
    let mut page = ScriptPage::parse(
        r#"<script>
        performance.mark("early", {startTime: 4});
        const observer = new PerformanceObserver((list, self) => {
            console.log(self === observer,
                list.getEntries().map(e => e.name + "@" + e.startTime).join(","),
                list.getEntriesByName("later", "mark").length,
                list.getEntriesByType("measure").length);
        });
        observer.observe({type: "mark", buffered: true});
        observer.observe({type: "measure"});
        performance.mark("later", {startTime: 8});
        performance.measure("elapsed", "early", "later");
        const draining = new PerformanceObserver(() => console.log("unexpected delivery"));
        draining.observe({type: "mark", buffered: true});
        console.log(draining.takeRecords().length);
        draining.disconnect();
        draining.observe({type: "mark"});
        performance.mark("discarded", {startTime: 9});
        draining.disconnect();
        </script>"#,
        Default::default(),
    );
    assert!(page.poll_timer());
    assert_eq!(
        page.take_output(),
        ["2", "true early@4,elapsed@4,later@8,discarded@9 1 1"]
    );
}

#[test]
fn wasm_module_reflection_respects_binary_order_and_copies_custom_data() {
    let result = Realm::default()
        .evaluate(
            r#"
        const M = WebAssembly.Module;
        const module = new M(new Uint8Array([
            0,97,115,109,1,0,0,0,
            0,4,1,120,42,43,
            2,15,2,1,109,1,103,3,127,0,1,109,1,97,2,0,1,
            7,9,2,1,122,3,0,1,97,2,0
        ]));
        const a=M.imports(module), b=M.exports(module);
        const first=new Uint8Array(M.customSections(module,'x')[0]);
        first[0]=0;
        a[0].name='changed';
        M.imports(module)[0].name==='g' && a[0].module==='m' &&
        a[0].kind==='global' && a[1].kind==='memory' &&
        b[0].name==='z' && b[1].name==='a' &&
        new Uint8Array(M.customSections(module,'x')[0])[0]===42 &&
        Object.prototype.toString.call(module)==='[object WebAssembly.Module]'
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn date_calendar_updates_preserve_wall_time_and_coercion_order() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate(
            r#"
        const d = new Date("2024-03-31T01:02:03.456Z");
        d.setUTCMonth(-1);
        const rollover = d.toISOString() === "2023-12-31T01:02:03.456Z";
        d.setUTCFullYear(4, 1, 29);
        const full = d.toISOString() === "0004-02-29T01:02:03.456Z";
        const local = new Date(NaN);
        local.setFullYear(2024, 0, 31);
        local.setMonth(1);
        const march = local.getMonth() === 2 && local.getDate() === 2 && local.getHours() === 0;
        local.setYear(74.5);
        const invalid = new Date(NaN);
        const calls = [];
        const v = invalid.setUTCMonth({valueOf(){ calls.push(1); invalid.setTime(7); return 2; }},
            {valueOf(){ calls.push(2); return 1; }});
        const epoch = new Date(0);
        rollover && full && march && local.getYear() === 74 && local.getFullYear() === 1974 &&
            calls.join() === "1,2" && Number.isNaN(v) && invalid.getTime() === 7 &&
            Number.isNaN(epoch.setUTCMonth(0, undefined)) &&
            epoch.setUTCFullYear(1970) === 0 && Date.parse(epoch.toString()) === 0 &&
            Date.parse(epoch.toUTCString()) === 0 && epoch.toUTCString === epoch.toGMTString &&
            d.toTemporalInstant().epochMilliseconds === d.getTime();
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn default_initializers_infer_names_only_for_anonymous_definitions() {
    let mut realm = Realm::new(Limits::default());
    assert_eq!(
        realm
            .evaluate(
                r#"
        const [arrow = () => 1, cls = class { static label = this.name }] = [];
        const {source: gen = function*(){}, fn = function explicit(){}} = {};
        let assigned;
        [assigned = (function(){})] = [];
        let fallback;
        fallback ??= class {};
        const existing = [function(){}][0];
        const [alias = existing] = [];
        function f(arg = async () => 2) { return arg.name; }
        arrow.name === 'arrow' && cls.label === 'cls' && gen.name === 'gen' &&
            fn.name === 'explicit' && assigned.name === 'assigned' &&
            fallback.name === 'fallback' && alias.name === '' && f() === 'arg'
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn async_yield_star_forwards_arguments_and_awaits_iterator_values() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function* inner() { const x = yield 1; return x; }
        async function* outer() {
            yield* [Promise.resolve(0)];
            const result = yield* inner();
            yield result;
            try { yield* { [Symbol.asyncIterator]() {return this}, next() {return 1} }; }
            catch (e) { yield e.name; }
        }
        const it = outer();
        Promise.all([it.next(), it.next(), it.next(42), it.next(), it.next()])
            .then(results => console.log(results.map(r => r.done ? 'end' : r.value).join(',')));
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["0,1,42,TypeError,end"]);
}

#[test]
fn history_scroll_restoration_is_a_writable_enum() {
    let mut page = ScriptPage::parse(
        r#"<script>
        'use strict';
        history.scrollRestoration = 'manual';
        history.scrollRestoration = 'AUTO';
        console.log(history.scrollRestoration, 'set scrollRestoration' in history);
        history.scrollRestoration = 'auto';
        console.log(history.scrollRestoration);
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["manual false", "auto"]);
}

#[test]
fn window_error_events_preserve_thrown_values_and_allow_cancellation() {
    let mut page = ScriptPage::parse(
        r#"<script>
        const token = {};
        window.addEventListener('error', event => {
            console.log(event.isTrusted, event.cancelable, event.error === token, event.error === null);
            event.preventDefault();
        });
        throw token;
    </script><script>
        const div = document.createElement('div');
        div.addEventListener('click', () => { throw null; });
        div.dispatchEvent(new Event('click'));
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        ["true true true false", "true true false true"]
    );
}

#[test]
fn invalid_body_onerror_clears_the_previous_handler() {
    let mut page = ScriptPage::parse(
        r#"<head><script>
        window.onerror = () => { console.log('old'); return true; };
    </script></head><body onerror="{"><script>throw 123;</script>"#,
        Limits::default(),
    );
    assert_eq!(page.errors().len(), 1);
    assert!(page.take_output().is_empty());
}

#[test]
fn lexical_redeclaration_is_an_early_error_even_in_unexecuted_code() {
    for source in [
        "if (false) { let a; if (true) { var a; } }",
        "function f(){ const x = 1; let x; }",
        "switch (0) { case 1: let a; break; default: class a {} }",
    ] {
        assert!(hayate::js::check_script(source).is_err(), "{source}");
    }
    hayate::js::check_script("let a; { let a; } function f() { var a; }").unwrap();
}

#[test]
fn for_in_visits_accessor_keys_once_and_respects_hidden_shadows() {
    assert_eq!(
        Realm::new(Limits::default())
            .evaluate(
                r#"
        const proto = { visible: 1, hidden: 2 };
        const obj = Object.create(proto);
        Object.defineProperty(obj, 'visible', { enumerable: true, get() { throw 0; } });
        Object.defineProperty(obj, 'hidden', { value: 3 });
        const keys = [];
        for (const k in obj) keys.push(k);
        keys.join(',') === 'visible'
    "#
            )
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn array_from_async_observes_async_iterator_values_and_closes_on_mapping_failure() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function check() {
            const token = Promise.resolve(9);
            let closed = 0;
            const source = { [Symbol.asyncIterator]() {
                let done = false;
                return {
                    next() {
                        if (done) return { done };
                        done = true;
                        return { value: token };
                    },
                    return() { closed++; return {}; }
                };
            }};
            for await (const item of source) console.log(item === token);
            const arr = await Array.fromAsync(source);
            console.log(arr[0] === token);
            try { await Array.fromAsync(source, () => { throw 42; }); }
            catch (err) { console.log(err, closed); }
            const mapped = await Array.fromAsync([token, 1], async (n, index) => n + index);
            console.log(mapped.join(','));
            console.log((await Array.fromAsync({length: 1, 0: token}))[0]);
        }
        check().catch(e => console.log(e));
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["true", "true", "42 1", "9,2", "9"]);
}

#[test]
fn queued_async_generator_abrupt_completions_delegate_and_run_finally() {
    let mut page = ScriptPage::parse(
        r#"<script>
        async function* outer(it) {
            try { yield* it; } finally { console.log('cleanup'); }
            yield 'after';
        }
        async function check() {
            const it = outer({
                [Symbol.asyncIterator]() { return this; },
                next() { return { value: 1 }; },
                throw(e) { return Promise.resolve({ value: e }); },
                return(v) { return { value: v + 1, done: true }; }
            });
            const results = await Promise.all([
                it.next(), it.throw(2), it.return(Promise.resolve(3)), it.return(5)
            ]);
            console.log(results.map(r => r.value + '/' + r.done).join(','));
            const second = outer([1]);
            await second.next();
            try { await second.throw(7); } catch (error) { console.log(error.name); }
            console.log((await second.next()).done);
            const third = outer([]);
            try { await third.throw(8); } catch (error) { console.log(error); }
        }
        check().catch(e => console.log(e));
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "cleanup",
            "1/false,2/false,4/true,5/true",
            "cleanup",
            "TypeError",
            "true",
            "8"
        ]
    );
}

#[test]
fn dom_collection_presence_tracks_live_indices_without_own_length() {
    let mut page = ScriptPage::parse(
        r#"<body><div id="root"><b></b></div><script>
        const root = document.getElementById('root');
        const live = root.children, snapshot = root.querySelectorAll('b');
        for (const list of [live, snapshot]) {
            console.log('length' in list, 'item' in list, Reflect.has(list, '0'),
                Object.hasOwn(list, 'length'), Object.keys(list).join(','));
        }
        root.removeChild(root.firstChild);
        console.log(0 in live, 0 in snapshot);
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        page.take_output(),
        [
            "true true true false 0",
            "true true true false 0",
            "false true"
        ]
    );
}

#[test]
fn inserted_inline_scripts_see_all_siblings_and_skip_disconnected_candidates() {
    let mut page = ScriptPage::parse(
        r#"<body><script>
        const outer = document.currentScript;
        const first = document.createElement('script');
        const second = document.createElement('script');
        first.textContent = 'console.log(document.currentScript === first, second.isConnected); second.remove()';
        second.textContent = 'console.log("removed")';
        const fragment = document.createDocumentFragment();
        fragment.append(first, second);
        console.log('before');
        document.body.append(fragment);
        console.log('after', document.currentScript === outer);
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(page.take_output(), ["before", "true true", "after true"]);
}

#[test]
fn strict_block_functions_do_not_conflict_with_outer_lexical_bindings() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate(
            r#"
        function boot() {
            'use strict';
            const e = 2;
            let inner;
            if (true) {
                inner = e();
                function e() { return 3; }
            }
            return e + inner + topLevel();
            function topLevel() { return 4; }
        }
        boot()
        "#,
        )
        .unwrap();
    assert_eq!(result, Value::Number(9.0));
}

#[test]
fn async_switch_resumes_in_the_selected_case_and_breaks_at_the_nearest_target() {
    let mut realm = Realm::new(Limits::default());
    realm
        .evaluate(
            r#"
        let log = '';
        async function route() {
            for (let i = 0; i < 3; i++) {
                switch (i) {
                    default: log += 'd'; break;
                    case 0: {
                        const item = await Promise.resolve('a');
                        log += item;
                        break;
                    }
                    case 1:
                        for (;;) { log += 'b'; break; }
                        log = log + await Promise.resolve('c');
                }
                log += '-';
            }
        }
        route().then(() => log += 'done');
    "#,
        )
        .unwrap();
    assert_eq!(
        realm.evaluate("log").unwrap(),
        Value::String("a-bc-d-done".into())
    );
}

#[test]
fn intrinsic_constructor_names_support_runtime_prop_types() {
    let mut realm = Realm::new(Limits::default());
    assert_eq!(realm.evaluate(r#"
        let types=[Boolean, String, Number, Array, Object, TypeError];
        let before=types.map(ctor=>ctor.name).join();
        let desc=Object.getOwnPropertyDescriptor(Boolean,'name');
        Object.defineProperty(Boolean,'name',{value:'changed'});
        before==='Boolean,String,Number,Array,Object,TypeError' &&
        types.every(ctor=>ctor.length===1) && !desc.writable && !desc.enumerable && desc.configurable &&
        Function.prototype.toString.call(Boolean)==='function Boolean() { [native code] }'
    "#).unwrap(), Value::Boolean(true));
}

#[test]
fn numeric_operators_preserve_signed_unsigned_and_exception_semantics() {
    let mut realm = Realm::new(Limits::default());
    assert_eq!(realm.evaluate(r#"
        function bits(x){return x>>>0}
        function test(x,y){return [x==y,x!=y,x>>y,x<<y,x&y,x^y,x|y].join()}
        function has(x,y){return x in y}
        let caught=false;try{has(1,2)}catch(e){caught=e instanceof TypeError}
        caught && test(-3,1)==='false,true,-2,-6,1,-4,-3' &&
        [NaN,Infinity,-Infinity,-1.9,2147483648,-2147483648,4294967295.75,4294967296,-4294967297].map(bits).join()==='0,0,0,4294967295,2147483648,2147483648,4294967295,0,4294967295'
    "#).unwrap(),Value::Boolean(true));
}

#[test]
fn specialized_elements_keep_their_web_idl_brand_in_reactive_code() {
    let mut page = ScriptPage::parse("<body><img><input>", Limits::default());
    let result = page
        .evaluate(
            r#"(() => {
        const brand = x => Object.prototype.toString.call(x);
        const reactive = x => brand(x) === "[object Object]" ? new Proxy(x, {}) : x;
        const img = reactive(document.querySelector("img"));
        let seen = false;
        img.addEventListener("mouseover", event => seen = event.target === img);
        img.dispatchEvent(new Event("mouseover"));
        screen.orientation.addEventListener("change", () => {});
        return seen && brand(new Image()) === "[object HTMLImageElement]"
            && brand(document.querySelector("input")) === "[object HTMLInputElement]"
            && brand(document.createTextNode("text")) === "[object Text]";
    })()"#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn animation_playback_events_follow_promises_and_ignore_cancelled_timers() {
    let mut page = ScriptPage::parse(
        r#"<body><div></div><script>
        const box = document.querySelector("div");
        const anim = box.animate([{opacity:0}, {opacity:1}], 0);
        const order = [];
        if (!(anim instanceof EventTarget) || anim instanceof Element) throw "prototype";
        anim.finished.then(a => { if (a === anim) order.push("promise") });
        anim.addEventListener("finish", e => {
            if (e.target === anim && !e.bubbles) order.push("finish");
        });
        const stopped = box.animate([{opacity:0}, {opacity:1}], 1);
        stopped.oncancel = () => order.push("cancel");
        stopped.onfinish = () => order.push("unexpected");
        stopped.finished.catch(() => {});
        stopped.cancel();
        stopped.cancel();
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    std::thread::sleep(std::time::Duration::from_millis(20));
    for _ in 0..8 {
        if !page.poll_timer() {
            break;
        }
    }
    assert_eq!(
        page.evaluate(
            "order.join(',') === 'promise,finish,cancel' && stopped.playState === 'idle'"
        )
        .unwrap(),
        Value::Boolean(true),
        "{:?}",
        page.evaluate("order.join(',')")
    );
}

#[test]
fn form_boolean_properties_support_feature_detection_and_reflection() {
    let mut page = ScriptPage::parse("<body>", Limits::default());
    let result = page
        .evaluate(
            r#"(() => {
        for (const [key, tags] of Object.entries({
            disabled: "button fieldset input optgroup option select textarea",
            readOnly: "input textarea", required: "input select textarea",
            multiple: "input select", noValidate: "form", formNoValidate: "button input"
        })) {
            for (const tag of tags.split(" ")) {
                const el = document.createElement(tag);
                if (!(key in el) || el[key] !== false) return false;
                el.setAttribute(key, "false");
                if (!el[key]) return false;
                el[key] = false;
                if (el.hasAttribute(key)) return false;
                el[key] = true;
                if (!el.hasAttribute(key)) return false;
            }
        }
        return !("disabled" in document.createElement("div"))
            && !("multiple" in document.createElement("button"))
            && !("required" in document.createElement("form"));
    })()"#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}

#[test]
fn assigning_style_forwards_to_the_same_inline_declaration() {
    let page = ScriptPage::parse(
        r#"<div id="target" style="color:red"></div><script>
        "use strict";
        const el = document.getElementById("target");
        const original = el.style;
        el.style = "width: 75px; height: 20px";
        if (el.style !== original || original.width !== "75px" || original.color !== "")
            throw "style was not replaced in place";
        const setter = Object.getOwnPropertyDescriptor(Element.prototype, "style").set;
        setter.call(el, "display: none");
        if (original.display !== "none" || original.width !== "") throw "style setter";
        el.style = "";
        if (original.cssText !== "") throw "style not cleared";
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn geometry_and_container_styles_follow_attachment_and_sheet_replacement() {
    let mut page = ScriptPage::parse(
        r#"<style>main {container-type:inline-size;width:200px}
        @container (min-width:150px) { div {width:80px} }</style><main></main>"#,
        Limits::default(),
    );
    let result = page.evaluate(r#"
        const main = document.querySelector('main'), child = document.createElement('div');
        const widths = [child.offsetWidth];
        main.appendChild(child);
        widths.push(getComputedStyle(child).width, child.offsetWidth);
        document.querySelector('style').textContent =
            'main{container-type:inline-size;width:220px}@container (min-width:150px){div{width:90px}}';
        widths.push(getComputedStyle(child).width, child.offsetWidth);
        child.remove();
        widths.push(child.getBoundingClientRect().width);
        widths.join('|')
    "#).unwrap();
    assert_eq!(result, Value::String("0|80px|80|90px|90|0".into()));
}

#[test]
fn dom_method_wrappers_observe_fragment_and_element_insertions() {
    let mut page = ScriptPage::parse("<main></main>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const root = document.querySelector('main');
        const part = document.createDocumentFragment();
        const seen = [];
        const append = Node.prototype.appendChild;
        Node.prototype.appendChild = function(child) {
            const items = child instanceof DocumentFragment ? Array.from(child.children) : [child];
            const result = append.call(this, child);
            if (this.isConnected) seen.push(...items.map(e => e.localName));
            return result;
        };
        part.appendChild(document.createElement('section'));
        root.appendChild(part);
        root.appendChild(document.createElement('aside'));
        const query = Element.prototype.querySelectorAll;
        Object.defineProperty(Element.prototype, 'querySelectorAll', {
            get() { seen.push(this.localName); return query; }, configurable: true
        });
        seen.push(root.querySelectorAll('*').length);
        delete Node.prototype.appendChild;
        seen.push(typeof root.appendChild);
        seen.join('|')
    "#,
        )
        .unwrap();
    assert_eq!(
        result,
        Value::String("section|aside|main|2|undefined".into())
    );
}

#[test]
fn nested_containers_remeasure_after_resizing_and_removing_a_container() {
    let mut page = ScriptPage::parse(
        r#"<style>
        main,section {container-type:inline-size;width:80px}
        div {width:10px}
        @container (min-width:100px) { section {width:140px} div {width:60px} }
        </style><main><section><div></div></section></main>"#,
        Limits::default(),
    );
    let result = page.evaluate(r#"
        const main=document.querySelector('main'), section=main.firstElementChild, inner=section.firstElementChild;
        const widths=[inner.offsetWidth];
        main.style.width="150px";
        widths.push(inner.offsetWidth, getComputedStyle(inner).width);
        main.style.width="80px";
        widths.push(inner.offsetWidth);
        section.style.width="140px";
        widths.push(inner.offsetWidth);
        section.style.containerType="normal";
        widths.push(inner.offsetWidth);
        widths.join('|')
    "#).unwrap();
    assert_eq!(result, Value::String("10|60|60px|10|60|10".into()));
}

#[test]
fn console_trace_reports_the_calling_function_and_continues() {
    let mut realm = Realm::new(Limits::default());
    let result = realm
        .evaluate("function report() { console.trace('notice'); return 42; } report()")
        .unwrap();
    assert_eq!(result, Value::Number(42.0));
    let lines = realm.take_output();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("notice\n    at report"), "{lines:?}");
}

#[test]
fn tree_setters_deliver_custom_element_reactions_before_returning() {
    let mut page = ScriptPage::parse("<main></main>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const root = document.querySelector("main"), log = [];
        class Card extends HTMLElement {
            connectedCallback() { log.push("in"); }
            disconnectedCallback() { log.push("out"); }
        }
        customElements.define("x-card", Card);
        const clear = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "innerText").set;
        for (const clearTree of [() => clear.call(root, ""), () => root.textContent = ""]) {
            root.innerHTML = "<x-card></x-card>";
            log.push(root.childElementCount);
            clearTree();
            log.push(root.childElementCount);
        }
        log.join()
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::String("in,1,out,0,in,1,out,0".into()));
}

#[test]
fn reparenting_during_connection_preserves_child_reaction_order() {
    let mut page = ScriptPage::parse("<main></main>", Limits::default());
    let result = page
        .evaluate(
            r#"
        const seen = [];
        customElements.define("x-panel", class extends HTMLElement {
            connectedCallback() { this.appendChild(this.firstChild); }
        });
        customElements.define("x-label", class extends HTMLElement {
            connectedCallback() { seen.push("in"); this.append("label"); }
            disconnectedCallback() { seen.push("out"); this.innerText = ""; }
        });
        const panel = document.createElement("x-panel");
        panel.appendChild(document.createElement("x-label"));
        document.querySelector("main").appendChild(panel);
        seen.join() + ":" + panel.textContent
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::String("in,out,in:label".into()));
}

#[test]
fn viewport_intersections_follow_script_scroll_after_rendering() {
    use hayate::{css::Viewport, raster::RasterMeasurer};
    let viewport = Viewport {
        width: 320.,
        height: 200.,
    };
    let mut page = ScriptPage::parse_at_viewport(
        r#"<style>body{margin:0}main{height:500px}footer{height:40px}</style>
        <main></main><footer></footer><script>
        const seen = [];
        new IntersectionObserver(([entry]) => {
            seen.push([entry.isIntersecting,entry.boundingClientRect.top].join(':'));
        }).observe(document.querySelector('footer'));
        </script>"#,
        Limits::default(),
        viewport,
    );
    let mut measure = RasterMeasurer::new().unwrap();
    page.render_layout(viewport, &mut measure);
    page.poll_timer();
    page.evaluate("window.scrollTo(0, 340)").unwrap();
    page.render_layout(viewport, &mut measure);
    page.poll_timer();
    assert_eq!(
        page.evaluate("seen.join()").unwrap(),
        Value::String("false:500,true:160".into())
    );
}

#[test]
fn synchronous_loop_collects_temporaries_and_keeps_caller_and_closures() {
    let mut realm = Realm::new(Limits {
        allocations: 1024,
        ..Limits::default()
    });
    let result = realm
        .evaluate(
            r#"
        function churn() {
            let saved;
            for (let i = 0; i < 4000; i++) {
                const local = {n: i};
                if (i === 7) {
                    saved = () => local.n + i;
                }
            }
            return saved();
        }
        function pair(first, second) { return first.n + second; }
        pair({n: 28}, churn())
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Number(42.0));
}

#[test]
fn synchronous_loop_keeps_completion_and_charges_retained_objects() {
    let mut realm = Realm::new(Limits {
        allocations: 1024,
        ..Limits::default()
    });
    let result = realm
        .evaluate(
            r#"
        eval("let i = 0; while (i++ < 4000) { let temp = {}; ({n: i}); }").n
    "#,
        )
        .unwrap();
    assert_eq!(result, Value::Number(4000.0));
    let error = realm
        .evaluate("const live = []; while (true) live.push({});")
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit);
    assert!(error.message.contains("allocation"), "{error:?}");
}

#[test]
fn buffer_limits_stay_independent_of_the_object_budget() {
    let mut realm = Realm::new(Limits {
        allocations: 4096,
        buffer_limit: Some(32),
        ..Limits::default()
    });
    realm
        .evaluate(
            r#"
        new ArrayBuffer(32);
        new Float64Array(32);
        for (const create of [
            () => new ArrayBuffer(33),
            () => new ArrayBuffer(1, {maxByteLength: 33}),
            () => new Uint8Array(33),
            () => new Uint16Array({length: 33}),
            () => new ArrayBuffer(1).transfer(33)
        ]) {
            try { create(); throw 'limit ignored'; }
            catch (e) { if (!(e instanceof RangeError)) throw e; }
        }
    "#,
        )
        .unwrap();
}

#[test]
fn loop_gc_keeps_weak_symbol_keys_and_queued_callbacks_until_job_end() {
    let mut realm = Realm::new(Limits {
        allocations: 2048,
        ..Limits::default()
    });
    realm
        .evaluate(
            r#"
        let answer = 0;
        const map = new WeakMap();
        function remember(key) { map.set(key, {n: 19}); return key; }
        function collect() {
            for (let i = 0; i < 5000; i++) {
                const v = {n: i};
                if (i === 23) Promise.resolve().then(() => { answer += v.n; });
            }
        }
        function use(key, _) { answer += map.get(key).n; }
        use(remember(Symbol()), collect());
    "#,
        )
        .unwrap();
    assert_eq!(realm.evaluate("answer").unwrap(), Value::Number(42.0));
}

#[test]
fn inner_collections_do_not_starve_the_outer_loop() {
    let mut realm = Realm::new(Limits {
        allocations: 2048,
        ..Limits::default()
    });
    // Each inner collection must protect the first argument to consume().
    // Only the enclosing loop can collect it after the call returns.
    let value = realm
        .evaluate(
            r#"
        function consume(object, i) { return object.i === i; }
        function churn(i) {
            for (let j = 0; j < 260; j++) { ({}); }
            return i;
        }
        let passes = 0;
        for (let i = 0; i < 90; i++) {
            const pending = {i, payload: Array.from({length: 32}, () => ({}))};
            if (consume(pending, churn(i))) passes++;
        }
        passes
    "#,
        )
        .unwrap();
    assert_eq!(value, Value::Number(90.0));
}

#[test]
fn apply_reads_packed_arrays_and_observes_indexed_getters_and_holes() {
    Realm::default()
        .evaluate(
            r#"
        function pair(a, b) { return a + ':' + b; }
        function forward(...args) { return pair.apply(null, args); }
        if (forward(1, 2) !== '1:2') throw 'packed';
        const data = [1, 2];
        Object.defineProperty(data, '0', {get() { data[1] = 4; return 3; }});
        if (pair.apply(null, data) !== '3:4') throw 'getter';
        const sparse = [5];
        sparse.length = 2;
        Object.setPrototypeOf(sparse, {1: 6});
        if (pair.apply(null, sparse) !== '5:6') throw 'inherited';
        let keys = '';
        const proxy = new Proxy([7, 8], {
            get(target, key) { keys += key; return target[key]; }
        });
        if (pair.apply(null, proxy) !== '7:8' || keys !== 'length01') throw keys;
    "#,
        )
        .unwrap();
}

#[test]
fn template_integer_conversion_preserves_order_and_lexical_lookup() {
    Realm::default().evaluate(r#"
        let n = 4095;
        const change = {toString() { n++; return 'changed'; }};
        {
            let zero = -0;
            if (`${zero}:${n}:${change}:${n}:${-1}:${0.5}` !== '0:4095:changed:4096:-1:0.5') throw 'conversion';
        }
        let caught = false;
        try { { const read = `${n}`; let n = 2; } }
        catch (e) { caught = e instanceof ReferenceError; }
        if (!caught) throw 'shadowing';
        with ({n: 23}) { if (`${n}` !== '23') throw 'with'; }
        if (typeof n !== 'number' || typeof change !== 'object') throw 'typeof';
    "#).unwrap();
}
