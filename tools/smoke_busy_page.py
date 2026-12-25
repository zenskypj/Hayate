#!/usr/bin/env python3
"""Exercise the GTK browser under Xvfb with xdotool and Pillow's XCB support."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Thread
import time

from PIL import ImageGrab


PAGE = (
    b"""<!doctype html><title>BusyTest</title>
    <style>body{margin:0;background:white}div,p{height:80px;width:340px;margin:0}
    div{background:#eb3412}p{background:#148ace}</style>"""
    + b"<div></div><p></p>" * 60
    + b"""<script>
    function work() {
        var until = Date.now() + 3500;
        while (Date.now() < until) {}
    }
    setTimeout(function() {
        fetch('/start');
        setTimeout(function(){fetch('/alive')}, 200);
        work();
        document.title = 'AllDone';
        fetch('/done');
    }, 900);
    </script>"""
)


def run(browser, stop):
    events = {path: Event() for path in ('/start', '/alive', '/done')}

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path in events:
                events[self.path].set()
            body = PAGE if self.path == '/' else b''
            self.send_response(200)
            self.send_header('Content-Type', 'text/html')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server, TemporaryDirectory() as home:
        Thread(target=server.serve_forever, daemon=True).start()
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, GDK_BACKEND='x11', TMPDIR=home)
        for key in ('KAZE_PROFILE', 'KAZE_PRIVATE', 'KAZE_TRACE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        url = f'http://127.0.0.1:{server.server_port}/'
        app = subprocess.Popen([browser, '--browse', url], env=env, start_new_session=True)
        try:
            if not events['/start'].wait(20):
                raise RuntimeError('test page did not start')
            started = time.monotonic()
            exercise(events, stop, started)
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=5)
            server.shutdown()


def exercise(events, stop, started):
    def x(*args):
        return subprocess.check_output(['xdotool', *args], text=True, timeout=3).strip()

    def grab():
        return ImageGrab.grab(xdisplay=os.environ['DISPLAY'])

    def check(label, command, visible):
        before = time.monotonic()
        x(*command)
        while not visible():
            if time.monotonic() - before > 1:
                raise RuntimeError(f'{label} did not respond while JavaScript ran')
            time.sleep(.008)
        print(f'{label} {(time.monotonic() - before) * 1000:.1f} ms', flush=True)

    window = x('search', '--onlyvisible', '--name', 'BusyTest').splitlines()[-1]
    x('windowfocus', window, 'mousemove', '--window', window, '225', '350')
    if stop:
        time.sleep(1.9)
        check('Esc', ('key', 'Escape'), events['/alive'].is_set)
        if events['/done'].is_set() or time.monotonic() - started >= 3.4:
            raise RuntimeError('Esc did not stop the running job')
        return

    original = grab()
    if original.getpixel((350, 350)) != (255, 255, 255):
        raise RuntimeError('expected a white margin beside the stripes')
    check('wheel', ('click', '--delay', '1', '5'),
          lambda: grab().crop((200, 240, 220, 580)).tobytes()
          != original.crop((200, 240, 220, 580)).tobytes())
    check('zoom', ('key', '--delay', '1', 'ctrl+equal'),
          lambda: grab().getpixel((350, 350)) != (255, 255, 255))
    check('new tab', ('key', '--delay', '1', 'ctrl+t'),
          lambda: 'BusyTest' not in x('getwindowname', window))
    check('switch back', ('key', '--delay', '1', 'ctrl+1'),
          lambda: 'BusyTest' in x('getwindowname', window))
    check('next tab', ('key', '--delay', '1', 'ctrl+Page_Down'),
          lambda: 'BusyTest' not in x('getwindowname', window))
    check('previous tab', ('key', '--delay', '1', 'ctrl+Page_Up'),
          lambda: 'BusyTest' in x('getwindowname', window))
    if events['/done'].is_set() or events['/alive'].is_set():
        raise RuntimeError('expected JavaScript to still be running')
    if not events['/done'].wait(5) or not events['/alive'].wait(2):
        raise RuntimeError('JavaScript or the next timer did not finish')
    print(f'callback and following timer completed in {time.monotonic() - started:.3f} s')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('browser', type=Path)
    args = parser.parse_args()
    if os.environ.get('HAYATE_BUSY_TEST_XVFB') == '1':
        run(args.browser.resolve(strict=True), False)
        run(args.browser.resolve(strict=True), True)
    else:
        import sys
        subprocess.run(['xvfb-run', '-a', '-s', '-screen 0 1250x850x24',
                        sys.executable, __file__, str(args.browser)],
                       env=dict(os.environ, HAYATE_BUSY_TEST_XVFB='1'), check=True)
