#!/usr/bin/env node
// Compare complete edits, including the resulting selection and input events.
import { compare } from './compare_dom_runner.mjs';

function editing() {
    const box = document.createElement('div');
    box.contentEditable = 'true';
    box.id = 'box';
    document.body.append(box);
    const results = {};
    results.commands = Object.entries(
        (() => {
            const sel = getSelection(),
                out = {};
            const values = {
                foreColor: 'red',
                backColor: 'red',
                hiliteColor: 'red',
                fontSize: '5',
                fontName: 'Arial',
                createLink: 'https://example.org',
                insertImage: 'x',
                insertHTML: '<i>x</i>',
                insertText: 'X',
                formatBlock: 'h2',
            };
            const names =
                'bold italic underline strikeThrough superscript subscript removeFormat foreColor backColor hiliteColor fontName fontSize createLink unlink insertText insertHTML insertImage insertLineBreak insertParagraph insertHorizontalRule delete forwardDelete selectAll formatBlock justifyLeft justifyRight justifyFull justifyCenter insertOrderedList insertUnorderedList indent outdent styleWithCSS useCSS defaultParagraphSeparator nonsense'.split(
                    ' ',
                );
            for (const c of names) {
                box.innerHTML = 'abcd';
                box.focus();
                sel.setBaseAndExtent(box.firstChild, 1, box.firstChild, 3);
                const get = () => [
                    document.queryCommandSupported(c),
                    document.queryCommandEnabled(c),
                    document.queryCommandState(c),
                    document.queryCommandIndeterm(c),
                    document.queryCommandValue(c),
                ];
                out[c] = [
                    get(),
                    document.execCommand(c, false, values[c] || ''),
                    box.innerHTML,
                    sel.toString(),
                    get(),
                ];
            }
            return out;
        })(),
    );
    results.selections = Object.entries(
        (() => {
            const sel = getSelection(),
                out = {};
            const cases = [
                ['bold', '<b>abcd</b>', 1, 3],
                ['bold', '<b>abcd</b>', 0, 4],
                ['bold', 'a<b>bc</b>d', 0, 4],
                ['underline', '<b>abcd</b>', 1, 3],
                ['italic', '<i>abcd</i>', 1, 3],
                ['removeformat', '<b><i>abcd</i></b>', 1, 3],
                ['unlink', '<a href="test">abcd</a>', 1, 3],
                ['createlink', '<a href="test">abcd</a>', 1, 3, 'https://example.com'],
                ['delete', 'a😀d', 3, 3],
                ['forwarddelete', 'a😀d', 1, 1],
                ['delete', 'abcd', 0, 4],
                ['inserttext', 'abcd', 2, 2, ' '],
                ['inserttext', 'abcd', 1, 3, 'a\nb'],
                ['inserttext', 'abcd', 1, 3, ''],
                ['insertparagraph', 'abcd', 0, 0],
                ['insertparagraph', 'abcd', 4, 4],
                ['insertlinebreak', 'abcd', 4, 4],
                ['inserttext', '<b>abcd</b>', 1, 2, 'xyz'],
                ['insertparagraph', '<p>abcd</p>', 2, 2],
                ['bold', 'abcd', 2, 2],
                ['subscript', 'abcd', 1, 3],
                ['bold', 'abcd', 1, 3, '', true],
                ['strikethrough', 'abcd', 1, 3, '', true],
                ['forecolor', 'abcd', 1, 3, 'red', true],
                ['inserttext', 'abcd', 3, 1, 'new'],
            ];
            let i = 0;
            for (const [c, h, a, b, v, css] of cases) {
                box.innerHTML = h;
                box.focus();
                let n = box;
                while (n.firstChild) n = n.firstChild;
                const last = h === 'a<b>bc</b>d' ? box.lastChild : n;
                sel.setBaseAndExtent(n, a, last, last === n ? b : 1);
                document.execCommand('styleWithCSS', false, String(!!css));
                const before = [document.queryCommandState(c), document.queryCommandIndeterm(c)];
                let events = [];
                box.oninput = e => events.push([e.inputType, e.data]);
                const ok = document.execCommand(c, false, v || '');
                out[++i + ' ' + c] = [
                    before,
                    ok,
                    box.innerHTML,
                    sel.toString(),
                    document.queryCommandState(c),
                    events,
                ];
            }
            return out;
        })(),
    );
    document.execCommand('styleWithCSS', false, 'false');
    box.oninput = null;
    results.controls = Object.entries(
        (() => {
            const out = {},
                sel = getSelection(),
                b = box;
            for (const tag of ['input', 'textarea']) {
                const el = document.createElement(tag);
                document.body.append(el);
                el.focus();
                for (const cmd of [
                    'bold',
                    'selectAll',
                    'insertText',
                    'delete',
                    'forwardDelete',
                    'insertLineBreak',
                    'insertParagraph',
                    'insertHTML',
                ]) {
                    el.value = 'a😀d';
                    el.setSelectionRange(1, 3);
                    const events = [];
                    el.oninput = e => events.push([e.inputType, e.data]);
                    out[tag + cmd] = [
                        document.queryCommandEnabled(cmd),
                        document.execCommand(cmd, false, 'X'),
                        el.value,
                        el.selectionStart,
                        el.selectionEnd,
                        events,
                    ];
                }
                el.remove();
            }
            for (const name of ['plaintext-only', 'true', 'false']) {
                b.setAttribute('contenteditable', name);
                for (const c of [
                    'bold',
                    'insertText',
                    'insertHTML',
                    'insertLineBreak',
                    'insertParagraph',
                    'delete',
                    'selectAll',
                    'styleWithCSS',
                    'useCSS',
                ]) {
                    b.innerHTML = 'abc';
                    b.focus();
                    sel.setBaseAndExtent(b.firstChild, 1, b.firstChild, 2);
                    out[name + c] = [
                        document.queryCommandEnabled(c),
                        document.execCommand(c, false, '<b>X</b>'),
                        b.innerHTML,
                    ];
                }
            }
            return out;
        })(),
    );
    return results;
}

function ranges(mode) {
    const results = {};
    // The selection can fall inside a surrogate pair. Vary the replaced
    // interval independently, keeping the resulting string well-formed.
    results.ranges = [];
    for (const tag of ['input', 'textarea']) {
        const el = document.createElement(tag);
        document.body.append(el);
        const sample = 'a😀bc';
        for (const start of [0, 1, 3, 4, 5]) {
            for (const end of [0, 1, 3, 4, 5]) {
                if (end < start) continue;
                for (let a = 0; a <= sample.length; a++) {
                    for (let b = a; b <= sample.length; b++) {
                        el.value = sample;
                        el.setSelectionRange(a, b);
                        el.setRangeText('x', start, end, mode);
                        results.ranges.push([
                            tag,
                            start,
                            end,
                            a,
                            b,
                            mode,
                            el.value,
                            el.selectionStart,
                            el.selectionEnd,
                        ]);
                    }
                }
            }
        }
        el.remove();
    }
    return results;
}
compare(editing);
// Bound the work per page without changing either engine's execution limits.
for (const mode of ['preserve', 'select', 'end', 'start']) compare(ranges, mode);
