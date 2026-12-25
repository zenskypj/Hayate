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

WIDE = b"""<!doctype html><title>PanTest</title>
<style>
body{margin:0}
main{width:2400px;height:1800px;background:#1177aa}
#start{width:96px;height:100%;background:#00ee33}
#end{position:absolute;top:1700px;left:2240px;width:160px;height:100px;background:#ee3311}
#pin{position:fixed;top:20px;right:20px;width:120px;height:60px;background:#ffcc00}
</style>
<main><div id=start></div><a id=end></a></main><a id=pin></a>
<script>
let hit = 'none';
function report() {
    document.title = ['PanTest', Math.round(scrollX), Math.round(scrollY),
                      innerWidth, innerHeight, hit].join('_');
}
document.addEventListener('scroll', report);
window.addEventListener('resize', report);
document.addEventListener('click', function(e) { hit = e.target.id || 'page'; report() });
report();
</script>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        data = {'/': PAGE, '/wide': WIDE}.get(self.path, b'')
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


def exercise_wide():
    window = x('search', '--sync', '--onlyvisible', '--name', 'PanTest').splitlines()[-1]
    x('windowfocus', window)
    x('windowsize', '--sync', window, 850, 650)

    def snapshot():
        geometry = dict(line.split('=') for line in x('getwindowgeometry', '--shell', window).splitlines())
        left, top, width, height = [int(geometry[k]) for k in ('X', 'Y', 'WIDTH', 'HEIGHT')]
        return ImageGrab.grab((left, top, left + width, top + height), xdisplay=os.environ['DISPLAY'])

    def state():
        title = x('getwindowname', window).split()[0].split('_')
        if len(title) == 6:
            return (*map(int, title[1:5]), title[-1])
        return None

    def until(check, action):
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if check():
                return
            time.sleep(.05)
        raise RuntimeError(f'{action} failed, last reported state was {state()}')

    green, blue, red, gold = (0, 238, 51), (17, 119, 170), (238, 51, 17), (255, 204, 0)
    until(lambda: state() and 400 < state()[2] <= 850 and green in snapshot().getdata(),
          'narrow viewport')
    _, _, width, height, _ = state()
    screen = snapshot()
    top = next(y for y in range(screen.height) if screen.getpixel((48, y)) == green)
    right, bottom = 2400 - width, 1800 - height

    def move(px, py):
        x('mousemove', '--window', window, px, py + top)

    def check(left, down, hit, px, py, color):
        def ready():
            if state() != (left, down, width, height, hit):
                return False
            image = snapshot()
            return (image.getpixel((px, py + top)) == color and
                    image.getpixel((width - 70, top + 50)) == gold)
        until(ready, f'pan to ({left}, {down}) and hit {hit}')
        print(f'scrollX={left} scrollY={down} painted pixels and {hit} agree')

    move(220, 200)
    x('click', 1)
    check(0, 0, 'page', 72, 200, green)
    x('keydown', 'Shift_L')
    try:
        x('click', 5)
    finally:
        x('keyup', 'Shift_L')
    check(48, 0, 'page', 72, 200, blue)
    # Closing find must return keyboard scrolling to the page.
    x('key', 'ctrl+f', 'Escape', 'Right')
    check(96, 0, 'page', 12, 200, blue)
    # Cancel an empty address edit, then leave the restored address.
    x('key', 'ctrl+l', 'BackSpace', 'Escape', 'Escape', 'Left')
    check(48, 0, 'page', 12, 200, green)
    for start, middle, end in [
        ((55, height - 6), (width // 2, height - 6), (width - 2, height - 6)),
        ((width - 6, 24), (width - 6, height // 2), (width - 6, height - 2)),
    ]:
        move(*start)
        x('mousedown', 1)
        move(*middle)
        move(*end)
        x('mouseup', 1)
    check(right, bottom, 'page', width - 60, height - 50, red)
    for px, py, target, color in [(width - 60, height - 50, 'end', red),
                                  (width - 70, 50, 'pin', gold)]:
        move(px, py)
        x('click', 1)
        check(right, bottom, target, px, py, color)


def run(browser, path='/', test=exercise):
    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server, TemporaryDirectory() as home:
        Thread(target=server.serve_forever, daemon=True).start()
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, GDK_BACKEND='x11', TMPDIR=home)
        for key in ('HAYATE_PROFILE', 'KAZE_PROFILE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        url = f'http://127.0.0.1:{server.server_port}{path}'
        app = subprocess.Popen([browser, '--browse', url], env=env, start_new_session=True)
        try:
            test()
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=5)
            server.shutdown()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('browser', type=Path)
    executable = parser.parse_args().browser.resolve(strict=True)
    run(executable)
    run(executable, '/wide', exercise_wide)
