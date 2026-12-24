//! Local DOM benchmark. Construction is timed only in the parse case.
use hayate::js::{Limits, ScriptPage, Value};
use std::{fmt::Write, hint::black_box, time::Instant};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let case = args[1].as_str();
    let n: usize = args[2].parse().unwrap();
    let calls: usize = args[3].parse().unwrap();
    assert!(n > 0 && calls > 0);
    let mut html = String::from("<!doctype html><main id=box>");
    for i in 0..n {
        write!(html, "<span id=r{i} class=row>item</span>").unwrap();
    }
    html.push_str("</main>");
    let mut samples = Vec::new();
    if case == "parse" {
        for _ in 0..6 {
            let start = Instant::now();
            let doc = hayate::html::parse(black_box(&html));
            samples.push(start.elapsed().as_secs_f64() * 1000.);
            assert_eq!(
                doc.walk(hayate::html::Document::ROOT)
                    .filter(|(_, node)| node.name() == Some("span"))
                    .count(),
                n
            );
        }
    } else {
        let mut page = ScriptPage::parse(
            &html,
            Limits {
                steps: 500_000_000,
                allocations: 8_000_000,
                ..Limits::default()
            },
        );
        let expression = match case {
            "append" => "",
            "id" => "document.getElementById('r'+k)",
            "query" => "document.querySelector('#r'+k)",
            "children" => "kids[k]",
            "tag" => "tags[k]",
            "mutation" => "document.getElementById('r'+k)",
            _ => panic!("unknown case"),
        };
        let change = if case == "mutation" {
            "box.setAttribute('data-step',i);"
        } else {
            ""
        };
        let source = format!("var box=document.getElementById('box'),kids=box.children,tags=box.getElementsByTagName('span');
          function run(){{var count=0;for(var i=0;i<{calls};i++){{var k=(i*313+59)%{n};{change}if({expression}.id==='r'+k)count++;}}return count;}}");
        let source = if case == "append" {
            format!(
                "function run(){{var fragment=document.createDocumentFragment();for(var i=0;i<{calls};i++)fragment.appendChild(document.createElement('b'));return fragment.childNodes.length;}}"
            )
        } else {
            source
        };
        page.evaluate(&source).unwrap();
        for _ in 0..6 {
            let start = Instant::now();
            let result = page.evaluate("run()").unwrap();
            samples.push(start.elapsed().as_secs_f64() * 1000.);
            assert_eq!(result, Value::Number(calls as f64));
        }
    }
    println!(
        "{}",
        serde_json::json!({"case": case, "nodes": n,"calls": calls, "ms": &samples[1..]})
    );
}
