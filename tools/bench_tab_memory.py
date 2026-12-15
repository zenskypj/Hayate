#!/usr/bin/env python3
"""Linux desktop tab memory benchmark. Run on a dedicated X display.
Requires Python psutil. Uses a new temporary profile per run.
"""
import argparse
from contextlib import suppress
import ctypes
import json
import os
from pathlib import Path
import select
import signal
from statistics import median
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote
import psutil

def serialized_url(url):
    return quote(url, safe=":/?#[]@!$&'()*+,;=%")

def memory(pid, processes):
    fields = {
        'Pss': 'pss_kib',
        'Pss_Anon': 'anonymous_pss_kib',
        'Pss_File': 'file_pss_kib',
        'Pss_Shmem': 'shared_memory_pss_kib',
        'SwapPss': 'swap_pss_kib',
    }
    totals = dict.fromkeys(fields.values(), 0)
    totals.update(processes=0, browser_pss_kib=0)
    for proc in processes:
        try:
            with open(f'/proc/{proc.pid}/smaps_rollup') as stream:
                stats = dict(line.split(':',1) for line in stream if ':' in line)
        except (ProcessLookupError, FileNotFoundError):
            if proc.pid == pid:
                raise
            continue
        for name, key in fields.items():
            totals[key] += int(stats[name].split()[0])
        if proc.pid == pid:
            totals['browser_pss_kib'] = int(stats['Pss'].split()[0])
        totals['processes'] += 1
    if totals['browser_pss_kib'] == 0:
        raise RuntimeError('Browser process missing from memory sample')
    return totals

def adopt_browser_helpers():
    # Chrome's crash handler detaches from the browser process. Keep any
    # detached descendants under this benchmark so we can count and reap them.
    set_child_subreaper = 36
    libc = ctypes.CDLL(None, use_errno=True)
    zero = ctypes.c_ulong(0)
    if libc.prctl(set_child_subreaper, ctypes.c_ulong(1), zero, zero, zero) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))

def stop_browser(app, runner):
    if app.poll() is None:
        with suppress(ProcessLookupError):
            os.killpg(app.pid, signal.SIGTERM)
        try:
            app.wait(10)
        except subprocess.TimeoutExpired:
            with suppress(ProcessLookupError):
                os.killpg(app.pid, signal.SIGKILL)
            app.wait()
    children = runner.children(recursive=True)
    for proc in children:
        with suppress(psutil.NoSuchProcess):
            proc.terminate()
    _, alive = psutil.wait_procs(children, timeout=3)
    for proc in alive:
        with suppress(psutil.NoSuchProcess):
            proc.kill()
    _, alive = psutil.wait_procs(alive, timeout=3)
    if alive:
        raise RuntimeError('Browser helpers did not exit')

class Chrome:
    """Use a private DevTools pipe to count loaded tabs. No debugging port."""
    def __init__(self, binary, env, home, log):
        read, self.out = os.pipe()
        self.inp, write = os.pipe()
        # Map inherited pipe ends in the child without changing the parent's descriptors.
        wrapper = ('import os,sys; r=os.dup(int(sys.argv[1])); w=os.dup(int(sys.argv[2])); '
                   'os.dup2(r,3); os.dup2(w,4); os.set_inheritable(3,True); os.set_inheritable(4,True); os.execv(sys.argv[3], sys.argv[3:])')
        self.app = subprocess.Popen([sys.executable, '-c', wrapper, str(read), str(write), binary,
            '--remote-debugging-pipe', '--user-data-dir='+str(home/'chrome'),
            '--no-default-browser-check', '--no-first-run', '--ozone-platform=x11',
            '--window-size=1200,820','about:blank'], env=env, pass_fds=(read, write),
            start_new_session=True, stdout=log, stderr=log)
        os.close(read)
        os.close(write)
        self.seq = 0
        self.buffer = b''

    def call(self, method, session=None, **params):
        self.seq += 1
        request = dict(id=self.seq, method=method, params=params)
        if session:
            request['sessionId'] = session
        os.write(self.out, json.dumps(request).encode()+b'\0')
        while True:
            while b'\0' not in self.buffer:
                if not select.select([self.inp], [], [], 30)[0]:
                    raise TimeoutError(method)
                chunk = os.read(self.inp, 65536)
                if not chunk:
                    raise RuntimeError('Chrome closed its control pipe')
                self.buffer += chunk
            msg, self.buffer = self.buffer.split(b'\0',1)
            answer = json.loads(msg)
            if answer.get('id') == self.seq:
                if 'error' in answer:
                    raise RuntimeError(answer['error'])
                return answer['result']

    def pages(self):
        return [p for p in self.call('Target.getTargets')['targetInfos'] if p['type']=='page']

    def load(self, args):
        initial = self.pages()
        for i, url in enumerate(args.pages):
            foreground = i == 0 or i + 1 == args.count
            self.call('Target.createTarget', url=url, background=not foreground)
            if i == 0:
                for page in initial:
                    self.call('Target.closeTarget',targetId=page['targetId'])
            if i % 4 == 3 or i+1 == args.count:
                until = time.monotonic()+90
                while True:
                    pages = self.pages()
                    if self.matches(args, pages, i + 1):
                        break
                    if time.monotonic() > until:
                        raise RuntimeError((len(pages),[p['title'] for p in pages if args.title not in p['title']][:3]))
                    time.sleep(.25)
                print('Chrome titles',len(pages),flush=True)
        return {'loaded':len(pages), 'title':pages[0]['title'],
                'version': self.call('Browser.getVersion')['product']}

    def check(self, args):
        pages = self.pages()
        if not self.matches(args, pages, args.count):
            raise RuntimeError('Chrome page count, URL or title changed')
        visible = []
        # Inspect after measuring, so that DevTools sessions do not inflate the samples.
        for page in pages:
            sid = self.call('Target.attachToTarget', targetId=page['targetId'], flatten=True)['sessionId']
            try:
                state = self.call('Runtime.evaluate', session=sid, returnByValue=True,
                    expression="({live: document.readyState === 'complete' && !!document.body && !document.wasDiscarded, "
                               "visible: document.visibilityState === 'visible'})")['result']['value']
                if not state['live']:
                    raise RuntimeError('Incomplete or previously discarded Chrome page')
                if state['visible']:
                    visible.append(serialized_url(page['url']))
            finally:
                self.call('Target.detachFromTarget', sessionId=sid)
        if args.urls is not None and visible != [serialized_url(args.pages[-1])]:
            raise RuntimeError(f'Unexpected visible Chrome pages: {visible}')
        return {'live_pages':len(pages), 'suspended':0, 'visible_urls':visible}

    @staticmethod
    def matches(args, pages, count):
        return (len(pages) == count and all(args.title in p['title'] for p in pages)
                and (args.urls is None or sorted(serialized_url(p['url']) for p in pages)
                     == sorted(map(serialized_url, args.pages[:count]))))

class Hayate:
    def __init__(self, binary, env, home, log, args):
        profile = home/'kaze'/'page-data'
        profile.mkdir(parents=True)
        (profile/'settings.json').write_text(json.dumps(dict(
            tab_limit=256, discard_after_minutes=0, setup_complete=True)))
        env['HAYATE_TAB_TRACE_TITLE'] = args.title
        self.log = Path(log.name)
        self.app = subprocess.Popen([binary, '--browse', *args.pages],
            env=env, start_new_session=True, stdout=log, stderr=log)

    def events(self):
        if self.app.poll() is not None:
            raise RuntimeError(self.log.read_text(errors='replace')[-500:])
        state = {}
        for line in self.log.read_text(errors='replace').splitlines():
            if line.startswith('tab-trace '):
                _, tab, event, *details = line.split(maxsplit=4)
                if event != 'layout':
                    raise RuntimeError('Tab suspended during live benchmark')
                pid, *url = details
                state[int(tab)] = (int(pid), serialized_url(url[0]) if url else None)
        return state

    def load(self, args):
        until = time.monotonic()+480
        last = 0
        while True:
            state = self.events()
            if len(state) != last:
                last = len(state)
                print('Hayate layouts',last,flush=True)
            if len(state) == args.count:
                if args.urls is not None:
                    urls = [url for _, url in state.values()]
                    if None in urls or sorted(urls) != sorted(map(serialized_url, args.pages)):
                        raise RuntimeError(f'Unexpected Hayate page URLs: {urls}')
                self.loaded = state
                return {'loaded':len(state)}
            if time.monotonic() > until:
                raise TimeoutError(state)
            time.sleep(.2)

    def check(self, args):
        state = self.events()
        processes = {p.pid for p in psutil.Process(self.app.pid).children()
                     if p.status() != 'zombie' and '--engine-worker' in p.cmdline()}
        pids = {pid for pid, _ in state.values()}
        if state != self.loaded or len(pids) != args.count or not processes.issuperset(pids):
            raise RuntimeError('Missing or replaced live engine')
        return {'live_pages': len(state), 'live_engines': len(state), 'suspended': 0}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('browser',choices=['chrome','hayate'])
    parser.add_argument('binary', type=Path)
    parser.add_argument('--count', type=int, default=100)
    urls = parser.add_mutually_exclusive_group()
    urls.add_argument('--url', default='https://ja.wikipedia.org/', help='open this URL in every tab')
    urls.add_argument('--urls', nargs='+', help='open each explicit URL in its own tab and verify it')
    parser.add_argument('--title', default='Wikipedia')
    parser.add_argument('--settle', type=int, default=30)
    parser.add_argument('--output',type=Path, required=True)
    args=parser.parse_args()
    if args.urls is not None:
        args.count = len(args.urls)
    if not 1 <= args.count <= 256:
        parser.error('use 1–256 tabs')
    args.pages = args.urls if args.urls is not None else [args.url] * args.count
    binary = str(args.binary.resolve(strict=True))
    adopt_browser_helpers()
    runner = psutil.Process()
    with tempfile.TemporaryDirectory(prefix='b') as temp, open(args.output.with_suffix('.log'),'wb') as log:
        home=Path(temp)
        env=dict(os.environ, HOME=temp, XDG_DATA_HOME=temp, XDG_CACHE_HOME=temp,
                 XDG_CONFIG_HOME=temp,TMPDIR=temp,GDK_BACKEND='x11')
        for key in ['KAZE_PRIVATE','KAZE_PROFILE','WAYLAND_DISPLAY','HAYATE_CONSOLE','KAZE_TRACE']:
            env.pop(key,None)
        start=time.monotonic()
        result={'browser':args.browser,'count':args.count,'settle_s':args.settle}
        result.update({'url': args.url} if args.urls is None else {'urls': args.pages})
        if args.browser=='chrome':
            browser=Chrome(binary,env,home,log)
        else:
            browser=Hayate(binary,env,home,log,args)
        try:
            result.update(browser.load(args))
            result['startup_s']=round(time.monotonic()-start,2)
            time.sleep(args.settle)
            if args.browser == 'hayate':
                browser.check(args)
            samples=[]
            for _ in range(5):
                samples.append(memory(browser.app.pid, runner.children(recursive=True)))
                time.sleep(1)
            result['samples']=samples
            result['median_mib']=round(median(s['pss_kib'] for s in samples)/1024,2)
            result['median_total_mib']=round(median(
                s['pss_kib'] + s['swap_pss_kib'] for s in samples)/1024,2)
            result.update(browser.check(args))
            print(json.dumps(result,ensure_ascii=False),flush=True)
            args.output.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n')
        finally:
            stop_browser(browser.app, runner)

if __name__=='__main__':
    main()
