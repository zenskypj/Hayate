#!/usr/bin/env node
// Offline differential checks. Both engines run the same inline script in
// detached elements. No WPT checkout, browser extension or server is needed.
import { compare } from './compare_dom_runner.mjs';

function cases() {
    const result = {};
    // An explicit attribute after "=" covers IDL names with a different spelling.
    const fields = {
        div: 'slot role ariaAtomic=aria-atomic ariaAutoComplete=aria-autocomplete ariaBusy=aria-busy ' +
            'ariaBrailleLabel=aria-braillelabel ' +
            'ariaBrailleRoleDescription=aria-brailleroledescription ariaChecked=aria-checked ' +
            'ariaColCount=aria-colcount ariaColIndex=aria-colindex ariaColSpan=aria-colspan ' +
            'ariaCurrent=aria-current ariaDescription=aria-description ariaDisabled=aria-disabled ' +
            'ariaExpanded=aria-expanded ariaHasPopup=aria-haspopup ariaHidden=aria-hidden ' +
            'ariaInvalid=aria-invalid ariaKeyShortcuts=aria-keyshortcuts ariaLabel=aria-label ' +
            'ariaLevel=aria-level ariaLive=aria-live ariaModal=aria-modal ' +
            'ariaMultiLine=aria-multiline ariaMultiSelectable=aria-multiselectable ' +
            'ariaOrientation=aria-orientation ariaPlaceholder=aria-placeholder ' +
            'ariaPosInSet=aria-posinset ariaPressed=aria-pressed ariaReadOnly=aria-readonly ' +
            'ariaRelevant=aria-relevant ariaRequired=aria-required ' +
            'ariaRoleDescription=aria-roledescription ariaRowCount=aria-rowcount ' +
            'ariaRowIndex=aria-rowindex ariaRowSpan=aria-rowspan ariaSelected=aria-selected ' +
            'ariaSetSize=aria-setsize ariaSort=aria-sort ariaValueMax=aria-valuemax ' +
            'ariaValueMin=aria-valuemin ariaValueNow=aria-valuenow ariaValueText=aria-valuetext ' +
            'ariaColIndexText=aria-colindextext ariaRowIndexText=aria-rowindextext title accessKey ' +
            'autofocus inert tabIndex draggable translate spellcheck contentEditable ' +
            'isContentEditable=contenteditable autocapitalize inputMode enterKeyHint popover',
        form: 'action method enctype encoding=enctype autocomplete',
        input: 'indeterminate defaultChecked=checked defaultValue=value formAction formTarget ' +
            'formEnctype formMethod dirName src popoverTargetAction',
        button: 'type formAction formTarget formEnctype formMethod popoverTargetAction',
        textarea: 'rows cols dirName wrap',
        select: 'size',
        optgroup: 'label',
        a: 'download ping type hreflang referrerPolicy shape coords charset rev',
        area: 'download ping referrerPolicy coords shape noHref',
        link: 'type hreflang integrity as imageSrcset imageSizes crossOrigin fetchPriority ' +
            'referrerPolicy charset rev',
        script: 'crossOrigin fetchPriority referrerPolicy integrity charset',
        iframe: 'width height allow allowFullscreen referrerPolicy loading scrolling frameBorder',
        video: 'width height crossOrigin playsInline disablePictureInPicture',
        audio: 'crossOrigin',
        track: 'kind src srclang label default',
        style: 'type',
        meta: 'httpEquiv=http-equiv media scheme',
        details: 'name',
        dialog: 'closedBy',
        ol: 'start reversed type',
        ul: 'type',
        li: 'value type',
        data: 'value',
        time: 'dateTime',
        ins: 'cite dateTime',
        q: 'cite',
        embed: 'src type width height',
        object: 'data type width height',
    };
    for (const tag of Object.keys(fields)) {
        for (const field of fields[tag].split(/\s+/)) {
            const [key, attr = key.toLowerCase()] = field.split('=');
            const el = document.createElement(tag);
            const rows = result[tag + '.' + key] = [];
            for (const v of [null, '', 'XXX', 'TRUE', 'auto', ' -2x', ' +12px',
                '2147483648', 'PoSt', 'OFF', 'false', 'ON']) {
                if (v !== null) el.setAttribute(attr, v);
                // Chrome loads a file URL, --run-html loads about:blank.
                // Empty form actions must resolve to the running document.
                if ((key === 'action' || key === 'formAction') && !v) {
                    rows.push(el[key] === document.URL ? '<document>' : el[key]);
                } else {
                    rows.push(el[key]);
                }
            }
            for (const v of [null, undefined, -1, 0, 2147483648, true,
                'true', 'INHERIT', 'FALSE', 'AUTO', 'XxX']) {
                el.removeAttribute(attr);
                try {
                    el[key] = v;
                    rows.push([el[key], el.getAttribute(attr)]);
                } catch (error) {
                    rows.push(error.name);
                }
            }
        }
    }

    const attrs = 'accept accept-charset accesskey align alink alt aria-label autocomplete autofocus ' +
        'axis bgcolor charset checked class clear codetype color compact contenteditable crossorigin data-x ' +
        'declare defer disabled dir draggable enctype face formmethod frame hidden hreflang http-equiv id ' +
        'inputmode lang language link loading media method multiple name nohref noresize noshade nowrap ' +
        'readonly referrerpolicy rel required rev role rules scope scrolling selected shape spellcheck ' +
        'target text translate type valign valuetype value vlink wrap';
    for (const attr of attrs.split(' ')) {
        const el = document.createElement('div');
        el.setAttribute(attr, 'AbCd');
        const rows = result['selector.' + attr] = [];
        for (const test of ['=abcd', '^=ab', '$=cd', '*=BC', '~=abcd', '=abcd i']) {
            rows.push(el.matches('[' + attr + test + ']'));
        }
    }

    const types = ['date', 'time', 'month', 'week', 'datetime-local', 'number', 'range', 'text'];
    const input = document.createElement('input');
    for (const kind of [...types, 'email', 'url', 'color']) {
        input.type = kind;
        const rows = result['value.' + kind] = [];
        for (const text of ['', ' +5', '-2.5', '42', '1e3', '1.', '-0', '2024-02-29',
            '2023-02-29', '2024-W02', '2020-W53', '2023-02', '00:02:03.5',
            '2024-02-29 12:00:00', '  a@b.com  ', 'foo\nbar', '#ABCDEF']) {
            input.value = text;
            rows.push([input.value, input.valueAsNumber, input.validity.badInput]);
        }
        for (const n of [0, -1, 1, 3, 12.5, 1000, 60001, 86400000, -259200000, NaN, Infinity]) {
            try {
                input.valueAsNumber = n;
                rows.push([input.value, input.valueAsNumber]);
            } catch (error) {
                rows.push(error.name);
            }
        }
    }

    function steps(el, rows, values) {
        for (const value of values) {
            for (const n of [1, -1, 0, 2]) {
                el.value = value;
                try {
                    el.stepUp(n);
                    rows.push(el.value);
                } catch (error) {
                    rows.push(error.name);
                }
            }
        }
    }
    for (const kind of types) {
        const el = document.createElement('input');
        el.type = kind;
        const rows = result['dateAndSteps.' + kind] = [];
        for (const v of [0, 123456789, -1, Date.UTC(2024, 1, 29), NaN, null, undefined, 's']) {
            try {
                el.valueAsDate = typeof v === 'number' ? new Date(v) : v;
                rows.push([el.value, el.valueAsDate?.getTime()]);
            } catch (error) {
                rows.push(error.name);
            }
        }
        steps(el, rows, ['', '3', '0.1', '2024-02-29', '2024-W02', '2024-12', '23:59', '2023-01-01T00:00']);
    }
    for (const [min, max, step] of [['2', '8', '2'], ['-6', '4', '3'], ['', '', '0.1'], ['', '5', 'any']]) {
        const el = document.createElement('input');
        el.type = 'number';
        el.min = min;
        el.max = max;
        el.step = step;
        steps(el, result['bounds.' + step] = [], ['', '-10', '1', '3', '8', '12', '0.3']);
    }
    return result;
}

compare(cases);
