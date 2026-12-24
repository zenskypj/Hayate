#!/usr/bin/env python3
"""Compare two desktop builds by clicking the same links in fresh processes."""

import argparse
import html
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit


def run(binary, source, destination, profile, directory):
    env = os.environ.copy()
    env.pop("KAZE_TRACE", None)
    env.pop("KAZE_LAYOUT_PROFILE", None)
    if profile:
        env["KAZE_LAYOUT_PROFILE"] = "1"
    for name in ("XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
        env[name] = str(Path(directory) / name)
    cmd = [str(binary.resolve()), "--bench-navigation", source, destination]
    if sys.platform == "linux" and Path("/usr/bin/time").is_file():
        cmd[:0] = ["/usr/bin/time", "-f", "RSS %M"]
    result = subprocess.run(cmd, env=env, timeout=90, capture_output=True, check=True)
    data = json.loads(result.stdout)
    log = result.stderr.decode(errors="replace")
    rss = re.search(r"^RSS (\d+)$", log, re.M)
    data["peak_rss_kib"] = int(rss[1]) if rss else None
    if profile:
        data["layout_log"] = [
            line for line in log.splitlines()
            if line.startswith(("KAZE_LAYOUT_TIME ", "KAZE_MEASURE ", "KAZE_FONT_PREP "))
        ]
    if data["complete_ms"] is None:
        raise RuntimeError(f"navigation did not settle for {destination}")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("urls", nargs="+")
    parser.add_argument("--rounds", type=int, default=2, help="pairs per destination")
    parser.add_argument("--profile", action="store_true")
    args = parser.parse_args()
    if args.rounds < 1 or any(urlsplit(url).scheme not in ("http", "https") for url in args.urls):
        parser.error("use positive rounds and HTTP(S) destinations")
    links = "<br>".join(
        f'<a href="{html.escape(url)}">Destination {i}</a>'
        for i, url in enumerate(args.urls)
    ).encode()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(links)))
            self.end_headers()
            self.wfile.write(links)

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        source = f"http://127.0.0.1:{server.server_port}/"
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            for iteration in range(args.rounds):
                for index, url in enumerate(args.urls):
                    order = ("before", "after")
                    if (iteration + index) % 2:
                        order = order[::-1]
                    for label in order:
                        with tempfile.TemporaryDirectory() as directory:
                            row = run(getattr(args, label), source, url, args.profile, directory)
                        row.update(version=label, round=iteration + 1)
                        row.pop("source", None)
                        print(json.dumps(row, ensure_ascii=False), flush=True)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    main()
