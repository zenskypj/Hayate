#!/usr/bin/env python3
"""Run pinned samples and reject per-case regressions from the previous green run."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
MANIFESTS = ROOT / "tools/ci"
SUITES = ("html", "js", "layout")
STATES = {"passed", "failed", "skipped"}


def revision(checkout):
    return subprocess.check_output(
        ["git", "-C", str(checkout), "rev-parse", "HEAD"], text=True,
    ).strip()


def load_cases(report, suite):
    if report.get("schema") != 1 or report.get("suite") != suite:
        raise ValueError(f"invalid {suite} report schema")
    cases = {}
    for case in report["cases"]:
        identifier = case["id"]
        if not isinstance(identifier, str) or not identifier or identifier in cases:
            raise ValueError(f"invalid or repeated {suite} case identifier")
        if case.get("status") not in STATES:
            raise ValueError(f"invalid {suite} case outcome")
        cases[identifier] = case
    if not cases:
        raise ValueError(f"{suite} ran no cases")
    counts = dict(Counter(case["status"] for case in cases.values()))
    if counts != report.get("counts"):
        raise ValueError(f"{suite} case counts do not match the report")
    return cases


def compare(current, previous):
    """A passing test becoming skipped is a regression too; omissions never pass."""
    problems = []
    if current.get("schema") != 1 or previous.get("schema") != 1:
        return ["Result schema changed; review and explicitly reset the baseline."]
    if current.get("identity") != previous.get("identity"):
        return ["Corpus pins or manifests changed; review and explicitly reset the baseline."]
    for suite in SUITES:
        before = load_cases(previous["suites"][suite], suite)
        after = load_cases(current["suites"][suite], suite)
        if before.keys() != after.keys():
            problems.append(f"{suite}: case coverage changed without a manifest change")
        for identifier, prior in before.items():
            value = after.get(identifier)
            if value is None:
                problems.append(f"{suite}/{identifier}: case disappeared")
            elif prior["status"] == "passed" and value["status"] != "passed":
                problems.append(f"{suite}/{identifier}: passed -> {value['status']}")
            elif prior["status"] == "failed" and value["status"] == "skipped":
                problems.append(f"{suite}/{identifier}: failed -> skipped (coverage lost)")
    return problems


def summary(result, previous, problems):
    lines = ["# Nightly conformance sample", "",
             "| Suite | Passed | Failed | Skipped | Previously passed |",
             "| --- | ---: | ---: | ---: | ---: |"]
    for suite in SUITES:
        counts = result["suites"][suite]["counts"]
        prior = (previous["suites"][suite]["counts"].get("passed", 0) if previous else "initial")
        lines.append(f"| {suite} | {counts.get('passed', 0)} | {counts.get('failed', 0)} | "
                     f"{counts.get('skipped', 0)} | {prior} |")
    lines.extend(["", "The sample is a regression monitor, not a claim of complete conformance."])
    if not previous:
        lines.append("No previous baseline was supplied; this result establishes the initial sample.")
    if problems:
        lines.extend(["", "## Regressions or invalid results", ""])
        lines.extend(f"- {problem}" for problem in problems)
    return "\n".join(lines) + "\n"


def run(args):
    pins = json.loads((MANIFESTS / "corpora.json").read_text(encoding="utf-8"))
    for name, checkout in (("wpt", args.wpt), ("test262", args.test262)):
        if revision(checkout) != pins[name]:
            raise ValueError(f"{name} checkout does not match tools/ci/corpora.json")
    args.output.mkdir(parents=True, exist_ok=True)
    identity = {"corpora": pins, "manifests": {
        suite: sha256((MANIFESTS / f"{suite}_cases.txt").read_bytes()).hexdigest()
        for suite in SUITES
    }}
    result = {"schema": 1, "identity": identity, "commit": revision(ROOT), "suites": {}}
    commands = {
        "html": [str(args.wpt), "--manifest", str(MANIFESTS / "html_cases.txt"), "--run-scripted"],
        "js": [str(args.test262), "--manifest", str(MANIFESTS / "js_cases.txt"), "--run-async"],
        "layout": [str(args.wpt), str(MANIFESTS / "layout_cases.txt")],
    }
    problems = []
    for suite, arguments in commands.items():
        report_path = args.output / f"{suite}.json"
        report_path.unlink(missing_ok=True)
        with (args.output / f"{suite}.log").open("w", encoding="utf-8") as log:
            completed = subprocess.run(
                [sys.executable, str(ROOT / f"tools/check_{suite}.py"), *arguments,
                 "--binary", str(args.binary.resolve()), "--json-output", str(report_path)],
                stdout=log, stderr=subprocess.STDOUT, check=False, timeout=25 * 60,
            )
        report = json.loads(report_path.read_text(encoding="utf-8"))
        load_cases(report, suite)
        result["suites"][suite] = report
        # Exit 1 is the runners' documented unsupported/failure result. Missing
        # reports and crashes must never establish or refresh a baseline.
        if completed.returncode not in (0, 1):
            problems.append(f"{suite}: runner exited with {completed.returncode}")
        if not report["counts"].get("passed", 0):
            problems.append(f"{suite}: no case passed")
        print(f"{suite}: {report['counts']}", flush=True)
    previous = None
    if args.previous:
        previous = json.loads(args.previous.read_text(encoding="utf-8"))
        problems.extend(compare(result, previous))
    (args.output / "results.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8",
    )
    report = summary(result, previous, problems)
    (args.output / "summary.md").write_text(report, encoding="utf-8")
    print(report)
    return int(bool(problems))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wpt", type=Path, required=True)
    parser.add_argument("--test262", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/hayate"))
    parser.add_argument("--output", type=Path, default=Path("conformance-results"))
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    try:
        return run(args)
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        args.output.mkdir(parents=True, exist_ok=True)
        (args.output / "runner-error.txt").write_text(str(error) + "\n", encoding="utf-8")
        print(f"Conformance runner failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
