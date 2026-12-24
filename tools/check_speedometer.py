#!/usr/bin/env python3
"""Run Speedometer 3.1 workloads separately in Hayate. No comparative score."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
import math
from pathlib import Path
import re
import subprocess
import threading
import time
from urllib.parse import urlencode


def suites(root):
    # Inspect the pinned 3.1 declarations without evaluating benchmark code
    # outside the browser. Fail on a changed catalog instead of losing cases.
    source = (root / "resources/tests.mjs").read_text(encoding="utf-8")
    entries = []
    for block in source.split("Suites.push({")[1:]:
        name = re.search(r'^    name: "([A-Za-z0-9-]+)",', block, re.M)
        if not name:
            raise ValueError("unknown Speedometer suite declaration")
        entries.append((name[1], "disabled: true" not in block))
    if len(set(name for name, _ in entries)) != 32 or len(entries) != 32 or sum(
            enabled for _, enabled in entries) != 20:
        raise ValueError("expected Speedometer 3.1 with 32 suites (20 default)")
    return entries


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def run_page(args, server, suite=None):
    # A combined run lets Speedometer itself compute the score. Individual
    # suite results cannot be averaged into a Speedometer score.
    iterations = args.measure if suite is None else 1
    query = {"iterationCount": iterations}
    if suite is not None:
        query["suite"] = suite
    url = f"http://127.0.0.1:{server.server_port}/?startAutomatically&{urlencode(query)}"
    timeout = args.timeout if suite else args.measure_timeout
    path = args.output / f"{suite or 'combined'}.log"
    start = time.monotonic()
    item = dict(status="failed", iterations=iterations, callback_seconds=args.callback_timeout)
    with path.open("wb") as log:
        try:
            run = subprocess.run([args.adapter.resolve(), url, str(timeout), str(args.callback_timeout)],
                                 stdout=subprocess.PIPE, stderr=log, timeout=timeout + 45, check=False)
            log.write(run.stdout)
            result = re.fullmatch(rb"Completed in [^,]+, (\d+) layouts, reported value (\S+)", run.stdout.strip())
            if run.returncode == 0 and result:
                try:
                    score = float(result[2])
                except ValueError:
                    score = 0
                if math.isfinite(score) and score > 0:
                    item.update(status="passed", reported_value=score, layouts=int(result[1]))
        except subprocess.TimeoutExpired:
            item["status"] = "timeout"
    item["seconds"] = round(time.monotonic() - start, 3)
    return item


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--adapter", type=Path, default=Path("target/release/examples/speedometer"))
    parser.add_argument("--all", action="store_true", help="also run non-default suites")
    parser.add_argument("--timeout", type=int, default=30, help="seconds per suite")
    parser.add_argument("--callback-timeout", type=int, choices=range(1, 11), default=2,
                        help="top-level callback budget in seconds (diagnostic default 2, browser default 6)")
    parser.add_argument("--measure", type=int, default=0, metavar="ITERATIONS",
                        help="also run the 20 default suites together for a headless measurement")
    parser.add_argument("--measure-timeout", type=int, default=600, help="seconds for the combined run")
    args = parser.parse_args()
    if args.measure < 0 or args.measure_timeout < 1:
        parser.error("invalid measurement settings")
    entries = suites(args.checkout)
    if not args.adapter.is_file() or args.timeout <= 0:
        parser.error("supply an existing adapter and a positive timeout")
    args.output.mkdir(parents=True, exist_ok=False)
    revision = None
    if (args.checkout / ".git").exists():
        git = subprocess.run(["git", "-C", args.checkout.resolve(), "rev-parse", "HEAD"],
                             capture_output=True, text=True, check=False)
        if git.returncode == 0:
            revision = git.stdout.strip()
    with args.adapter.open("rb") as adapter:
        digest = hashlib.file_digest(adapter, "sha256").hexdigest()
    metadata = dict(version="3.1", headless=True, viewport=[1280, 800],
                    revision=revision, iterations=args.measure, suite_timeout=args.timeout,
                    measure_timeout=args.measure_timeout,
                    adapter_sha256=digest,
                    suites=[name for name, enabled in entries if enabled or args.all],
                    default_suites=[name for name, enabled in entries if enabled],
                    callback_seconds=args.callback_timeout)
    (args.output / "provenance.json").write_text(json.dumps(metadata, indent=2) + "\n")
    results = []
    handler = partial(Handler, directory=str(args.checkout.resolve()))
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            measurement = None
            if args.measure:
                measurement = run_page(args, server)
                measurement.update(default_suites=sum(enabled for _, enabled in entries),
                                   headless=True, viewport=[1280, 800])
                (args.output / "measurement.json").write_text(json.dumps(measurement, indent=2) + "\n")
                print(json.dumps(measurement), flush=True)
            for name, enabled in entries:
                if not (enabled or args.all):
                    continue
                item = dict(suite=name, default=enabled, **run_page(args, server, name))
                results.append(item)
                print(json.dumps(item), flush=True)
                (args.output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
        finally:
            server.shutdown()
    return int(any(item["status"] != "passed" for item in results)
               or (measurement is not None and measurement["status"] != "passed"))


if __name__ == "__main__":
    raise SystemExit(main())
