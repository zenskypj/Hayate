#!/usr/bin/env python3
"""Render the public and in-browser license document from Cargo's locked graph."""

import argparse
from collections import defaultdict
from html import escape
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "OPEN_SOURCE_LICENSES.html"

ASSETS = (
    ("jemalloc (Linux x86-64)", "BSD-2-Clause", "LICENSES/jemalloc-COPYING.txt"),
    ("PDFium Foxit fallback PDF fonts (hayro-font)", "BSD-3-Clause", "LICENSES/PDFium-Foxit-Fonts-BSD-3-Clause.txt"),
    ("Adobe PDF CMaps (hayro-cmap)", "BSD-3-Clause", "LICENSES/Adobe-CMaps-BSD-3-Clause.txt"),
    ("PDF / JPEG 2000 color profiles (hayro)", "CC0-1.0", "LICENSES/Hayro-Color-Profiles-CC0-1.0.txt"),
    ("Material Symbols", "Apache-2.0", "LICENSES/Material-Symbols-Apache-2.0.txt"),
    ("otf-fonts-woff", "NOTICE", "LICENSES/otf-fonts-woff-NOTICE.txt"),
    ("otf-compress", "NOTICE", "LICENSES/otf-compress-NOTICE.txt"),
    ("Unicode character data", "Unicode-3.0", "LICENSES/Unicode-v3.txt"),
    ("WHATWG HTML named character references", "BSD-3-Clause", "LICENSES/WHATWG-BSD-3-Clause.txt"),
    ("Noto Sans JP / Noto Sans CJK", "OFL-1.1", "packaging/fonts/OFL.txt"),
    ("BIZ UDPGothic", "OFL-1.1", "packaging/fonts/bizudpgothic-OFL.txt"),
    ("LINE Seed JP", "OFL-1.1", "packaging/fonts/lineseedjp-OFL.txt"),
)

# cargo-about otherwise substitutes generic SPDX text for these crate versions.
SUPPLEMENTAL = {
    ("asn1-rs-impl", "0.2.0"): ("MIT", "asn1-rs-MIT.txt"),
    ("ab_glyph_rasterizer", "0.1.10"): ("Apache-2.0", "ab_glyph_rasterizer-Apache-2.0.txt"),
    ("alloc-stdlib", "0.2.4"): ("BSD-3-Clause", "dropbox-brotli-BSD-3-Clause.txt"),
    ("aws-lc-rs", "1.20.0"): ("ISC AND (Apache-2.0 OR ISC)", "aws-lc-rs-LICENSE.txt"),
    ("aws-lc-sys", "0.48.0"): ("ISC, Apache-2.0, MIT and BSD-3-Clause", "aws-lc-sys-LICENSE.txt"),
    ("brotli-decompressor", "5.0.3"): ("BSD-3-Clause", "dropbox-brotli-BSD-3-Clause.txt"),
    ("brotli-decompressor", "6.4.2"): ("BSD-3-Clause", "dropbox-brotli-BSD-3-Clause.txt"),
    ("cesu8", "1.1.0"): ("Apache-2.0", "Apache-2.0.txt"),
    ("jni-sys-macros", "0.4.1"): ("Apache-2.0", "Apache-2.0.txt"),
    ("windows-sys", "0.45.0"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-targets", "0.42.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows_x86_64_gnu", "0.42.2"): ("MIT", "windows-rs-MIT.txt"),
    ("cms", "0.2.3"): ("Apache-2.0", "Apache-2.0.txt"),
    ("constant_time_eq", "0.6.2"): ("Apache-2.0", "Apache-2.0.txt"),
    ("dunce", "1.0.5"): ("Apache-2.0", "Apache-2.0.txt"),
    ("flatbuffers", "25.12.19"): ("Apache-2.0", "Apache-2.0.txt"),
    ("gpu-descriptor", "0.3.2"): ("MIT", "gpu-descriptor-MIT.txt"),
    ("gpu-descriptor-types", "0.2.0"): ("MIT", "gpu-descriptor-MIT.txt"),
    ("hexf-parse", "0.2.1"): ("CC0-1.0", "../Hayro-Color-Profiles-CC0-1.0.txt"),
    ("libm", "0.2.16"): ("MIT and upstream notices", "libm-LICENSE.txt"),
    ("profiling", "1.0.18"): ("MIT", "profiling-MIT.txt"),
    ("rcgen", "0.14.12"): ("MIT OR Apache-2.0", "rcgen-LICENSE.txt"),
    ("seahash", "4.1.0"): ("MIT", "seahash-MIT.txt"),
    ("spirv", "0.3.0+sdk-1.3.268.0"): ("Apache-2.0", "spirv-Apache-2.0.txt"),
    ("wasmi", "2.0.5"): ("MIT", "wasmi-MIT.txt"),
    ("wasmi_collections", "2.0.5"): ("MIT", "wasmi-MIT.txt"),
    ("wasmi_core", "2.0.5"): ("MIT", "wasmi-MIT.txt"),
    ("wasmi_ir", "2.0.5"): ("MIT", "wasmi-MIT.txt"),
    ("wasmparser", "0.228.0"): ("MIT", "wasm-tools-MIT.txt"),
    ("winapi-x86_64-pc-windows-gnu", "0.4.0"): ("MIT", "winapi-rs-MIT.txt"),
    ("windows", "0.62.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-collections", "0.3.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-core", "0.62.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-future", "0.3.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-implement", "0.60.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-interface", "0.59.3"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-link", "0.2.1"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-numerics", "0.3.1"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-result", "0.4.1"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-strings", "0.5.1"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-sys", "0.52.0"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-sys", "0.61.2"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-targets", "0.52.6"): ("MIT", "windows-rs-MIT.txt"),
    ("windows-threading", "0.2.1"): ("MIT", "windows-rs-MIT.txt"),
    ("windows_x86_64_gnu", "0.52.6"): ("MIT", "windows-rs-MIT.txt"),
    # Workspace packages omit the root license in some crates.io archives.
    # These exact versions all map to rtc commit faec193535109de6d2d3ce4fda5185e2f03c23ba.
    **{
        (f"rtc-{name}", "0.21.3"): ("MIT", "webrtc-rs-rtc-MIT.txt")
        for name in (
            "crypto", "datachannel", "dtls", "ice", "interceptor", "mdns", "media", "rtcp",
            "rtp", "sctp", "sdp", "shared", "srtp", "stun", "turn",
        )
    },
}

HEADER = """<!doctype html>
<!-- Generated by tools/generate_licenses.py. -->
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>オープンソースライセンス – Hayate Browser</title>
<style>
html { background: #fff; color: #202124; font: 16px/1.5 system-ui, sans-serif }
body { margin: 0; padding: 24px }
main { max-width: 880px; margin: 0 auto }
a { color: #1a73e8 }
details { padding: .5em 0; border-bottom: 1px solid #888 }
summary { cursor: pointer }
pre { white-space: pre-wrap; overflow-wrap: anywhere; font: .875em/1.5 monospace }
@media (prefers-color-scheme: dark) {
  html { background: #202124; color: #e8eaed }
  a { color: #8ab4f8 }
}
</style>
</head>
<body><main>
<h1>オープンソースライセンス</h1>
<p><a href="#hayate">Hayate Browser</a> · <a href="#assets">同梱素材</a> · <a href="#rust">Rust 依存ライブラリ</a></p>
<h2 id="hayate">Hayate Browser</h2>
"""


def notice(title, body):
    text = body.replace("\r\n", "\n").strip()
    return f"<details><summary>{escape(title)}</summary>\n<pre>{escape(text)}</pre></details>\n"


def render(report):
    parts = [HEADER, notice("Mozilla Public License 2.0", (ROOT / "LICENSE").read_text(encoding="utf-8"))]
    parts.append('<h2 id="assets">同梱素材</h2>\n')
    for name, identifier, path in ASSETS:
        parts.append(notice(f"{name} ({identifier})", (ROOT / path).read_text(encoding="utf-8")))
    parts.append(
        '<h2 id="rust">Rust 依存ライブラリ</h2>\n'
        '<p>Linux x86-64、Windows x64、Android arm64-v8a・x86_64 向けの Cargo.lock から生成しています。'
        '配布物に同梱される GTK などのネイティブライブラリのライセンスは'
        '配布物内の licenses ディレクトリにあります。</p>\n'
    )
    notices = defaultdict(set)
    for license in report["licenses"]:
        for item in license["used_by"]:
            crate = item["crate"]
            if crate["name"] == "hayate":
                continue
            identity = (crate["name"], crate["version"])
            identifier, text = license["id"], license["text"]
            if license["source_path"] is None:
                if identity not in SUPPLEMENTAL:
                    raise ValueError(f"cargo-about found only a license template for {identity}")
                identifier, filename = SUPPLEMENTAL[identity]
                text = (ROOT / "LICENSES" / "cargo" / filename).read_text(encoding="utf-8")
            notices[identifier, text].add(identity)
    if not notices:
        raise ValueError("Cargo reported no dependency licenses")
    for identifier, crates, text in sorted(
        (identifier, sorted(crates), text) for (identifier, text), crates in notices.items()
    ):
        names = ", ".join(f"{name} {version}" for name, version in crates)
        parts.append(notice(f"{identifier} · {names}", text))
    return "".join(parts) + "</main></body></html>\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify the published document is current")
    parser.add_argument("--offline", action="store_true", help="use cached Cargo dependencies")
    parser.add_argument("--output", type=Path, default=OUTPUT, help="write the document to this path")
    args = parser.parse_args()
    command = ["cargo", "about", "generate", "--format", "json", "--locked", "--fail"]
    if args.offline:
        command.append("--offline")
    report = json.loads(subprocess.check_output(command, cwd=ROOT))
    content = render(report).encode("utf-8")
    if args.check:
        if not args.output.exists() or args.output.read_bytes() != content:
            parser.exit(1, f"{args.output.name} is out of date. Run python3 tools/generate_licenses.py.\n")
    else:
        args.output.write_bytes(content)


if __name__ == "__main__":
    main()
