"""Classify all non-passes in a completed check_js.py JSON report."""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path

from release_benchmarks import read, test262_index


def cause(row):
    """Return an observed failure mode. Never regrade an adapter result."""
    if row["status"] != "failed":
        return row["status"]
    actual = row.get("actual") or {}
    phase = actual.get("phase", "unknown")
    kind = actual.get("error_type")
    message = row.get("reason", "")
    if row.get("negative"):
        if phase == "complete":
            return "missing_" + row["negative"]["phase"] + "_exception"
        if phase != row["negative"]["phase"]:
            return "wrong_exception_phase"
        return "wrong_exception_type"
    if phase == "parse":
        return "unexpected_parse_error"
    if "is not defined" in message:
        return "unresolved_binding"
    if "not supported" in message:
        return "unsupported_operation"
    if "not callable" in message or "not a constructor" in message:
        return "invalid_call_or_constructor"
    if "null or undefined" in message or "of undefined" in message:
        return "nullish_receiver"
    if "descriptor should" in message or "verifyProperty" in message:
        return "descriptor_mismatch"
    if "to be thrown but no exception" in message:
        return "missing_asserted_exception"
    if "Expected a" in message and "but got a" in message:
        return "wrong_asserted_exception"
    if "SameValue" in message or "Expected values" in message:
        return "value_mismatch"
    return f"{phase}/{kind or 'other'}"


def classify(report, previous=None):
    current = test262_index(report)
    old = test262_index(previous) if previous else None
    if previous and (report["test262_revision"] != previous["test262_revision"]
                     or old.keys() != current.keys()):
        raise ValueError("comparison requires identical revision and variants")
    causes = Counter()
    areas = defaultdict(Counter)
    failures = []
    for row in report["results"]:
        path, variant = row["path"], row["variant"]
        parts = path.removeprefix("test/").split("/")
        area = "/".join(parts[:3 if parts[1:2] == ["Temporal"] else 2])
        if row["status"] == "passed":
            continue
        label = cause(row)
        causes[label] += 1
        areas[area][label] += 1
        item = dict(path=path, variant=variant, status=row["status"], cause=label,
                    area=area, reason=row.get("reason", ""))
        if old is not None:
            item["previous"] = old[path, variant]
        failures.append(item)
    return dict(revision=report["test262_revision"], variants=len(current),
                non_pass=len(failures), causes=dict(causes.most_common()),
                areas={k: dict(v.most_common()) for k, v in sorted(
                    areas.items(), key=lambda item: -item[1].total())}, failures=failures)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    result = classify(read(args.report), read(args.previous) if args.previous else None)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(result["non_pass"], result["causes"])
