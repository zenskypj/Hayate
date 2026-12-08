#!/usr/bin/env python3
"""Report conservative source-name matches against the supplied web catalog."""

import argparse
import csv
import re
from collections import Counter
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("catalog", type=Path)
    args = parser.parse_args()
    rows = list(csv.DictReader(args.catalog.open(encoding="utf-8-sig")))
    source = "\n".join(
        path.read_text(errors="ignore")
        for root in (Path("src"), Path("tests"))
        for path in root.rglob("*.rs")
    ).lower()
    for domain in ("HTML", "CSS", "JavaScript", "Web API"):
        selected = [row for row in rows if row["domain"] == domain]
        matched = [
            row
            for row in selected
            if len(row["name"].strip()) >= 3
            and re.search(
                r"(?<![a-z0-9])"
                + re.escape(row["name"].strip().lower())
                + r"(?![a-z0-9])",
                source,
            )
        ]
        ratio = 100 * len(matched) / len(selected) if selected else 0
        print(f"{domain}: {len(matched)}/{len(selected)} ({ratio:.2f}%)")
        print("  catalog categories:", ", ".join(f"{key}={value}" for key, value in Counter(row["category"] for row in selected).most_common(6)))
    print(f"all: {len(rows)} catalog entries")
    print("This is a conservative lexical lower bound, not a conformance claim.")


if __name__ == "__main__":
    main()
