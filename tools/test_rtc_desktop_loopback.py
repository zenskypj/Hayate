#!/usr/bin/env python3
"""Exercise real Hayate UI, renderer process, parent IPC and UDP with no external endpoints.
Pass a built Hayate executable. Uses GTK Linux Broadway if DISPLAY isn't set.
Runs an isolated profile and ephemeral numeric-loopback HTTP fixture only.
"""
import argparse
import http.server
import json
import os
import pathlib
import queue
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit

PAGE = b"""<!doctype html><meta charset=utf-8><title>RTC loopback QA</title>
<body>Hayate RTC test
<script>
function report(s){location.href='/result/'+s;}
if(typeof RTCPeerConnection!=='function'){report('not-enabled');}
else {
 const a=new RTCPeerConnection(), b=new RTCPeerConnection();
 const c=a.createDataChannel('rtc-test');
 b.ondatachannel=e=>{const r=e.channel;
   let text=false;
   r.onmessage=m=>{
     if(typeof m.data==='string'){text=m.data==='hello';return;}
     const bytes=new Uint8Array(m.data);
     if(text && r.label==='rtc-test' && bytes.length===3 && bytes[0]===37 && bytes[1]===0 && bytes[2]===255){
       a.close(); b.close(); report('pass');
     } else report('bad-payload');
   };
 };
 c.onopen=()=>{c.send('hello');c.send(new Uint8Array([37,0,255]));};
 a.createOffer().then(x=>a.setLocalDescription(x)).then(()=>b.setRemoteDescription(a.localDescription))
  .then(()=>b.createAnswer()).then(x=>b.setLocalDescription(x)).then(()=>a.setRemoteDescription(b.localDescription))
  .catch(e=>report('rejected-'+e.name));
}
</script>"""
PEER_PAGE = b"""<meta charset=utf-8><title>two-tab RTC</title><script>
const pc=new RTCPeerConnection();const role=location.pathname;
function report(x){location.href='/result/'+x;}
function post(name,d){return fetch('/signal/'+name,{method:'POST',body:JSON.stringify({type:d.type,sdp:d.sdp})});}
function poll(name,cb){fetch('/signal/'+name).then(r=>r.text()).then(s=>{if(s)cb(JSON.parse(s));else setTimeout(()=>poll(name,cb),100);});}
if(role==='/offerer'){
 const dc=pc.createDataChannel('independent-renderers');dc.onopen=()=>dc.send('authored in tab A');
 pc.createOffer().then(d=>pc.setLocalDescription(d)).then(()=>post('offer',pc.localDescription)).then(()=>poll('answer',d=>pc.setRemoteDescription(d)));
}else{
 pc.ondatachannel=e=>{const dc=e.channel;dc.onmessage=m=>{if(dc.label==='independent-renderers' && m.data==='authored in tab A'){pc.close();report('cross-tab-pass');}else report('bad-payload');};};
 poll('offer',d=>pc.setRemoteDescription(d).then(()=>pc.createAnswer()).then(a=>pc.setLocalDescription(a)).then(()=>post('answer',pc.localDescription)));
}
</script>"""
def run(exe, expect_disabled=False, cross_tab=False):
    result=queue.Queue()
    descriptions={}
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            path=urlsplit(self.path).path
            body=PAGE if path=='/' else PEER_PAGE if path in ('/offerer','/answerer') else descriptions.get(path,b'') if path.startswith('/signal/') else b'ok'
            self.send_response(200);self.send_header('Content-Type','text/html');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
            if path.startswith('/result/'):result.put(path)
        def do_POST(self):
            if self.path not in ('/signal/offer','/signal/answer'):self.send_error(404);return
            size=int(self.headers.get('Content-Length','0'))
            if not 0 < size <= 65536:self.send_error(413);return
            body=self.rfile.read(size);obj=json.loads(body)
            if obj.get('type')!=self.path.split('/')[-1] or not isinstance(obj.get('sdp'),str):self.send_error(400);return
            descriptions[self.path]=body
            self.send_response(200);self.send_header('Content-Length','0');self.end_headers()
        def log_message(self,*_):pass
    with tempfile.TemporaryDirectory(prefix='hayate-rtc-desktop-') as root, http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler) as httpd:
        origin='http://127.0.0.1:'+str(httpd.server_port)
        env=os.environ.copy()
        for key in ('HOME','XDG_DATA_HOME','XDG_CONFIG_HOME','XDG_CACHE_HOME','XDG_RUNTIME_DIR'):
            d=pathlib.Path(root)/key.lower();d.mkdir(mode=0o700);env[key]=str(d)
        if expect_disabled: env.pop('KAZE_RTC_LOOPBACK_ORIGIN',None)
        else: env['KAZE_RTC_LOOPBACK_ORIGIN']=origin
        children=[]
        def spawn(args):
            p=subprocess.Popen(args,env=env,start_new_session=True);children.append(p);return p
        threading.Thread(target=httpd.serve_forever,daemon=True).start()
        try:
            if not env.get('DISPLAY') and not env.get('WAYLAND_DISPLAY'):
                with socket.socket() as sock:sock.bind(('127.0.0.1',0)); port=sock.getsockname()[1]
                ident=':'+str(port)
                env.update(GDK_BACKEND='broadway',BROADWAY_DISPLAY=ident)
                daemon=shutil.which('broadwayd')
                if not daemon: raise RuntimeError('Need a GTK display or broadwayd')
                spawn([daemon,'--address=127.0.0.1','--port='+str(port),ident]);time.sleep(.3)
            proc=spawn([str(pathlib.Path(exe).resolve())]+([origin+'/offerer',origin+'/answerer'] if cross_tab else [origin+'/']))
            deadline=time.monotonic()+35
            while time.monotonic()<deadline:
                try:actual=result.get(timeout=.15);break
                except queue.Empty:
                    if proc.poll() is not None:raise RuntimeError('Hayate exited '+str(proc.returncode))
            else:raise RuntimeError('No page result before timeout')
            expected='/result/not-enabled' if expect_disabled else '/result/cross-tab-pass' if cross_tab else '/result/pass'
            if actual!=expected:raise RuntimeError('expected '+expected+', got '+actual)
            print(actual,flush=True)
        finally:
            for p in reversed(children):
                if p.poll() is None:
                    os.killpg(p.pid,signal.SIGTERM)
                    try:p.wait(3)
                    except subprocess.TimeoutExpired:os.killpg(p.pid,signal.SIGKILL);p.wait()
            httpd.shutdown()
if __name__=='__main__':
    ap=argparse.ArgumentParser();ap.add_argument('binary');ap.add_argument('--disabled',action='store_true');ap.add_argument('--cross-tab',action='store_true');args=ap.parse_args();run(args.binary,args.disabled,args.cross_tab)
