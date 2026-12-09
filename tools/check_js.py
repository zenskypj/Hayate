"""Run selected scripts from a local Test262 checkout in Kaze's non-strict mode."""
import argparse
from collections import Counter
from pathlib import Path
import re
import subprocess

import yaml

from conformance_results import manifest_paths, write_results

METADATA = re.compile(r"/\*---(.*?)---\*/", flags=re.S)
UNSUPPORTED_FLAGS = {"onlyStrict", "module", "CanBlockIsFalse", "CanBlockIsTrue"}
ASYNC_PREFIX = "Test262:AsyncTest"


def run(binary, mode, source):
    return subprocess.run(
        [str(binary), mode, "-"], input=source, text=True, capture_output=True,
        check=False, timeout=5,
    )


def error_is(result, expected):
    return result.returncode == 1 and (
        result.stderr.startswith((f"{expected}:", f"{expected} at byte ", f"Uncaught: {expected}:"))
        or result.stderr.strip() == f"Uncaught: {expected}"
    )


def test_file(binary, harness, path, run_async=False):
    source = path.read_text(encoding="utf-8")
    metadata = METADATA.search(source)
    if metadata is None:
        return "skipped", "test metadata missing"
    options = yaml.safe_load(metadata[1]) or {}
    flags = set(options.get("flags", []))
    unsupported = flags & UNSUPPORTED_FLAGS
    asynchronous = "async" in flags
    if asynchronous and not run_async:
        unsupported.add("async")
    if unsupported:
        return "skipped", ", ".join(sorted(unsupported))
    negative = options.get("negative")
    if negative and negative.get("phase") not in {"parse", "runtime"}:
        return "skipped", f"unsupported negative phase {negative.get('phase')}"
    if negative and negative["phase"] == "parse":
        result = run(binary, "--check-js", source)
        if error_is(result, negative["type"]):
            return "passed", ""
        return "failed", result.stderr.strip() or f"expected {negative['type']} during parsing"
    if "raw" not in flags:
        includes = ["sta.js", "assert.js", *options.get("includes", [])]
        if any(Path(name).name != name for name in includes):
            return "skipped", "unsupported harness include path"
        if asynchronous:
            if "doneprintHandle.js" not in includes:
                includes.append("doneprintHandle.js")
            source = "function print(message) { console.log(message); }\n" + source
        source = "\n".join((harness / name).read_text(encoding="utf-8") for name in includes) + "\n" + source
    if asynchronous and not negative:
        source += "\n;void 0;"
    result = run(binary, "--run-js", source)
    if asynchronous and not negative and result.returncode == 0:
        reports = [line for line in result.stdout.splitlines() if line.startswith(ASYNC_PREFIX)]
        if reports == [ASYNC_PREFIX + "Complete"]:
            return "passed", ""
        return "failed", "; ".join(reports) or "$DONE was not called"
    if negative and error_is(result, negative["type"]) or not negative and result.returncode == 0:
        return "passed", ""
    return "failed", result.stderr.strip() or f"unexpected exit status {result.returncode}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("groups", nargs="*", help="paths relative to the Test262 checkout")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/kaze"))
    parser.add_argument("--details", type=int, default=10)
    parser.add_argument("--run-async", action="store_true", help="require the Test262 async completion marker")
    parser.add_argument("--manifest", type=Path, help="exact fixture paths relative to the checkout")
    parser.add_argument("--json-output", type=Path, help="write every case outcome, including skips")
    args = parser.parse_args()
    harness = args.checkout / "harness"
    binary = args.binary.resolve()
    if not binary.is_file() or not harness.is_dir():
        parser.error("a Kaze executable and a Test262 harness are required")
    if not args.groups and args.manifest is None:
        parser.error("at least one test group or --manifest is required")

    counts = Counter()
    records = []
    shown = 0
    groups = []
    if args.manifest:
        try:
            groups.append((str(args.manifest), manifest_paths(args.checkout, args.manifest)))
        except (OSError, ValueError) as error:
            parser.error(str(error))
    for group in args.groups:
        path = args.checkout / group
        files = sorted(path.rglob("*.js")) if path.is_dir() else [path]
        files = [file for file in files if file.is_file() and not file.stem.endswith("_FIXTURE")]
        if not files:
            parser.error(f"no tests in {group}")
        groups.append((group, files))
    for group, files in groups:
        group_counts = Counter()
        for file in files:
            try:
                outcome, reason = test_file(binary, harness, file, args.run_async)
            except (subprocess.TimeoutExpired, OSError, yaml.YAMLError) as error:
                outcome, reason = "failed", str(error)
            group_counts[outcome] += 1
            records.append({"id": file.resolve().relative_to(args.checkout.resolve()).as_posix(),
                            "status": outcome, "reason": reason})
            if outcome == "failed" and shown < args.details:
                print(f"{file.relative_to(args.checkout)}: {reason}")
                shown += 1
        counts.update(group_counts)
        print(f"{group}: {group_counts['passed']} passed, {group_counts['failed']} failed, {group_counts['skipped']} skipped")
    print(f"Total: {counts['passed']} passed, {counts['failed']} failed, {counts['skipped']} skipped")
    write_results(args.json_output, "js", records)
    return int(bool(counts["failed"] or counts["skipped"] or not counts["passed"]))


if __name__ == "__main__":
    raise SystemExit(main())
