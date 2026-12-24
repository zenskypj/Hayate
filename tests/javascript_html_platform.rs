use hayate::js::{Limits, ScriptPage, Value};

fn check(body: &str, script: &str) {
    let mut page = ScriptPage::parse(&format!("<!doctype html><body>{body}"), Limits::default());
    assert_eq!(
        page.evaluate(script).unwrap(),
        Value::Boolean(true),
        "{script}"
    );
}

#[test]
fn prototype_accessors_and_platform_brands() {
    check(
        "<input id=i>",
        r#"
        const d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');
        d.set.call(i,'test');
        let threw=false;
        try { d.get.call(document.body); } catch(e) { threw=e instanceof TypeError; }
        threw && d.get.call(i)==='test' && 'dataset' in i && 'readyState' in document &&
        'scrollBy' in i && navigator instanceof Navigator && location instanceof Location &&
        history instanceof History && performance instanceof Performance
    "#,
    );
}

#[test]
fn live_form_collections() {
    check(
        "<form id=f><label><input name=a></label><input type=radio name=r value=x checked><input type=radio name=r value=y><select id=s><option>a</option></select></form>",
        r#"
        const list=f.elements.namedItem('r'), labels=f.a.labels, selected=s.selectedOptions;
        list.value='y';
        s.options.add(new Option('b','b'));
        s.selectedIndex=1;
        const ok=list instanceof RadioNodeList && list.value==='y' && f.elements.a===f.a &&
            labels.length===1 && s.length===2 && selected[0].value==='b';
        f.a.parentElement.remove();
        s.options.length=0;
        ok && labels.length===1 && selected.length===0 && s.length===0
    "#,
    );
}

#[test]
fn slot_distribution_event_path_and_sanitizing() {
    check(
        "<div id=h><b slot=x>hi</b></div>",
        r#"
        const root=h.attachShadow({mode:'open'});
        root.innerHTML='<slot name=x></slot>';
        const slot=root.firstChild, b=h.firstChild;
        let seen=0;
        slot.addEventListener('go',e=>{if(e.target===b)seen++});
        h.addEventListener('go',e=>{if(e.target===b)seen++});
        b.dispatchEvent(new Event('go',{bubbles:true}));
        const el=document.createElement('div');
        el.setHTMLUnsafe('<p><template shadowrootmode=open>hello</template></p>');
        const ok=el.firstChild.shadowRoot.getHTML()==='hello';
        el.setHTML('<b onclick="evil()">ok</b><script>bad()</script>');
        ok && seen===2 && b.assignedSlot===slot && slot.assignedElements()[0]===b &&
          el.getHTML()==='<b>ok</b>'
    "#,
    );
}

#[test]
fn activation_and_close_cancellation() {
    check(
        "<button id=b popovertarget=p>open</button><div id=p popover></div><dialog id=d></dialog><details id=a name=g open></details><details id=c name=g></details>",
        r#"
        b.click();
        const open=p.matches(':popover-open');
        document.body.click();
        d.showModal();
        d.addEventListener('cancel',e=>e.preventDefault(),{once:true});
        d.requestClose();
        const kept=d.open;
        d.requestClose('yes');
        c.open=true;
        open && !p.matches(':popover-open') && kept && !d.open && d.returnValue==='yes' && !a.open
    "#,
    );
}

#[test]
fn form_associated_and_customized_elements() {
    check(
        "<form id=f><x-entry name=key id=x></x-entry><button is=custom-button id=b></button></form>",
        r#"
        customElements.define('x-entry', class extends HTMLElement {
          static formAssociated=true;
          constructor(){super();this.i=this.attachInternals()}
        });
        customElements.define('custom-button',class extends HTMLButtonElement {
          connectedCallback(){this.ready=true}
        },{extends:'button'});
        x.i.states.add('ready');
        x.i.setFormValue('v');
        x.i.setValidity({valueMissing:true},'required');
        const invalid=!f.checkValidity() && x.i.validity.valueMissing;
        x.i.setValidity({});
        invalid && f.checkValidity() && b.ready && x.matches(':state(ready)') &&
          new FormData(f).get('key')==='v'
    "#,
    );
}

#[test]
fn event_numbers_files_xpath_and_canvas() {
    check(
        "<input type=file id=i><canvas id=c></canvas>",
        r#"
        const t=new DataTransfer();
        t.items.add(new File(['x'],'x.txt'));
        i.files=t.files;
        t.setData('text','hello');
        const ctx=c.getContext('2d');
        ctx.setTransform(2,0,0,1,3,4);
        const r=document.evaluate('//input[@id="i"]',document,null,XPathResult.FIRST_ORDERED_NODE_TYPE,null);
        r.singleNodeValue===i && ctx.getTransform().e===3 && !ctx.isContextLost() &&
        new ClipboardEvent('paste',{clipboardData:t}).clipboardData.getData('text/plain')==='hello' &&
        i.files[0].name==='x.txt' && new WheelEvent('wheel',{deltaY:-2.5}).deltaY===-2.5 &&
        new PointerEvent('pointerdown',{pressure:0.25}).pressure===0.25
    "#,
    );
}

#[test]
fn declarative_roots_and_shadow_styles() {
    check(
        "<div id=h><template shadowrootmode=open shadowrootserializable><slot></slot></template><b>light</b></div>",
        r#"
        const root=h.shadowRoot, sheet=new CSSStyleSheet();
        sheet.replaceSync('::slotted(b){color:rgb(1,2,3)}');
        root.adoptedStyleSheets=[sheet];
        const html=h.getHTML({serializableShadowRoots:true});
        root.serializable && html.includes('shadowrootmode="open"') &&
          !h.getHTML().includes('template') &&
          getComputedStyle(h.firstChild).color==='rgb(1, 2, 3)' &&
          document.adoptedStyleSheets.length===0
        "#,
    );
}

#[test]
fn pointer_capture_fullscreen_and_window_actions() {
    check(
        "<button id=b>hello</button>",
        r#"
        let events=[];
        b.addEventListener('gotpointercapture',e=>events.push(e.pointerId));
        b.addEventListener('lostpointercapture',e=>events.push(-e.pointerId));
        b.setPointerCapture(7);
        const held=b.hasPointerCapture(7);
        b.releasePointerCapture(7);
        b.requestFullscreen();
        const full=b.matches(':fullscreen') && document.fullscreenElement===b;
        document.exitFullscreen();
        let prints=0;
        onbeforeprint=()=>prints++;
        onafterprint=()=>prints++;
        window.print();
        held && !b.hasPointerCapture(7) && events.join(',')==='7,-7' &&
          full && !document.fullscreenElement && prints===2 &&
          typeof window.origin==='string' && 'onbeforeunload' in window
    "#,
    );
}

#[test]
fn changes_are_coalesced_and_handled_rejections_stay_silent() {
    let mut page = ScriptPage::parse(
        "<body><div id=h></div><details id=d></details>",
        Limits::default(),
    );
    page.evaluate(r#"
        let changes=0, toggles=0, reasons=[];
        const root=h.attachShadow({mode:'open'});
        root.innerHTML='<slot></slot>';
        root.firstChild.onslotchange=()=>changes++;
        h.append('a');h.append('b');
        d.ontoggle=e=>{if(e instanceof ToggleEvent && e.newState==='open')toggles++};
        d.open=true;d.open=false;d.open=true;
        onunhandledrejection=e=>{e.preventDefault();if(e instanceof PromiseRejectionEvent)reasons.push(e.reason)};
        Promise.reject(1).catch(()=>{});
        Promise.reject(2);
    "#).unwrap();
    assert_eq!(
        page.evaluate("changes===1 && toggles===1 && reasons.join(',')==='2'")
            .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn text_and_option_properties() {
    check(
        "<a id=a href=/x>a<b>b</b></a><form id=f><select id=s><option> x \n y </option><optgroup><option id=o label=L value=v>t<script>1</script></option></optgroup></select><textarea id=t></textarea></form><title id=h>T</title>",
        r#"
        const before = a.text === 'ab' && 'text' in a && s.options[0].text === 'x y' &&
            o.text === 't' && o.label === 'L' && s.options[0].label === 'x y' &&
            o.index === 1 && o.form === f && s.type === 'select-one' && t.type === 'textarea' &&
            h.text === 'T';
        a.text = '<i>';
        o.text = 'new';
        o.label = 'M';
        s.multiple = true;
        const single = new Option('z');
        before && a.innerHTML === '&lt;i&gt;' && o.text === 'new' && o.getAttribute('label') === 'M' &&
            s.type === 'select-multiple' && single.index === 0 && single.form === null &&
            document.createElement('area').text === undefined
    "#,
    );
}
