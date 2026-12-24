"""Sample Linux process RSS separately from the timed JS benchmark."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import time


def sample(binary, case, workload, reference):
    command = [binary, case, workload["size"], workload["calls"],
               reference["iterations_per_sample"], reference["samples_per_process"]]
    peak = None
    with subprocess.Popen(list(map(str, command)), stdout=subprocess.PIPE) as process:
        status = Path(f"/proc/{process.pid}/status")
        while process.poll() is None:
            try:
                lines = status.read_text().splitlines()
            except (FileNotFoundError, ProcessLookupError):
                break
            fields = {key: int(value.split()[0]) for line in lines
                      for key, _, value in [line.partition(":")]
                      if key in ("VmRSS", "RssAnon", "RssFile", "RssShmem")}
            if len(fields) == 4 and (peak is None or fields["VmRSS"] > peak["VmRSS"]):
                peak = fields
            time.sleep(0.001)
        output, _ = process.communicate()
        if process.returncode or not peak or json.loads(output)["expected_result"] != workload["expected"]:
            raise RuntimeError(f"Invalid run for {case}")
    return peak


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("reference", type=Path, help="JSON from bench_numeric_loops.py --rss")
    args = parser.parse_args()
    reference = json.loads(args.reference.read_text())
    binaries = {"before": args.before, "after": args.after}
    hashes = {k: hashlib.sha256(v.read_bytes()).hexdigest() for k, v in binaries.items()}
    if hashes != reference["binary_sha256"]:
        parser.error("Use the same binaries as the timed benchmark")
    results = {}
    for case, workload in reference["results"].items():
        runs = {k: [] for k in binaries}
        for i in range(reference["rounds"]):
            for key in (reversed(binaries) if i % 2 else binaries):
                runs[key].append(sample(binaries[key], case, workload, reference))
        results[case] = {
            "runs_kib": runs,
            "median_kib": {key: {k: statistics.median(row[k] for row in rows)
                                 for k in rows[0]} for key, rows in runs.items()},
        }
    print(json.dumps({"binary_sha256": hashes, "sleep_ms": 1, "results": results}, indent=2))


if __name__ == "__main__":
    main()
