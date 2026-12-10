//! Execution-only microbenchmarks with deterministic results on both revisions.
//!
//! Usage: bench_javascript SCENARIO SIZE CALLS ITERATIONS_PER_SAMPLE SAMPLES
//! Compile this same example against each revision and alternate their order.

use std::{env, time::Instant};

use hayate::js::{Limits, Realm, Value};

fn positive_argument(arguments: &[String], index: usize, default: usize) -> usize {
    let value = arguments.get(index).map_or(default, |text| {
        text.parse().expect("expected a positive integer")
    });
    assert!(value > 0, "arguments must be positive");
    value
}

fn workload(scenario: &str, size: usize, calls: usize) -> (String, f64) {
    match scenario {
        "declarations" => {
            let mut source = String::from("function dispatch(value) {\n");
            for branch in 0..size {
                source.push_str(&format!("if (value === {branch}) return {};\n", branch + 1));
            }
            source.push_str("return -1;\n}\n");
            let hot = size.min(8);
            source.push_str(&format!(
                "function runBenchmark() {{ var sum = 0; for (var i = 0; i < {calls}; i++) sum += dispatch(i % {hot}); return sum; }}"
            ));
            let cycles = calls / hot;
            let remainder = calls % hot;
            let expected = cycles as f64 * hot as f64 * (hot + 1) as f64 / 2.0
                + remainder as f64 * (remainder + 1) as f64 / 2.0;
            (source, expected)
        }
        "calls" => (
            format!(
                "function leaf(a, b) {{ return a + b; }} function runBenchmark() {{ var sum = 0; for (var i = 0; i < {calls}; i++) sum += leaf(i, 1); return sum; }}"
            ),
            calls as f64 * (calls as f64 + 1.0) / 2.0,
        ),
        "assignments" => (
            format!(
                "function runBenchmark() {{ var total = 0; for (var i = 0; i < {calls}; i++) {{ total += i; total -= i; total += 1; }} return total; }}"
            ),
            calls as f64,
        ),
        "bound" => {
            let source = format!(
                "function target(a, b, c) {{ return a + b * 10 + c * 100; }} var bound = target; for (var depth = 0; depth < {size}; depth++) bound = bound.bind(null, depth + 1); function runBenchmark() {{ var sum = 0; for (var i = 0; i < {calls}; i++) sum += bound(100, 200, 300); return sum; }}"
            );
            let per_call = match size {
                1 => 21_001.0,
                2 => 10_021.0,
                _ => 321.0,
            };
            (source, per_call * calls as f64)
        }
        "splice" | "reverse" => {
            let method = if scenario == "splice" {
                format!("input.toSpliced(0, {})[0]", size - 1)
            } else {
                "input.toReversed()[0]".into()
            };
            (
                format!(
                    "var input = []; for (var i = 0; i < {size}; i++) input.push(i); function runBenchmark() {{ var sum = 0; for (var i = 0; i < {calls}; i++) sum += {method}; return sum; }}"
                ),
                (size - 1) as f64 * calls as f64,
            )
        }
        _ => panic!("scenario must be declarations, calls, assignments, bound, splice, or reverse"),
    }
}

fn main() {
    let arguments: Vec<String> = env::args().collect();
    let scenario = arguments.get(1).map_or("declarations", String::as_str);
    let size = positive_argument(&arguments, 2, 512);
    let calls = positive_argument(&arguments, 3, 10_000);
    let iterations = positive_argument(&arguments, 4, 3);
    let samples = positive_argument(&arguments, 5, 9);
    let (source, expected) = workload(scenario, size, calls);
    let mut realm = Realm::new(Limits {
        steps: 500_000_000,
        allocations: 8_000_000,
        ..Limits::default()
    });
    // Realm creation, parsing the workload and constructing its arrays/bound
    // chain are excluded. The same fixed short invocation is parsed each run;
    // evaluation and its normal microtask/GC checkpoint remain timed.
    realm.evaluate(&source).expect("workload setup failed");
    let invocation = "runBenchmark()";
    assert_eq!(realm.evaluate(invocation).unwrap(), Value::Number(expected));

    let mut timings = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            assert_eq!(realm.evaluate(invocation).unwrap(), Value::Number(expected));
        }
        timings.push(start.elapsed().as_secs_f64() * 1000.0 / iterations as f64);
    }
    let mut sorted = timings.clone();
    sorted.sort_by(f64::total_cmp);
    let median = if samples % 2 == 1 {
        sorted[samples / 2]
    } else {
        (sorted[samples / 2 - 1] + sorted[samples / 2]) / 2.0
    };
    let p95 = sorted[(samples * 95).div_ceil(100) - 1];
    println!(
        "{}",
        serde_json::json!({
            "benchmark": "javascript-execution",
            "scenario": scenario,
            "size": size,
            "calls_per_run": calls,
            "iterations_per_sample": iterations,
            "samples": samples,
            "warmup_runs": 1,
            "setup_source_bytes": source.len(),
            "expected_result": expected,
            "median_ms_per_run": median,
            "p95_ms_per_run": p95,
            "samples_ms_per_run": timings,
            "limits": {
                "steps": 500_000_000,
                "allocations": 8_000_000,
                "source_bytes": Limits::default().source_bytes,
                "call_depth": Limits::default().call_depth,
                "wall_clock": null,
            },
        })
    );
}
