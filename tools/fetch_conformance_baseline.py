#!/usr/bin/env python3
"""Download the latest unexpired sample from a successful default-branch run."""

import argparse
import json
from pathlib import Path
import subprocess


def gh_json(*args):
    return json.loads(subprocess.check_output(["gh", *args], text=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--branch", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    runs = gh_json("run", "list", "--repo", args.repository,
                   "--workflow", "nightly-conformance.yml", "--branch", args.branch,
                   "--status", "success", "--limit", "100", "--json", "databaseId")
    if not runs:
        print("No successful nightly exists: establishing the first baseline.")
        return
    for run in runs:
        identifier = str(run["databaseId"])
        artifacts = gh_json("api", f"repos/{args.repository}/actions/runs/{identifier}/artifacts")
        if any(item["name"] == "conformance-results" and not item["expired"]
               for item in artifacts["artifacts"]):
            subprocess.run(["gh", "run", "download", identifier, "--repo", args.repository,
                            "--name", "conformance-results", "--dir", str(args.output)], check=True)
            if not (args.output / "results.json").is_file():
                raise SystemExit("Previous artifact has no results.json; baseline not accepted.")
            print(f"Using successful run {identifier} as the comparison baseline.")
            return
    raise SystemExit("Successful runs exist but their artifacts are unavailable. "
                     "Review the results, then explicitly reset the baseline with workflow_dispatch.")


if __name__ == "__main__":
    main()
