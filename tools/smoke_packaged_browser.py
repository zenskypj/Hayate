#!/usr/bin/env python3
"""Check a packaged browser renders a local page and keeps its desktop window alive."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import signal
import struct
import subprocess
import sys
import time


def run(args):
    binary = args.binary.resolve()
    fixture = Path(__file__).resolve().parent / "ci/package-smoke.html"
    args.output.mkdir(parents=True, exist_ok=True)
    screenshot = (args.output / "render.png").resolve()
    report = {"binary_sha256": sha256(binary.read_bytes()).hexdigest(), "platform": sys.platform}
    with (args.output / "render.log").open("w", encoding="utf-8") as log:
        subprocess.run([str(binary), "--render-html", str(fixture), str(screenshot), "640", "400"],
                       check=True, stdout=log, stderr=subprocess.STDOUT, timeout=60)
    data = screenshot.read_bytes()
    if len(data) < 100 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError("packaged renderer did not produce a PNG")
    width, height = struct.unpack(">II", data[16:24])
    if width != 640 or height < 400:
        raise ValueError(f"unexpected render dimensions: {width} x {height}")
    report["render"] = {"width": width, "height": height, "bytes": len(data)}
    if sys.platform == "win32":
        with (args.output / "sandbox.log").open("w", encoding="utf-8") as log:
            subprocess.run([str(binary), "--check-page-sandbox"], check=True,
                           stdout=log, stderr=subprocess.STDOUT, timeout=90)
        report["page_sandbox"] = "passed"
    with (args.output / "desktop.log").open("w", encoding="utf-8") as log:
        process = subprocess.Popen([str(binary), "--private", "about:blank"], stdout=log,
                                   stderr=subprocess.STDOUT, start_new_session=sys.platform != "win32")
        try:
            time.sleep(5)
            if process.poll() is not None:
                raise ValueError(f"desktop exited during startup: {process.returncode}")
            report["desktop"] = "running after five seconds"
        finally:
            if sys.platform == "win32":
                subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
            else:
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=10)
    (args.output / "smoke.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        args.output.mkdir(parents=True, exist_ok=True)
        (args.output / "failure.txt").write_text(str(error) + "\n", encoding="utf-8")
        raise SystemExit(f"Package smoke test failed: {error}")


if __name__ == "__main__":
    main()
