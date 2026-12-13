#!/usr/bin/env python3
"""Time the first visible completion marker on an isolated X11 desktop."""
import argparse
import hashlib
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
import time

from PIL import ImageGrab

from bench_alpha_load import Handler, PARTS


class DisplayHandler(Handler):
    def do_GET(self):
        if self.path == '/':
            self.server.start = time.monotonic_ns()
        self.server.log.append((self.path, time.monotonic_ns()))
        super().do_GET()


def measure(server, program, output, name):
    server.start = 0
    server.log = []
    server.requests = []
    program = program.resolve(strict=True)
    url = f'http://127.0.0.1:{server.server_port}/'
    with TemporaryDirectory() as home, (output/f'{name}-gui.log').open('wb') as log:
        profile = Path(home)/'kaze/page-data'
        profile.mkdir(parents=True)
        (profile/'settings.json').write_text('{"setup_complete":true}')
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, TMPDIR=home, GDK_BACKEND='x11')
        for key in ('KAZE_PROFILE', 'KAZE_PRIVATE', 'KAZE_TRACE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        start = time.monotonic_ns()
        proc = subprocess.Popen([program, '--browse', url], env=env, stdout=log,
                                stderr=log, start_new_session=True)
        try:
            shot = None
            while time.monotonic_ns() - start < 25_000_000_000:
                if not server.start:
                    time.sleep(.002)
                    continue
                shot = ImageGrab.grab(xdisplay=os.environ['DISPLAY'])
                at = time.monotonic_ns()
                if (shot.getpixel((195, 260))[:3] == (34, 136, 97)
                        and shot.getpixel((370, 270))[:3] == (34, 136, 97)):
                    break
            else:
                if shot is not None:
                    shot.save(output/f'{name}-failure.png')
                raise RuntimeError(f'No completion marker for {name}: {server.log}')
            if sorted(server.requests) != sorted(PARTS):
                raise RuntimeError(f'Unexpected requests: {server.requests}')
            shot.save(output/f'{name}-gui.png')
            return dict(sha256=hashlib.sha256(program.read_bytes()).hexdigest(),
                        elapsed_ms=(at-server.start)/1e6, launch_ms=(at-start)/1e6,
                        requests=[(u, round((t-server.start)/1e6, 2)) for u, t in server.log])
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('previous', 'current', 'output'):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    results = {}
    with ThreadingHTTPServer(('127.0.0.1', 0), DisplayHandler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            for name in ('previous', 'current'):
                results[name] = measure(server, getattr(args, name), args.output, name)
                print(name, results[name], flush=True)
                (args.output/'display.json').write_text(json.dumps(results, indent=2)+'\n')
                time.sleep(.75)
        finally:
            server.shutdown()


if __name__ == '__main__':
    main()
