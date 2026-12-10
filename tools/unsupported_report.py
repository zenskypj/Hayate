#!/usr/bin/env python3
"""Render an explicit local URL list and summarize opt-in Hayate JSONL diagnostics.

No telemetry service is contacted. Rendering visits only the supplied URLs and
normal resources needed by those pages, using Hayate's ordinary network policy.
"""
from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit

KINDS = {"css-property", "css-at-rule", "js-global", "js-method", "js-syntax", "load-error"}


def summarize(path: Path) -> tuple[list[dict], int]:
    counts: Counter = Counter()
    skipped = 0
    with path.open(encoding="utf-8") as source:
        for line in source:
            try:
                row = json.loads(line)
                key = (row["url"], row["kind"], row["name"])
                count = row["count"]
                if (
                    not all(isinstance(value, str) for value in key)
                    or key[1] not in KINDS
                    or not isinstance(count, int)
                    or isinstance(count, bool)
                    or count <= 0
                    or len(key[0]) > 2048
                    or len(key[2]) > 160
                ):
                    raise ValueError("invalid diagnostic record")
                counts[key] += count
            except (ValueError, TypeError, KeyError):
                # A process may have been interrupted during an append. Keep
                # complete records and report, rather than hide, invalid lines.
                skipped += 1
    rows = [
        {"url": url, "kind": kind, "name": name, "count": count}
        for (url, kind, name), count in sorted(counts.items(), key=lambda item: (-item[1], item[0]))
    ]
    return rows, skipped


def summarize_features(rows: list[dict]) -> list[dict]:
    totals: Counter = Counter()
    sites: dict[tuple[str, str], set[tuple[str, str, int]]] = {}
    for row in rows:
        feature = (row["kind"], row["name"])
        totals[feature] += row["count"]
        try:
            url = urlsplit(row["url"])
            if url.scheme in {"http", "https"} and url.hostname:
                origin = (url.scheme, url.hostname, url.port or (443 if url.scheme == "https" else 80))
                sites.setdefault(feature, set()).add(origin)
        except ValueError:
            continue
    return [
        {"kind": kind, "name": name, "count": count, "sites": len(sites.get((kind, name), ()))}
        for (kind, name), count in sorted(
            totals.items(),
            key=lambda item: (-len(sites.get(item[0], ())), -item[1], item[0]),
        )
    ]


def render_urls(args: argparse.Namespace) -> list[dict]:
    results = []
    with tempfile.TemporaryDirectory(prefix="hayate-diagnostics-") as temporary:
        for line_number, raw in enumerate(args.urls.read_text(encoding="utf-8").splitlines(), 1):
            address = raw.strip()
            if not address or address.startswith("#"):
                continue
            parsed = urlsplit(address)
            if parsed.scheme not in {"http", "https"} or not parsed.hostname or parsed.username or parsed.password:
                raise ValueError(f"URL list line {line_number}: expected an HTTP(S) URL without credentials")
            command = [str(args.hayate.resolve()), "--log-unsupported", str(args.log.resolve())]
            if args.full_urls:
                command.append("--log-unsupported-full-urls")
            command += ["--render-url", address, str(Path(temporary) / "page.png")]
            try:
                completed = subprocess.run(command, capture_output=True, timeout=args.timeout, check=False)
                status = "ok" if completed.returncode == 0 else "failed"
                result = {"line": line_number, "status": status, "exit_code": completed.returncode}
            except subprocess.TimeoutExpired:
                result = {"line": line_number, "status": "timeout", "exit_code": None}
            # Do not copy stdout/stderr: page script output can contain secrets.
            results.append(result)
            print(f"URL list line {line_number}: {result['status']}", file=sys.stderr)
    return results


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", required=True, type=Path, help="JSONL log to append to or analyze")
    parser.add_argument("--urls", type=Path, help="optional local UTF-8 file, one HTTP(S) URL per line")
    parser.add_argument("--hayate", type=Path, default=Path("target/release/hayate"), help="Hayate executable for --urls")
    parser.add_argument("--timeout", type=float, default=60, help="per-page timeout in seconds")
    parser.add_argument("--full-urls", action="store_true", help="opt in to recording paths and query strings")
    parser.add_argument("--output", type=Path, help="write JSON report here; otherwise print to stdout")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    try:
        renders = render_urls(args) if args.urls else []
        rows, skipped = summarize(args.log) if args.log.exists() else ([], 0)
        report = {
            "features": summarize_features(rows),
            "records": rows,
            "invalid_lines": skipped,
            "renders": renders,
        }
        encoded = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
        if args.output:
            args.output.write_text(encoded, encoding="utf-8")
        else:
            sys.stdout.write(encoded)
        if skipped:
            print(f"Skipped {skipped} invalid or incomplete JSONL lines", file=sys.stderr)
        return int(any(result["status"] != "ok" for result in renders))
    except (OSError, ValueError) as error:
        print(f"unsupported_report: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
