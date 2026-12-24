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
        "scan" | "dot" | "filter" => {
            let mut source = format!(
                "var data=[], weights=[]; for(var j=0;j<{size};j++) {{data.push((j*31+7)%257);weights.push((j*17+3)%61);}}"
            );
            let expr = match scenario {
                "scan" => "sum += a[i]",
                "dot" => "sum += a[i] * b[i]",
                _ => "sum = sum * 0.875 + a[i]",
            };
            source.push_str(&format!(
                "function process(a,b,n) {{var sum=0;for(var i=0;i<n;i++){{{expr};}}return sum;}} function runBenchmark() {{var total=0;for(var k=0;k<{calls};k++) total+=process(data,weights,{size});return total;}}"
            ));
            let one = (0..size).fold(0.0, |sum, i| {
                let x = ((i * 31 + 7) % 257) as f64;
                match scenario {
                    "scan" => sum + x,
                    "dot" => sum + x * ((i * 17 + 3) % 61) as f64,
                    _ => sum * 0.875 + x,
                }
            });
            (source, (0..calls).fold(0., |total, _| total + one))
        }
        "own-keys" => {
            let source = format!(
                "var record={{}};for(var j=0;j<{size};j++)record['field'+j]=j;
                 function runBenchmark(){{var n=0;for(var i=0;i<{calls};i++){{
                   for(var k in record)if(Object.hasOwn(record,k))n++;
                 }}return n;}}"
            );
            (source, size as f64 * calls as f64)
        }
        "burst" => {
            let source = format!(
                "function update(x,n){{for(var i=0;i<n;i++)x=3.875*x*(1-x)+0.0001;return x;}}
                 function runBenchmark(){{var x=0.375;for(var j=0;j<{calls};j++)x=update(x,{size});return x;}}"
            );
            (
                source,
                (0..size * calls).fold(0.375, |x, _| 3.875 * x * (1. - x) + 0.0001),
            )
        }
        "pairs" => {
            let source = format!(
                "function make(n){{var a=[];for(var i=0;i<n;i++)a.push([i,i+1]);return a;}}
                 var pairs=make({size});
                 function runBenchmark(){{var sum=0;for(var j=0;j<{calls};j++)for(var i=0;i<{size};i++)sum+=pairs[i][1];return sum;}}"
            );
            (
                source,
                size as f64 * (size as f64 + 1.) * 0.5 * calls as f64,
            )
        }
        "pipeline" | "pipeline-branch" => {
            // Chain first-order filters, each reading the previous stage's new value.
            let mut source = String::from("function runBenchmark(){var x0=0.375;");
            for j in 1..=size {
                source.push_str(&format!("var x{j}=0;"));
            }
            source.push_str(&format!("for(var i=0;i<{calls};i++){{"));
            let conditional = scenario == "pipeline-branch";
            source.push_str(if conditional {
                "if(x0<0.5)x0=x0*1.9375;else x0=(1-x0)*1.9375;"
            } else {
                "x0=3.875*x0*(1-x0)+0.0001;"
            });
            for j in 1..=size {
                source.push_str(&format!("x{j}=x{j}*0.75+x{}*0.25;", j - 1));
            }
            source.push_str(&format!("}}return x{size};}}"));
            let mut x = vec![0.; size + 1];
            x[0] = 0.375;
            for _ in 0..calls {
                x[0] = if conditional {
                    if x[0] < 0.5 {
                        x[0] * 1.9375
                    } else {
                        (1. - x[0]) * 1.9375
                    }
                } else {
                    3.875 * x[0] * (1. - x[0]) + 0.0001
                };
                for j in 1..=size {
                    x[j] = x[j] * 0.75 + x[j - 1] * 0.25;
                }
            }
            (source, x[size])
        }
        "nonlinear" => (
            format!(
                "function runBenchmark() {{var x=0.375;for(var i=0;i<{calls};i++) x=3.875*x*(1-x)+0.0001;return x;}}"
            ),
            (0..calls).fold(0.375, |x, _| 3.875 * x * (1.0 - x) + 0.0001),
        ),
        "branch" => (
            format!(
                "function runBenchmark() {{var x=0.375;for(var i=0;i<{calls};i++) {{if(x<0.5) x=x*1.9375; else x=(1-x)*1.9375;}}return x;}}"
            ),
            (0..calls).fold(0.375, |x, _| {
                if x < 0.5 {
                    x * 1.9375
                } else {
                    (1.0 - x) * 1.9375
                }
            }),
        ),
        "declarations" | "dispatch-all" => {
            let mut source = String::from("function dispatch(value) {\n");
            for branch in 0..size {
                source.push_str(&format!("if (value === {branch}) return {};\n", branch + 1));
            }
            source.push_str("return -1;\n}\n");
            let hot = if scenario == "dispatch-all" {
                size
            } else {
                size.min(8)
            };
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
        "let-assignments" => (
            format!(
                "function runBenchmark() {{ let total = 0; for (let i = 0; i < {calls}; i++) {{ total += i; total -= i; total += 1; }} return total; }}"
            ),
            calls as f64,
        ),
        "recurrence" => (
            format!(
                "function runBenchmark() {{ var x = 1; for (var i = 0; i < {calls}; i++) x = (x * 17 + i) % 65521; return x; }}"
            ),
            (0..calls).fold(1.0, |x, i| (x * 17.0 + i as f64) % 65521.0),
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
        _ => panic!(
            "scenario must be own-keys, burst, pairs, pipeline, pipeline-branch, scan, dot, filter, nonlinear, branch, dispatch-all, declarations, calls, assignments, let-assignments, recurrence, bound, splice, or reverse"
        ),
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
    if arguments.get(6).is_some_and(|arg| arg == "--source") {
        println!(
            "{}",
            serde_json::json!({"source": source, "expected": expected})
        );
        return;
    }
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
