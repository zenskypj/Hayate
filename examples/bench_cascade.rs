//! Reproducible microbenchmark for CSS selector matching.
//!
//! Run the same file on the base and proposed revisions, in release mode:
//! `cargo run --release --locked --example bench_cascade -- grouped 2000 2000 5 9`
//! `cargo run --release --locked --example bench_cascade -- separate 2000 2000 5 9`
//!
//! Arguments: scenario, nodes, selectors, iterations/sample, samples.
//! Parsing is excluded; one complete cascade pass over all target nodes is
//! timed. This is not an end-to-end page-load or Chrome comparison.

use std::{hint::black_box, time::Instant};

use hayate::{
    css::Cascade,
    html::{Document, parse},
};

fn number(args: &[String], index: usize, fallback: usize) -> usize {
    args.get(index)
        .map(|value| value.parse().expect("expected a positive integer"))
        .unwrap_or(fallback)
        .max(1)
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let scenario = args.first().map_or("grouped", String::as_str);
    let fixed_selector = match scenario {
        "adjacent" => Some("p + p"),
        "relative" => Some("p:has(+ p)"),
        "siblings" => Some("p ~ p"),
        "relative-siblings" => Some("p:has(~ p)"),
        "relative-child" => Some("p:has(> span)"),
        "grouped" | "separate" => None,
        _ => panic!("unknown scenario: {scenario}"),
    };
    let nodes = number(&args, 1, 2000);
    let selectors = number(&args, 2, 2000);
    let selectors = if fixed_selector.is_some() {
        1
    } else {
        selectors
    };
    let iterations = number(&args, 3, 5);
    let samples = number(&args, 4, 9);
    let mut source = String::from("<!doctype html><style>");
    for index in 0..selectors {
        if let Some(selector) = fixed_selector {
            source.push_str(selector);
            source.push_str(" { color: green }");
        } else if scenario == "grouped" {
            if index > 0 {
                source.push(',');
            }
            source.push_str(&format!(".item{index}"));
        } else {
            source.push_str(&format!(".item{index} {{ color: green }}"));
        }
    }
    if scenario == "grouped" {
        source.push_str(" { color: green }");
    }
    source.push_str("</style><main>");
    for index in 0..nodes {
        source.push_str(&format!("<p class=item{}>", index % selectors));
        if scenario == "relative-child" {
            source.push_str("<span></span>");
        }
        source.push_str("</p>");
    }
    source.push_str("</main>");
    let document = parse(&source);
    let cascade = Cascade::from_document(&document);
    let targets = document
        .walk(Document::ROOT)
        .filter_map(|(node, element)| (element.name() == Some("p")).then_some(node))
        .collect::<Vec<_>>();
    assert_eq!(targets.len(), nodes);
    let pass = || {
        let mut matched = 0;
        for &node in &targets {
            let declarations = cascade.declarations(black_box(&document), black_box(node));
            matched += usize::from(declarations.contains_key("color"));
            black_box(declarations);
        }
        assert_eq!(
            matched,
            nodes
                - usize::from(matches!(
                    scenario,
                    "adjacent" | "relative" | "siblings" | "relative-siblings"
                ))
        );
    };
    pass(); // Warm allocator and code paths before recording samples.
    let mut milliseconds = Vec::with_capacity(samples);
    for _ in 0..samples {
        let started = Instant::now();
        for _ in 0..iterations {
            pass();
        }
        milliseconds.push(started.elapsed().as_secs_f64() * 1000.0 / iterations as f64);
    }
    milliseconds.sort_by(f64::total_cmp);
    println!(
        "{}",
        serde_json::json!({
            "benchmark": "cascade-selector-list",
            "scenario": scenario,
            "nodes": nodes,
            "selectors": selectors,
            "iterations_per_sample": iterations,
            "samples": samples,
            "median_ms_per_pass": milliseconds[samples / 2],
            "p95_ms_per_pass": milliseconds[((samples as f64 * 0.95).ceil() as usize - 1).min(samples - 1)],
            "samples_ms_per_pass": milliseconds,
        })
    );
}
