"""Run local WPT rendering and script assertions through Hayate's HTTP loader."""
import argparse
from collections import Counter
from functools import partial
from html.parser import HTMLParser
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from urllib.parse import quote, unquote, urljoin, urlsplit
from xml.sax.saxutils import escape

from PIL import Image, ImageChops

from conformance_results import write_results


DOCUMENTS = {".html", ".htm", ".xht", ".xhtml"}
IMAGES = {".gif", ".jpeg", ".jpg", ".png", ".webp"}
CSS_IMPORT = re.compile(
    r'''@import\s+(?:url\(\s*(?:"([^"]*)"|'([^']*)'|([^\s)]+))\s*\)|"([^"]*)"|'([^']*)')([^;{}]*);''',
    re.I,
)


class FixtureHandler(SimpleHTTPRequestHandler):
    REPORTER = b"""
add_completion_callback(function(tests, status) {
    fetch('/__hayate_wpt_report' + location.pathname, {
        method: 'POST',
        body: JSON.stringify({
            status: status.status, message: status.message,
            count: tests.length,
            failures: tests.filter(test => test.status !== 0)
                           .map(test => [test.name, test.message])
        })
    });
});
"""
    extensions_map = {
        **SimpleHTTPRequestHandler.extensions_map,
        ".html": "text/html; charset=utf-8",
        ".htm": "text/html; charset=utf-8",
        ".xht": "application/xhtml+xml",
        ".xhtml": "application/xhtml+xml",
        ".css": "text/css",
        ".js": "text/javascript",
    }

    def send_head(self):
        if urlsplit(self.path).path == "/resources/testharnessreport.js":
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript")
            self.send_header("Content-Length", str(len(self.REPORTER)))
            self.end_headers()
            return BytesIO(self.REPORTER)
        resolved = Path(self.translate_path(self.path)).resolve()
        if not resolved.is_relative_to(Path(self.directory)) or not resolved.is_file():
            self.send_error(404)
            return None
        return super().send_head()

    def log_message(self, *_):
        pass

    def do_POST(self):
        prefix = "/__hayate_wpt_report"
        length = int(self.headers.get("Content-Length", 0))
        if not self.path.startswith(prefix + "/") or not 0 < length <= 1024 * 1024:
            self.send_error(400)
            return
        try:
            payload = json.loads(self.rfile.read(length))
        except ValueError:
            self.send_error(400)
            return
        self.server.reports[unquote(self.path[len(prefix):])] = payload
        self.send_response(204)
        self.end_headers()


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.references = []
        self.assets = []
        self.css = []
        self.unsupported = set()
        self.base = None
        self.in_style = False
        self.has_script = False
        self.feed(path.read_text(encoding="utf-8-sig"))
        self.close()

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        self.handle_endtag(tag)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        relation = (attrs.get("rel") or "").lower().split()
        if tag == "base" and self.base is None:
            self.base = attrs.get("href")
        if tag == "style":
            self.in_style = True
        if tag == "link":
            href = attrs.get("href")
            for comparison in ("match", "mismatch"):
                if comparison in relation and href:
                    self.references.append((comparison, href))
            if "stylesheet" in relation and href and "disabled" not in attrs:
                self.assets.append(("stylesheet", href))
        if tag == "meta" and attrs.get("name") == "fuzzy":
            self.unsupported.add("fuzzy comparison")
        if tag in {"svg", "math", "canvas", "iframe", "video", "object", "picture"}:
            self.unsupported.add(tag)
        if tag == "img" and attrs.get("src"):
            self.assets.append(("image", attrs["src"]))
        if tag == "script":
            self.has_script = True
            if (attrs.get("type") or "").lower() == "module" or ("async" in attrs and attrs.get("src")):
                self.unsupported.add("module or async script")
            elif attrs.get("src"):
                self.assets.append(("script", attrs["src"]))
        if "reftest-wait" in (attrs.get("class") or "").split():
            self.unsupported.add("deferred capture")
        if attrs.get("style"):
            self.css.append(attrs["style"])

    def handle_endtag(self, tag):
        if tag == "style":
            self.in_style = False

    def handle_data(self, data):
        if self.in_style:
            self.css.append(data)


def unsupported_css(source, origin, root, base, seen):
    source = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    found = set()
    for rule in CSS_IMPORT.finditer(source):
        reference = next(value for value in rule.groups()[:-1] if value is not None)
        target = local_target(origin, root, base, reference)
        if target is None:
            found.add(f"import unavailable: {reference}")
        elif target not in seen:
            seen.add(target)
            found.update(unsupported_css(
                target.read_text(encoding="utf-8-sig"), origin, root,
                fixture_url(origin, root, target), seen,
            ))
    remainder = CSS_IMPORT.sub("", source)
    if re.search(r"@import\b", remainder, re.I):
        found.add("stylesheet imports")
    return found


def fixture_url(origin, root, path):
    return origin + "/" + quote(path.relative_to(root).as_posix())


def local_target(origin, root, base, reference):
    url = urlsplit(urljoin(base, reference))
    if f"{url.scheme}://{url.netloc}" != origin:
        return None
    path = (root / unquote(url.path).lstrip("/")).resolve()
    return path if path.is_relative_to(root) and path.is_file() else None


def unsupported_page(origin, root, path, page):
    unsupported = set(page.unsupported)
    if page.has_script and path.suffix.lower() in {".xht", ".xhtml"}:
        unsupported.add("XHTML scripts")
    base = urljoin(fixture_url(origin, root, path), page.base or "")
    seen = set()
    for source in page.css:
        unsupported.update(unsupported_css(source, origin, root, base, seen))
    for kind, reference in page.assets:
        asset = local_target(origin, root, base, reference)
        if asset is None:
            unsupported.add(f"{kind} unavailable: {reference}")
        elif kind == "stylesheet":
            if asset not in seen:
                seen.add(asset)
                unsupported.update(unsupported_css(
                    asset.read_text(encoding="utf-8-sig"), origin, root,
                    fixture_url(origin, root, asset), seen,
                ))
        elif kind == "image" and asset.suffix.lower() not in IMAGES:
            unsupported.add(f"unsupported image: {reference}")
    return unsupported


def render(binary, url, output, environment, *, compare=True):
    result = subprocess.run(
        [str(binary), "--render-url", url, str(output), "800", "600"],
        check=False, capture_output=True, text=True, timeout=30, env=environment,
    )
    if result.returncode or result.stderr:
        raise ValueError(result.stderr.strip() or f"renderer exited with {result.returncode}")
    if compare:
        with Image.open(output) as image:
            return image.convert("RGB").crop((0, 0, 800, 600))


def check(binary, origin, root, test, output, reports, environment):
    if test.suffix.lower() not in DOCUMENTS:
        return "skipped", "requires an HTML or XHTML document"
    page = Page(test)
    if not page.references:
        if not any(reference == "/resources/testharness.js" for kind, reference in page.assets
                   if kind == "script"):
            return "failed", "no rendering reference or WPT script harness"
        render(binary, fixture_url(origin, root, test), output / "test.png", environment,
               compare=False)
        report = reports.pop("/" + test.relative_to(root).as_posix(), None)
        if report is None:
            return "failed", "WPT script did not report completion"
        if report["status"] or not report["count"] or report["failures"]:
            failures = "; ".join(f"{name}: {message}" for name, message in report["failures"][:4])
            return "failed", failures or report["message"] or "WPT script ran no assertions"
        return "passed", f'{report["count"]} script assertions'
    features = unsupported_page(origin, root, test, page)
    if features:
        return "skipped", ", ".join(sorted(features))
    references = []
    for comparison, href in page.references:
        reference = local_target(origin, root, fixture_url(origin, root, test), href)
        if reference is None:
            return "skipped", f"reference unavailable: {href}"
        if reference.suffix.lower() not in DOCUMENTS:
            return "skipped", "reference requires an HTML or XHTML document"
        features = unsupported_page(origin, root, reference, Page(reference))
        if features:
            return "skipped", f"{href} requires {', '.join(sorted(features))}"
        references.append((comparison, reference))
    actual = render(binary, fixture_url(origin, root, test), output / "test.png", environment)
    passed_match = False
    requires_match = any(comparison == "match" for comparison, _ in references)
    for comparison, file in references:
        expected = render(binary, fixture_url(origin, root, file), output / "reference.png",
                          environment)
        equal = ImageChops.difference(actual, expected).getbbox() is None
        if comparison == "mismatch" and equal:
            return "failed", f"matches mismatch reference {file.name}"
        passed_match |= comparison == "match" and equal
    if requires_match and not passed_match:
        return "failed", "differs from every match reference"
    return "passed", ""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("manifest", type=Path, help="one fixture path relative to the WPT root per line")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/hayate"))
    parser.add_argument("--json-output", type=Path, help="write every case outcome, including skips")
    args = parser.parse_args()
    binary = args.binary.resolve()
    root = args.fixtures.resolve()
    if not root.is_dir() or not binary.is_file():
        parser.error("a WPT checkout and a Hayate executable are required")
    paths = [
        line for line in map(str.strip, args.manifest.read_text().splitlines())
        if line and not line.startswith("#")
    ]
    if not paths:
        parser.error("the fixture manifest is empty")
    counts = Counter()
    records = []
    handler = partial(FixtureHandler, directory=str(root))
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        server.reports = {}
        origin = f"http://127.0.0.1:{server.server_port}"
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            with TemporaryDirectory(prefix="hayate-css-reftest-") as temporary:
                output = Path(temporary)
                environment = os.environ.copy()
                if (root / "fonts" / "Ahem.ttf").is_file():
                    font_directory = output / "fonts"
                    font_directory.mkdir()
                    (font_directory / "Ahem.ttf").write_bytes((root / "fonts" / "Ahem.ttf").read_bytes())
                    config = output / "fonts.conf"
                    system = Path(environment.get("FONTCONFIG_FILE", "/etc/fonts/fonts.conf"))
                    include = f'<include>{escape(str(system))}</include>' if system.is_file() else ""
                    config.write_text(
                        '<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">'
                        f'<fontconfig>{include}<dir>{escape(str(font_directory))}</dir></fontconfig>',
                        encoding="utf-8",
                    )
                    environment["FONTCONFIG_FILE"] = str(config)
                for path in paths:
                    case = (root / path).resolve()
                    if not case.is_relative_to(root):
                        parser.error(f"fixture outside root: {path}")
                    try:
                        outcome, reason = check(binary, origin, root, case, output, server.reports,
                                                environment)
                    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                        outcome, reason = "failed", str(error)
                    counts[outcome] += 1
                    records.append({"id": path, "status": outcome, "reason": reason})
                    print(f"{outcome:7} {path}" + (f" ({reason})" if reason else ""))
        finally:
            server.shutdown()
            worker.join()
    print(f"Total: {counts['passed']} passed, {counts['failed']} failed, {counts['skipped']} skipped")
    write_results(args.json_output, "layout", records)
    return int(bool(counts["failed"] or counts["skipped"] or not counts["passed"]))


if __name__ == "__main__":
    raise SystemExit(main())
