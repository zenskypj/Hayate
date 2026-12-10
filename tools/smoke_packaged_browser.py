#!/usr/bin/env python3
"""Check a packaged browser renders the fixture and paints a desktop page."""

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
import zlib


def png_rows(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("packaged renderer did not produce a PNG")
    header = None
    compressed = bytearray()
    offset = 8
    complete = False
    while offset + 12 <= len(data):
        length, kind = struct.unpack_from(">I4s", data, offset)
        end = offset + 8 + length
        if end + 4 > len(data):
            raise ValueError("truncated PNG chunk")
        contents = data[offset + 8:end]
        (checksum,) = struct.unpack_from(">I", data, end)
        if zlib.crc32(kind + contents) != checksum:
            raise ValueError("invalid PNG chunk checksum")
        if kind == b"IHDR" and offset == 8 and length == 13:
            header = struct.unpack(">IIBBBBB", contents)
        elif kind == b"IDAT":
            compressed.extend(contents)
        elif kind == b"IEND" and length == 0:
            complete = True
            break
        offset = end + 4
    if not complete or header is None:
        raise ValueError("incomplete PNG")
    width, height, depth, color, compression, filtering, interlace = header
    if (width != 640 or not 400 <= height <= 4096 or depth != 8 or color not in (2, 6)
            or compression or filtering or interlace):
        raise ValueError(f"unexpected PNG format: {header}")
    channels = 3 if color == 2 else 4
    stride = width * channels
    size = height * (stride + 1)
    decoder = zlib.decompressobj()
    decoded = decoder.decompress(compressed, size + 1)
    if not decoder.eof or len(decoded) != size:
        raise ValueError("invalid PNG pixel data")
    previous = bytearray(stride)
    for offset in range(0, size, stride + 1):
        kind = decoded[offset]
        if kind > 4:
            raise ValueError("invalid PNG row filter")
        row = bytearray(decoded[offset + 1:offset + 1 + stride])
        if kind:
            for index in range(stride):
                left, above = row[index - channels] if index >= channels else 0, previous[index]
                if kind == 4:
                    diagonal = previous[index - channels] if index >= channels else 0
                    distances = (abs(above - diagonal), abs(left - diagonal), abs(left + above - 2 * diagonal))
                    predictor = (left, above, diagonal)[distances.index(min(distances))]
                else:
                    predictor = (left, above, (left + above) // 2)[kind - 1]
                row[index] = (row[index] + predictor) & 255
        previous = row
        yield width, height, channels, row


def verify_render(data):
    swatch = 0
    for width, height, channels, row in png_rows(data):
        swatch += sum(row[index:index + 3] == b"\x19\x87\x54"
                      for index in range(0, len(row), channels))
    if swatch < 1000:
        raise ValueError("packaged renderer did not draw the fixture's green swatch")
    return {"width": width, "height": height, "bytes": len(data), "swatch_pixels": swatch}


def run(args):
    binary = args.binary.resolve()
    # The existing Windows workflow invokes the upgrade alias. Check that it
    # contains the same bytes, then exercise the executable the new shortcut uses.
    if sys.platform == "win32" and binary.name.lower() == "kaze.exe":
        renamed = binary.with_name("hayate.exe")
        if renamed.read_bytes() != binary.read_bytes():
            raise ValueError("legacy and canonical Windows executables differ")
        binary = renamed
    fixture = Path(__file__).resolve().parent / "ci/package-smoke.html"
    args.output.mkdir(parents=True, exist_ok=True)
    screenshot = (args.output / "render.png").resolve()
    report = {"binary_sha256": sha256(binary.read_bytes()).hexdigest(), "platform": sys.platform}
    with (args.output / "render.log").open("w", encoding="utf-8") as log:
        subprocess.run([str(binary), "--render-html", str(fixture), str(screenshot), "640", "400"],
                       check=True, stdout=log, stderr=subprocess.STDOUT, timeout=60)
    report["render"] = verify_render(screenshot.read_bytes())
    if sys.platform == "win32":
        with (args.output / "sandbox.log").open("w", encoding="utf-8") as log:
            subprocess.run([str(binary), "--check-page-sandbox"], check=True,
                           stdout=log, stderr=subprocess.STDOUT, timeout=90)
        report["page_sandbox"] = "passed"
    ready_file = (args.output / "desktop-ready.txt").resolve()
    ready_file.unlink(missing_ok=True)
    environment = dict(os.environ, KAZE_PACKAGE_SMOKE_REPORT=str(ready_file))
    with (args.output / "desktop.log").open("w", encoding="utf-8") as log:
        process = subprocess.Popen([str(binary), "--private", "hayate:licenses"], stdout=log,
                                   stderr=subprocess.STDOUT, env=environment,
                                   start_new_session=sys.platform != "win32")
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise ValueError(f"desktop exited during startup: {process.returncode}")
                if ready_file.is_file() and ready_file.read_bytes() == b"hayate:licenses\n":
                    break
                time.sleep(0.1)
            else:
                raise ValueError("desktop did not paint the local licenses page")
            report["desktop"] = {"page": "hayate:licenses", "mapped": True, "worker_painted": True}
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
    except (OSError, ValueError, zlib.error, subprocess.SubprocessError) as error:
        args.output.mkdir(parents=True, exist_ok=True)
        (args.output / "failure.txt").write_text(str(error) + "\n", encoding="utf-8")
        raise SystemExit(f"Package smoke test failed: {error}")


if __name__ == "__main__":
    main()
