#!/usr/bin/env python3
"""Measure the Moon film's visible Wikipedia load and Linux process-tree PSS.

Run on an isolated 1250x850 Xvfb display at 96 dpi with xdotool and Pillow.
Use standalone binaries without a distribution marker (no update dialog).
Screen thresholds are specific to this window size and the light theme.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time
from urllib.parse import quote

from PIL import ImageChops, ImageGrab
import psutil

from bench_tab_memory import Hayate, adopt_browser_helpers, memory, stop_browser


WIKI = 'https://ja.wikipedia.org/'
ARTICLES = '地球 月 太陽系 日本 東京 日本語 太平洋 富士山 ウィキペディア 物理学'.split()


def xdo(*args):
    return subprocess.check_output(['xdotool', *args], timeout=8).decode().strip()


def grab():
    return ImageGrab.grab(xdisplay=os.environ['DISPLAY'])


def ink(image):
    # Avoid the logo in the centre of the home page and the toolbar.
    # A dark landscape wallpaper has plenty of dark pixels but no paper.
    histogram = image.crop((55, 270, 350, 775)).convert('L').histogram()
    return sum(histogram[:140]) if sum(histogram[240:]) >= 90000 else 0


def visible_load(browser, directory):
    window = xdo('search', '--sync', '--onlyvisible', '--pid', str(browser.app.pid)).splitlines()[0]
    xdo('windowmove', window, '0', '0', 'windowsize', window, '1200', '820',
        'windowfocus', window, 'mousemove', '1210', '840')
    time.sleep(2)
    xdo('key', 'ctrl+l')
    xdo('type', '--delay', '2', WIKI)
    time.sleep(.3)
    home = grab()
    button = (97, 69, 117, 89)
    before = home.crop(button)
    if ink(home) >= 2000:
        home.save(directory/'unexpected-home.png')
        raise RuntimeError('Home page overlaps the article detection area')
    start = time.monotonic()
    down = subprocess.Popen(['xdotool', 'key', 'Return'])
    loading = None
    frames = []
    try:
        while time.monotonic() - start < 35:
            shot = grab()
            now = time.monotonic()
            frames.append(now)
            if loading is None:
                change = ImageChops.difference(shot.crop(button), before).convert('L')
                if sum(change.histogram()[35:]) >= 15:
                    loading, first = now, shot
            if ink(shot) >= 2000:
                break
            time.sleep(.005)
        else:
            shot.save(directory/'timeout.png')
            raise RuntimeError('No visible article')
    finally:
        down.wait(timeout=5)
    shot.save(directory/'article.png')
    if loading is None or loading == now:
        raise RuntimeError('Missing loading indicator')
    first.save(directory/'loading.png')
    return dict(visible_ms=round(1000*(now-loading), 2),
                enter_ms=round(1000*(now-start), 2), frames=len(frames),
                body_pixels=ink(shot), home_pixels=ink(home),
                final_gap_ms=round(1000*(frames[-1]-frames[-2]), 2))


def run(args):
    directory = args.output
    directory.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve(strict=True)
    if (binary.parent.parent/'share/hayate/distribution').exists():
        raise ValueError('Use a standalone binary to avoid the update dialog')
    pages = [WIKI+'wiki/'+quote(name) for name in ARTICLES] if args.ten else ['hayate:home']
    # v0.3.0 records a title match and worker PID but no URL.
    config = argparse.Namespace(pages=pages, title='Wikipedia', count=len(pages), urls=None)
    result = dict(sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), count=len(pages),
                  requested=pages if args.ten else [WIKI], settle_s=args.settle,
                  started_utc=time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
                  load_average=os.getloadavg())
    adopt_browser_helpers()
    runner = psutil.Process()
    with tempfile.TemporaryDirectory() as temp, (directory/'browser.log').open('wb') as log:
        env = dict(os.environ, HOME=temp, XDG_DATA_HOME=temp, XDG_CONFIG_HOME=temp,
                   XDG_CACHE_HOME=temp, TMPDIR=temp, GDK_BACKEND='x11')
        for key in ('KAZE_PRIVATE', 'KAZE_PROFILE', 'WAYLAND_DISPLAY', 'KAZE_TRACE'):
            env.pop(key, None)
        browser = Hayate(str(binary), env, Path(temp), log, config)
        try:
            if not args.ten:
                result.update(visible_load(browser, directory))
            deadline = time.monotonic() + 90
            while len(browser.events()) != config.count:
                if time.monotonic() > deadline:
                    raise RuntimeError(f'Incomplete page set: {browser.events()}')
                time.sleep(.1)
            result.update(browser.load(config))
            urls = [url for _, url in browser.loaded.values() if url]
            if args.ten and urls and sorted(urls) != sorted(pages):
                raise RuntimeError(f'Unexpected URLs: {urls}')
            result['reported_urls'] = urls
            time.sleep(args.settle)
            result.update(browser.check(config))
            samples = []
            for i in range(5):
                if i:
                    time.sleep(1)
                samples.append(memory(browser.app.pid, runner.children(recursive=True)))
            browser.check(config)
            result['samples'] = samples
            result['total_mib'] = round(median(s['pss_kib'] + s['swap_pss_kib']
                                               for s in samples)/1024, 2)
            grab().save(directory/'settled.png')
            (directory/'result.json').write_text(json.dumps(result, indent=2)+'\n')
            print(directory, result.get('visible_ms'), result['total_mib'], flush=True)
        finally:
            stop_browser(browser.app, runner)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--ten', action='store_true', help='open ten Japanese Wikipedia articles')
    parser.add_argument('--settle', type=int, default=30)
    run(parser.parse_args())
