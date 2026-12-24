#!/usr/bin/env python3
"""Compare two release builds of examples/bench_dom.rs on Linux."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--rounds", type=int, default=6)
    args = parser.parse_args()
    binaries = {"before": args.before.resolve(), "after": args.after.resolve()}
    data = {"sha256": {}, "cases": {}}
    for label, path in binaries.items():
        with path.open("rb") as f:
            data["sha256"][label] = hashlib.file_digest(f, "sha256").hexdigest()
    cases = [(name, 4096, 300) for name in ("id", "query", "children", "tag", "mutation")]
    cases += [("append", 1, 3000), ("parse", 50000, 1)]
    with tempfile.TemporaryDirectory() as tmp:
        rss = Path(tmp) / "rss"
        for name, nodes, calls in cases:
            results = {label: [] for label in binaries}
            for i in range(args.rounds):
                for label in reversed(binaries) if i % 2 else binaries:
                    cmd = ["/usr/bin/time", "-f", "%M", "-o", rss, binaries[label],
                           name, str(nodes), str(calls)]
                    sample = json.loads(subprocess.check_output(cmd))
                    results[label].append(dict(ms=median(sample["ms"]), peak_kib=int(rss.read_text())))
            summary = {label: {key: median(row[key] for row in rows) for key in ("ms", "peak_kib")}
                       for label, rows in results.items()}
            data["cases"][name] = dict(nodes=nodes, calls=calls, summary=summary, samples=results)
    print(json.dumps(data, indent=2))


if __name__ == "__main__":
    main()
