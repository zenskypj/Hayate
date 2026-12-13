#!/usr/bin/env python3
"""One page load per release. Compare completed renders of the same local page."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
import time

from PIL import Image


HTML = b'''<!doctype html><meta charset=utf-8><title>Hayate</title>
<style>body{margin:0;background:white}#stage{width:640px;height:320px;background:#ff5050}
.ready{background:#228861!important}</style><div id="stage"></div>
<script>var order = "";</script>
<script defer src="/one.js"></script><script defer src="/two.js"></script>
<script defer src="/three.js"></script><script defer src="/four.js"></script>'''
PARTS = {name: f'order += "{index}";'.encode()
         for index, name in enumerate(('/one.js', '/two.js', '/three.js', '/four.js'))}
PARTS['/four.js'] += b'if(order==="0123") document.getElementById("stage").className="ready";'


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == '/':
            data, media = HTML, 'text/html; charset=utf-8'
        elif self.path in PARTS:
            self.server.requests.append(self.path)
            time.sleep(.25)
            data, media = PARTS[self.path], 'text/javascript'
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header('Content-Type', media)
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


def measure(server, program, output):
    server.requests = []
    program = program.resolve(strict=True)
    url = f'http://127.0.0.1:{server.server_port}/'
    with TemporaryDirectory() as home:
        env = dict(os.environ, HOME=home, XDG_CACHE_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_DATA_HOME=home, TMPDIR=home)
        for key in ('KAZE_PROFILE', 'KAZE_PRIVATE', 'KAZE_TRACE'):
            env.pop(key, None)
        digest = hashlib.sha256(program.read_bytes()).hexdigest()
        start = time.monotonic_ns()
        subprocess.run([program, '--render-url', url, output, '960', '540'],
                       check=True, timeout=45, env=env)
        elapsed = time.monotonic_ns() - start
    if sorted(server.requests) != sorted(PARTS):
        raise RuntimeError(f'unexpected requests {server.requests}')
    with Image.open(output) as image:
        if image.convert('RGB').getpixel((100, 100)) != (34, 136, 97):
            raise RuntimeError('script completion marker missing')
    return dict(sha256=digest, elapsed_ms=elapsed/1e6, requests=server.requests)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('previous', type=Path)
    parser.add_argument('current', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        old = measure(server, args.previous, args.output/'v020.png')
        new = measure(server, args.current, args.output/'v030.png')
        server.shutdown()
    result = dict(previous=old, current=new, speedup=old['elapsed_ms']/new['elapsed_ms'])
    text = json.dumps(result, indent=2)
    (args.output/'page-load.json').write_text(text+'\n')
    print(text)


if __name__ == '__main__':
    main()
