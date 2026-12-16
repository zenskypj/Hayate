#!/usr/bin/env python3
"""Play two fragmented MP4 SourceBuffers through the Linux desktop media service."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Thread

PAGE = b"""<!doctype html><video controls muted></video><script>
const v = document.querySelector('video');
const fail = () => fetch('/failed');
const m = new MediaSource();
const url = URL.createObjectURL(m);
let updates = 0;
m.addEventListener('sourceopen', () => {
    URL.revokeObjectURL(url);
    m.duration = 2;
    const video = m.addSourceBuffer('video/mp4; codecs="avc1.42E01E"');
    const audio = m.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
    function load(buffer, path) {
        buffer.onerror = fail;
        let i = 0;
        function next() {
            fetch(path + i).then(r => r.arrayBuffer()).then(data => {
                buffer.appendBuffer(data);
                if (!buffer.updating) fail();
            }).catch(fail);
        }
        buffer.onupdateend = () => {
            updates++;
            // Let the first fragment drain before sending the next one.
            if (++i < 3) setTimeout(next, i === 2 ? 1500 : 100);
            if (updates === 6) m.endOfStream();
        };
        next();
    }
    load(video, '/video');
    load(audio, '/audio');
});
m.onsourceended = () => { if (m.readyState !== 'ended') fail(); };
v.onerror = fail;
v.onended = () => {
    if (checked && v.currentTime >= 1.9 && v.videoWidth === 320 && updates === 6 &&
        m.readyState === 'ended') fetch('/passed');
    else fail();
};
// A second element loading metadata must not take the playing video's decoder.
let checked = false;
v.addEventListener('playing', () => {
    if (checked) return;
    checked = true;
    const preview = document.createElement('video');
    preview.load();
    setTimeout(() => { if (!v.ended && (v.paused || !v.readyState)) fail(); }, 300);
});
v.src = url;
v.play().catch(fail);
</script>"""


ENCRYPTED_PAGE = b"""<!doctype html><video controls muted></video><script>
const v = document.querySelector('video');
const fail = () => fetch('/failed');
const m = new MediaSource();
const url = URL.createObjectURL(m);
const type = 'video/mp4; codecs="avc1.42E01E"';
let licensed = false;
v.addEventListener('encrypted', e => {
    const session = v.mediaKeys.createSession();
    session.addEventListener('message', msg => {
        const request = JSON.parse(new TextDecoder().decode(msg.message));
        if (request.kids[0] !== 'EBESExQVFhcYGRobHB0eHw') return fail();
        const license = {keys:[{kty:'oct',kid:request.kids[0],k:'AAECAwQFBgcICQoLDA0ODw'}]};
        session.update(new TextEncoder().encode(JSON.stringify(license))).then(() => {
            licensed = session.keyStatuses.size === 1;
        }).catch(fail);
    });
    session.generateRequest(e.initDataType,e.initData).catch(fail);
});
m.addEventListener('sourceopen', () => {
    URL.revokeObjectURL(url);
    const video = m.addSourceBuffer(type);
    video.onupdateend = () => m.endOfStream();
    fetch('/encrypted').then(r=>r.arrayBuffer()).then(data=>video.appendBuffer(data)).catch(fail);
});
v.onerror = fail;
v.onended = () => {
    if (licensed && v.videoWidth === 320 && v.currentTime >= 1.9) fetch('/passed');
    else fail();
};
navigator.requestMediaKeySystemAccess('org.w3.clearkey',
    [{initDataTypes:['keyids'],videoCapabilities:[{contentType:type}]}])
    .then(a=>a.createMediaKeys()).then(k=>v.setMediaKeys(k)).then(()=>{
        v.src=url;
        return v.play();
    }).catch(fail);
</script>"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('--encrypted', action='store_true', help='exercise EME with synthetic Clear Key media')
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    with TemporaryDirectory(prefix='hayate-mse-') as tmp:
        root = Path(tmp)
        files = {'/': ENCRYPTED_PAGE if args.encrypted else PAGE}
        for kind, source, opts in [
            ('video', 'testsrc2=size=320x180:rate=30:duration=2', ['-c:v', 'libx264', '-g', '30']),
            ('audio', 'sine=frequency=440:sample_rate=48000:duration=2', ['-c:a', 'aac']),
        ]:
            path = root / (kind + '.mp4')
            if args.encrypted:
                subprocess.run(['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i', source, *opts,
                                '-threads', '1', '-encryption_scheme', 'cenc-aes-ctr',
                                '-encryption_key', bytes(range(16)).hex(),
                                '-encryption_kid', bytes(range(16, 32)).hex(), str(path)], check=True)
                files['/encrypted'] = path.read_bytes()
                break
            subprocess.run(['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i', source, *opts,
                            '-threads', '1', '-movflags', 'empty_moov+default_base_moof',
                            '-frag_duration', '1000000', str(path)], check=True)
            data = path.read_bytes()
            start = data.index(b'moof') - 4
            mid = data.index(b'moof', start + 8) - 4
            for i, block in enumerate((data[:start], data[start:mid], data[mid:])):
                files[f'/{kind}{i}'] = block
        finished = Event()
        requests = []

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                data = files.get(self.path, b'')
                self.send_response(200)
                self.send_header('Content-Type', 'text/html' if self.path == '/' else 'application/octet-stream')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                if self.path in ('/passed', '/failed'):
                    finished.set()

        profile = root / 'kaze' / 'page-data'
        profile.mkdir(parents=True)
        (profile / 'settings.json').write_text('{"setup_complete":true}')
        env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=tmp, XDG_CACHE_HOME=tmp,
                   XDG_DATA_HOME=tmp, TMPDIR=tmp, GDK_BACKEND='x11')
        with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            browser = subprocess.Popen(
                [str(binary), '--browse', f'http://127.0.0.1:{server.server_port}/'],
                start_new_session=True, env=env)
            try:
                if not finished.wait(60) or '/passed' not in requests or '/failed' in requests:
                    raise RuntimeError(f'MSE playback failed, requests were {requests}')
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
