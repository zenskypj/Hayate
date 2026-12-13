#!/usr/bin/env python3
"""Run under xvfb-run with xdotool and Pillow to check native scrolling."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
import time

from PIL import ImageGrab


PAGE = (b"""<!doctype html><html><title>WheelTest0</title>
<style>html{height:100%;overflow-y:auto}body{margin:0}
div,p{height:96px;margin:0}div{background:#00ee33}p{background:#1177aa}
footer{height:96px;background:#ee3311}</style><body>"""
        + b"<div></div><p></p>" * 40
        + b"""<footer></footer><script>
document.addEventListener('scroll',function(){
    document.title='WheelTest'+window.scrollY;
});
</script>""")


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        data = PAGE if self.path == '/' else b''
        self.send_response(200)
        self.send_header('Content-Type', 'text/html')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def x(*args):
    return subprocess.check_output(['xdotool', *map(str, args)], text=True, timeout=15).strip()


def exercise():
    window = x('search', '--sync', '--onlyvisible', '--name', 'WheelTest').splitlines()[-1]
    geometry = dict(line.split('=') for line in x('getwindowgeometry', '--shell', window).splitlines())
    width, height = int(geometry['WIDTH']), int(geometry['HEIGHT'])
    left, top = int(geometry['X']), int(geometry['Y'])
    x('windowfocus', window)

    def column():
        return ImageGrab.grab((left + 200, top, left + 201, top + height),
                              xdisplay=os.environ['DISPLAY'])

    green, blue, red = (0, 238, 51), (17, 119, 170), (238, 51, 17)
    deadline = time.monotonic() + 10
    while True:
        image = column()
        rows = [y for y in range(height) if image.getpixel((0, y)) in (green, blue)]
        if rows:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError('page did not paint')
        time.sleep(.05)
    first, last = rows[0], rows[-1]
    maximum = 81 * 96 - (last - first + 1)

    def check(offset, row, color):
        deadline = time.monotonic() + 5
        while True:
            title = x('getwindowname', window).split()[0]
            pixel = column().getpixel((0, row))
            if title == f'WheelTest{offset}' and pixel == color:
                print(f'scrollY={offset} and painted row {row} agree')
                return
            if time.monotonic() >= deadline:
                raise RuntimeError(f'expected {offset}, {color}, got {title}, {pixel}')
            time.sleep(.05)

    def move(px, py):
        x('mousemove', '--window', window, px, py)

    bar = width - 6
    move(200, height // 2)
    x('click', 5)
    check(48, first + 64, blue)
    move(bar, height // 2)
    x('click', 5)
    check(96, first + 12, blue)
    move(200, height // 2)
    x('click', '--repeat', 2, 4)
    check(0, first + 12, green)
    for start, end, offset, row, color in [
        (first + 20, last, maximum, last - 10, red),
        (last - 20, first, 0, first + 12, green),
    ]:
        move(bar, start)
        x('mousedown', 1)
        move(bar, height // 2)
        move(bar, end)
        x('mouseup', 1)
        check(offset, row, color)


def run(browser):
    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server, TemporaryDirectory() as home:
        Thread(target=server.serve_forever, daemon=True).start()
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, GDK_BACKEND='x11', TMPDIR=home)
        for key in ('HAYATE_PROFILE', 'KAZE_PROFILE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        url = f'http://127.0.0.1:{server.server_port}/'
        app = subprocess.Popen([browser, '--browse', url], env=env, start_new_session=True)
        try:
            exercise()
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=5)
            server.shutdown()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('browser', type=Path)
    run(parser.parse_args().browser.resolve(strict=True))
