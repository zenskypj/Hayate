"""Fetch only the files in a pinned Test262 manifest, retaining its LICENSE.

No complete git checkout, package manager, or runtime dependency is needed.
Existing matching files are reused. --offline verifies the cache without I/O
to the network. Every downloaded file is bounded and SHA-256 checked.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import tempfile
from urllib.parse import quote
from urllib.request import Request, urlopen

REPOSITORY = "https://github.com/tc39/test262"
MAX_FILE_BYTES = 2 * 1024 * 1024


def load_manifest(path):
    manifest = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(manifest, dict) or manifest.get("schema_version") != 1 or manifest.get("repository") != REPOSITORY:
        raise ValueError("expected a Test262 subset manifest version 1")
    if not isinstance(manifest.get("revision"), str) or not re.fullmatch(r"[0-9a-f]{40}", manifest["revision"]):
        raise ValueError("a full commit SHA is required")
    files = manifest.get("files")
    if not isinstance(files, dict) or not files or len(files) > 256 or "LICENSE" not in files:
        raise ValueError("manifest must contain LICENSE and at most 256 pinned files")
    for name, digest in files.items():
        path = PurePosixPath(name)
        if path.is_absolute() or ".." in path.parts or "\\" in name:
            raise ValueError(f"invalid manifest path: {name}")
        if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError(f"missing SHA-256 for {name}")
    tests = manifest.get("tests")
    if not isinstance(tests, list) or not tests or any(not isinstance(name, str) or name not in files for name in tests):
        raise ValueError("selected tests must have pinned file digests")
    return manifest


def fetch_file(destination, revision, name, expected, offline=False):
    path = (destination / name).resolve()
    if not path.is_relative_to(destination):
        raise ValueError(f"path escapes destination: {name}")
    if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == expected:
        return path.stat().st_size
    if offline:
        raise ValueError(f"offline file is missing or differs: {name}")
    request = Request(f"https://raw.githubusercontent.com/tc39/test262/{revision}/{quote(name, safe='/')}",
                      headers={"User-Agent": "Hayate-Test262-Subset/1"})
    with urlopen(request, timeout=30) as response:
        data = response.read(MAX_FILE_BYTES + 1)
    if len(data) > MAX_FILE_BYTES or hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"download size or SHA-256 mismatch: {name}")
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temporary:
        temporary.write(data)
        temporary_path = Path(temporary.name)
    try:
        temporary_path.replace(path)
    finally:
        temporary_path.unlink(missing_ok=True)
    return len(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--manifest", type=Path, default=Path(__file__).with_name("test262-subset.json"))
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    try:
        manifest = load_manifest(args.manifest)
        destination = args.destination.resolve()
        destination.mkdir(parents=True, exist_ok=True)
        def fetch(item):
            return fetch_file(destination, manifest["revision"], *item, args.offline)
        with ThreadPoolExecutor(max_workers=4) as pool:
            total = sum(pool.map(fetch, manifest["files"].items()))
        provenance = {"repository": REPOSITORY, "revision": manifest["revision"],
                      "manifest_sha256": hashlib.sha256(args.manifest.read_bytes()).hexdigest(),
                      "files": len(manifest["files"]), "tests": len(manifest["tests"])}
        (destination / "PROVENANCE.json").write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
    print(f"Verified {len(manifest['files'])} files ({total} bytes), {len(manifest['tests'])} tests at {manifest['revision']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
