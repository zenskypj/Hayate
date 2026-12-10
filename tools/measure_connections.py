#!/usr/bin/env python3
"""Measure actual HTTP/1.1 connections against a bounded local asset fixture."""

import argparse
from collections import Counter
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import socket
import ssl
import struct
import subprocess
from tempfile import TemporaryDirectory
from threading import Lock, Thread
import time
import zlib


def png():
    def chunk(name, value):
        return struct.pack(">I", len(value)) + name + value + struct.pack(">I", zlib.crc32(name + value))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\0" + b"\x28\xa0\x70" * 16) * 16)) + chunk(b"IEND", b""))


class Fixture(ThreadingHTTPServer):
    daemon_threads = True
    block_on_close = False

    def __init__(self, address, assets, delay, close, context=None):
        self.assets = assets
        self.delay = delay
        self.close = close
        self.tls = context
        self.lock = Lock()
        self.connections = {}
        self.requests = []
        self.next_connection = 0
        self.failed_handshakes = 0
        super().__init__(address, Handler)

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(15)
        connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        resumed = False
        alpn = None
        if self.tls:
            try:
                connection = self.tls.wrap_socket(connection, server_side=True)
                resumed = connection.session_reused
                alpn = connection.selected_alpn_protocol()
            except (OSError, ssl.SSLError):
                connection.close()
                with self.lock:
                    self.failed_handshakes += 1
                raise
        with self.lock:
            self.next_connection += 1
            self.connections[connection] = {
                "id": self.next_connection, "tls": bool(self.tls), "resumed": resumed, "alpn": alpn,
            }
        return connection, address

    def snapshot(self, run):
        with self.lock:
            records = [record.copy() for record in self.requests if record["run"] == run]
            connections = {record["connection"] for record in records}
            accepted = [value for value in self.connections.values() if value["id"] in connections]
        expected = {"/", *[f"/asset-{index}.{('css', 'js', 'png')[index % 3]}" for index in range(self.assets)]}
        received = {record["path"] for record in records if record["status"] == 200}
        timestamps = [record["at"] for record in records if record["path"] in expected]
        return {
            "expected_requests": len(expected), "requests": len(records),
            "missing": sorted(expected - received),
            "tcp_connections": len(connections),
            "tls_handshakes": sum(value["tls"] for value in accepted),
            "tls_resumptions": sum(value["resumed"] for value in accepted),
            "tls_alpn": dict(Counter(value["alpn"] or "none" for value in accepted if value["tls"])),
            "requests_per_connection": sorted(Counter(record["connection"] for record in records).values()),
            "duplicate_asset_requests": sum(record["path"] in expected for record in records)
                                        - len({record["path"] for record in records if record["path"] in expected}),
            "http_versions": dict(Counter(record["version"] for record in records)),
            "asset_window_ms": round(1000 * (max(timestamps) - min(timestamps)), 2) if timestamps else None,
        }


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        match = re.fullmatch(r"/run/([a-zA-Z0-9_-]+)(/[^?]*)?(?:\?[^#]*)?", self.path)
        if not match:
            self.send_error(404)
            return
        run, path = match[1], match[2] or "/"
        status = 200
        if path == "/":
            styles, scripts, images = [], [], []
            for index in range(self.server.assets):
                name = f"asset-{index}.{('css', 'js', 'png')[index % 3]}"
                if index % 3 == 0:
                    styles.append(f'<link rel="stylesheet" href="{name}">')
                elif index % 3 == 1:
                    scripts.append(f'<script src="{name}"></script>')
                else:
                    images.append(f'<img src="{name}" width="16" height="16">')
            body = ("<!doctype html><meta charset=utf-8><title>Connection fixture</title>"
                    + "".join(styles) + "".join(scripts) + "<h1>Connection reuse</h1>"
                    + "".join(images)).encode()
            media = "text/html; charset=utf-8"
        elif re.fullmatch(r"/asset-\d+\.(css|js|png)", path):
            time.sleep(self.server.delay)
            if path.endswith(".css"):
                body, media = b"body{background:white;color:#18324d}img{margin:2px}", "text/css"
            elif path.endswith(".js"):
                body, media = b"window.fixtureScripts=(window.fixtureScripts||0)+1;", "text/javascript"
            else:
                body, media = png(), "image/png"
        else:
            status, body, media = 404, b"missing", "text/plain"
        self.send_response(status)
        self.send_header("Content-Type", media)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        if self.server.close:
            self.send_header("Connection", "close")
            self.close_connection = True
        self.end_headers()
        with self.server.lock:
            self.wfile.write(body)
            self.wfile.flush()
            self.server.requests.append({"run": run, "path": path, "status": status,
                                         "connection": self.server.connections[self.connection]["id"],
                                         "version": self.request_version, "at": time.perf_counter()})


@contextmanager
def serving(assets=24, delay=0.01, close=False, context=None, bind="127.0.0.1"):
    with Fixture((bind, 0), assets, delay, close, context) as server:
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/hayate"))
    parser.add_argument("--client-command-json", help="alternative client's argument array; {url}, {output}, {profile} placeholders")
    parser.add_argument("--label", default="Hayate")
    parser.add_argument("--assets", type=int, default=24)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--delay-ms", type=float, default=10)
    parser.add_argument("--close-connections", action="store_true", help="negative control: server closes after every response")
    parser.add_argument("--cert", type=Path, help="optional TLS certificate chain already trusted by the selected browser")
    parser.add_argument("--key", type=Path, help="matching TLS private key; its contents are never recorded")
    parser.add_argument("--hostname", default="127.0.0.1", help="fixture hostname; for TLS it must resolve to the bound host and match the certificate")
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not 3 <= args.assets <= 192 or not 1 <= args.runs <= 10 or not 0 <= args.delay_ms <= 250:
        parser.error("use 3..192 assets, 1..10 runs and 0..250 ms delay")
    if bool(args.cert) != bool(args.key):
        parser.error("--cert and --key are required together")
    if not re.fullmatch(r"[a-zA-Z0-9.-]+", args.hostname):
        parser.error("--hostname must be a DNS name or IPv4 address without a port")
    if args.client_command_json:
        try:
            command = json.loads(args.client_command_json)
        except ValueError as error:
            parser.error(str(error))
        if not isinstance(command, list) or not command or not all(isinstance(value, str) for value in command):
            parser.error("client command must be a nonempty JSON array of strings")
        if not any("{url}" in value for value in command):
            parser.error("client command must include {url}")
    else:
        command = [str(args.binary.resolve()), "--render-url", "{url}", "{output}", "800", "600"]
    context = None
    if args.cert:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.set_alpn_protocols(["http/1.1"])
        context.load_cert_chain(args.cert, args.key)
        context.set_alpn_protocols(["http/1.1"])
    args.output.parent.mkdir(parents=True, exist_ok=True)
    result = {"schema": 1, "label": args.label, "protocol": "HTTP/1.1", "tls": bool(context),
              "assets": args.assets, "delay_ms": args.delay_ms, "server_closes_connections": args.close_connections,
              "runs": []}
    with serving(args.assets, args.delay_ms / 1000, args.close_connections, context, args.bind) as server:
        with TemporaryDirectory(prefix="hayate-connection-fixture-") as temporary:
            directory = Path(temporary)
            for index in range(args.runs):
                run = f"sample-{index}"
                url = f"{'https' if context else 'http'}://{args.hostname}:{server.server_port}/run/{run}/"
                profile = directory / f"profile-{index}"
                profile.mkdir()
                replacements = {"url": url, "output": str(directory / f"render-{index}.png"), "profile": str(profile)}
                arguments = [value.format_map(replacements) for value in command]
                started = time.perf_counter()
                failure = None
                environment = os.environ.copy()
                if not args.client_command_json:
                    environment["KAZE_PRIVATE"] = "1"
                try:
                    completed = subprocess.run(arguments, capture_output=True, check=False, timeout=90,
                                               env=environment)
                    if completed.returncode:
                        failure = f"client exited with {completed.returncode}"
                except (OSError, subprocess.TimeoutExpired) as error:
                    failure = str(error)
                sample = server.snapshot(run)
                sample["process_elapsed_ms"] = round(1000 * (time.perf_counter() - started), 2)
                if failure:
                    sample["error"] = failure
                result["runs"].append(sample)
                print(json.dumps(sample), flush=True)
        result["failed_tls_handshakes"] = server.failed_handshakes
    args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    return int(any(sample.get("error") or sample["missing"] for sample in result["runs"]))


if __name__ == "__main__":
    raise SystemExit(main())
