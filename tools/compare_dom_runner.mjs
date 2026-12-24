// Execute a self-contained function that returns groups of comparable rows.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

// Keep missing properties and non-finite numbers distinct from null.
function encodeSpecial(key, value) {
    if (value === undefined) return { missing: true };
    if (typeof value === 'number' && !Number.isFinite(value)) return { number: String(value) };
    return value;
}

function run(bin, args, marker) {
    const process = spawnSync(bin, args, { encoding: 'utf8', timeout: 60000, maxBuffer: 4194304 });
    if (process.error) throw process.error;
    const output = process.stdout + '\n' + process.stderr;
    const match = output.match(marker);
    if (process.status !== 0 || !match) throw new Error(bin + ' failed: ' + output.slice(-500));
    return JSON.parse(decodeURIComponent(match[1]));
}

export function compare(cases, parameter = null) {
    const dir = mkdtempSync(join(tmpdir(), 'hayate-controls-'));
    try {
        const file = join(dir, 'controls.html');
        const prefix =
            '<!doctype html><meta charset=utf-8><base href="https://example.invalid/test/"><body><script>';
        const expression = `encodeURIComponent(JSON.stringify((${cases})(${JSON.stringify(parameter)}), ${encodeSpecial}))`;
        writeFileSync(file, prefix + 'document.body.textContent=' + expression + '</script>');
        const chrome = run(
            process.env.CHROME_BIN || 'google-chrome',
            [
                '--headless',
                '--disable-background-networking',
                '--user-data-dir=' + join(dir, 'chrome'),
                '--dump-dom',
                pathToFileURL(file).href,
            ],
            /<body>([^<]+)<\/body>/,
        );
        writeFileSync(file, prefix + 'console.log(' + expression + ')</script>');
        const hayate = run(
            process.env.HAYATE_BIN || 'target/debug/hayate',
            ['--run-html', file],
            /console\.log: (\S+)/,
        );
        let total = 0,
            differences = 0;
        for (const name of Object.keys(chrome)) {
            if (hayate[name]?.length !== chrome[name].length) throw new Error('Missing rows for ' + name);
            chrome[name].forEach((expected, index) => {
                total++;
                const actual = hayate[name][index];
                if (JSON.stringify(actual) !== JSON.stringify(expected)) {
                    differences++;
                    console.dir({ name, index, expected, actual }, { depth: null });
                }
            });
        }
        if (!total) throw new Error('No cases were evaluated');
        console.log({ total, differences });
        if (differences) process.exitCode = 1;
    } finally {
        rmSync(dir, { recursive: true, force: true });
    }
}
