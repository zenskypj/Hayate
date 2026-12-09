"""Exact known-gap regression gates; never change the underlying test results."""
import hashlib
import json


def load_expectations(path, manifest_path, manifest, planned):
    expected = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(expected, dict) or expected.get("schema_version") != 1:
        raise ValueError("expected regression expectations version 1")
    digest = hashlib.sha256(manifest_path.read_bytes()).hexdigest()
    if expected.get("test262_revision") != manifest["revision"] or expected.get("manifest_sha256") != digest:
        raise ValueError("expectations revision or manifest SHA-256 differs")
    if expected.get("file_count") != len(set(manifest["tests"])) or expected.get("variant_count") != len(planned):
        raise ValueError("expectations file/variant count differs from the pinned selection")
    records = expected.get("non_pass")
    if not isinstance(records, list):
        raise ValueError("expectations non_pass must be a list")
    known = {}
    for record in records:
        if not isinstance(record, dict) or not all(isinstance(record.get(key), str)
                                                   for key in ("path", "variant", "status", "reason")):
            raise ValueError("expectation requires path, variant, status and reason strings")
        key = (record["path"], record["variant"])
        if key not in planned or key in known:
            raise ValueError(f"unknown or duplicate expected variant: {key}")
        # Infrastructure failure, timeout, execution limits and crashes can
        # never be turned into a green gate by listing them in this file.
        if record["status"] not in {"failed", "unsupported"}:
            raise ValueError(f"cannot expect {record['status']}: {key}")
        known[key] = (record["status"], record["reason"])
    return {"path": str(path.resolve()), "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "known": known, "planned": planned}


def evaluate_gate(expectations, results):
    problems = []
    observed = {}
    for record in results:
        key = (record["path"], record["variant"])
        if key in observed:
            problems.append(f"duplicate result: {key}")
        observed[key] = (record["status"], record["reason"])
        if record["status"] not in {"passed", "failed", "unsupported"}:
            problems.append(f"unacceptable result {record['status']}: {key}")
    missing = expectations["planned"] - observed.keys()
    extra = observed.keys() - expectations["planned"]
    problems.extend(f"missing variant result: {key}" for key in sorted(missing))
    problems.extend(f"unexpected variant result: {key}" for key in sorted(extra))
    actual = {key: value for key, value in observed.items() if value[0] != "passed"}
    known = expectations["known"]
    for key in sorted(actual.keys() - known.keys()):
        problems.append(f"new non-pass: {key}: {actual[key]}")
    for key in sorted(known.keys() - actual.keys()):
        problems.append(f"expected non-pass disappeared (review improvement or missing run): {key}")
    for key in sorted(known.keys() & actual.keys()):
        if known[key] != actual[key]:
            problems.append(f"changed non-pass: {key}: expected {known[key]}, observed {actual[key]}")
    return {"matched": not problems, "expectations_path": expectations["path"],
            "expectations_sha256": expectations["sha256"],
            "expected_variants": len(expectations["planned"]), "observed_variants": len(results),
            "expected_non_pass": len(known), "observed_non_pass": len(actual), "problems": problems}
