"""Stable per-case reports shared by the local conformance runners."""

from collections import Counter
import json
from pathlib import Path


def manifest_paths(root, manifest):
    root = root.resolve()
    paths = []
    for line in manifest.read_text(encoding="utf-8").splitlines():
        name = line.strip()
        if not name or name.startswith("#"):
            continue
        path = (root / name).resolve()
        if not path.is_relative_to(root) or not path.is_file():
            raise ValueError(f"manifest fixture is missing or outside checkout: {name}")
        if path in paths:
            raise ValueError(f"duplicate manifest fixture: {name}")
        paths.append(path)
    if not paths:
        raise ValueError("fixture manifest is empty")
    return paths


def write_results(path, suite, cases):
    if path is None:
        return
    if len({case["id"] for case in cases}) != len(cases):
        raise ValueError("duplicate conformance case identifiers")
    result = {
        "schema": 1,
        "suite": suite,
        "counts": dict(Counter(case["status"] for case in cases)),
        "cases": cases,
    }
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
