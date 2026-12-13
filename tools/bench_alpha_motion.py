#!/usr/bin/env python3
"""Count visible position changes of the same CSS animation in two browsers."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
from threading import Thread
import time

from PIL import ImageGrab


PAGE = b"""<!doctype html><title>Orbit</title>
<style>body{margin:0;background:white}
@keyframes move{from{transform:translateX(0px)}to{transform:translateX(600px)}}
div{margin-top:200px}div::before{display:block;content:"";width:20px;height:20px;
background:red;animation:move 2s linear infinite}</style><div></div>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header('Content-Type', 'text/html')
        self.send_header('Content-Length', str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *args):
        pass


def measure(program, server, output):
    program = program.resolve(strict=True)
    with tempfile.TemporaryDirectory() as home, output.with_suffix('.log').open('wb') as log:
        profile = Path(home)/'kaze/page-data'
        profile.mkdir(parents=True)
        (profile/'settings.json').write_text('{"setup_complete":true}')
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, TMPDIR=home, GDK_BACKEND='x11')
        for key in ('KAZE_PROFILE', 'KAZE_PRIVATE', 'KAZE_TRACE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        app = subprocess.Popen([program, '--browse', f'http://127.0.0.1:{server.server_port}/'],
                               env=env, stderr=log, stdout=log, start_new_session=True)
        try:
            w = subprocess.check_output(['xdotool', 'search', '--sync', '--onlyvisible',
                                         '--pid', str(app.pid)], timeout=12).splitlines()[0]
            subprocess.run(['xdotool', 'windowmove', w, '0', '0', 'windowsize', w, '1200', '820',
                            'mousemove', '1210', '840'], check=True)
            time.sleep(2)
            positions = []
            samples = 0
            start = time.monotonic()
            while time.monotonic()-start < 4:
                shot = ImageGrab.grab(xdisplay=env['DISPLAY'])
                now = time.monotonic()-start
                if now >= 4:
                    break
                crop = shot.crop((4, 220, 870, 500))
                rect = crop.getchannel('G').point(lambda x: 255 if x < 200 else 0).getbbox()
                if not rect or not 12 <= rect[2]-rect[0] <= 23 or rect[3]-rect[1] != 20:
                    shot.save(output)
                    raise RuntimeError(f'invalid animation bounds {rect}')
                if not positions or positions[-1][1] != rect[0]:
                    positions.append([round(now, 5), rect[0]])
                samples += 1
            shot.save(output)
            if len(positions) < 2:
                raise RuntimeError('animation did not move')
            return dict(sha256=hashlib.sha256(program.read_bytes()).hexdigest(),
                        samples=samples, changes=len(positions)-1,
                        changes_per_second=(len(positions)-1)/4, positions=positions)
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ['previous', 'current', 'output']:
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        data = {}
        for name in ['previous', 'current']:
            result = measure(getattr(args, name), server, args.output/(name+'.png'))
            data[name] = result
            print(name, result['changes'], result['samples'], flush=True)
            (args.output/'motion.json').write_text(json.dumps(data, indent=2)+'\n')
        server.shutdown()
        print('ratio', data['current']['changes']/data['previous']['changes'])


if __name__ == '__main__':
    main()
