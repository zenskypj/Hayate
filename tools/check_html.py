"""Compare Hayate's DOM output with a local WPT HTML tree-construction corpus."""
import argparse
from collections import Counter
from difflib import unified_diff
from pathlib import Path
import re
import subprocess

from conformance_results import manifest_paths, write_results

SECTION = re.compile(r"(?m)^#(description|errors|new-errors|document-fragment|document|script-on|script-off)\n")


def cases(path):
    raw = path.read_bytes().decode("utf-8")
    for index, fixture in enumerate(re.split(r"(?m)^#data\n", raw)[1:], 1):
        source, *sections = SECTION.split(fixture)
        metadata = dict(zip(sections[::2], sections[1::2], strict=True))
        yield index, source.removesuffix("\n"), metadata


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/hayate"))
    parser.add_argument("--diffs", type=int, default=3)
    parser.add_argument("--run-scripted", action="store_true", help="execute script-on document fixtures")
    parser.add_argument("--manifest", type=Path, help="fixture paths relative to fixtures")
    parser.add_argument("--json-output", type=Path, help="write every case outcome, including skips")
    args = parser.parse_args()
    try:
        paths = (manifest_paths(args.fixtures, args.manifest) if args.manifest else
                 sorted(args.fixtures.glob("*.dat")) if args.fixtures.is_dir() else [args.fixtures])
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if not paths or not args.binary.is_file():
        parser.error("the WPT fixture path and compiled Hayate executable are required")
    outcomes = Counter()
    records = []
    root = args.fixtures.resolve() if args.fixtures.is_dir() else args.fixtures.resolve().parent
    shown = 0
    for fixture in paths:
        file_counts = Counter()
        for index, source, metadata in cases(fixture):
            identifier = f"{fixture.resolve().relative_to(root).as_posix()}:{index}"
            if "script-on" in metadata and not args.run_scripted:
                file_counts["scripted"] += 1
                records.append({"id": identifier, "status": "skipped", "reason": "script-on fixture"})
                continue
            fragment = metadata.get("document-fragment")
            flags = ["--script-off"] if "script-off" in metadata else []
            if fragment is None:
                flags.append("--run-html" if "script-on" in metadata else "--parse-html")
            else:
                flags.extend(["--parse-fragment", fragment.strip()])
            expected = metadata["document"].rstrip("\n")
            try:
                invocation = subprocess.run(
                    [str(args.binary.resolve()), *flags, "-"], input=source.encode("utf-8"),
                    capture_output=True, check=False, timeout=3,
                )
                actual = invocation.stdout.decode("utf-8").rstrip("\n")
                error = invocation.stderr.decode("utf-8").strip() if invocation.returncode else ""
            except subprocess.TimeoutExpired:
                error, actual = "parser timed out", ""
            result = "passed" if actual == expected and not error else "failed"
            file_counts[result] += 1
            records.append({"id": identifier, "status": result,
                            "reason": error or ("tree mismatch" if result == "failed" else "")})
            if result == "failed" and shown < args.diffs:
                print(f"\n{fixture.name}:{index} {source!r}")
                if error:
                    print(error)
                print("\n".join(unified_diff(
                    expected.splitlines(), actual.splitlines(),
                    fromfile="WPT", tofile="Hayate", lineterm="",
                )))
                shown += 1
        outcomes.update(file_counts)
        if file_counts["failed"]:
            print(f"{fixture.name}: {file_counts['passed']} passed, {file_counts['failed']} failed")
    print(f"Total: {outcomes['passed']} passed, {outcomes['failed']} failed, "
          f"{outcomes['scripted']} scripted cases skipped")
    write_results(args.json_output, "html", records)
    return int(bool(outcomes["failed"] or outcomes["scripted"] or not outcomes["passed"]))


if __name__ == "__main__":
    raise SystemExit(main())
