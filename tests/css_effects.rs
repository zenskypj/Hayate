//! Computed values and behavior of the paint related CSS modules.
use hayate::js::{Limits, ScriptPage};

fn passes(html: &str) {
    let page = ScriptPage::parse(html, Limits::default());
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn effects_serialize_their_computed_values() {
    passes(
        r#"<!doctype html><div id=a style="color: rgb(0, 0, 9)"></div><script>
        const style = getComputedStyle(a);
        for (const [name, value, expected] of [
            ['text-shadow', '1px 2px', 'rgb(0, 0, 9) 1px 2px 0px'],
            ['filter', 'blur(2px) contrast(50%)', 'blur(2px) contrast(0.5)'],
            ['backdrop-filter', 'blur(4px)', 'blur(4px)'],
            ['clip-path', 'polygon(0 0, 10px 10px, 0 50%)', 'polygon(0px 0px, 10px 10px, 0px 50%)'],
            ['clip-path', 'bogus(1px)', 'none'],
            ['will-change', 'transform, opacity', 'transform, opacity'],
            ['will-change', 'none', 'auto'],
            ['transition-timing-function', 'linear(0, .5 20%, 1)', 'linear(0 0%, 0.5 20%, 1 100%)'],
            ['transition-timing-function', 'steps(3, jump-none)', 'steps(3, jump-none)'],
            ['transition-timing-function', 'steps(1, jump-none)', 'ease'],
            ['transition-behavior', 'allow-discrete', 'allow-discrete'],
            ['animation-name', 'x, y', 'x, y'],
            ['animation', 'x 1s, y 2s linear', undefined],
            ['offset-distance', '25%', '25%'],
            ['shape-outside', 'circle(50%)', undefined],
            ['zoom', '150%', '1.5'],
            ['box-shadow', 'inset 1px 2px 3px red', 'rgb(255, 0, 0) 1px 2px 3px 0px inset'],
            ['box-shadow', '0 0 #000, inset 0 1px blue', 'rgb(0, 0, 0) 0px 0px 0px 0px, rgb(0, 0, 255) 0px 1px 0px 0px inset'],
            ['box-shadow', 'inset 1px 1px inset', 'none'],
        ]) {
            a.style.cssText = 'color: rgb(0, 0, 9)';
            a.style.setProperty(name, value);
            const actual = style.getPropertyValue(name);
            if (expected === undefined ? actual === 'none' || !CSS.supports(name, value)
                : actual !== expected && !(expected === 'ease' && actual.startsWith('cubic-bezier')))
                throw name + ': ' + value + ' became ' + actual;
        }
        a.style.cssText = 'width: 100px; height: 100px; transform: rotateX(90deg)';
        if (!style.transform.startsWith('matrix3d(')) throw style.transform;
        a.style.transform = 'translate3d(1px, 2px, 0)';
        if (style.transform !== 'matrix(1, 0, 0, 1, 1, 2)') throw style.transform;
        </script>"#,
    );
}

#[test]
fn typed_attributes_and_zoom_reach_used_lengths() {
    passes(
        r#"<!doctype html><style>
            #a { width: attr(data-width px, 10px); --copy: attr(data-width type(<number>), 1);
                height: calc(var(--copy) * 1px); margin-left: attr(data-none type(<length>), 7px);
                color: attr(data-color type(<color>), red) }
            #outer { zoom: 2 } #inner { width: 10px; font-size: 10px; height: 1em; padding-left: 1rem }
        </style>
        <div id=a data-width=40 data-color="rgb(1, 2, 3)"></div>
        <div id=outer><div id=inner></div></div><script>
        const style = getComputedStyle(a);
        const check = (actual, expected) => {
            if (actual !== expected) throw actual + ' is not ' + expected;
        };
        check(style.width, '40px');
        check(style.height, '40px');
        check(style.marginLeft, '7px');
        check(style.color, 'rgb(1, 2, 3)');
        a.dataset.width = 'x';
        check(style.width, '10px');
        a.dataset.width = 25;
        check(style.width, '25px');
        const box = inner.getBoundingClientRect();
        check(box.width, 20 + 32);
        check(box.height, 20);
        </script>"#,
    );
}

#[test]
fn scoped_rules_stay_inside_and_the_closest_root_wins() {
    passes(
        r#"<!doctype html><style>
            @scope (.light) { p { color: rgb(1, 1, 1) } :scope { margin-top: 3px } }
            @scope (.dark) { p { color: rgb(2, 2, 2) } }
            @scope (.card) to (.slot) { i { color: rgb(3, 3, 3) } > b { color: rgb(4, 4, 4) } }
        </style>
        <p id=out>o</p>
        <div class=light id=light><p id=one>1</p><div class=dark><p id=two>2</p>
            <div class=light><p id=three>3</p></div></div></div>
        <div class=card><i id=four>4</i><b id=five>5</b><div><b id=six>6</b></div>
            <div class=slot><i id=seven>7</i></div></div><script>
        const color = (node) => getComputedStyle(node).color;
        const check = (node, expected) => {
            if (color(node) !== expected) throw node.id + ': ' + color(node);
        };
        check(out, 'rgb(0, 0, 0)');
        check(one, 'rgb(1, 1, 1)');
        check(two, 'rgb(2, 2, 2)');
        check(three, 'rgb(1, 1, 1)');
        check(four, 'rgb(3, 3, 3)');
        check(five, 'rgb(4, 4, 4)');
        check(six, 'rgb(0, 0, 0)');
        check(seven, 'rgb(0, 0, 0)');
        if (getComputedStyle(light).marginTop !== '3px') throw 'root';
        document.querySelector('.slot').className = '';
        check(seven, 'rgb(3, 3, 3)');
        </script>"#,
    );
}

#[test]
fn lines_follow_the_shape_of_a_float() {
    passes(
        r#"<!doctype html><style>
            body { margin: 0; font: 10px/10px monospace; width: 300px }
            #a { float: left; width: 100px; height: 100px; shape-outside: polygon(0 0, 100% 100%, 0 100%) }
        </style><div id=a></div><div id=text></div><script>
        text.innerHTML = Array.from({length: 9}, (_, i) => `<span id=s${i}>x</span>`).join('<br>');
        const left = (i) => document.getElementById('s' + i).getBoundingClientRect().left;
        for (let i = 1; i < 9; i++)
            if (!(left(i) > left(i - 1) + 5 && left(i) < 100)) throw i + ': ' + left(i);
        // Text stays clear of the shape down to the bottom of each line.
        if (Math.abs(left(0) - 10) > 1) throw 'first: ' + left(0);
        a.style.shapeOutside = 'none';
        if (left(0) !== 100) throw 'rectangle: ' + left(0);
        </script>"#,
    );
}

#[test]
fn boxes_move_along_a_path() {
    passes(
        r#"<!doctype html><style>body { margin: 0 }
            #a { width: 20px; height: 20px; offset-path: path('M 0 0 H 100 V 100'); offset-distance: 25% }
        </style><div id=a></div><script>
        const at = () => { const r = a.getBoundingClientRect(); return [r.left + 10, r.top + 10].map(Math.round).join(); };
        if (at() !== '50,0') throw at();
        a.style.offsetDistance = '75%';
        if (at() !== '100,50') throw at();
        </script>"#,
    );
}

#[test]
fn hosts_match_by_selector_and_context() {
    passes(
        r#"<!doctype html><section class=dark><x-card id=a class=big open></x-card></section><x-card id=b></x-card><script>
        for (const host of [a, b]) {
            host.attachShadow({ mode: 'open' }).innerHTML = `<style>
                :host { display: block; width: 10px } :host(.big) { width: 20px }
                :host([open]) > p { width: 30px } :host([open]) i { width: 7px; display: block }
                :host-context(.dark) p { height: 40px } p { width: 5px; height: 6px; margin: 0 }
                :host(.missing) p { width: 99px }
            </style><p><i></i></p><div><p></p></div>`;
        }
        const size = (host, selector, name) =>
            getComputedStyle(selector ? host.shadowRoot.querySelector(selector) : host)[name];
        const check = (actual, expected) => {
            if (actual !== expected) throw new Error(actual + ' is not ' + expected);
        };
        check(size(a, '', 'width'), '20px');
        check(size(b, '', 'width'), '10px');
        check(size(a, 'p', 'width'), '30px');
        check(size(a, 'div p', 'width'), '5px');
        check(size(b, 'p', 'width'), '5px');
        check(size(a, 'i', 'width'), '7px');
        check(size(a, 'p', 'height'), '40px');
        check(size(b, 'p', 'height'), '6px');
        a.classList.remove('big');
        a.removeAttribute('open');
        check(size(a, '', 'width'), '10px');
        check(size(a, 'p', 'width'), '5px');
        document.querySelector('section').className = '';
        check(size(a, 'p', 'height'), '6px');
        for (const selector of [':host', ':host(.a)', ':host-context(.a)', '::backdrop', '::file-selector-button'])
            check(CSS.supports(`selector(${selector})`), true);
        check(CSS.supports('selector(:host(.a .b))'), false);
        </script>"#,
    );
}

#[test]
fn a_backdrop_covers_the_page_below_its_dialog() {
    passes(
        r#"<!doctype html><button id=below style="position: absolute; left: 0; top: 0; width: 50px; height: 50px"></button>
        <dialog id=box style="width: 40px; height: 40px">text</dialog><script>
        const at = () => document.elementFromPoint(10, 10).id;
        if (at() !== 'below') throw 'closed: ' + at();
        box.show();
        if (at() !== 'below') throw 'not modal: ' + at();
        box.close();
        box.showModal();
        if (at() !== 'box') throw 'modal: ' + at();
        const { width, left } = box.getBoundingClientRect();
        if (width !== 78 || left < 50) throw 'the backdrop is not part of the box: ' + width;
        box.close();
        if (at() !== 'below') throw 'closed again: ' + at();
        </script>"#,
    );
}
