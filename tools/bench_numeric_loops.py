"""Compare two bench_javascript binaries and local Chrome on identical JS."""
import argparse
import hashlib
import json
import re
import statistics
import subprocess
import tempfile
from pathlib import Path

CASES = ("assignments", "let-assignments", "recurrence", "calls")


def invoke(binary, *args):
    return subprocess.check_output([binary, *map(str, args)], text=True, timeout=180)


def compare_rss(args):
    """Linux GNU time measures one fresh process per case and round."""
    binaries = {"before": args.before, "after": args.after}
    settings = [(case, 128, args.calls) for case in CASES] + [
        ("declarations", 512, 10000), ("bound", 128, 2000),
        ("splice", 2000, 1000), ("reverse", 2000, 50),
    ]
    if args.throughput:
        settings = [
            ("declarations", 512, 10000), ("dispatch-all", 512, 10000),
            ("nonlinear", 128, args.calls), ("branch", 128, args.calls),
            ("scan", 2048, 50), ("dot", 2048, 50), ("filter", 2048, 50),
        ]
    if args.jit:
        settings = [
            ("burst", 256, 400), ("pairs", 65536, 1),
            ("pipeline", 16, args.calls), ("pipeline-branch", 16, args.calls),
            ("nonlinear", 128, args.calls), ("branch", 128, args.calls),
            ("scan", 65536, 2), ("dot", 65536, 2),
        ]
    if args.stages:
        settings = [(case, args.stages, args.calls) for case in ("pipeline", "pipeline-branch")]
    if args.large_arrays:
        # Both inputs stay live. Each run scans the full data array twice.
        settings = [(case, 65536, 2) for case in ("scan", "dot", "filter")]
    if args.stress:
        settings = [(case, size, calls * (20 if case == "splice" else 10))
                    for case, size, calls in settings]
    results = {}
    prefix = [args.wine] if args.wine else []
    rounds, iterations, samples = args.rounds, args.iterations, 5
    for index, (case, size, calls) in enumerate(settings):
        params = (case, size, calls, iterations, samples)
        workloads = [json.loads(invoke(*prefix, binary, *params, "--source"))
                     for binary in binaries.values()]
        if workloads[0] != workloads[1]:
            raise ValueError(f"Different workload for {case}")
        runs = {key: [] for key in binaries}
        for round_index in range(rounds):
            order = list(binaries)
            if (round_index + index) % 2:
                order.reverse()
            for key in order:
                with tempfile.NamedTemporaryFile() as rss:
                    output = invoke("/usr/bin/time", "-f", "%M", "-o", rss.name,
                                    *prefix, binaries[key], *params)
                    peak = int(rss.read())
                run = json.loads(output)
                if run["expected_result"] != workloads[0]["expected"] or peak <= 0:
                    raise ValueError(f"Invalid measurement for {case}")
                runs[key].append({"peak_rss_kib": peak, "ms": run["samples_ms_per_run"]})
        results[case] = {
            "size": size, "calls": calls, "expected": workloads[0]["expected"],
            "runs": runs,
            "median_ms": {k: statistics.median(statistics.median(r["ms"]) for r in v)
                          for k, v in runs.items()},
            "median_peak_rss_kib": {k: statistics.median(r["peak_rss_kib"] for r in v)
                                    for k, v in runs.items()},
        }
    return {
        "binary_sha256": {k: hashlib.sha256(Path(v).read_bytes()).hexdigest()
                          for k, v in binaries.items()},
        "loader": args.wine,
        "rounds": rounds, "iterations_per_sample": iterations,
        "samples_per_process": samples, "warmup_runs_per_process": 1,
        "results": results,
    }


def chrome_samples(chrome, workload, iterations, samples):
    with tempfile.TemporaryDirectory(prefix="hayate-loops-") as work:
        page = Path(work) / "loops.html"
        page.write_text(
            "<!doctype html><body><script>\n"
            + workload["source"]
            + f"""
            const timings = [];
            function checked() {{
                const value = runBenchmark();
                if (value !== {workload["expected"]}) throw Error(value);
            }}
            checked();
            for (let sample = 0; sample < {samples}; sample++) {{
                const start = performance.now();
                for (let run = 0; run < {iterations}; run++) checked();
                timings.push((performance.now() - start) / {iterations});
            }}
            document.body.textContent = JSON.stringify(timings);
            </script>""",
            encoding="utf-8",
        )
        html = invoke(
            chrome, "--headless", "--disable-background-networking",
            "--user-data-dir=" + str(Path(work) / "profile"), "--dump-dom",
            page.resolve().as_uri(),
        )
        result = re.search(r"<body>(\[[^<]+\])</body>", html)
        if not result:
            raise RuntimeError("Chrome did not finish the checked workload")
        return json.loads(result[1])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--chrome", default="google-chrome")
    parser.add_argument("--calls", type=int, default=100_000)
    parser.add_argument("--rss", action="store_true",
                        help="Compare two Hayate builds with GNU time, including array and call cases")
    suite = parser.add_mutually_exclusive_group()
    parser.add_argument("--wine", help="Run Windows executables with this Wine loader under GNU time")
    suite.add_argument("--jit", action="store_true",
                       help="With --rss, compare repeated calls, numeric JIT and array storage")
    suite.add_argument("--stages", type=int, choices=range(1, 18),
                       help="With --rss, run chained numeric filters with and without branching")
    suite.add_argument("--large-arrays", action="store_true",
                       help="With --rss, measure two live 65536-element arrays")
    suite.add_argument("--throughput", action="store_true",
                        help="With --rss, measure loops that require every iteration")
    parser.add_argument("--stress", action="store_true",
                        help="For --rss, use 10x the work per run (20x for splice)")
    parser.add_argument("--iterations", type=int, default=3,
                        help="Invocations per sample for --rss")
    parser.add_argument("--rounds", type=int, default=6,
                        help="Fresh processes per binary and case for --rss")
    args = parser.parse_args()
    if (args.jit or args.wine) and not args.rss:
        parser.error("--jit and --wine require --rss")
    if args.stages and not args.rss:
        parser.error("--stages requires --rss")
    if args.large_arrays and not args.rss:
        parser.error("--large-arrays requires --rss")
    if args.throughput and not args.rss:
        parser.error("--throughput requires --rss")
    if args.stress and not args.rss:
        parser.error("--stress requires --rss")
    if args.iterations < 1 or (args.iterations != 3 and not args.rss):
        parser.error("--iterations requires --rss and a positive value")
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    if args.calls < 1:
        parser.error("--calls must be positive")
    if args.rss:
        print(json.dumps(compare_rss(args), indent=2))
        return
    samples = 7
    iterations = {"before": 3, "after": 3, "chrome": 100}
    results = {}
    for case in CASES:
        source = [json.loads(invoke(binary, case, 128, args.calls, 1, 1, "--source"))
                  for binary in (args.before, args.after)]
        if source[0] != source[1]:
            raise ValueError(f"Different workload for {case}")
        data = {key: [] for key in iterations}
        for order in (("before", "after", "chrome"), ("chrome", "after", "before")):
            for key in order:
                if key == "chrome":
                    times = chrome_samples(args.chrome, source[0], iterations[key], samples)
                else:
                    run = json.loads(invoke(getattr(args, key), case, 128, args.calls,
                                            iterations[key], samples))
                    if run["expected_result"] != source[0]["expected"]:
                        raise ValueError(f"Different result for {case}")
                    times = run["samples_ms_per_run"]
                data[key].append(times)
        results[case] = {
            **source[0], "samples_ms": data,
            "median_ms": {key: statistics.median(runs[0] + runs[1]) for key, runs in data.items()},
        }
    print(json.dumps({
        "chrome": invoke(args.chrome, "--version").strip(),
        "calls": args.calls, "iterations_per_sample": iterations,
        "samples_per_process": samples, "warmup_runs_per_process": 1,
        "results": results,
    }, indent=2))


if __name__ == "__main__":
    main()
