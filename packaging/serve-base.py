#!/usr/bin/env python3
"""Serve Hayate downloads on an allowed IPv4 subnet."""

import argparse
import hashlib
import ssl
import subprocess
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from ipaddress import IPv4Address, IPv4Network
from os import fstat
from pathlib import Path
from shutil import copyfileobj
from string import Template
from urllib.parse import urlsplit


BASE = "HayateBrowser-base.AppImage"
DEVELOPMENT = "HayateBrowser-development.AppImage"
WINDOWS = "HayateBrowser-Windows-x64.exe"


def download_card(artifact, platform, description, label):
    return f"""    <section>
      <h2>{platform}</h2>
      <p>{description}</p>
      <div class="actions">
        <a class="download" href="/{artifact}" download>{label}</a>
        <a href="/{artifact}.sha256" aria-label="{platform} 版の SHA-256">SHA-256</a>
        <a href="/{artifact}.sha256.sig" aria-label="{platform} 版の署名">署名</a>
      </div>
    </section>"""


def signed_checksum(path, public_key):
    checksum = path.with_name(path.name + ".sha256").read_bytes()
    if len(checksum) > 512:
        raise ValueError("checksum manifest too large")
    with path.with_name(path.name + ".sha256.sig").open("rb") as signature_file:
        descriptor = signature_file.fileno()
        signature = signature_file.read(16385)
        if not signature or len(signature) > 16384:
            raise ValueError("invalid checksum signature size")
        signature_file.seek(0)
        subprocess.run(
            ["openssl", "dgst", "-sha256", "-verify", str(public_key),
             "-signature", f"/proc/self/fd/{descriptor}"],
            input=checksum, pass_fds=(descriptor,), capture_output=True, check=True, timeout=10,
        )
    digest = checksum[:64].decode("ascii")
    if (len(digest) != 64 or any(ch not in "0123456789abcdef" for ch in digest)
            or checksum != f"{digest}  {path.name}\n".encode("ascii")):
        raise ValueError("checksum manifest does not name this artifact")
    return digest, checksum, signature


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bind", required=True, type=IPv4Address)
    parser.add_argument("--subnet", required=True, type=IPv4Network)
    parser.add_argument("--port", type=int, default=3322)
    parser.add_argument("--sha256", help="pin the build to a known SHA-256")
    parser.add_argument("--tls-cert", required=True, type=Path)
    parser.add_argument("--tls-key", required=True, type=Path)
    parser.add_argument("--signing-public-key", required=True, type=Path)
    parser.add_argument("artifact", type=Path)
    args = parser.parse_args()
    if args.bind not in args.subnet:
        parser.error("bind address must belong to the allowed subnet")
    filename = args.artifact.name
    if filename not in (BASE, DEVELOPMENT) or not args.artifact.is_file():
        parser.error(f"expected an existing {BASE} or {DEVELOPMENT}")
    pinned = args.sha256.lower() if args.sha256 else None
    if filename == BASE and pinned is None:
        parser.error("the base build requires --sha256")
    if pinned is not None:
        with args.artifact.open("rb") as artifact:
            if hashlib.file_digest(artifact, "sha256").hexdigest() != pinned:
                parser.error("AppImage SHA-256 does not match the pinned build")

    artifacts = {filename: (args.artifact, pinned)}
    if filename == DEVELOPMENT:
        artifacts[WINDOWS] = (args.artifact.with_name(WINDOWS), None)

    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.minimum_version = ssl.TLSVersion.TLSv1_2
    tls.load_cert_chain(args.tls_cert, args.tls_key)
    public_key = args.signing_public_key.resolve(strict=True)

    template = Template(Path(__file__).with_name("downloads.html").read_text(encoding="utf-8"))
    redirects = {"/linux": f"/{filename}", "/linux/": f"/{filename}"}
    if filename == DEVELOPMENT:
        redirects.update({
            f"/{BASE}": f"/{filename}",
            f"/{BASE}.sha256": f"/{filename}.sha256",
            f"/{BASE}.sha256.sig": f"/{filename}.sha256.sig",
            "/windows": f"/{WINDOWS}",
            "/windows/": f"/{WINDOWS}",
        })

    class Download(BaseHTTPRequestHandler):
        def setup(self):
            self.request.settimeout(20)
            self.request = tls.wrap_socket(self.request, server_side=True)
            super().setup()

        def finish(self):
            try:
                super().finish()
            finally:
                self.request.close()

        def do_HEAD(self):
            self.serve(send_body=False)

        def do_GET(self):
            self.serve(send_body=True)

        def serve(self, send_body):
            path = urlsplit(self.path).path
            if path in ("/", "/downloads", "/downloads/"):
                cards = [download_card(filename, "Linux x86-64", "Wayland / X11", "AppImage をダウンロード")]
                if WINDOWS in artifacts and artifacts[WINDOWS][0].is_file():
                    cards.insert(0, download_card(WINDOWS, "Windows x64", "Windows 用インストーラー", ".exe をダウンロード"))
                body = template.substitute(downloads="\n".join(cards)).encode("utf-8")
                self.send_response(HTTPStatus.OK)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("X-Content-Type-Options", "nosniff")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if send_body:
                    self.wfile.write(body)
                return

            if path in redirects:
                self.send_response(HTTPStatus.FOUND)
                self.send_header("Location", redirects[path])
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return

            signature_request = path.endswith(".sha256.sig")
            checksum_request = path.endswith(".sha256")
            requested = path.removeprefix("/")
            if signature_request:
                requested = requested.removesuffix(".sig")
            requested = requested.removesuffix(".sha256")
            if requested not in artifacts:
                self.send_error(HTTPStatus.NOT_FOUND)
                return
            artifact_path, pinned_digest = artifacts[requested]
            try:
                digest, checksum, signature = signed_checksum(artifact_path, public_key)
                with artifact_path.open("rb") as artifact:
                    if ((pinned_digest is not None and digest != pinned_digest)
                            or hashlib.file_digest(artifact, "sha256").hexdigest() != digest):
                        raise ValueError("artifact does not match the signed checksum")
                    self.send_response(HTTPStatus.OK)
                    self.send_header("Cache-Control", "no-store")
                    if checksum_request or signature_request:
                        body = checksum if checksum_request else signature
                        mime = "text/plain; charset=us-ascii" if checksum_request else "application/octet-stream"
                        self.send_header("Content-Type", mime)
                        self.send_header("Content-Length", str(len(body)))
                        self.end_headers()
                        if send_body:
                            self.wfile.write(body)
                    else:
                        size = fstat(artifact.fileno()).st_size
                        artifact.seek(0)
                        self.send_header("Content-Type", "application/octet-stream")
                        self.send_header("Content-Disposition", f'attachment; filename="{requested}"')
                        self.send_header("Content-Length", str(size))
                        self.end_headers()
                        if send_body:
                            copyfileobj(artifact, self.wfile)
            except (FileNotFoundError, ValueError, subprocess.SubprocessError):
                self.send_error(HTTPStatus.SERVICE_UNAVAILABLE, "Signed download unavailable")
            except (BrokenPipeError, ConnectionResetError):
                return

    class LanServer(ThreadingHTTPServer):
        def verify_request(self, request, client_address):
            return IPv4Address(client_address[0]) in args.subnet

    with LanServer((str(args.bind), args.port), Download) as server:
        print(f"Serving {filename} on https://{args.bind}:{args.port} for {args.subnet}", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
