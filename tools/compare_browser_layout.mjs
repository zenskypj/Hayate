#!/usr/bin/env node
// Compare element geometry with the same CSS viewport in both browsers.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { setTimeout as sleep } from 'node:timers/promises';

const [url, output, arg3, arg4] = process.argv.slice(2);
// --probe-url currently has a fixed viewport. Clicks are always opt-in.
const click = arg3 === '--click';
const [width, height] = click ? ['1000', '800'] : [arg3 ?? '1280', arg4 ?? '900'];
if (click && (!/^\d+,\d+$/.test(arg4) || arg4.split(',').some((v, i) => +v >= +[width, height][i]))) {
    throw new Error('Expected --click X,Y inside the 1000 × 800 viewport');
}
if (!url || !output || ![width, height].every(value => /^[1-9]\d*$/.test(value))) {
    throw new Error('Usage: node tools/compare_browser_layout.mjs URL OUTPUT_DIRECTORY [WIDTH HEIGHT | --click X,Y]');
}
const directory = resolve(output);
const hayate = resolve(process.env.HAYATE_BIN || 'target/debug/hayate');
const chrome = process.env.CHROME_BIN || 'google-chrome';
const setup = process.env.LAYOUT_SETUP_JS
    ? await readFile(resolve(process.env.LAYOUT_SETUP_JS), 'utf8')
    : '';

function observeClick() {
    window.__hayateClickTrace = [];
    document.addEventListener('click', event => {
        window.__hayateClickTrace.push({
            tag: event.target.nodeName, id: event.target.id,
            x: event.clientX, y: event.clientY, buttons: event.buttons,
            detail: event.detail, trusted: event.isTrusted,
        });
    }, true);
}

function clickState() {
    const describe = el => [el.localName, el.id, el.getAttribute('aria-label')];
    const list = selector => Array.from(document.querySelectorAll(selector), describe);
    return {
        events: window.__hayateClickTrace,
        focus: document.activeElement && describe(document.activeElement),
        expanded: list('[aria-expanded=true]'),
        open: list('details[open],dialog[open]'),
        checked: list('input:checked'),
    };
}

const beforeClick = setup + '\n;(' + observeClick.toString() + ')();';

function geometry() {
    const elements = Array.from(document.querySelectorAll('*'));
    const idCounts = new Map();
    for (const element of elements) {
        if (element.id) idCounts.set(element.id, (idCounts.get(element.id) || 0) + 1);
    }
    const ancestors = new Map();
    const siblingCounts = new Map();
    const rows = [];
    for (const element of elements) {
        const parent = ancestors.get(element.parentElement) || '';
        const tag = element.localName;
        const type = parent + '/' + tag;
        const ordinal = (siblingCounts.get(type) || 0) + 1;
        siblingCounts.set(type, ordinal);
        const key = element.id && idCounts.get(element.id) === 1
            ? '#' + encodeURIComponent(element.id)
            : type + '[' + ordinal + ']';
        ancestors.set(element, key);
        const box = element.getBoundingClientRect();
        rows.push({
            key, parent, tag,
            cls: element.getAttribute('class') || '',
            rect: [box.x, box.y, box.width, box.height],
        });
    }
    const root = document.documentElement;
    return {
        url: location.href,
        viewport: [innerWidth, innerHeight],
        client: [root.clientWidth, root.clientHeight],
        document: [root.scrollWidth, root.scrollHeight],
        rows,
    };
}

async function chromeGeometry(profile, expression) {
    const process = spawn(chrome, [
        '--headless', '--hide-scrollbars', '--remote-debugging-port=0', '--no-first-run',
        '--disable-background-networking', '--user-data-dir=' + profile, 'about:blank',
    ], { stdio: ['ignore', 'ignore', 'inherit'], signal: AbortSignal.timeout(90_000) });
    const closed = once(process, 'close').catch(() => {});
    try {
        let port;
        for (let attempt = 0; attempt < 100 && !port; ++attempt) {
            try {
                port = (await readFile(join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0];
            } catch (error) {
                if (error.code !== 'ENOENT') throw error;
                await sleep(100);
            }
        }
        if (!port) throw new Error('Chrome DevTools did not start');
        const targets = await (await fetch('http://127.0.0.1:' + port + '/json/list')).json();
        const socket = new WebSocket(targets.find(target => target.type === 'page').webSocketDebuggerUrl);
        await once(socket, 'open');
        let sequence = 0;
        const pending = new Map();
        let loaded;
        socket.onmessage = ({ data }) => {
            const message = JSON.parse(data);
            if (message.method === 'Page.loadEventFired') loaded?.();
            if (message.id) {
                const { accept, reject } = pending.get(message.id);
                pending.delete(message.id);
                if (message.error) reject(new Error(message.error.message));
                else accept(message.result);
            }
        };
        function send(method, params = {}) {
            return new Promise((accept, reject) => {
                const id = ++sequence;
                pending.set(id, { accept, reject });
                socket.send(JSON.stringify({ id, method, params }));
            });
        }
        try {
            await send('Page.enable');
            await send('Emulation.setDeviceMetricsOverride', {
                width: Number(width), height: Number(height), deviceScaleFactor: 1, mobile: false,
            });
            const ready = new Promise(accept => { loaded = accept; });
            const navigation = await send('Page.navigate', { url });
            if (navigation.errorText) throw new Error(navigation.errorText);
            await Promise.race([ready, sleep(30_000, null, { ref: false }).then(() => {
                throw new Error('Chrome page load timed out');
            })]);
            if (click) {
                await sleep(1000);
                const before = await send('Runtime.evaluate', { expression: beforeClick });
                if (before.exceptionDetails) throw new Error(before.exceptionDetails.text);
                await sleep(600);
                const [x, y] = arg4.split(',').map(Number);
                for (const type of ['mousePressed', 'mouseReleased']) {
                    await send('Input.dispatchMouseEvent', {
                        type, x, y, button: 'left', clickCount: 1, buttons: type === 'mousePressed' ? 1 : 0,
                    });
                }
                await sleep(1000);
            }
            const result = await send('Runtime.evaluate', {
                expression: 'document.fonts.ready.then(() => ' + expression + ')',
                awaitPromise: true, returnByValue: true,
            });
            if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
            if (click) {
                const shot = await send('Page.captureScreenshot', { format: 'png' });
                await writeFile(join(directory, 'chrome.png'), Buffer.from(shot.data, 'base64'));
            }
            return result.result.value;
        } finally {
            socket.close();
        }
    } finally {
        process.kill();
        await closed;
    }
}

async function hayateGeometry(profile, expression) {
    const script = join(profile, 'measure.js');
    await writeFile(script, 'console.log("__LAYOUT_GEOMETRY__" + JSON.stringify(' + expression + '));');
    const pre = join(profile, 'before.js');
    if (click) await writeFile(pre, beforeClick);
    const child = spawn(hayate, click ? [
        '--probe-url', url, '--seconds', '1', '--eval-before', pre, '--click', arg4,
        '--eval', script, '--shot', join(directory, 'hayate.png'),
    ] : [
        '--render-eval', url, script, join(profile, 'page.png'), width, height,
    ], {
        env: { ...process.env, XDG_DATA_HOME: profile, XDG_CONFIG_HOME: profile, XDG_CACHE_HOME: profile },
        stdio: ['ignore', 'pipe', 'inherit'],
        signal: AbortSignal.timeout(90_000),
    });
    const closed = once(child, 'close');
    child.stdout.setEncoding('utf8');
    let stdout = '';
    child.stdout.on('data', chunk => { stdout += chunk; });
    const [status] = await closed;
    if (click) {
        const errors = stdout.split('\n').filter(line => line.startsWith('script error:'));
        await writeFile(join(directory, 'hayate-errors.json'), JSON.stringify(errors, null, 2));
    }
    const prefix = 'console: __LAYOUT_GEOMETRY__';
    const result = stdout.split('\n').find(line => line.startsWith(prefix));
    if (status !== 0 || !result) throw new Error('Hayate geometry script did not complete');
    return JSON.parse(result.slice(prefix.length));
}

function compare(chrome, hayate) {
    const chromeRows = new Map(chrome.rows.map(row => [row.key, row]));
    const hayateRows = new Map(hayate.rows.map(row => [row.key, row]));
    const chromeOnly = chrome.rows.filter(row => !hayateRows.has(row.key));
    const hayateOnly = hayate.rows.filter(row => !chromeRows.has(row.key));
    const matched = [];
    for (const row of chrome.rows) {
        const other = hayateRows.get(row.key);
        if (!other) continue;
        const delta = other.rect.map((value, index) => value - row.rect[index]);
        const parent = chromeRows.get(row.parent);
        const otherParent = hayateRows.get(other.parent);
        const parentDelta = parent && otherParent
            ? otherParent.rect.map((value, index) => value - parent.rect[index])
            : [0, 0, 0, 0];
        const local = [delta[0] - parentDelta[0], delta[1] - parentDelta[1], delta[2], delta[3]];
        matched.push({ key: row.key, tag: row.tag, cls: row.cls, hayateClass: other.cls,
            chrome: row.rect, hayate: other.rect, delta, local });
    }
    const count = (indices, tolerance) => matched.filter(row =>
        indices.some(index => Math.abs(row.delta[index]) >= tolerance)).length;
    const summary = {
        viewport: { chrome: chrome.viewport, hayate: hayate.viewport },
        client: { chrome: chrome.client, hayate: hayate.client },
        document: { chrome: chrome.document, hayate: hayate.document },
        elements: { chrome: chrome.rows.length, hayate: hayate.rows.length, matched: matched.length,
            chromeOnly: chromeOnly.length, hayateOnly: hayateOnly.length },
        sizeDeltaAtLeast1px: count([2, 3], 1),
        positionDeltaAtLeast1px: count([0, 1], 1),
        subpixelSizeDelta: count([2, 3], 1e-6) - count([2, 3], 1),
        subpixelPositionDelta: count([0, 1], 1e-6) - count([0, 1], 1),
    };
    return { summary, matched, chromeOnly, hayateOnly };
}

await mkdir(directory, { recursive: true });
// Keep Chrome's Unix socket paths short even for deeply nested reports.
const profile = await mkdtemp(join(tmpdir(), 'hayate-compare-'));
try {
    const expression = click
        ? '(' + clickState.toString() + ')()'
        : '(() => {\n' + setup + '\nreturn (' + geometry.toString() + ')();\n})()';
    const [reference, candidate] = await Promise.allSettled([
        chromeGeometry(join(profile, 'chrome'), expression),
        hayateGeometry(profile, expression),
    ]);
    for (const outcome of [reference, candidate]) {
        if (outcome.status === 'rejected') throw outcome.reason;
    }
    const result = click ? {
        summary: {
            point: arg4.split(',').map(Number),
            bothClicked: !!reference.value.events?.length && !!candidate.value.events?.length,
            differences: Object.keys({ ...reference.value, ...candidate.value }).filter(key =>
                JSON.stringify(reference.value[key]) !== JSON.stringify(candidate.value[key])),
        },
    } : compare(reference.value, candidate.value);
    await Promise.all([
        writeFile(join(directory, 'chrome.json'), JSON.stringify(reference.value)),
        writeFile(join(directory, 'hayate.json'), JSON.stringify(candidate.value)),
        writeFile(join(directory, 'diff.json'), JSON.stringify(result)),
        writeFile(join(directory, 'summary.json'), JSON.stringify(result.summary, null, 2) + '\n'),
    ]);
    console.log(JSON.stringify(result.summary, null, 2));
} finally {
    await rm(profile, { recursive: true, force: true });
}
