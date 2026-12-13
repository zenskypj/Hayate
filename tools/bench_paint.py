"""Run on a dedicated Linux X display. Requires psutil, Pillow and xdotool."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import signal
import subprocess
import tempfile
from threading import Thread
import time

import psutil
from PIL import ImageGrab

STRIPES = b'<style>body{margin:0}div,p{height:80px;margin:0;width:340px}div{background:red}p{background:blue}</style>' + b'<div></div><p></p>' * 100
DOT = b"""<style>@keyframes move {from{transform:translateX(0px)}to{transform:translateX(600px)}}
div{margin-top:200px}div::before{display:block;content:"";width:20px;height:20px;background:red;animation:move 2s linear infinite}</style><div></div>"""


def percentiles(values):
    values = sorted(values)
    return [round(values[math.ceil(len(values)*p)-1]/1000, 2)
            for p in (.5, .95, .99)] if values else []


def summarize(lines, start, end):
    stages = {}
    inputs = []
    intervals, latency, waits = [], [], []
    last = None
    total = allocated = raster = 0
    # Include completions from the short drain after the measurement to
    # avoid classifying the final in-flight request as a dropped frame.
    for line in lines:
        fields = line.split()
        if len(fields) != 6 or fields[0] != b'paint':
            continue
        _, stamp, pid, seq, event, size = fields
        stamp = int(stamp)
        if stamp > end and event in (b'draw', b'unchanged') and (pid, seq) in stages:
            stages[pid, seq][event] = stamp
        if not start <= stamp <= end:
            continue
        frame = stages.setdefault((pid, seq), {})
        frame[event] = stamp
        if event == b'input':
            inputs.append(stamp)
        elif event == b'receive':
            total += int(size)
            if b'request' in frame:
                waits.append(stamp - frame[b'request'])
        elif event == b'raster':
            raster += int(size)
        elif event == b'ready':
            allocated += int(size)
        elif event == b'draw':
            if last is not None:
                intervals.append(stamp-last)
            last = stamp
            latency.extend(stamp-t for t in inputs)
            inputs.clear()
    requests = [s for s in stages.values() if b'request' in s]
    if not any(line.split()[4] == b'draw' for line in lines):
        raise RuntimeError('no GTK paint trace')
    return dict(draw_ms=percentiles(intervals), input_ms=percentiles(latency),
                wait_ms=percentiles(waits), requests=len(requests),
                missed=sum(b'draw' not in s and b'unchanged' not in s for s in requests),
                draws=len(intervals)+int(last is not None), bytes=total, raster_bytes=raster, allocated=allocated)


def sample(process):
    cpu = pss = shared = 0
    children = process.children(recursive=True)
    for p in [process, *children]:
        try:
            times = p.cpu_times()
            cpu += times.user + times.system
            for line in Path(f'/proc/{p.pid}/smaps_rollup').read_text().splitlines():
                if line.startswith('Pss:'):
                    pss += int(line.split()[1])
                if line.startswith('Pss_Shmem:'):
                    shared += int(line.split()[1])
        except (psutil.NoSuchProcess, ProcessLookupError, FileNotFoundError):
            continue
    return cpu, pss, shared, len(children)+1


def run(args, case, port):
    def x(*cmd):
        return subprocess.check_output(['xdotool', *cmd], timeout=5).splitlines()[-1:]

    with tempfile.TemporaryDirectory() as home, tempfile.TemporaryFile() as log:
        env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home,
                   XDG_CACHE_HOME=home, GDK_BACKEND='x11', TMPDIR=home, HAYATE_PAINT_TRACE='1')
        for key in ('KAZE_PROFILE', 'KAZE_PRIVATE', 'KAZE_TRACE', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        profile = Path(home)/'kaze'/'page-data'
        profile.mkdir(parents=True)
        (profile/'settings.json').write_text(json.dumps(dict(
            tab_limit=128, discard_after_minutes=0, setup_complete=True)))
        url = f'http://127.0.0.1:{port}/{case}'
        urls = [url]*100 if case == 'hundred' else [url]
        if case == 'tabs':
            urls.insert(0, f'http://127.0.0.1:{port}/green')
        app = subprocess.Popen([args.browser, '--browse', *urls], env=env,
                               stderr=log, start_new_session=True)
        try:
            window = x('search', '--sync', '--onlyvisible', '--pid', str(app.pid))[0]
            time.sleep(18 if case == 'hundred' else 2)
            x('windowfocus', window, 'mousemove', '--window', window, '225', '350')
            process = psutil.Process(app.pid)
            cpu0 = sample(process)[0]
            start = time.monotonic_ns()//1000
            for i in range(40):
                if case == 'scroll':
                    x('click', '--delay', '1', '5')
                if case == 'zoom':
                    x('key', '--delay', '1', 'ctrl+equal' if i%8 < 4 else 'ctrl+minus')
                if case == 'tabs':
                    x('key', '--delay', '1', 'ctrl+1' if i%2 == 0 else 'ctrl+2')
                time.sleep(max(0, start/1e6+(i+1)*.1-time.monotonic()))
            end = time.monotonic_ns()//1000
            cpu, pss, shared, count = sample(process)
            time.sleep(.3)
            img = ImageGrab.grab(xdisplay=os.environ['DISPLAY'])
            crop = img.crop((5, 220, 950, 700))
            crop.save(args.out / (case+'.png'))
            if case == 'tabs':
                # Check both the short-lived snapshot and the cold return
                # after eviction, outside the measured interval.
                for delay in (.12, .7):
                    x('key', '--delay', '1', 'ctrl+1')
                    time.sleep(delay)
                    green = ImageGrab.grab(xdisplay=os.environ['DISPLAY'])
                    if green.getpixel((150, 350))[:3] != (0, 128, 0):
                        raise RuntimeError('wrong foreground tab')
                    x('key', '--delay', '1', 'ctrl+2')
                    time.sleep(.2)
                    restored = ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((5, 220, 950, 700))
                    if restored.tobytes() != crop.tobytes():
                        raise RuntimeError('tab pixels changed across switches')
            if case == 'video':
                time.sleep(.25)
                next_image = ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((5, 220, 950, 700))
                video_changed = crop.tobytes() != next_image.tobytes()
            if case == 'dot':
                # Fractional translations can cover 21 columns. Any distant
                # residual trail, disappearing dot or duplicate fails the run.
                positions = set()
                for _ in range(8):
                    box = crop.getchannel('G').point(lambda g: 255 if g < 240 else 0).getbbox()
                    if not box or box[2]-box[0] not in (20, 21) or box[3]-box[1] != 20:
                        raise RuntimeError(f'unexpected dot bounds {box}')
                    positions.add(box[0])
                    time.sleep(.05)
                    crop = ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((5, 220, 950, 700))
                if len(positions) < 2:
                    raise RuntimeError('stationary dot')
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=5)
        log.seek(0)
        events = [line for line in log if line.startswith(b'paint ') and len(line.split()) == 6
                  and line.split()[4] in (b'input', b'request', b'raster', b'ready',
                                          b'receive', b'draw', b'unchanged')
                  and all(line.split()[i].isdigit() for i in (1, 2, 3, 5))]
        (args.out / (case+'.trace')).write_bytes(b''.join(events))
        result = summarize(events, start, end)
        if case == 'video':
            result['video_changed'] = video_changed
        if case == 'hundred' and count < 101:
            raise RuntimeError(f'only {count} processes')
        print(json.dumps(dict(case=case, cpu_pct=round(1e8*(cpu-cpu0)/(end-start), 1),
                              pss_kib=pss, shmem_kib=shared, processes=count, **result)), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('browser', type=Path)
    parser.add_argument('out', type=Path)
    parser.add_argument('cases', nargs='+', choices='static dot scroll zoom tabs winter video hundred'.split())
    parser.add_argument('--winter', type=Path)
    parser.add_argument('--video', type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    pages = {'/dot': DOT, '/green': b'<body style="background:green">',
             '/video': b'<video autoplay muted loop src="/clip.webm"></video>'}
    if args.winter:
        pages['/winter'] = args.winter.read_bytes()
    if args.video:
        pages['/clip.webm'] = args.video.read_bytes()
    if ('winter' in args.cases and not args.winter) or ('video' in args.cases and not args.video):
        parser.error('supply the corresponding --winter or --video fixture')

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            body = pages.get(self.path, STRIPES if self.path[1:] in args.cases else b'')
            self.send_response(200)
            self.send_header('Content-Type', 'video/webm' if self.path.endswith('.webm') else 'text/html')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        for case in args.cases:
            run(args, case, server.server_port)
        server.shutdown()
