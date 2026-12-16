#!/usr/bin/env python3
"""Run against a Linux desktop build under Xvfb. Requires FFmpeg, bwrap."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Thread

import signal


PAGE = b"""<!doctype html><title>Media smoke test</title>
<video controls muted preload="metadata"><source src="/clip.mp4"></video>
<video id="live" muted></video>
<script>
const v = document.querySelector('video');
const fail = () => fetch('/failed');
v.onerror = fail;
v.onloadedmetadata = () => {
    if (v.videoWidth !== 160 || !v.paused || !v.currentSrc.endsWith('/clip.mp4')) {
        fail();
        return;
    }
    v.play().then(() => {
        v.pause();
        v.currentTime = 1;
    }).catch(fail);
};
v.onseeked = () => {
    if (!v.paused || v.currentTime !== 1) {
        fail();
        return;
    }
    v.playbackRate = 2;
    v.play().catch(fail);
};
v.onended = () => {
    const a = new Audio('/sound.wav');
    a.muted = true;
    a.volume = 0.5;
    a.onerror = fail;
    a.onended = () => {
        if (v.ended && a.ended && a.paused && a.duration > 0 && a.volume === 0.5) {
            const live = document.querySelector('#live');
            live.onerror = fail;
            live.onloadedmetadata = () => {
                if (live.videoWidth !== 1280 || live.videoHeight !== 720 ||
                    live.duration !== Infinity || !live.canPlayType('application/vnd.apple.mpegurl')) {
                    fail();
                }
            };
            live.onended = () => {
                if (live.duration >= 1.9 && live.duration < 3) fetch('/passed');
                else fail();
            };
            live.src = '/master.m3u8';
            live.play().catch(fail);
        } else {
            fail();
        }
    };
    a.play().catch(fail);
};
</script>"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('--large', action='store_true', help='exercise disk-backed seek above 256 MiB')
    parser.add_argument('--software', action='store_true', help='disable hardware decoding')
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    with TemporaryDirectory(prefix='hayate-media-') as directory:
        home = Path(directory)
        files = {'/': ('text/html', PAGE)}
        for name, mime, source in [
            ('clip.mp4', 'video/mp4', 'color=c=red:s=160x90:r=24:d=2'),
            ('sound.wav', 'audio/wav', 'sine=frequency=440:duration=0.5'),
        ]:
            output = home / name
            subprocess.run(['ffmpeg', '-loglevel', 'error', '-f', 'lavfi', '-i', source,
                            '-threads', '1', str(output)], check=True)
            files['/' + name] = (mime, output.read_bytes())
        subprocess.run(['ffmpeg', '-loglevel', 'error', '-f', 'lavfi', '-i',
                        'color=c=blue:s=1280x720:r=60:d=2', '-f', 'lavfi', '-i',
                        'sine=duration=2', '-threads', '1', '-g', '60', '-hls_time', '1',
                        '-f', 'hls', 'live.m3u8'], cwd=home, check=True)
        for segment in home.glob('*.ts'):
            files['/' + segment.name] = ('video/mp2t', segment.read_bytes())
        mime = 'application/vnd.apple.mpegurl'
        files['/master.m3u8'] = (mime, b'#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\nlive.m3u8')
        files['/live.m3u8'] = (mime, (home / 'live.m3u8').read_bytes())
        requests = []
        finished = Event()

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                mime, body = files.get(self.path, ('text/plain', b''))
                if self.path == '/live.m3u8' and requests.count(self.path) == 1:
                    body = body.split(b'live0.ts')[0] + b'live0.ts\n'
                padding = 257 if args.large and self.path == '/clip.mp4' else 0
                self.send_response(200)
                self.send_header('Content-Type', mime)
                self.send_header('Content-Length', str(len(body) + padding * 1024 * 1024))
                self.end_headers()
                self.wfile.write(body)
                if padding:
                    chunk = bytes(1024 * 1024)
                    for _ in range(padding):
                        self.wfile.write(chunk)
                if self.path in ('/passed', '/failed'):
                    finished.set()

        profile = home / 'kaze' / 'page-data'
        profile.mkdir(parents=True)
        (profile / 'settings.json').write_text(json.dumps({
            'setup_complete': True, 'video_acceleration': not args.software,
        }))
        env = dict(os.environ, HOME=directory, XDG_CONFIG_HOME=directory, XDG_CACHE_HOME=directory,
                   XDG_DATA_HOME=directory, TMPDIR=directory, GDK_BACKEND='x11')
        with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            browser = subprocess.Popen(
                [str(binary), '--browse', f'http://127.0.0.1:{server.server_port}/'],
                start_new_session=True, env=env)
            try:
                if (not finished.wait(40) or '/failed' in requests
                        or requests.count('/live0.ts') != 1 or requests.count('/live1.ts') != 1
                        or requests.count('/live.m3u8') != 2 or '/passed' not in requests
                        or requests.count('/clip.mp4') != 1 or requests.count('/sound.wav') != 1):
                    raise RuntimeError(f'Media smoke test failed, requests were {requests}')
            finally:
                if browser.poll() is None:
                    os.killpg(browser.pid, signal.SIGTERM)
                    try:
                        browser.wait(5)
                    except subprocess.TimeoutExpired:
                        os.killpg(browser.pid, signal.SIGKILL)
                        browser.wait()
                server.shutdown()
                thread.join()


if __name__ == '__main__':
    main()
