#!/usr/bin/env python3
"""Run the same correctness-checking JavaScript example on two saved binaries.

Build and validate both revisions before running this script. Stop competing
builds, tests and engine processes during calibration and formal measurement.
No historical measurements are inputs to this driver.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import time
from datetime import datetime, timezone


SETTINGS = [
    ("declarations", 1, 10000),
    ("declarations", 512, 10000),
    ("calls", 1, 10000),
    ("assignments", 1, 30000),
    ("bound", 1, 2000),
    ("bound", 128, 2000),
    ("splice", 2000, 1000),
    ("reverse", 2000, 50),
]
DISABLED_VARIABLES = [
    "KAZE_TRACE",
    "KAZE_PROFILE",
    "KAZE_PROFILE_ALLOCATIONS",
    "KAZE_GC_TRIGGER",
    "KAZE_GC_VERIFY",
]


def utc_now():
    return datetime.now(timezone.utc).isoformat()


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def command_output(command):
    return subprocess.check_output(command, text=True).strip()


def git(repo, *arguments):
    return command_output(["git", "-C", str(repo), *arguments])


def input_hashes(repo):
    files = []
    for directory in ("src", "tests", "examples"):
        files.extend(path for path in (repo / directory).rglob("*") if path.is_file())
    for name in ("Cargo.toml", "Cargo.lock", "build.rs", "rust-toolchain.toml"):
        path = repo / name
        if path.is_file():
            files.append(path)
    return {
        path.relative_to(repo).as_posix(): sha256(path)
        for path in sorted(set(files))
    }


def cpu_models():
    path = Path("/proc/cpuinfo")
    if not path.is_file():
        return [platform.processor()]
    return sorted(
        {
            line.split(":", 1)[1].strip()
            for line in path.read_text().splitlines()
            if line.startswith("model name")
        }
    )


def persist(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    temporary.replace(path)


def validate_result(result, scenario, size, calls, iterations, samples):
    expected_fields = {
        "scenario": scenario,
        "size": size,
        "calls_per_run": calls,
        "iterations_per_sample": iterations,
        "samples": samples,
        "warmup_runs": 1,
    }
    for name, expected in expected_fields.items():
        if result.get(name) != expected:
            raise RuntimeError("unexpected {}: {!r}".format(name, result.get(name)))
    timings = result["samples_ms_per_run"]
    if len(timings) != samples or any(value <= 0 for value in timings):
        raise RuntimeError("missing or invalid raw timings")
    if statistics.median(timings) != result["median_ms_per_run"]:
        raise RuntimeError("process median disagrees with its raw samples")
    if "expected_result" not in result:
        raise RuntimeError("example omitted its asserted numeric result")


def summarize(runs, settings, rounds):
    output = []
    for scenario, size, calls in settings:
        matching = [
            run
            for run in runs
            if run["result"]["scenario"] == scenario
            and run["result"]["size"] == size
            and run["result"]["calls_per_run"] == calls
        ]
        expected = {run["result"]["expected_result"] for run in matching}
        if len(expected) != 1:
            raise RuntimeError("baseline and candidate expected results differ")
        medians = {}
        for version in ("baseline", "candidate"):
            values = [
                run["result"]["median_ms_per_run"]
                for run in matching
                if run["version"] == version
            ]
            if len(values) != rounds:
                raise RuntimeError("incomplete process collection")
            medians[version] = values
        baseline = statistics.median(medians["baseline"])
        candidate = statistics.median(medians["candidate"])
        output.append(
            {
                "scenario": scenario,
                "size": size,
                "calls_per_run": calls,
                "expected_result": next(iter(expected)),
                "baseline_ms_per_run": baseline,
                "candidate_ms_per_run": candidate,
                "speedup": baseline / candidate,
                "round_medians_ms_per_run": medians,
            }
        )
    return output


def main():
    directory = Path(__file__).resolve().parent
    workspace = directory.parent.parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, default=directory / "bench-javascript-baseline")
    parser.add_argument("--candidate", type=Path, default=directory / "bench-javascript-candidate")
    parser.add_argument("--baseline-repo", type=Path, default=workspace / "Hayate-js-baseline")
    parser.add_argument("--candidate-repo", type=Path, default=workspace / "Hayate-js")
    parser.add_argument("--baseline-commit", default="30fbe366")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--build-metadata", type=Path, default=directory / "release-build-metadata.json")
    parser.add_argument("--calibrate", action="store_true")
    args = parser.parse_args()

    rounds, iterations, samples = (1, 1, 3) if args.calibrate else (3, 3, 9)
    output = args.output or directory / (
        "javascript-calibration.json" if args.calibrate else "javascript-execution.json"
    )
    # An existing measurement must be deliberately moved aside, not silently
    # replaced by a partial rerun or calibration.
    if output.exists():
        parser.error("output already exists: {}".format(output))
    binaries = {"baseline": args.baseline.resolve(), "candidate": args.candidate.resolve()}
    repos = {"baseline": args.baseline_repo.resolve(), "candidate": args.candidate_repo.resolve()}
    heads = {version: git(repo, "rev-parse", "HEAD") for version, repo in repos.items()}
    if not heads["baseline"].startswith(args.baseline_commit):
        parser.error("baseline HEAD does not match {}".format(args.baseline_commit))
    if git(repos["baseline"], "diff", "HEAD", "--", "src"):
        parser.error("baseline production source has local changes")
    hashes = {version: input_hashes(repo) for version, repo in repos.items()}
    example = "examples/bench_javascript.rs"
    for name in (example, "Cargo.lock"):
        if hashes["baseline"].get(name) != hashes["candidate"].get(name):
            parser.error("revisions must use the same {}".format(name))
    binary_hashes = {version: sha256(path) for version, path in binaries.items()}
    environment = os.environ.copy()
    for name in DISABLED_VARIABLES:
        environment.pop(name, None)

    data = {
        "benchmark": "JavaScript execution microbenchmarks",
        "mode": "calibration" if args.calibrate else "formal",
        "baseline_commit": heads["baseline"],
        "candidate_git_head_at_measurement": heads["candidate"],
        "candidate_was_dirty_worktree": bool(git(repos["candidate"], "status", "--porcelain")),
        "candidate_provenance_note": (
            "Candidate HEAD alone may name its unchanged parent. The input hashes below "
            "identify the measured working-tree inputs; the binaries were built separately."
        ),
        "input_hash_scope": "All files under src/, tests/, examples/ and Cargo/build/toolchain inputs",
        "baseline_input_sha256": hashes["baseline"],
        "candidate_input_sha256": hashes["candidate"],
        "example_sha256": hashes["candidate"][example],
        "cargo_lock_sha256": hashes["candidate"]["Cargo.lock"],
        "driver_sha256": sha256(Path(__file__).resolve()),
        "binary_sha256": binary_hashes,
        "binary_size_bytes": {version: path.stat().st_size for version, path in binaries.items()},
        "environment": {
            "os": platform.platform(),
            "cpu": cpu_models(),
            "logical_cpus": os.cpu_count(),
            "rustc": command_output(["rustc", "-Vv"]),
            "cargo": command_output(["cargo", "--version"]),
            "python": platform.python_version(),
            "release_profile": {"lto": "thin"},
            "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS"),
            "CARGO_INCREMENTAL": os.environ.get("CARGO_INCREMENTAL"),
            "disabled_environment_variables": DISABLED_VARIABLES,
            "affinity_set_by_driver": False,
        },
        "method": {
            "rounds": rounds,
            "samples_per_process": samples,
            "iterations_per_sample": iterations,
            "warmup_runs_per_process": 1,
            "settings": [dict(zip(("scenario", "size", "calls_per_run"), row)) for row in SETTINGS],
            "order": "Alternate baseline/candidate order by round and scenario",
            "summary": "Median of the per-process sample medians; speedup = baseline/candidate",
            "timed": "Execution, parsing the fixed short invocation, and the normal microtask/GC checkpoint",
            "excluded": "Build, process startup, Realm construction, workload compilation and setup",
            "correctness": "The same example asserts the expected numeric result for warmup and every timed run",
            "scope": "Synthetic JavaScript execution cases, not end-to-end pages or a Chrome comparison",
            "workload_count_semantics": "calls_per_run is loop iterations for assignments, calls for the other cases",
            "ablation": False,
            "calibration_included_in_formal_results": False,
        },
        "started_at_utc": utc_now(),
        "runs": [],
        "complete": False,
    }
    if args.build_metadata.is_file():
        data["build_metadata"] = json.loads(args.build_metadata.read_text())
        data["build_metadata_sha256"] = sha256(args.build_metadata)
    persist(output, data)
    try:
        for round_index in range(rounds):
            for scenario_index, (scenario, size, calls) in enumerate(SETTINGS):
                versions = ["baseline", "candidate"]
                if (round_index + scenario_index) % 2:
                    versions.reverse()
                for version in versions:
                    command = [str(binaries[version]), scenario, str(size), str(calls), str(iterations), str(samples)]
                    run = {"round": round_index + 1, "version": version, "command": command, "started_at_utc": utc_now()}
                    start = time.perf_counter()
                    process = subprocess.run(command, capture_output=True, text=True, env=environment)
                    run.update(
                        {
                            "completed_at_utc": utc_now(),
                            "wall_seconds_including_setup": time.perf_counter() - start,
                            "returncode": process.returncode,
                            "stdout": process.stdout,
                            "stderr": process.stderr,
                            "load_average_after_run": list(os.getloadavg()) if hasattr(os, "getloadavg") else None,
                        }
                    )
                    data["runs"].append(run)
                    persist(output, data)
                    if process.returncode:
                        raise RuntimeError("{} exited {}: {}".format(version, process.returncode, process.stderr))
                    result = json.loads(process.stdout)
                    run["result"] = result
                    validate_result(result, scenario, size, calls, iterations, samples)
                    persist(output, data)
                    print(
                        "round {}/{} {} {} {}: {:.6f} ms/run".format(
                            round_index + 1, rounds, scenario, size, version, result["median_ms_per_run"]
                        ),
                        flush=True,
                    )
        data["summary"] = summarize(data["runs"], SETTINGS, rounds)
        data["input_hashes_unchanged_after_runs"] = all(
            input_hashes(repo) == hashes[version] for version, repo in repos.items()
        )
        data["binary_hashes_unchanged_after_runs"] = all(
            sha256(path) == binary_hashes[version] for version, path in binaries.items()
        )
        if not data["input_hashes_unchanged_after_runs"] or not data["binary_hashes_unchanged_after_runs"]:
            raise RuntimeError("source inputs or binaries changed during measurement")
        data["complete"] = True
    except BaseException as error:
        data["error"] = "{}: {}".format(type(error).__name__, error)
        raise
    finally:
        data["completed_at_utc"] = utc_now()
        persist(output, data)


if __name__ == "__main__":
    main()
