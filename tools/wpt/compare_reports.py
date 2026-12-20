"""Compare two single-run wptrunner wptreport files on the same WPT commit.

A passing file has a passing harness (OK) or test (PASS), and every
reported subtest passed. Always report subtest totals separately because
fixing setup errors can change how many subtests are able to run.
"""
import argparse
from collections import Counter
import gzip
import json
from pathlib import Path


def load_report(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as source:
        data = json.load(source)
    results = {entry["test"]: entry for entry in data["results"]}
    if not results or len(results) != len(data["results"]):
        raise ValueError(f"{path}: expected one result per test, with at least one test")
    return data["run_info"], results


def passed(result):
    return result["status"] in {"OK", "PASS"} and all(
        item["status"] == "PASS" for item in result.get("subtests", [])
    )


def summarize(results):
    subtests = Counter(
        s["status"] for r in results.values() for s in r.get("subtests", [])
    )
    return {
        "files": len(results),
        "fully_passed": sum(passed(r) for r in results.values()),
        "file_statuses": dict(Counter(r["status"] for r in results.values())),
        "subtests": sum(subtests.values()),
        "subtest_statuses": dict(subtests),
    }


def category(test):
    parts = test.lstrip("/").split("/")
    return "/".join(parts[:2]) if parts[0] in {"css", "html"} else parts[0]


def compare(before, after):
    before_info, old = before
    after_info, new = after
    if not before_info.get("revision") or before_info["revision"] != after_info.get("revision"):
        raise ValueError("Missing or mismatched WPT revisions")
    if old.keys() != new.keys():
        raise ValueError(f"Test selections differ by {len(old.keys() ^ new.keys())} files")
    gained, lost = [], []
    groups = {}
    for test in sorted(old):
        group = groups.setdefault(category(test), Counter())
        group["files"] += 1
        group["before"] += passed(old[test])
        group["after"] += passed(new[test])
        if passed(old[test]) != passed(new[test]):
            (gained if passed(new[test]) else lost).append(test)
    return {
        "revision": before_info["revision"],
        "before": summarize(old),
        "after": summarize(new),
        "by_area": groups,
        "gained": gained,
        "lost": lost,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    data = compare(load_report(args.before), load_report(args.after))
    output = json.dumps(data, ensure_ascii=False, indent=2, sort_keys=True)
    if args.output:
        args.output.write_text(output + "\n", encoding="utf-8")
    else:
        print(output)


if __name__ == "__main__":
    main()
