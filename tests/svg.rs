//! Geometry and hit testing of inline SVG artwork and of text ranges.
use hayate::js::{Limits, ScriptPage, Value};

fn evaluate(html: &str, script: &str) -> String {
    let mut page = ScriptPage::parse(html, Limits::default());
    match page.evaluate(script).unwrap() {
        Value::String(text) => text.to_string_lossy(),
        other => format!("{other:?}"),
    }
}

const DRAWING: &str = "<!doctype html><style>body{margin:8px}</style>\
    <svg id=s width=300 height=150 viewBox='0 0 600 300'><g id=g transform='translate(20,30)'>\
    <rect id=r x=10 y=20 width=200 height=100 /><circle id=c cx=300 cy=60 r=40 /></g>\
    <path id=p d='M10 250H110V200' fill=none stroke=red stroke-width=8 />\
    <text id=t x=350 y=250 font-size=40>Label</text></svg>";

#[test]
fn elements_report_boxes_matrices_and_lengths() {
    let result = evaluate(
        DRAWING,
        "(() => {
            const f = r => [r.x, r.y, r.width, r.height].map(Math.round).join(' ');
            const m = r.getScreenCTM();
            const point = Object.assign(s.createSVGPoint(), {x: 23, y: 33}).matrixTransform(m.inverse());
            return [f(r.getBBox()), f(g.getBBox()), f(r.getBoundingClientRect()), f(c.getBoundingClientRect()),
                [m.a, m.e, m.f].join(' '), [point.x, point.y].map(Math.round).join(' '),
                p.getTotalLength(), f({x: p.getPointAtLength(120).x, y: p.getPointAtLength(120).y, width: 0, height: 0}),
                t.getComputedTextLength() > 50 && t.getBBox().y < 250].join('|');
        })()",
    );
    assert_eq!(
        result,
        "10 20 200 100|10 20 330 100|23 33 100 50|148 33 40 40|0.5 18 23|10 20|150|110 230 0 0|true"
    );
}

#[test]
fn points_hit_the_shapes_and_not_their_surroundings() {
    let result = evaluate(
        DRAWING,
        "[[30,40],[168,53],[290,20],[40,133],[40,120],[190,128]].map(([x, y]) => document.elementFromPoint(x, y).id).join()",
    );
    assert_eq!(result, "r,c,s,p,s,t");
}

#[test]
fn interfaces_and_animated_values_follow_the_elements() {
    let result = evaluate(
        DRAWING,
        "(() => {
            const list = g.transform.baseVal;
            const matrix = list.consolidate().matrix;
            r.width.baseVal.value = 50;
            return [r instanceof SVGRectElement && r instanceof SVGGeometryElement && r instanceof SVGElement,
                r instanceof SVGPathElement, g.constructor.name, matrix.e, matrix.f, list.numberOfItems,
                r.getAttribute('width'), s.viewBox.baseVal.width, r.ownerSVGElement.id].join();
        })()",
    );
    assert_eq!(result, "true,false,SVGGElement,20,30,1,50,600,s");
}

#[test]
fn ranges_measure_the_selected_text() {
    let result = evaluate(
        "<!doctype html><style>body{margin:0;font:20px sans-serif}p{margin:0;width:200px}</style>\
         <p id=p>one   <b id=b>two</b> <span id=w>a long phrase that has to wrap</span></p>",
        "(() => {
            const rect = (a, i, b, j) => { const r = document.createRange(); r.setStart(a, i); r.setEnd(b, j); return r; };
            const text = p.firstChild, first = rect(text, 0, text, 3).getBoundingClientRect();
            const two = rect(b.firstChild, 0, b.firstChild, 3).getBoundingClientRect();
            const box = b.getBoundingClientRect(), caret = rect(text, 3, text, 3).getBoundingClientRect();
            return [first.left, first.width > 20 && first.width < 60, Math.abs(two.left - box.left) < 0.1,
                Math.abs(two.width - box.width) < 0.1, caret.width, Math.abs(caret.left - first.right) < 0.1,
                w.getClientRects().length > 1, p.getClientRects().length,
                rect(w.firstChild, 0, w.firstChild, 30).getClientRects().length === w.getClientRects().length].join();
        })()",
    );
    assert_eq!(result, "0,true,true,true,0,true,true,1,true");
}
