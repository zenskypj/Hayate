#!/usr/bin/env python3
"""Iterate every URL in the freshly generated WPT manifest against Hayate."""
import argparse
from collections import Counter, OrderedDict, deque
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
import hashlib
import json
import os
import re
import socket
from pathlib import Path
import subprocess
import tempfile
import time
from threading import Lock
from urllib.parse import parse_qs, quote, urljoin, urlsplit

from PIL import Image, ImageChops

HOST = "web-platform.test"
SERVER_CONFIG = Path(__file__).with_name("wpt") / "config.json"
AUTOMATED = {"testharness", "test262", "reftest", "crashtest"}
SCHEDULED_KINDS = ("testharness", "reftest", "crashtest", "test262")


def digest(path):
    sha256 = hashlib.sha256()
    with path.open("rb") as input_file:
        for chunk in iter(lambda: input_file.read(1024 * 1024), b""):
            sha256.update(chunk)
    return sha256.hexdigest()


def leaves(tree, prefix=""):
    for name, value in tree.items():
        path = prefix + name
        if isinstance(value, dict):
            yield from leaves(value, path + "/")
        else:
            for item in value[1:]:
                yield path, item


def flags(path):
    url = urlsplit(path)
    filename = url.path.rsplit("/", 1)[-1]
    return set(filename.split(".")[1:-1]) | set(parse_qs(url.query).get("wpt_flags", []))


def resolve_test(path, ports):
    url = urlsplit(path)
    parts = flags(path)
    secure = bool({"https", "h2", "serviceworker", "serviceworker-module"} & parts)
    port = ports["https" if secure else "http"][0]
    host = ["www", HOST] if "www" in parts else [HOST]
    encoded = quote(url.path, safe="/%:@;+,=&")
    return url._replace(scheme="https" if secure else "http",
                        netloc=f"{'.'.join(host)}:{port}", path="/" + encoded.lstrip("/")).geturl()


def difference(source, target):
    diff = ImageChops.difference(source, target)
    red, green, blue = diff.split()
    merged = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    return merged.getextrema()[1], source.width * source.height - merged.histogram()[0]


def compare(first, second, relation, fuzzy):
    if first.size != second.size:
        return relation == "!="
    delta, pixels = difference(first, second)
    if not fuzzy:
        equal = pixels == 0
    else:
        (delta_min, delta_max), (pixels_min, pixels_max) = fuzzy
        equal = (
            (pixels == 0 and pixels_min == 0)
            or (delta == 0 and delta_min == 0)
            or (delta_min <= delta <= delta_max and pixels_min <= pixels <= pixels_max)
        )
    return equal if relation == "==" else not equal


class Runner:
    def __init__(self, args, catalog):
        self.args = args
        self.catalog = catalog
        self.reference_images = OrderedDict()
        self.reference_lock = Lock()
        self.environment = os.environ.copy()
        for key in ("http_proxy", "https_proxy", "all_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"):
            self.environment.pop(key, None)
        self.environment.update(
            KAZE_PRIVATE="1", LD_PRELOAD=str(args.loopback), FONTCONFIG_FILE=str(args.fonts),
        )

    def probe(self, kind, url, timeout, output):
        process = subprocess.run(
            [str(self.args.probe), kind, url, str(timeout), str(output), str(self.args.ca)],
            env=self.environment, capture_output=True, text=True, errors="replace",
            timeout=timeout + 12,
        )
        if process.returncode:
            return {"status": "crash" if process.returncode < 0 or process.returncode == 101 else "runner_error",
                    "reason": process.stderr[-1500:] or f"exit {process.returncode}"}
        try:
            return json.loads(process.stdout.strip().splitlines()[-1])
        except (IndexError, ValueError):
            return {"status": "runner_error", "reason": "invalid probe result"}

    def screenshot(self, address, timeout, output, is_reference):
        if is_reference:
            with self.reference_lock:
                cached = self.reference_images.get(address)
                if cached is not None:
                    self.reference_images.move_to_end(address)
                    return cached
        outcome = self.probe("reftest", address, timeout, output)
        if outcome["status"] != "complete":
            return outcome
        with Image.open(output) as bitmap:
            image = bitmap.convert("RGB")
        if is_reference:
            with self.reference_lock:
                self.reference_images[address] = image
                self.reference_images.move_to_end(address)
                if len(self.reference_images) > 48:
                    self.reference_images.popitem(last=False)
        return image

    def reftest(self, url, item, output, timeout):
        screenshots = {}
        checks = []
        stack = [(url, urljoin(url, ref), relation, item[-1]) for ref, relation in reversed(item[1])]
        seen = set()
        first_error = None
        while stack:
            source, target, relation, metadata = stack.pop()
            key = (source, target, relation)
            if key in seen:
                continue
            seen.add(key)
            if len(seen) > 200:
                return {"status": "limit", "reason": "reference graph exceeded 200 edges", "checks": checks}
            images = []
            for address in (source, target):
                if address not in screenshots:
                    screenshots[address] = self.screenshot(address, timeout, output, address == target)
                images.append(screenshots[address])
            error = next((image for image in images if isinstance(image, dict)), None)
            if error:
                first_error = error if first_error is None else first_error
                continue
            tolerances = {}
            for item_key, limits in metadata.get("fuzzy", []):
                if isinstance(item_key, list):
                    if len(item_key) == 3:
                        start, end, op = item_key
                        tolerances[(urljoin(source, start), urljoin(source, end), op)] = limits
                elif item_key is None:
                    tolerances[None] = limits
                else:
                    tolerances[urljoin(source, item_key)] = limits
            fuzzy = tolerances.get(key, tolerances.get(target, tolerances.get(None)))
            passed = compare(*images, relation, fuzzy)
            checks.append({"source": source, "reference": target, "operator": relation, "passed": passed})
            if passed:
                following = self.catalog.get(target)
                if not following or not following[1]:
                    return {"status": "passed", "checks": checks}
                stack.extend((target, urljoin(target, ref), op, following[-1])
                             for ref, op in reversed(following[1]))
        if first_error:
            return {**first_error, "checks": checks}
        return {"status": "failed", "reason": "no reference path satisfied its comparisons", "checks": checks}

    def run(self, case):
        kind, path, variant, item = case
        record = {"kind": kind, "path": path, "variant": variant}
        metadata = item[-1]
        if kind not in AUTOMATED:
            reason = {
                "manual": "requires a human observer",
                "visual": "requires a visual reference or human observer",
                "aamtest": "requires OS accessibility inspection",
                "print-reftest": "requires the WPT print-to-PDF executor",
                "wdspec": "requires a Hayate WebDriver endpoint",
            }.get(kind, "WPT manifest type has no Hayate executor")
            return {**record, "status": "unsupported", "reason": reason}
        if metadata.get("testdriver"):
            return {**record, "status": "unsupported", "reason": "requires WPT testdriver automation"}
        if metadata.get("jsshell"):
            return {**record, "status": "unsupported", "reason": "requires the WPT JS shell executor"}
        if metadata.get("pac"):
            return {**record, "status": "unsupported", "reason": "requires a proxy auto-configuration executor"}
        if flags(variant) & {"h2", "h3", "websocket-h3", "webtransport-h3"}:
            return {**record, "status": "unsupported", "reason": "requires HTTP/2 or HTTP/3 transport"}
        variant_url = urlsplit(variant)
        if variant_url.scheme or variant_url.netloc:
            return {**record, "status": "unsupported", "reason": "manifest URL is not local"}
        url = resolve_test(variant, self.args.ports)
        timeout = 60 if metadata.get("timeout") == "long" else 10
        try:
            with tempfile.TemporaryDirectory(dir=self.args.output.parent, prefix="wpt-case-") as work:
                output = Path(work) / "frame.png"
                if kind == "reftest":
                    outcome = self.reftest(url, item, output, timeout)
                else:
                    outcome = self.probe(kind, url, timeout, output)
                    if outcome["status"] == "report":
                        report = outcome["report"]
                        tests = report.get("subtests", [])
                        status = report.get("status")
                        if status == 0:
                            outcome["status"] = (
                                "passed" if all(test.get("status") == 0 for test in tests) else "failed"
                            )
                        elif status == 2:
                            outcome["status"] = "timeout"
                        else:
                            outcome["status"] = "harness_error"
                    elif outcome["status"] == "complete":
                        outcome["status"] = "passed"
                return {**record, **outcome}
        except subprocess.TimeoutExpired:
            return {**record, "status": "timeout", "reason": "probe process exceeded its watchdog limit"}
        except (OSError, ValueError, KeyError, TypeError) as error:
            return {**record, "status": "runner_error", "reason": str(error)}


def scheduled_cases(cases):
    by_kind = {kind: deque() for kind in SCHEDULED_KINDS}
    for case in cases:
        kind = case[0]
        if kind in by_kind:
            by_kind[kind].append(case)
        else:
            yield case
    pending = deque(queue for queue in by_kind.values() if queue)
    while pending:
        queue = pending.popleft()
        yield queue.popleft()
        if queue:
            pending.append(queue)


def next_cases(remaining, count):
    for _ in range(count):
        case = next(remaining, None)
        if case is None:
            break
        yield case


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("manifest", "probe", "ca", "fonts", "loopback", "output", "revision"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--server-config", default=SERVER_CONFIG, type=Path)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--resume-from", type=Path, help="reuse completed results from an identical WPT run")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--match", default="", help="select variants containing this substring")
    selection.add_argument("--match-regex", help="select variants matching this regular expression")
    parser.add_argument("--kind", choices=sorted(AUTOMATED), action="append")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    try:
        pattern = re.compile(args.match_regex) if args.match_regex is not None else None
    except re.error as error:
        parser.error(f"invalid --match-regex: {error}")
    args.ports = json.loads(args.server_config.read_text(encoding="utf-8"))["ports"]
    for name in ("probe", "ca", "fonts", "loopback"):
        path = getattr(args, name).resolve()
        if not path.is_file():
            parser.error(f"{name} file not found: {path}")
        setattr(args, name, path)
    for scheme in ("http", "https"):
        try:
            with socket.create_connection(("127.0.0.1", args.ports[scheme][0]), timeout=2):
                pass
        except OSError as error:
            parser.error(f"WPT {scheme} server is unavailable: {error}")
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))["items"]
    catalog = {}
    cases = []
    for kind, group in manifest.items():
        if kind == "support":
            continue
        for path, item in leaves(group):
            variant = item[0] or path
            if kind == "reftest":
                catalog[resolve_test(variant, args.ports)] = item
            selected = pattern.search(variant) if pattern is not None else args.match in variant
            if selected and (not args.kind or kind in args.kind):
                cases.append((kind, path, variant, item))
    counts = Counter()
    start = time.monotonic()
    provenance = {
        "revision": args.revision.read_text().strip(),
        "manifest_sha256": digest(args.manifest),
        "probe_sha256": digest(args.probe),
        "server_config_sha256": digest(args.server_config),
        "ca_sha256": digest(args.ca),
        "fonts_sha256": digest(args.fonts),
        "loopback_sha256": digest(args.loopback),
        "runner_sha256": digest(Path(__file__)),
        "cases": len(cases),
        "match": args.match,
        "match_regex": args.match_regex,
        "kinds": args.kind,
        "jobs": args.jobs,
    }
    prior = {}
    if args.resume_from:
        previous = args.resume_from.with_suffix(".provenance.json")
        try:
            original = json.loads(previous.read_text(encoding="utf-8"))
            if original != provenance:
                parser.error("resume requires the same corpus, probe, server options and selection")
            with args.resume_from.open(encoding="utf-8") as history:
                for line in history:
                    if not line.endswith("\n"):
                        break
                    result = json.loads(line)
                    key = result["kind"], result["path"], result["variant"]
                    prior[key] = result
        except (OSError, KeyError, ValueError) as error:
            parser.error(str(error))
    keys = {case[:3] for case in cases}
    if prior.keys() - keys:
        parser.error("resume file contains cases outside the current selection")
    with args.output.open("x", buffering=1, encoding="utf-8") as out, ThreadPoolExecutor(max_workers=args.jobs) as pool:
        with args.output.with_suffix(".provenance.json").open("x", encoding="utf-8") as metadata:
            json.dump(provenance, metadata, indent=2)
            metadata.write("\n")
        print(json.dumps(provenance), flush=True)
        for result in prior.values():
            counts[(result["kind"], result["status"])] += 1
            out.write(json.dumps(result, ensure_ascii=True) + "\n")
        runner = Runner(args, catalog)
        remaining = scheduled_cases(case for case in cases if case[:3] not in prior)
        active = {pool.submit(runner.run, case) for case in next_cases(remaining, args.jobs)}
        position = len(prior)
        while active:
            finished, active = wait(active, return_when=FIRST_COMPLETED)
            for future in finished:
                position += 1
                result = future.result()
                counts[(result["kind"], result["status"])] += 1
                out.write(json.dumps(result, ensure_ascii=True) + "\n")
                if position % 100 == 0:
                    print(f"{position}/{len(cases)} {dict(counts)}", flush=True)
            active.update(pool.submit(runner.run, case) for case in next_cases(remaining, len(finished)))
    summary = {
        **provenance,
        "elapsed_seconds": round(time.monotonic() - start),
        "counts": {f"{kind}/{status}": count for (kind, status), count in counts.items()},
    }
    args.output.with_suffix(".summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary), flush=True)


if __name__ == "__main__":
    main()
