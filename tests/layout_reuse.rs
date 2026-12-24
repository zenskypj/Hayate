//! Layout keeps styles and boxes between renderings. These pages change in
//! arbitrary ways, and `KAZE_LAYOUT_VERIFY` compares every rendering with one
//! that kept nothing.
use hayate::{
    css::{Font, Viewport},
    js::{Limits, ScriptPage, Value},
    layout::{TextMeasurer, TextMetrics},
};

struct Measure;

impl TextMeasurer for Measure {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
        TextMetrics {
            advance: text.chars().count() as f64 * font.size * 0.5,
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
        }
    }
}

const STYLE: &str = r#"
body { margin: 4px; font: 16px/1.25 serif }
.flex { display: flex; gap: 3px } .flex > * { flex: 1 1 30px }
.column { display: flex; flex-direction: column; height: 120px }
.grid { display: grid; grid-template-columns: 1fr auto 40px; gap: 2px }
.float { float: left; width: 40px } .clear { clear: both }
.abs { position: absolute; top: 5px; right: 7px; width: 30% }
.rel { position: relative; left: 3px; z-index: 1 }
.fixed { position: fixed; bottom: 0; height: 10% }
.sticky { position: sticky; top: 0 }
.scroll { overflow: auto; height: 40px } .clip { overflow: hidden }
.inline { display: inline-block; padding: 2px } .none { display: none }
.table { display: table } .cell { display: table-cell; border: 1px solid }
.collapse { border-collapse: collapse } .contents { display: contents }
.columns { column-count: 2 } .percent { height: 50%; width: 50% }
.before::before { content: "<" attr(data-label) ">"; color: red }
.after::after { content: "after"; display: block; height: 7px }
.item { display: list-item; margin-left: 20px } .item::marker { color: blue }
.big { font-size: 24px } .em { width: 5em; margin: 1em 0 }
.transform { transform: translate(4px, 5px) } .fade { opacity: .5; transition: opacity 1s }
.pulse { animation: pulse 1s infinite } @keyframes pulse { from { opacity: 0 }}
.a .b { padding: 3px } .a > .c { margin: 5px } .b + .c { border: 2px solid } .c ~ .d { color: green }
.a:hover .d { height: 9px } .e:first-child { width: 77px } .e:last-child { margin-top: 6px }
.f:nth-child(2n) { padding-left: 11px } .f:nth-last-child(2) .b { height: 13px }
.g:empty { height: 17px } .h:has(> .b) { border-top: 4px solid } .h:has(+ .c) .d { height: 19px }
.i:not(.b) { margin-left: 2px } :is(.j .b, .k) > .c { padding-top: 8px }
input:checked + .b, input:checked ~ .c .d { height: 21px } input:disabled { width: 23px }
input:focus { width: 31px } form:invalid .b { width: 45% } [data-label="2"] .c { width: 60px }
div:only-child { min-height: 5px } p:first-of-type { text-indent: 9px } li:dir(rtl) { padding-right: 6px }
.vertical { writing-mode: vertical-rl } .ratio { aspect-ratio: 2; width: 40px }
.shift { width: calc(sibling-index() * 10px) } .nowrap { white-space: nowrap }
"#;

const SCRIPT: &str = r#"
var state = 1;
function random(n) { state = (state * 48271) % 2147483647; return state % n; }
function pick(list) { return list[random(list.length)]; }
var classes = ("flex column grid float clear abs rel fixed sticky scroll clip inline none table cell collapse " +
  "contents columns percent before after item big em transform fade pulse a b c d e f g h i j k vertical ratio shift nowrap").split(" ");
var tags = "div div div span span p ul li table tbody tr td input b a h2 form fieldset button details summary img bdi select option textarea br svg label".split(" ");
var words = "one two three four five six seven eight nine ten עברית".split(" ");
function text() { var s = ""; for (var i = random(6); i >= 0; i--) s += pick(words) + " "; return s; }
function make(depth) {
  var tag = pick(tags), node = document.createElement(tag);
  while (random(3)) node.classList.add(pick(classes));
  if (tag === "input") node.type = pick(["text", "checkbox", "radio"]);
  if (random(4) === 0) node.setAttribute("data-label", random(4));
  if (depth > 0 && tag !== "input" && tag !== "br" && tag !== "img")
    for (var i = 1 + random(4); i > 0; i--) node.append(random(4) ? make(depth - 1) : text());
  return node;
}
function all() { return document.querySelectorAll("body *:not(script)"); }
function any() { var list = all(); return list.length ? pick(list) : document.body; }
var node, other, op;
function plan() { node = any(); other = any(); op = random(22); }
function step() {
  switch (op) {
    case 0: case 1: node.append(make(2)); break;
    case 2: node.remove(); break;
    case 3: case 4: case 5: node.classList.toggle(pick(classes)); break;
    case 6: node.append(text()); break;
    case 7: if (node.firstChild && node.firstChild.nodeType === 3) node.firstChild.data = text(); break;
    case 8: node.style.width = random(200) + "px"; break;
    case 9: node.style.cssText = pick(["", "color:red", "height:30px", "margin:3px", "display:block", "float:right", "font-size:20px"]); break;
    case 10: node.setAttribute("data-label", random(4)); break;
    case 11: if (!node.contains(other) && other.parentNode) other.parentNode.insertBefore(node, other); break;
    case 12: node.id = "n" + random(5); break;
    case 13: document.querySelectorAll("input").forEach(function (item) { if (!random(3)) item.checked = !item.checked; }); break;
    case 14: document.querySelectorAll("input").forEach(function (item) { if (!random(3)) item.value = pick(words); }); break;
    case 15: var list = document.querySelectorAll("input,button"); if (list.length) pick(list).focus(); break;
    case 16: node.toggleAttribute(pick(["disabled", "hidden", "open", "required", "checked", "inert"])); break;
    case 17: node.dir = pick(["", "rtl", "ltr", "auto"]); break;
    case 18: if (!node.contains(document.body)) node.replaceWith(make(3)); break;
    case 19: document.body.append(make(3)); break;
    case 20: document.body.className = pick(["", "a", "h", "big", "j"]); break;
    case 21: node.innerHTML = "<p>" + text() + "</p><p class='" + pick(classes) + "'>" + text() + "</p>"; break;
  }
}
function start(seed) { state = seed * 7919 + 12345; for (var i = 0; i < 25; i++) document.body.append(make(4)); }
"#;

/// Each page uses other rules. A single selector that concerns every element
/// would otherwise hide mistakes in all the others.
fn style(seed: u64) -> String {
    let mut state = seed;
    STYLE
        .split_inclusive('}')
        .filter(|rule| {
            state = (state * 48271 + 11) % 2147483647;
            rule.contains("body") || rule.contains("@") || state / 7 % 5 < 3
        })
        .collect::<String>()
        .replace("} }", "}}")
}

#[test]
fn reused_layouts_match_complete_layouts() {
    unsafe { std::env::set_var("KAZE_LAYOUT_VERIFY", "1") };
    let seeds: u64 = std::env::var("LAYOUT_REUSE_SEEDS").map_or(24, |value| value.parse().unwrap());
    let steps: u64 = std::env::var("LAYOUT_REUSE_STEPS").map_or(60, |value| value.parse().unwrap());
    let first: u64 = std::env::var("LAYOUT_REUSE_FIRST").map_or(1, |value| value.parse().unwrap());
    let viewport = Viewport {
        width: 400.,
        height: 300.,
    };
    let next = std::sync::atomic::AtomicU64::new(first);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    loop {
                        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if seed >= first + seeds {
                            break;
                        }
                        let mut page = ScriptPage::parse(
                            &format!(
                                "<!doctype html><style>{}</style><body><script>{SCRIPT}</script>",
                                style(seed)
                            ),
                            Limits::default(),
                        );
                        page.evaluate(&format!("start({seed})")).unwrap();
                        for step in 0..steps {
                            // A stack overflow leaves no other trace of the page.
                            if let Ok(path) = std::env::var("LAYOUT_REUSE_DUMP") {
                                let html =
                                    page.evaluate("document.documentElement.outerHTML").unwrap();
                                let Value::String(html) = html else { panic!() };
                                std::fs::write(
                                    path,
                                    format!("<!doctype html>{}", html.to_string_lossy()),
                                )
                                .unwrap();
                            }
                            let result =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    page.render_layout(viewport, &mut Measure);
                                    // An unchanged page must keep everything.
                                    page.render_layout(viewport, &mut Measure);
                                }));
                            if result.is_err() {
                                let html = page.evaluate(
                                    "document.body.innerHTML.replace(/<script.*?<\\/script>/s, '')",
                                );
                                panic!("seed {seed}, step {step}: {html:?}");
                            }
                            for _ in 0..=step % 3 {
                                page.evaluate("plan(); step()").unwrap();
                            }
                        }
                    }
                })
                .unwrap();
        }
    });
}

#[test]
fn a_positioned_checkbox_inside_static_wrappers_is_placed_once() {
    let mut page = ScriptPage::parse(
        "<!doctype html><style>body{margin:0}label{position:relative;display:block;height:40px}\
         input{position:absolute;top:50%;left:10px;margin:0}</style>\
         <label><span><b><input type=checkbox checked></b></span></label>",
        Limits::default(),
    );
    let viewport = Viewport {
        width: 400.,
        height: 300.,
    };
    let layout = page.render_layout(viewport, &mut Measure);
    let boxes: Vec<_> = layout
        .fragments()
        .filter(|(_, fragment)| {
            fragment
                .node
                .is_some_and(|node| page.document().node(node).name() == Some("input"))
        })
        .map(|(rect, _)| [rect.x, rect.y])
        .collect();
    assert_eq!(boxes[0], [10., 20.]);
    assert!(boxes.len() < 5, "{boxes:?}");
}

/// One change per way in which a rule can depend on another element. Nothing
/// else on the page changes, so a missed dependency cannot hide.
#[test]
fn distant_changes_reach_the_elements_that_depend_on_them() {
    unsafe { std::env::set_var("KAZE_LAYOUT_VERIFY", "1") };
    let cases = [
        (
            ":popover-open + b{width:9px}",
            "<p><i id=p popover></i><b id=t></b></p>",
            "p.showPopover()",
        ),
        (
            ":fullscreen + b{width:9px}",
            "<p><i id=p></i><b id=t></b></p>",
            "p.requestFullscreen()",
        ),
        (
            ":state(active) + b{width:9px}",
            "<p><x-state id=p></x-state><b id=t></b></p>",
            "customElements.define('x-state',class extends HTMLElement{}); p.attachInternals().states.add('active')",
        ),
        (
            "form:invalid b{width:9px}",
            "<form><x-ctrl id=p></x-ctrl><b id=t></b></form>",
            "customElements.define('x-ctrl',class extends HTMLElement{static formAssociated=true}); p.attachInternals().setValidity({customError:true},'missing')",
        ),
        (
            "details[open] + b{width:9px}",
            "<details id=p></details><b id=t></b>",
            "p.open=true",
        ),
        (
            "",
            "<div id=p><b slot=x style='width:9px'></b></div>",
            "p.attachShadow({mode:'open'}).innerHTML='<slot name=y></slot>'",
        ),
        (
            ":user-invalid + b{width:9px}",
            "<form id=p><input required><b id=t></b></form>",
            "p.requestSubmit()",
        ),
        (
            "",
            "<div id=p><b slot=x>content</b></div>",
            "let root=p.attachShadow({mode:'open'}); root.innerHTML='<slot name=x></slot>'; let sheet=new CSSStyleSheet(); sheet.replaceSync('::slotted(b){height:41px!important}'); root.adoptedStyleSheets=[sheet]",
        ),
        // Position among siblings.
        (
            "i:first-child{width:9px}",
            "<p id=p><i id=t></i></p>",
            "p.prepend(document.createElement('b'))",
        ),
        (
            "i:last-child{width:9px}",
            "<p id=p><i id=t></i></p>",
            "p.append(document.createElement('b'))",
        ),
        (
            "i:only-of-type{width:9px}",
            "<p id=p><i id=t></i></p>",
            "p.append(document.createElement('i'))",
        ),
        (
            "i:nth-child(2) b{width:9px}",
            "<p id=p><u></u><i><b id=t></b></i></p>",
            "p.firstChild.remove()",
        ),
        (
            "i:nth-child(1 of .x){width:9px}",
            "<p id=p><u></u><i id=t class=x></i></p>",
            "p.firstChild.className='x'",
        ),
        ("i:empty{width:9px}", "<p><i id=t></i></p>", "t.append('x')"),
        (
            "i:empty{width:9px}",
            "<p><i id=t>x</i></p>",
            "t.firstChild.data=''",
        ),
        (
            "i:empty + b{width:9px}",
            "<p><i id=p></i><b id=t></b></p>",
            "p.append('x')",
        ),
        (
            "i{width:calc(sibling-index() * 9px)}",
            "<p id=p><u></u><i id=t></i></p>",
            "p.firstChild.remove()",
        ),
        // Names on siblings and ancestors.
        (
            ".x + i{width:9px}",
            "<p><u id=p></u><i id=t></i></p>",
            "p.className='x'",
        ),
        (
            ".x ~ i b{width:9px}",
            "<p><u id=p></u><u></u><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        (
            ".x b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        (
            ".x b{width:9px}",
            "<p id=p class='x y'><i><b id=t></b></i></p>",
            "p.className='y'",
        ),
        (
            "#x b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.id='x'",
        ),
        (
            "[data-x='1'] b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.dataset.x=1",
        ),
        (
            "[class*=x] b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='axa'",
        ),
        (
            "[style] b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.style.color='red'",
        ),
        (
            ":is(.x i, u) b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        (
            "p:not(.x) b{width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        (
            ".x{& i{b{width:9px}}}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        // Relations towards descendants and following siblings.
        (
            "p:has(.x){height:9px}",
            "<p id=t><i><b id=p></b></i></p>",
            "p.className='x'",
        ),
        (
            "p:has(.x) u{width:9px}",
            "<p><i><b id=p></b></i><u id=t></u></p>",
            "p.className='x'",
        ),
        (
            "p:has(+ .x){height:9px}",
            "<p id=t></p><p id=p></p>",
            "p.className='x'",
        ),
        (
            "p:has(:checked){height:9px}",
            "<p id=t><input id=p type=checkbox></p>",
            "p.checked=true",
        ),
        (
            "p:has(:checked) + div{height:9px}",
            "<p><input id=p type=checkbox></p><div id=t></div>",
            "p.checked=true",
        ),
        // Form state, focus and direction.
        (
            ":checked + b{width:9px}",
            "<p><input id=p type=checkbox><b id=t></b></p>",
            "p.checked=true",
        ),
        (
            ":checked + b{width:9px}",
            "<p><input name=n type=radio checked><b id=t></b><input name=n id=p type=radio></p>",
            "p.checked=true",
        ),
        (
            ":focus b{width:9px}",
            "<p id=p tabindex=0><i><input id=q></i><b id=t></b></p>",
            "q.focus();p.focus()",
        ),
        (
            ":focus-visible{height:9px}",
            "<p><input id=p></p>",
            "p.focus()",
        ),
        (
            ":focus-visible + b{width:9px}",
            "<p><input id=p><b id=t></b></p>",
            "p.focus()",
        ),
        (
            ":popover-open + b{width:9px}",
            "<p><i id=p popover></i><b id=t></b></p>",
            "p.showPopover()",
        ),
        (
            ":modal + b{width:9px}",
            "<div><dialog id=p></dialog><b id=t></b></div>",
            "p.showModal()",
        ),
        (
            ":focus-within b{width:9px}",
            "<p><i><input id=p></i><b id=t></b></p>",
            "p.focus()",
        ),
        (
            "form:invalid b{width:9px}",
            "<form><b id=t></b><input id=p required></form>",
            "p.value='x'",
        ),
        (
            "input:disabled{width:9px}",
            "<fieldset id=p><input id=t></fieldset>",
            "p.disabled=true",
        ),
        (
            "input:placeholder-shown + b{width:9px}",
            "<input id=p placeholder=x><b id=t></b>",
            "p.value='x'",
        ),
        (
            "b:dir(rtl){width:9px}",
            "<p id=p dir=auto><b id=t>x</b></p>",
            "p.prepend('א')",
        ),
        (
            "option:checked{color:red}",
            "<select id=p size=3><option>a<option>b</select><b id=t></b>",
            "p.selectedIndex=1",
        ),
        (
            "b:lang(ja){width:9px}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.lang='ja'",
        ),
        // Presentational attributes.
        (
            "",
            "<table id=p><tr><td id=t>x</td></tr></table>",
            "p.cellPadding=9",
        ),
        (
            "",
            "<table id=p><tr><td id=t>x</td></tr></table>",
            "p.setAttribute('border', 9)",
        ),
        (
            "",
            "<p><a id=t href=x>x</a></p>",
            "document.body.setAttribute('link', 'red')",
        ),
        // Inherited values and generated content.
        (
            "",
            "<p id=p><i><b id=t>x</b></i></p>",
            "p.style.fontSize='40px'",
        ),
        (
            "b{width:2rem}",
            "<p><i><b id=t></b></i></p>",
            "document.documentElement.style.fontSize='40px'",
        ),
        (
            "b::before{content:attr(title)}",
            "<p><b id=t></b></p>",
            "t.title='x'",
        ),
        (
            ".x b::after{content:'x'}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.className='x'",
        ),
        (
            "b{width:var(--w)}",
            "<p id=p><i><b id=t></b></i></p>",
            "p.style.setProperty('--w', '9px')",
        ),
        (
            "p{display:none}.x{display:block}.y b{width:9px}",
            "<div id=q><p id=p><b id=t></b></p></div>",
            "p.className='x';q.className='y'",
        ),
    ];
    check(&cases);
}

/// Every change must show, and must show the same as in a new layout.
fn check(cases: &[(&str, &str, &str)]) {
    unsafe { std::env::set_var("KAZE_LAYOUT_VERIFY", "1") };
    let viewport = Viewport {
        width: 400.,
        height: 300.,
    };
    let mut unnoticed = Vec::new();
    for (style, body, change) in cases {
        let mut page = ScriptPage::parse(
            &format!(
                "<!doctype html><style>b,i,u{{display:inline-block;height:3px}}{style}</style><body>{body}"
            ),
            Limits::default(),
        );
        let shown = |page: &mut ScriptPage| {
            let page = page.render_layout(viewport, &mut Measure);
            format!(
                "{:?}",
                page.fragments()
                    .map(|(rect, f)| (rect, &f.kind))
                    .collect::<Vec<_>>()
            )
        };
        let before = shown(&mut page);
        page.evaluate(change).unwrap();
        let after = shown(&mut page);
        if before == after {
            unnoticed.push((style, body, change));
        }
        for width in [300., 400.] {
            page.render_layout(Viewport { width, ..viewport }, &mut Measure);
        }
    }
    assert!(unnoticed.is_empty(), "no effect: {unnoticed:#?}");
}

#[test]
fn boxes_notice_everything_their_layout_reads() {
    let mut cases = Vec::new();
    // Parents, and ancestors that contain positioned boxes.
    let nested = "<div id=p style='width:90px;height:50px'><div><div><b></b></div></div></div>";
    let below = "<div style='position:relative'><div id=p style='height:20px'><div><b></b></div></div></div>";
    let absolute = "b{position:absolute;width:50%;height:9px;top:5px}";
    cases.extend([
        (
            "b{width:20px;flex:none;z-index:2}",
            "<div id=p style='width:99px'><b>x</b></div>",
            "p.style.display='flex'",
        ),
        (absolute, nested, "p.style.position='relative'"),
        (absolute, nested, "p.style.transform='translate(3px)'"),
        (
            "b{position:fixed;width:50%;height:9px;top:5px}",
            nested,
            "p.style.transform='translate(3px)'",
        ),
        (absolute, below, "p.style.overflow='hidden'"),
        (
            "b{position:absolute;bottom:0;height:9px}#p{position:relative}",
            nested,
            "p.style.height='80px'",
        ),
        (
            "b{position:absolute;right:0;width:9px}#p{position:relative}",
            nested,
            "p.style.width='80px'",
        ),
        (
            "b{position:sticky;top:0;display:block}",
            nested,
            "p.style.overflow='auto'",
        ),
        // The window changes size after each of these changes.
        (
            "b{position:fixed;width:50%;height:9px;right:0}",
            nested,
            "p.append('x')",
        ),
        (
            "b{position:absolute;width:50%;height:9px;right:0}",
            nested,
            "p.append('x')",
        ),
        (
            "b{position:relative;z-index:1}",
            nested,
            "p.style.isolation='isolate'",
        ),
        ("div div{height:50%}", nested, "p.style.height='80px'"),
        (
            "",
            "<div id=p style='display:none'><div><b>x</b></div></div>",
            "p.style.display='block'",
        ),
        (
            "",
            "<div><div id=p><b>x</b></div></div>",
            "p.style.display='none'",
        ),
    ]);
    // Neighbours: floats, collapsed margins and borders, tracks and scrollbars.
    let float = "<b id=p></b><div><div>one two three four five six seven eight nine ten eleven twelve</div></div>";
    let scroll = "<div style='overflow:auto;height:40px;width:90px'><div><div>one two</div></div><b id=p></b></div>";
    let table = "<table style='border-collapse:collapse'><tr><td id=p>a<td><div>x</div></table>";
    cases.extend([
        ("b{float:left;width:50px;height:30px}", float, "p.style.width='90px'"),
        ("b{float:left;width:50px;height:30px}", float, "p.style.height='9px'"),
        ("b{float:left;width:50px;height:30px}", float, "p.style.float='right'"),
        ("b{float:left;width:50px;height:30px}", float, "p.remove()"),
        ("b{width:50px;height:30px}", float, "p.style.float='left'"),
        ("b{float:left;width:50px;height:30px}div div{clear:left}", float, "p.style.height='9px'"),
        ("b{float:left;width:50px;height:30px}div div{overflow:hidden}", float, "p.style.width='90px'"),
        ("b{float:left;width:50px;height:30px}div div{margin-top:-9px}div{padding-top:32px}", float, "p.style.height='40px'"),
        ("b{display:block;height:9px}div{height:auto}", scroll, "p.style.height='99px'"),
        ("b{display:block;height:99px}", scroll, "p.style.height='9px'"),
        ("td{border:1px solid}", table, "p.style.border='9px solid'"),
        ("td{border:1px solid}", table, "p.parentNode.style.border='9px solid'"),
        ("div{margin:5px 0}", "<div><div><div id=p>x</div></div></div>", "p.style.marginTop='30px'"),
        ("div{margin:5px 0}", "<div><div><div id=p>x</div></div></div><div>y</div>", "p.style.marginBottom='30px'"),
        ("div{display:grid;grid-template-columns:20px 30px}p{display:grid;grid-column:1/3;grid-template-columns:subgrid}", "<div id=p><p><b>x</b><b>y</b></p></div>", "p.style.gridTemplateColumns='40px 30px'"),
        ("div{display:grid;width:99px;grid-template-columns:auto 1fr}p{display:grid;grid-column:1/3;grid-template-columns:subgrid}", "<div><i id=p>x</i><i>y</i><p><b>x</b><b>y</b></p></div>", "p.style.width='50px'"),
        ("td{border:1px solid;height:20px}table{border-collapse:collapse}", "<table><tr><td id=p>x</td></tr><tr><td>x</td></tr></table>", "p.style.borderBottom='9px solid'"),
        ("div{display:grid;grid-template-columns:auto auto}", "<div><p>x</p><p id=p>y</p></div>", "p.append('long long')"),
        ("div{display:flex}p{flex:1 1 auto}", "<div><p>x<i></i></p><p id=p>y</p></div>", "p.append('long long')"),
    ]);
    // Numbers, markers and generated boxes.
    let list = "<ol id=p><li><b>a</b><li><b>b</b></ol>";
    cases.extend([
        ("", list, "p.start=5"),
        ("", list, "p.reversed=true"),
        ("", list, "p.firstChild.value=7"),
        ("", list, "p.firstChild.remove()"),
        ("", list, "p.prepend(document.createElement('li'))"),
        ("li{list-style-position:inside}", list, "p.start=500"),
        (".x li::marker{content:'zz'}", list, "p.className='x'"),
        (
            "b::before{content:'a'}",
            "<p id=p><b></b></p><p><b></b></p>",
            "p.prepend(document.createElement('b'))",
        ),
        (
            "b::before{content:'a'}.x::before{content:'b'}",
            "<p><b id=p></b></p><p><b></b></p>",
            "p.className='x'",
        ),
        (
            "b::before{content:'a'}.x::before{content:none}",
            "<p><b id=p></b></p><p><b></b></p>",
            "p.className='x'",
        ),
        (
            "b::before{content:'a';position:absolute;right:0}#p{width:90px}",
            "<div id=p><p><b></b></p></div>",
            "p.style.position='relative'",
        ),
        (
            "b{display:table-cell}",
            "<p><b>x</b></p><p id=p><b>y</b></p>",
            "p.append(document.createElement('b'))",
        ),
        (
            "b{display:table-cell}",
            "<p id=p><b>x</b></p><p><b>y</b></p>",
            "p.className='x';p.firstChild.style.display='block'",
        ),
    ]);
    // Controls, images and artwork.
    let artwork = "<p><svg width=9 height=9><use href=#s></use></svg></p><svg width=1 height=1><symbol id=s viewBox='0 0 9 9'><path id=p d='M0 0H9V9H0z'/></symbol></svg>";
    cases.extend([
        ("", "<p><input id=p value=a></p>", "p.value='b'"),
        ("", "<p><input id=p value=a></p>", "p.focus()"),
        ("", "<p><input id=p value=abc></p>", "p.type='password'"),
        ("", "<p><input id=p type=checkbox></p>", "p.checked=true"),
        (
            "",
            "<p><input id=p type=checkbox></p>",
            "p.indeterminate=true",
        ),
        (
            "",
            "<p><input name=n type=radio checked><input name=n id=p type=radio></p>",
            "p.checked=true",
        ),
        ("", "<p><textarea id=p>a</textarea></p>", "p.value='b'"),
        (
            "",
            "<p><textarea id=p>a</textarea></p>",
            "p.firstChild.data='b'",
        ),
        (
            "",
            "<p><select id=p><option>a<option>b</select></p>",
            "p.selectedIndex=1",
        ),
        (
            "",
            "<p><select><option id=p>a<option>b</select></p>",
            "p.textContent='c'",
        ),
        (
            "",
            "<p><select size=3><option>a<option id=p>b</select></p>",
            "p.selected=true",
        ),
        (
            ".x input::placeholder{color:red}",
            "<p id=p><input placeholder=a></p>",
            "p.className='x'",
        ),
        (
            ".x::placeholder{color:red}",
            "<p><input id=p placeholder=a></p>",
            "p.className='x'",
        ),
        ("", "<p><input id=p placeholder=a></p>", "p.placeholder='b'"),
        ("", "<p><img id=p alt=a></p>", "p.alt='b'"),
        ("", "<p><img id=p width=9 height=9></p>", "p.width=20"),
        (
            "",
            "<p><canvas id=p width=2 height=2></canvas></p>",
            "p.getContext('2d').fillRect(0,0,1,1)",
        ),
        (
            "",
            "<p><canvas id=p width=2 height=2></canvas></p>",
            "p.width=4",
        ),
        (
            "",
            "<details id=p><summary>a</summary><b>b</b></details>",
            "p.open=true",
        ),
        ("", artwork, "p.setAttribute('fill', 'red')"),
        (
            "svg{color:red}path{fill:currentColor}",
            artwork,
            "p.setAttribute('style', 'fill:blue')",
        ),
        (".x path{fill:red}", artwork, "document.body.className='x'"),
        (
            "path{transform-origin:0 0}.x path{transform:translate(3px,0)}",
            artwork,
            "document.body.className='x'",
        ),
        (
            "path{transform:rotate(9deg)}",
            artwork,
            "p.style.transformOrigin='4px 4px'",
        ),
    ]);
    // Boxes of inline elements, which hold positioned boxes as well.
    let inline = "<div id=q style='width:90px'><div>aa <span id=p>bb <em>cc</em> dd ee ff<b></b></span> gg</div></div>";
    cases.extend([
        (".x{background:red}", inline, "p.className='x'"),
        (
            "span{border:1px solid}",
            inline,
            "p.style.borderColor='red'",
        ),
        (
            "em{padding:0 2px;background:red}",
            inline,
            "p.style.fontSize='30px'",
        ),
        (
            "em{padding:0 5%;background:red}",
            inline,
            "q.style.width='70px'",
        ),
        (
            "em{position:relative;left:5%}",
            inline,
            "q.style.width='70px'",
        ),
        (
            "em{position:relative;top:50%}div div{height:40px}",
            inline,
            "p.parentNode.style.height='80px'",
        ),
        ("em{background:currentColor}", inline, "p.style.color='red'"),
        (
            "em{background:red}",
            inline,
            "p.firstChild.data='bbbbbbbbbb '",
        ),
        (
            "em{background:red}",
            inline,
            "p.style.direction='rtl';p.style.unicodeBidi='bidi-override'",
        ),
        ("span{opacity:.5}", inline, "p.style.opacity=.7"),
        (
            ".x{position:relative}b{position:absolute;right:0;width:9px}",
            inline,
            "p.className='x'",
        ),
        (
            "span{position:relative}b{position:absolute;left:0;width:9px}",
            inline,
            "p.parentNode.firstChild.data='aaaaaa '",
        ),
        (
            "span{position:relative}b{position:absolute;bottom:0;width:9px}",
            inline,
            "q.style.width='50px'",
        ),
        ("", inline, "p.lastChild.style.height='20px'"),
    ]);
    check(&cases);
}
