#!/usr/bin/env python3
"""Run reproducible script and style fixtures through bench_navigation.py."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
import threading
import time


SCRIPTS = b"""<!doctype html><title>loaded</title><p>dynamic scripts</p><script>
var count=0;
window.addEventListener('load',()=>{ if(count!==2)throw new Error("incomplete scripts"); });
for(const name of ['slow','fast']) {
 const s=document.createElement('script');
 s.async=true;s.src='/'+name+'.js';document.head.appendChild(s);
}
</script>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        mime = "text/html"
        if self.path == "/scripts":
            data = SCRIPTS
        elif self.path in ("/slow.js", "/fast.js"):
            time.sleep(0.25 if self.path == "/slow.js" else 0.2)
            data = b"count++;document.body.appendChild(document.createElement('b'));"
            mime = "text/javascript"
        elif self.path == "/styles":
            data = b"<!doctype html><style>span{font:14px sans-serif}</style>" + b"".join(
                f'<span style="color:#{i:06x}">a </span>'.encode() for i in range(5000)
            )
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


def main():
    if len(sys.argv) != 3:
        raise SystemExit("Usage: bench_navigation_fixtures.py BEFORE AFTER")
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            root = f"http://127.0.0.1:{server.server_port}/"
            subprocess.run([
                sys.executable, Path(__file__).with_name("bench_navigation.py"),
                *sys.argv[1:], root + "scripts", root + "styles", "--rounds", "4", "--profile",
            ], check=True)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    main()
