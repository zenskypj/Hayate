"""Run Test262 script variants through Hayate's isolated, phase-aware adapter.

Build with `cargo build --example test262`. --binary retains its previous CLI
syntax as a build-profile hint; use --adapter for an explicit adapter path.
Unsupported host conditions are reported separately and never count as passes.
"""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext
from functools import partial
import hashlib
import json
import math
from pathlib import Path
import re
import subprocess

import yaml
from conformance_results import manifest_paths, write_results
from fetch_test262 import load_manifest
from test262_expectations import evaluate_gate, load_expectations

METADATA = re.compile(r"/\*---(.*?)---\*/", re.S)
FLAGS = {"onlyStrict", "noStrict", "module", "raw", "async", "generated",
         "CanBlockIsFalse", "CanBlockIsTrue", "non-deterministic"}
STATUSES = ("passed", "failed", "unsupported", "harness_error", "runner_error",
            "timeout", "limit", "crash")
ASYNC_PREFIX = "Test262:AsyncTest"


def read_source(path):
    # read_text() normalizes CRLF, which changes some raw grammar tests.
    return path.read_bytes().decode("utf-8")


def metadata(source):
    blocks = METADATA.findall(source)
    if len(blocks) != 1:
        raise ValueError("expected exactly one Test262 metadata block")
    options = yaml.safe_load(blocks[0])
    if not isinstance(options, dict):
        raise ValueError("Test262 metadata must be a mapping")
    for key in ("flags", "includes", "features"):
        values = options.get(key, [])
        if not isinstance(values, list) or not all(isinstance(v, str) for v in values):
            raise ValueError(f"{key} must be a list of strings")
    flags = set(options.get("flags", []))
    if "onlyStrict" in flags and flags & {"noStrict", "module", "raw"}:
        raise ValueError("onlyStrict conflicts with noStrict/module/raw")
    if "module" in flags and "noStrict" in flags:
        raise ValueError("module conflicts with noStrict")
    if {"CanBlockIsTrue", "CanBlockIsFalse"} <= flags:
        raise ValueError("conflicting CanBlock flags")
    negative = options.get("negative")
    if negative is None:
        options.pop("negative", None)
    elif (not isinstance(negative, dict)
          or not isinstance(negative.get("phase"), str)
          or negative.get("phase") not in {"parse", "resolution", "runtime"}
          or not isinstance(negative.get("type"), str) or not negative["type"]):
        raise ValueError("negative requires a valid phase and exception type")
    return options


def variants(options):
    flags = set(options.get("flags", []))
    for flag, variant in (("module", "module"), ("raw", "raw"),
                          ("onlyStrict", "strict"), ("noStrict", "sloppy")):
        if flag in flags:
            return [variant]
    return ["sloppy", "strict"]


def unsupported(options, run_async, module_syntax=False, module=False, can_block=False,
                script_dynamic_import=False, host_bindings=(), source_phase_imports=False):
    flags = set(options.get("flags", []))
    unknown = flags - FLAGS
    if unknown:
        return "unknown flags: " + ", ".join(sorted(unknown))
    parse_only = options.get("negative", {}).get("phase") == "parse"
    if "module" in flags and not (module or parse_only and module_syntax):
        return "runner has no module resolver/phase adapter"
    if not can_block and flags & {"CanBlockIsFalse", "CanBlockIsTrue"}:
        return "runner cannot configure the agent CanBlock condition"
    if "non-deterministic" in flags:
        return "non-deterministic test excluded from this deterministic run"
    if "async" in flags and not run_async:
        return "async disabled; enable --run-async for Promise-job tests"
    negative = options.get("negative")
    if negative and negative["phase"] == "resolution" and not ("module" in flags and module):
        return "runner has no module resolution phase adapter"
    if negative and negative["phase"] == "runtime" and "async" in flags:
        return "async negative tests require structured asynchronous exceptions"
    if not negative or negative["phase"] != "parse":
        features = set(options.get("features", []))
        if "IsHTMLDDA" in features and "$262.IsHTMLDDA" not in host_bindings:
            return "runner lacks the IsHTMLDDA host object"
        if "source-phase-imports" in features and not source_phase_imports:
            return "runner lacks source-phase imports"
        if "dynamic-import" in features and not (module if "module" in flags else script_dynamic_import):
            return "runner lacks dynamic import resolution"
    return ""


def harness_scripts(checkout, options, pinned_files=None):
    flags = options.get("flags", [])
    if "raw" in flags or options.get("negative", {}).get("phase") == "parse":
        return []
    names = ["assert.js", "sta.js"]
    if "async" in flags:
        names.append("doneprintHandle.js")
    names.extend(options.get("includes", []))
    scripts = []
    root = (checkout / "harness").resolve()
    for name in names:
        path = (root / name).resolve()
        if not name.endswith(".js") or not path.is_relative_to(root):
            raise ValueError(f"invalid harness include: {name}")
        if pinned_files is not None:
            relative = path.relative_to(checkout.resolve()).as_posix()
            if relative not in pinned_files:
                raise ValueError(f"harness file is not pinned: {relative}")
        scripts.append({"name": name, "source": read_source(path)})
    return scripts


def adapter_call(adapter, request, timeout):
    process = subprocess.run(
        [str(adapter)], input=json.dumps(request).encode("utf-8"),
        capture_output=True, check=False, timeout=timeout,
    )
    if process.returncode:
        status = "crash" if process.returncode < 0 or process.returncode == 101 else "runner_error"
        return {"status": status, "reason": process.stderr.decode("utf-8", "replace").strip()
                or f"adapter exit status {process.returncode}"}
    try:
        response = json.loads(process.stdout)
        if not isinstance(response, dict) or response.get("protocol") != 1:
            raise ValueError("unexpected protocol")
        if not isinstance(response.get("phase"), str) or response["phase"] not in {"parse", "resolution", "runtime", "harness", "host", "complete"}:
            raise ValueError("invalid phase")
        if not isinstance(response.get("output"), list) or not all(
            isinstance(line, str) for line in response["output"]
        ):
            raise ValueError("invalid output")
        if response["phase"] != "complete" and (
            "error_type" not in response or not isinstance(response.get("message"), str)
            or response["error_type"] is not None and not isinstance(response["error_type"], str)
        ):
            raise ValueError("missing structured error")
        return response
    except (ValueError, UnicodeError) as error:
        return {"status": "runner_error", "reason": f"invalid adapter response: {error}"}


def classify(response, options):
    if "status" in response:
        return response["status"], response["reason"]
    phase = response["phase"]
    diagnostic = response.get("message", "")
    if phase in {"host", "harness"}:
        return "harness_error", f"{response.get('harness', phase)}: {diagnostic}"
    if response.get("error_type") == "ExecutionLimit":
        return "limit", diagnostic
    negative = options.get("negative")
    if negative:
        if phase != negative["phase"]:
            return "failed", f"expected {negative['phase']} error, observed {phase}: {diagnostic}"
        actual = response.get("error_type")
        if actual is None:
            if response.get("thrown_value") is True:
                return "failed", f"expected {negative['type']}, observed a different thrown value: {diagnostic}"
            return "unsupported", "public Error does not preserve the thrown value's constructor"
        if actual == negative["type"]:
            return "passed", ""
        return "failed", f"expected {negative['type']}, observed {actual}: {diagnostic}"
    if phase != "complete":
        return "failed", f"{phase}: {diagnostic}"
    if "async" in options.get("flags", []):
        reports = [line for line in response["output"] if line.startswith(ASYNC_PREFIX)]
        if reports != [ASYNC_PREFIX + "Complete"]:
            return "failed", "; ".join(reports) or "$DONE was not called before the job queue drained"
    return "passed", ""


def test_file(adapter, checkout, path, run_async=False, timeout=5, pinned_files=None,
              module_syntax=False, module=False, host_bindings=(), can_block=False, async_tasks=False,
              script_dynamic_import=False, source_phase_imports=False):
    relative = path.relative_to(checkout).as_posix()
    try:
        source = read_source(path)
        options = metadata(source)
        modes = variants(options)
    except (OSError, ValueError, yaml.YAMLError) as error:
        return [{"path": relative, "variant": "metadata", "status": "runner_error", "reason": str(error)}]
    # Pinned selections cannot import arbitrary, unverified fixture files.
    unpinned = pinned_files is None
    reason = unsupported(options, run_async, module_syntax, module and unpinned, can_block,
                         script_dynamic_import and unpinned, host_bindings, source_phase_imports and unpinned)
    scripts = []
    if not reason:
        try:
            scripts = harness_scripts(checkout, options, pinned_files)
        except (OSError, ValueError) as error:
            return [{"path": relative, "variant": mode, "status": "harness_error", "reason": str(error)}
                    for mode in modes]
        parse_only = options.get("negative", {}).get("phase") == "parse"
        # Conservative host-requirement detection; never count unsupported host
        # tests as engine passes. Includes are inspected as well as the test.
        bodies = [METADATA.sub("", source)]
        for script in scripts:
            body = script["source"]
            if "$262.detachArrayBuffer" in host_bindings and script["name"] == "detachArrayBuffer.js":
                # The upstream helper guards the existence of the host itself.
                # Preserve detection of every other binding, including aliases.
                body = re.sub(r"!\$262\s*\|\|", "", body)
            bodies.append(body)
        supported = [re.escape(key) for key in host_bindings
                     if isinstance(key, str) and re.fullmatch(r"\$262\.[a-zA-Z]+", key)]
        if supported:
            binding = re.compile(r"(?<![\w$])(?:" + "|".join(supported) + r")(?![\w$])")
            bodies = [binding.sub("", body) for body in bodies]
        # A declaration can replace the host object with a test double.
        # Continue checking property access, aliases and every include.
        if host_bindings:
            bodies[0] = re.sub(r"\b(?:var|const|let)\s+\$262\s*=(?!=)", "", bodies[0])
        if not parse_only and any(re.search(r"(?<![\w$])\$262(?![\w$])", body) for body in bodies):
            reason = "runner does not provide the required $262 host binding"
    results = []
    for mode in modes:
        record = {"path": relative, "variant": mode, "negative": options.get("negative"),
                  "flags": options.get("flags", []), "features": options.get("features", [])}
        if reason:
            status, detail = "unsupported", reason
        else:
            request = {"source": ('"use strict";\n' if mode == "strict" else "") + source,
                       "harness": scripts,
                       "parse_only": options.get("negative", {}).get("phase") == "parse"}
            flags = options.get("flags", [])
            if can_block and ("CanBlockIsFalse" in flags or "CanBlockIsTrue" in flags):
                request["can_block"] = "CanBlockIsTrue" in flags
            if async_tasks and "async" in flags:
                request["run_async"] = True
            if mode == "module":
                request["module_syntax"] = True
            if not request["parse_only"] and (mode == "module" or
                    {"dynamic-import", "source-phase-imports"}.intersection(record["features"])):
                request["module_path"] = {"checkout": str(checkout), "entry": str(path)}
            try:
                response = adapter_call(adapter, request, timeout)
                status, detail = classify(response, options)
                record["actual"] = response
            except subprocess.TimeoutExpired:
                status, detail = "timeout", f"process exceeded {timeout:g} seconds"
            except OSError as error:
                status, detail = "runner_error", str(error)
        record.update(status=status, reason=detail)
        results.append(record)
    return results


def select_files(checkout, groups):
    selected, fixtures = set(), set()
    duplicates = 0
    for group in groups:
        path = (checkout / group).resolve()
        if not path.is_relative_to(checkout):
            raise ValueError(f"test path escapes checkout: {group}")
        candidates = sorted(path.rglob("*.js")) if path.is_dir() else [path]
        found = 0
        for candidate in candidates:
            file = candidate.resolve()
            if not file.is_relative_to(checkout) or not file.is_file() or file.suffix != ".js":
                continue
            found += 1
            if "_FIXTURE" in file.name:
                fixtures.add(file)
            elif file in selected:
                duplicates += 1
            else:
                selected.add(file)
        if not found:
            raise ValueError(f"no test files in {group}")
    return sorted(selected), len(fixtures), duplicates


def pinned_manifest(path, checkout):
    manifest = load_manifest(path)
    for name, expected in manifest["files"].items():
        source = (checkout / name).resolve()
        if not source.is_relative_to(checkout):
            raise ValueError(f"manifest path escapes checkout: {name}")
        if hashlib.sha256(source.read_bytes()).hexdigest() != expected:
            raise ValueError(f"pinned file differs: {name}")
    return manifest


def revision_of(checkout):
    try:
        root = subprocess.check_output(["git", "-C", str(checkout), "rev-parse", "--show-toplevel"],
                                       stderr=subprocess.DEVNULL, text=True).strip()
        if Path(root).resolve() == checkout:
            return subprocess.check_output(["git", "-C", str(checkout), "rev-parse", "HEAD"],
                                           text=True).strip()
    except (OSError, subprocess.CalledProcessError):
        pass
    return None


def shared_cases(results):
    """Retain nightly's per-file IDs while requiring all variants to pass."""
    grouped = {}
    for result in results:
        grouped.setdefault(result["path"], []).append(result)
    cases = []
    for path, records in grouped.items():
        states = {record["status"] for record in records}
        status = ("passed" if states == {"passed"} else
                  "skipped" if states == {"unsupported"} else "failed")
        variants = [{key: record[key] for key in ("variant", "status", "reason")}
                    for record in records]
        reason = "; ".join(f"{r['variant']}: {r['status']}: {r['reason']}"
                           for r in records if r["status"] != "passed")
        cases.append({"id": path, "status": status, "reason": reason, "variants": variants})
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("groups", nargs="*", help="paths relative to the Test262 checkout")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/hayate"),
                        help="legacy Hayate CLI path; locate the adapter in its sibling examples directory")
    parser.add_argument("--adapter", type=Path, help="explicit path to the test262 example executable")
    parser.add_argument("--manifest", type=Path,
                        help="pinned JSON subset or legacy newline-delimited fixture paths")
    parser.add_argument("--expectations", type=Path,
                        help="optional exact known-gap regression gate; preserves failed/unsupported results")
    parser.add_argument("--json", type=Path, help="write variant-level results and provenance")
    parser.add_argument("--json-output", type=Path,
                        help="write nightly-compatible per-file results with variant details")
    parser.add_argument("--details", type=int, default=10)
    parser.add_argument("--jobs", type=int, default=1, help="number of concurrent test processes")
    parser.add_argument("--json-lines", type=Path, help="stream variant results to a new file")
    parser.add_argument("--revision-file", type=Path, help="upstream revision of an archive checkout")
    parser.add_argument("--resume-from", type=Path, help="reuse completed files from an identical JSON Lines run")
    parser.add_argument("--timeout", type=float, default=5)
    parser.add_argument("--run-async", action="store_true", help="require one completion after Promise jobs drain")
    args = parser.parse_intermixed_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    checkout = args.checkout.resolve()
    adapter = (args.adapter or args.binary.parent / "examples" /
               ("test262.exe" if args.binary.suffix == ".exe" else "test262")).resolve()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be positive and finite")
    if not adapter.is_file():
        parser.error(f"adapter missing: {adapter}; build cargo build --example test262 (same profile as --binary), or use --adapter")
    if not (checkout / "harness").is_dir():
        parser.error("a Test262 harness directory is required")
    try:
        pinned = args.manifest and args.manifest.suffix.lower() == ".json"
        if pinned and args.groups:
            raise ValueError("use either --manifest or explicit test groups")
        if args.expectations and not pinned:
            raise ValueError("--expectations requires a pinned JSON --manifest")
        manifest = pinned_manifest(args.manifest, checkout) if pinned else None
        revision = manifest["revision"] if manifest else revision_of(checkout)
        archive_file = args.revision_file
        if archive_file is None and revision is None:
            sidecar = checkout.with_name(checkout.name + ".revision")
            if sidecar.is_file():
                archive_file = sidecar
        if archive_file:
            archive_revision = archive_file.read_text(encoding="utf-8").strip()
            if not re.fullmatch(r"[0-9a-f]{40}", archive_revision):
                raise ValueError("revision file must contain a full commit SHA")
            if revision and archive_revision != revision:
                raise ValueError("revision file disagrees with the manifest or git checkout")
            revision = archive_revision
        groups = manifest["tests"] if manifest else list(args.groups)
        if args.manifest and not pinned:
            groups = [p.relative_to(checkout).as_posix()
                      for p in manifest_paths(checkout, args.manifest)] + groups
        if not groups:
            raise ValueError("at least one group or --manifest is required")
        files, fixtures, duplicates = select_files(checkout, groups)
        if not files:
            raise ValueError("selection contains only fixtures, no tests")
        expectations = None
        if args.expectations:
            planned = {(name, mode) for name in manifest["tests"]
                       for mode in variants(metadata(read_source(checkout / name)))}
            expectations = load_expectations(args.expectations, args.manifest, manifest, planned)
        capabilities = subprocess.run([str(adapter), "--capabilities"], capture_output=True,
                                      check=True, timeout=args.timeout)
        info = json.loads(capabilities.stdout)
        if not isinstance(info, dict) or info.get("protocol") != 1 or info.get("name") != "hayate-test262":
            raise ValueError("--adapter is not the Hayate Test262 protocol executable")
    except (OSError, ValueError, KeyError, yaml.YAMLError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    results = []
    shown = 0
    runner_digest = None
    adapter_digest = None
    if args.json or args.json_lines:
        runner_digest = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
        sha256 = hashlib.sha256()
        with adapter.open("rb") as source:
            for chunk in iter(lambda: source.read(1024 * 1024), b""):
                sha256.update(chunk)
        adapter_digest = sha256.hexdigest()
    manifest_digest = hashlib.sha256(args.manifest.read_bytes()).hexdigest() if args.manifest else None
    selection = [path.relative_to(checkout).as_posix() for path in files]
    provenance = {
        "revision": revision, "adapter_sha256": adapter_digest, "runner_sha256": runner_digest,
        "manifest_sha256": manifest_digest, "jobs": args.jobs, "timeout_seconds": args.timeout,
        "run_async": args.run_async, "selection_sha256": hashlib.sha256(
            "\n".join(selection).encode("utf-8")
        ).hexdigest(),
    }
    prior = {}
    if args.resume_from:
        if not args.json_lines or not revision:
            parser.error("resume requires --json-lines and a known upstream revision")
        try:
            metadata_path = args.resume_from.with_suffix(".provenance.json")
            if json.loads(metadata_path.read_text(encoding="utf-8")) != provenance:
                parser.error("resume requires the same Test262 revision, executable and selection")
            with args.resume_from.open(encoding="utf-8") as history:
                for line in history:
                    if not line.endswith("\n"):
                        break
                    result = json.loads(line)
                    prior.setdefault(result["path"], []).append(result)
            if prior:
                prior.pop(next(reversed(prior)))
        except (OSError, KeyError, ValueError) as error:
            parser.error(str(error))
        if prior.keys() - set(selection):
            parser.error("resume file contains paths outside the current selection")
    run_file = partial(test_file, adapter, checkout, run_async=args.run_async,
                       timeout=args.timeout, pinned_files=manifest["files"] if manifest else None,
                       module_syntax=info.get("module_syntax") is True,
                       module=info.get("module") is True, host_bindings=info.get("host_bindings", ()),
                       can_block=info.get("can_block") is True, async_tasks=info.get("async_tasks") is True,
                       script_dynamic_import=info.get("script_dynamic_import") is True,
                       source_phase_imports=info.get("source_phase_imports") is True)
    pool = ThreadPoolExecutor(max_workers=args.jobs) if args.jobs > 1 else nullcontext()
    try:
        stream = (args.json_lines.open("x", encoding="utf-8", buffering=1)
                  if args.json_lines else nullcontext())
    except OSError as error:
        parser.error(str(error))
    def run_or_reuse(path):
        relative = path.relative_to(checkout).as_posix()
        return prior[relative] if relative in prior else run_file(path)

    with stream as output, pool as workers:
        if args.json_lines:
            with args.json_lines.with_suffix(".provenance.json").open("x", encoding="utf-8") as provenance_file:
                json.dump(provenance, provenance_file, indent=2)
                provenance_file.write("\n")
        file_results = workers.map(run_or_reuse, files) if workers else map(run_or_reuse, files)
        for index, variants_result in enumerate(file_results, 1):
            if args.json_lines and index % 1000 == 0:
                print(f"{index}/{len(files)} files", flush=True)
            for result in variants_result:
                results.append(result)
                if output is not None:
                    output.write(json.dumps(result, ensure_ascii=True) + "\n")
                if result["status"] != "passed" and shown < args.details:
                    print(f"{result['path']} [{result['variant']}] {result['status']}: {result['reason']}")
                    shown += 1
    counts = Counter(result["status"] for result in results)
    totals = {status: counts[status] for status in STATUSES}
    print(f"Files: {len(files)}; variants: {len(results)}; fixtures excluded: {fixtures}; duplicate selections: {duplicates}")
    print("Total: " + ", ".join(f"{value} {name}" for name, value in totals.items()))
    print("This report counts each variant the adapter handled and records unsupported cases separately.")
    gate = evaluate_gate(expectations, results) if expectations else None
    if gate:
        print(f"Regression gate: {'matched' if gate['matched'] else 'FAILED'}; "
              f"{gate['observed_non_pass']} non-passing variants remain non-passing in this report.")
        for problem in gate["problems"][:max(0, args.details)]:
            print(f"  {problem}")
    if args.json:
        report = {"schema_version": 1, "test262_revision": revision,
                  "pinned_files_verified": bool(manifest), "adapter": str(adapter),
                  "manifest_sha256": manifest_digest,
                  "runner_sha256": runner_digest,
                  "adapter_sha256": adapter_digest,
                  "capabilities": info, "run_async": args.run_async, "timeout_seconds": args.timeout,
                  "full_corpus": not args.manifest and groups == ["test"] and args.run_async,
                  "selected_files": len(files), "variants": len(results), "excluded_fixtures": fixtures,
                  "duplicate_selections": duplicates, "counts": totals, "results": results}
        report["regression_gate"] = gate
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    write_results(args.json_output, "js", shared_cases(results))
    # Nightly permits exit 1 for known engine gaps; infrastructure failures
    # must never establish a green baseline through that compatibility path.
    if args.json_output and any(counts[status] for status in
                                ("harness_error", "runner_error", "timeout", "limit", "crash")):
        return 2
    if gate is not None:
        return int(not gate["matched"])
    return int(not counts["passed"] or any(counts[status] for status in STATUSES if status != "passed"))


if __name__ == "__main__":
    raise SystemExit(main())
