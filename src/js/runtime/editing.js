// Legacy editing commands operate on the same live ranges as Selection.
// Keep document settings local to the realm and never access the OS clipboard.
(() => {
    'use strict';
    const inline = {
        bold: ['b', 'font-weight', 'bold'],
        italic: ['i', 'font-style', 'italic'],
        underline: ['u', 'text-decoration-line', 'underline'],
        strikethrough: ['strike', 'text-decoration-line', 'line-through'],
        superscript: ['sup', 'vertical-align', 'super'],
        subscript: ['sub', 'vertical-align', 'sub'],
    };
    const font = {
        forecolor: ['color', 'color'],
        fontname: ['face', 'font-family'],
        fontsize: ['size', 'font-size'],
    };
    const align = { justifyleft: 'left', justifyright: 'right', justifycenter: 'center', justifyfull: 'justify' };
    const lists = { insertorderedlist: 'ol', insertunorderedlist: 'ul' };
    const settings = new Set(['stylewithcss', 'usecss', 'defaultparagraphseparator']);
    const plain = new Set([
        'inserthtml',
        'inserttext',
        'delete',
        'forwarddelete',
        'insertlinebreak',
        'insertparagraph',
        'selectall',
    ]);
    const commands = new Set([
        ...Object.keys(inline),
        ...Object.keys(font),
        ...Object.keys(align),
        ...Object.keys(lists),
        ...settings,
        ...plain,
        'backcolor',
        'hilitecolor',
        'createlink',
        'unlink',
        'removeformat',
        'insertimage',
        'inserthorizontalrule',
        'formatblock',
        'indent',
        'outdent',
    ]);
    const inputTypes = {
        inserttext: 'insertText',
        delete: 'deleteContentBackward',
        forwarddelete: 'deleteContentForward',
        insertparagraph: 'insertParagraph',
        insertlinebreak: 'insertLineBreak',
        insertorderedlist: 'insertOrderedList',
        insertunorderedlist: 'insertUnorderedList',
        bold: 'formatBold',
        italic: 'formatItalic',
        underline: 'formatUnderline',
        strikethrough: 'formatStrikeThrough',
        subscript: 'formatSubscript',
        superscript: 'formatSuperscript',
        removeformat: 'formatRemove',
        createlink: 'insertLink',
        indent: 'formatIndent',
        outdent: 'formatOutdent',
        inserthorizontalrule: 'insertHorizontalRule',
    };
    const blocks = new Set(
        'address blockquote div h1 h2 h3 h4 h5 h6 p pre article aside footer header main nav section li'.split(
            ' ',
        ),
    );
    const sizes = ['', 'x-small', 'small', 'medium', 'large', 'x-large', 'xx-large', 'xxx-large'];
    let css = false,
        separator = 'div',
        running = false,
        typing = null;
    const element = n => n && (n.nodeType === 1 ? n : n.parentElement);
    const ancestor = (node, stop, accept) => {
        for (let el = element(node); el && el !== stop; el = el.parentElement) {
            if (accept(el)) return el;
        }
        return null;
    };
    function hostOf(node) {
        let el = element(node);
        if (!el || !el.isContentEditable || el.closest('[inert]')) return null;
        while (el.parentElement && el.parentElement.isContentEditable && el !== document.body)
            el = el.parentElement;
        return el;
    }
    function context() {
        const sel = document.getSelection(),
            active = document.activeElement;
        if (
            active &&
            (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) &&
            active.selectionStart !== null
        ) {
            return { control: active, host: active, plain: true, sel };
        }
        let range = sel.rangeCount ? sel.getRangeAt(0) : null;
        let host = range && hostOf(range.startContainer);
        if (range && host !== hostOf(range.endContainer)) return null;
        if (!host) {
            if (range && (!range.collapsed || (active && active.contains(range.startContainer)))) return null;
            host = hostOf(active) || (document.designMode === 'on' && document.body);
            if (!host) return null;
            range = document.createRange();
            range.setStart(host, 0);
            range.collapse(true);
        }
        return { host, range, sel, plain: host.contentEditable === 'plaintext-only' };
    }
    function enabled(c, ctx) {
        if (settings.has(c) || c === 'selectall') return true;
        if (!ctx || (ctx.plain && !plain.has(c))) return false;
        return !ctx.control || (!ctx.control.readOnly && !ctx.control.disabled);
    }
    function pending(ctx) {
        return (
            typing &&
            typing.host === ctx.host &&
            ctx.range.collapsed &&
            typing.node === ctx.range.startContainer &&
            typing.offset === ctx.range.startOffset
        );
    }
    function remember(ctx, values) {
        const range = ctx.sel.getRangeAt(0);
        typing = { host: ctx.host, node: range.startContainer, offset: range.startOffset, values };
    }
    function tagMatches(c, tag) {
        return (
            tag === inline[c][0] ||
            (c === 'bold' && tag === 'strong') ||
            (c === 'italic' && tag === 'em') ||
            (c === 'strikethrough' && tag === 's')
        );
    }
    function formatAt(c, node, ctx) {
        if (lists[c]) return !!ancestor(node, ctx.host, el => el.localName === lists[c]);
        const [, prop, value] = inline[c];
        for (let el = element(node); el; el = el.parentElement) {
            const style = el.style && el.style.getPropertyValue(prop);
            if (style) return style.includes(value) || (c === 'bold' && Number(style) >= 600);
            if (tagMatches(c, el.localName)) return true;
            if (el === ctx.host) break;
        }
        const style = getComputedStyle(element(node)).getPropertyValue(prop);
        return style.includes(value) || (c === 'bold' && Number(style) >= 600);
    }
    // Freeze text boundaries before splitting or reparenting anything.
    function runs(ctx) {
        const r = ctx.range,
            result = [];
        if (r.collapsed) return result;
        const root = r.commonAncestorContainer;
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        for (let n = root.nodeType === 3 ? root : walker.nextNode(); n; n = walker.nextNode()) {
            if (hostOf(n) !== ctx.host || !r.intersectsNode(n)) continue;
            const start = n === r.startContainer ? r.startOffset : 0;
            const end = n === r.endContainer ? r.endOffset : n.length;
            if (start < end) result.push({ n, start, end });
        }
        return result;
    }
    function state(c, ctx, mixed) {
        if (c === 'stylewithcss') return !mixed && css;
        if (!ctx || ctx.plain) return false;
        if (align[c]) return !mixed && commandValue(c, ctx) === align[c];
        if (!inline[c] && !lists[c]) return false;
        if (pending(ctx) && typing.values.has(c)) return !mixed && !!typing.values.get(c);
        const parts = runs(ctx);
        if (!parts.length) return !mixed && formatAt(c, ctx.range.startContainer, ctx);
        const initial = formatAt(c, parts[0].n, ctx);
        const different = parts.some(part => formatAt(c, part.n, ctx) !== initial);
        return mixed ? different : initial && !different;
    }
    function commandValue(c, ctx) {
        if (c === 'defaultparagraphseparator') return separator;
        if (inline[c] || lists[c]) return String(state(c, ctx, false));
        if (!ctx || ctx.plain) return '';
        const n = ctx.range.startContainer,
            el = element(n);
        if (c === 'formatblock') {
            const block = ancestor(n, ctx.host, e => blocks.has(e.localName));
            return block ? block.localName : '';
        }
        if (align[c]) {
            const v = getComputedStyle(el).textAlign;
            return v === 'start' || !v ? 'left' : v;
        }
        if (font[c] || c === 'backcolor') {
            if (pending(ctx) && typing.values.has(c)) return typing.values.get(c);
            if (c === 'fontsize') {
                const f = ancestor(n, ctx.host, e => e.localName === 'font' && e.hasAttribute('size'));
                if (f) return f.getAttribute('size');
                const px = parseFloat(getComputedStyle(el).fontSize);
                return String(1 + [10, 13, 17, 21, 27, 40].filter(v => px > v).length);
            }
            if (c === 'fontname') {
                const f = ancestor(n, ctx.host, e => e.localName === 'font' && e.hasAttribute('face'));
                if (f) return f.getAttribute('face');
            }
            return getComputedStyle(el).getPropertyValue(c === 'backcolor' ? 'background-color' : font[c][1]);
        }
        return '';
    }
    function decorate(c, value) {
        let tag = 'span',
            attr,
            prop,
            text = value;
        if (inline[c]) {
            if (!css) tag = inline[c][0];
            else {
                prop = inline[c][1];
                text = inline[c][2];
            }
        } else if (c === 'createlink') {
            tag = 'a';
            attr = 'href';
        } else if (font[c]) {
            if (css) {
                prop = font[c][1];
                if (c === 'fontsize') text = sizes[Number(value)];
            } else {
                tag = 'font';
                attr = font[c][0];
                if (c === 'forecolor') {
                    // Canvas uses the CSS parser and returns opaque sRGB as #rrggbb.
                    const canvas = document.createElement('canvas');
                    canvas.width = canvas.height = 1;
                    const paint = canvas.getContext('2d');
                    if (paint) {
                        paint.fillStyle = value;
                        text = paint.fillStyle;
                    }
                }
            }
        } else prop = 'background-color';
        const el = document.createElement(tag);
        if (attr) el.setAttribute(attr, text);
        if (prop) el.style.setProperty(prop, text);
        return el;
    }
    function unwrap(el) {
        const parent = el.parentNode;
        while (el.firstChild) parent.insertBefore(el.firstChild, el);
        parent.removeChild(el);
    }
    // Isolate the selected branch, retaining formatting on either side.
    function isolate(node, wrapper) {
        for (let child = node; child && child.parentNode; child = child.parentNode) {
            const parent = child.parentNode;
            if (child.previousSibling) {
                const left = parent.cloneNode(false);
                left.removeAttribute('id');
                parent.parentNode.insertBefore(left, parent);
                while (child.previousSibling) left.appendChild(parent.firstChild);
            }
            if (child.nextSibling) {
                const right = parent.cloneNode(false);
                right.removeAttribute('id');
                parent.parentNode.insertBefore(right, parent.nextSibling);
                while (child.nextSibling) right.appendChild(child.nextSibling);
            }
            if (parent === wrapper) break;
        }
    }
    function clear(c, node, host) {
        const remove = [];
        for (let e = node.parentElement; e && e !== host && !blocks.has(e.localName); e = e.parentElement) {
            const tag = e.localName;
            if (
                (c === 'removeformat' &&
                    /^(b|strong|em|i|font|s|strike|u|sub|sup|small|big|tt|span)$/.test(tag)) ||
                ((c === 'unlink' || c === 'createlink') && tag === 'a') ||
                (inline[c] && (tagMatches(c, tag) || e.style.getPropertyValue(inline[c][1])))
            )
                remove.push(e);
        }
        for (const el of remove) {
            isolate(node, el);
            // A link or other semantic element can carry formatting too. Keep
            // the element and unrelated declarations when toggling one style.
            if (inline[c] && !tagMatches(c, el.localName)) {
                const [, prop, value] = inline[c];
                if (prop === 'text-decoration-line') {
                    const rest = el.style
                        .getPropertyValue(prop)
                        .split(/\s+/)
                        .filter(v => v !== value)
                        .join(' ');
                    if (rest) {
                        el.style.setProperty(prop, rest);
                        continue;
                    }
                }
                el.style.removeProperty(prop);
                if (!el.style.cssText) el.removeAttribute('style');
                if (el.localName !== 'span' || el.attributes.length) continue;
            }
            unwrap(el);
        }
    }
    function format(c, value, ctx) {
        const { sel, host, range } = ctx;
        const off = c === 'removeformat' || c === 'unlink' || (inline[c] && state(c, ctx, false));
        if (range.collapsed) {
            if (c === 'unlink') {
                const link = ancestor(range.startContainer, host, e => e.localName === 'a');
                if (link) unwrap(link);
                return true;
            }
            if (!sel.rangeCount) sel.addRange(range);
            const values = pending(ctx) ? typing.values : new Map();
            if (c === 'removeformat') values.clear();
            else values.set(c, off ? false : value || true);
            remember(ctx, values);
            return true;
        }
        const parts = runs(ctx);
        if (!parts.length && c === 'createlink' && !range.collapsed) {
            range.surroundContents(decorate(c, value));
            return true;
        }
        const backwards = sel.direction === 'backward';
        let lastWrapper = null;
        for (const part of parts) {
            let n = part.n;
            if (part.end < n.length) n.splitText(part.end);
            if (part.start) n = n.splitText(part.start);
            part.n = n;
            if (off || c === 'createlink') clear(c, n, host);
            if (!off && (!inline[c] || !formatAt(c, n, ctx))) {
                const el = decorate(c, value);
                n.parentNode.insertBefore(el, n);
                el.appendChild(n);
            }
            // Adjacent runs with the same simple formatting can share a wrapper.
            const wrapper = n.parentElement;
            if (inline[c] && !off && wrapper.localName === inline[c][0] && !wrapper.attributes.length) {
                if (lastWrapper && wrapper.previousSibling === lastWrapper) {
                    while (wrapper.firstChild) lastWrapper.appendChild(wrapper.firstChild);
                    wrapper.remove();
                } else lastWrapper = wrapper;
            } else lastWrapper = null;
        }
        if (parts.length) {
            const first = parts[0].n,
                last = parts[parts.length - 1].n;
            if (backwards) sel.setBaseAndExtent(last, last.length, first, 0);
            else sel.setBaseAndExtent(first, 0, last, last.length);
        }
        return true;
    }
    function blockCommand(c, value, ctx) {
        const { sel, host, range } = ctx;
        const start = range.startContainer,
            so = range.startOffset;
        const end = range.endContainer,
            eo = range.endOffset;
        const backwards = sel.direction === 'backward';
        const block = ancestor(start, host, e => blocks.has(e.localName));
        let tag = 'div';
        if (c === 'formatblock') {
            tag = value.toLowerCase().replace(/^<(.+)>$/, '$1');
            if (!blocks.has(tag) || tag === 'li') return false;
        }
        if (c === 'outdent') {
            const quote = ancestor(start, host, e => e.localName === 'blockquote');
            if (!quote) return true;
            unwrap(quote);
        } else if (lists[c] && block && block.localName === 'li' && block.parentElement !== host) {
            const list = block.parentElement;
            if (list.localName === lists[c]) {
                isolate(block, list);
                unwrap(list);
                unwrap(block);
            } else {
                const replacement = document.createElement(lists[c]);
                list.parentNode.insertBefore(replacement, list);
                while (list.firstChild) replacement.appendChild(list.firstChild);
                list.remove();
            }
        } else if (align[c] && block) {
            block.style.textAlign = align[c];
        } else {
            if (align[c] && state(c, ctx, false)) return true;
            if (c === 'indent') tag = 'blockquote';
            const wrapper = document.createElement(lists[c] || tag);
            if (align[c]) wrapper.style.textAlign = align[c];
            if (c === 'indent') wrapper.setAttribute('style', 'margin: 0 0 0 40px; border: none; padding: 0px;');
            const inner = lists[c] ? wrapper.appendChild(document.createElement('li')) : wrapper;
            if (block && c === 'formatblock') {
                block.parentNode.insertBefore(wrapper, block);
                while (block.firstChild) inner.appendChild(block.firstChild);
                block.remove();
            } else if (block) {
                block.parentNode.insertBefore(wrapper, block);
                inner.appendChild(block);
            } else {
                let child = start === host ? host.childNodes[so] : start;
                while (child && child.parentNode !== host) child = child.parentNode;
                while (child && child.previousSibling && !blocks.has(child.previousSibling.localName))
                    child = child.previousSibling;
                host.insertBefore(wrapper, child || null);
                while (child && !blocks.has(child.localName)) {
                    const next = child.nextSibling;
                    inner.appendChild(child);
                    child = next;
                }
                if (!inner.firstChild) inner.appendChild(document.createElement('br'));
            }
        }
        if (
            start.isConnected &&
            end.isConnected &&
            so <= (start.nodeType === 3 ? start.length : start.childNodes.length) &&
            eo <= (end.nodeType === 3 ? end.length : end.childNodes.length)
        ) {
            if (backwards) sel.setBaseAndExtent(end, eo, start, so);
            else sel.setBaseAndExtent(start, so, end, eo);
        }
        return true;
    }
    function deletion(text, start, end, backward) {
        if (start === end) {
            if (backward && start) {
                --start;
                if (start && text.codePointAt(start - 1) > 65535) --start;
            } else if (!backward && end < text.length) {
                end += text.codePointAt(end) > 65535 ? 2 : 1;
            }
        }
        return [start, end];
    }
    function controlCommand(c, value, el) {
        if (c === 'selectall') {
            el.select();
            return true;
        }
        let start = el.selectionStart,
            end = el.selectionEnd;
        if (c === 'delete' || c === 'forwarddelete') {
            [start, end] = deletion(el.value, start, end, c === 'delete');
            value = '';
        } else if (c !== 'inserttext') {
            if (!(el instanceof HTMLTextAreaElement)) return false;
            value = '\n';
        }
        if (el instanceof HTMLInputElement) value = value.replace(/[\r\n]/g, '');
        if (el.maxLength >= 0) value = value.slice(0, Math.max(0, el.maxLength - el.value.length + end - start));
        el.setRangeText(value, start, end, 'end');
        return true;
    }
    function replace(c, value, ctx) {
        const { range: r, host, sel } = ctx;
        const marks = pending(ctx) ? typing.values : null;
        const deleting = c === 'delete' || c === 'forwarddelete';
        if (deleting && r.collapsed) {
            const backward = c === 'delete';
            let n = r.startContainer,
                offset = r.startOffset;
            if (n.nodeType !== 3 || (backward ? offset === 0 : offset === n.length)) {
                let next = n.nodeType === 3 ? null : n.childNodes[offset - (backward ? 1 : 0)];
                while (!next && n !== host) {
                    next = backward ? n.previousSibling : n.nextSibling;
                    n = n.parentNode;
                }
                if (!next || hostOf(next) !== host) {
                    ctx.unchanged = true;
                    return true;
                }
                while (next.firstChild) next = backward ? next.lastChild : next.firstChild;
                if (hostOf(next) !== host) {
                    ctx.unchanged = true;
                    return true;
                }
                if (next.nodeType !== 3) {
                    next.remove();
                    return true;
                }
                n = next;
                offset = backward ? n.length : 0;
            }
            const [a, b] = deletion(n.data, offset, offset, backward);
            r.setStart(n, a);
            r.setEnd(n, b);
        }
        if (!r.collapsed) r.deleteContents();
        if (deleting) {
            if (!host.textContent && !host.querySelector('img,hr,br'))
                host.appendChild(document.createElement('br'));
            sel.collapse(r.startContainer, r.startOffset);
            return true;
        }
        if (c === 'insertparagraph') {
            if (
                r.startOffset === 0 &&
                (r.startContainer === host ||
                    (r.startContainer === host.firstChild && r.startContainer.nodeType === 3))
            ) {
                const empty = document.createElement(separator);
                empty.appendChild(document.createElement('br'));
                host.insertBefore(empty, host.firstChild);
                if (!empty.nextSibling) host.appendChild(document.createElement('br'));
                sel.collapse(host, 1);
                return true;
            }
            const block = ancestor(r.startContainer, host, e => blocks.has(e.localName)) || host;
            const after = r.cloneRange();
            after.setEnd(block, block.childNodes.length);
            const box = document.createElement(block === host ? separator : block.localName);
            box.appendChild(after.extractContents());
            if (!box.hasChildNodes() || (!box.textContent && !box.querySelector('img,br')))
                box.appendChild(document.createElement('br'));
            if (!block.textContent && !block.querySelector('img,br'))
                block.appendChild(document.createElement('br'));
            if (block === host) host.appendChild(box);
            else block.parentNode.insertBefore(box, block.nextSibling);
            sel.collapse(box, 0);
            return true;
        }
        if (ctx.plain && c === 'insertlinebreak') return replace('inserttext', '\n', ctx);
        const finalBreak =
            c === 'insertlinebreak' &&
            (r.startContainer === host
                ? r.startOffset === host.childNodes.length
                : r.startContainer === host.lastChild && r.startOffset === host.lastChild.length);
        let node, text;
        if (c === 'inserttext') {
            if (!marks && r.startContainer.nodeType === 3 && !value.includes('\n')) {
                const n = r.startContainer,
                    at = r.startOffset;
                n.insertData(at, value);
                sel.collapse(n, at + value.length);
                return true;
            }
            node = text = document.createTextNode(value);
            if (marks)
                for (const [command, v] of marks) {
                    if (!v) continue;
                    const outer = decorate(command, v);
                    outer.appendChild(node);
                    node = outer;
                }
        } else if (c === 'inserthtml') {
            node = r.createContextualFragment(value);
        } else if (c === 'insertimage') {
            node = document.createElement('img');
            node.setAttribute('src', value);
        } else {
            node = document.createElement(c === 'inserthorizontalrule' ? 'hr' : 'br');
        }
        if (host.childNodes.length === 1 && host.firstChild.localName === 'br') host.firstChild.remove();
        const last = node.nodeType === 11 ? node.lastChild : node;
        if (last) r.insertNode(node);
        if (finalBreak) host.appendChild(document.createElement('br'));
        if (text) {
            if (marks) for (const [command, v] of marks) if (!v) clear(command, text, host);
            sel.collapse(text, text.length);
            if (marks) remember(ctx, marks);
        } else {
            if (last && last.parentNode) r.setStartAfter(last);
            sel.collapse(r.startContainer, r.startOffset);
        }
        return true;
    }
    function execute(c, value, ctx) {
        if (settings.has(c)) {
            if (c === 'defaultparagraphseparator') {
                const tag = value.toLowerCase();
                if (tag === 'p' || tag === 'div') separator = tag;
            } else css = (value.toLowerCase() !== 'false') === (c === 'stylewithcss');
            return true;
        }
        if (c === 'selectall' && !(ctx && ctx.control)) {
            const host = ctx ? ctx.host : document.body;
            if (!host) return false;
            document.getSelection().selectAllChildren(host);
            return true;
        }
        if ((c === 'createlink' || c === 'insertimage') && !value) return false;
        if (c === 'fontsize') {
            const match = value.trim().match(/^([+-]?)(\d+)/);
            if (!match) return false;
            value = String(Math.max(1, Math.min(7, Number(match[0]) + (match[1] ? 3 : 0))));
        }
        if (c === 'forecolor' || c === 'backcolor' || c === 'hilitecolor') {
            if (!CSS.supports('color', value)) return false;
        }
        if (ctx.control) {
            const el = ctx.control;
            if (
                el.selectionStart === el.selectionEnd &&
                ((c === 'delete' && el.selectionStart === 0) ||
                    (c === 'forwarddelete' && el.selectionEnd === el.value.length))
            ) {
                ctx.unchanged = true;
                return true;
            }
            return controlCommand(c, value, el);
        }
        if (!ctx.range.collapsed && !inline[c] && !font[c]) {
            for (const island of ctx.host.querySelectorAll('[contenteditable=false], [inert]')) {
                if (ctx.range.intersectsNode(island)) return false;
            }
        }
        if (ctx.range.collapsed && !ctx.sel.rangeCount) ctx.sel.addRange(ctx.range);
        if (
            inline[c] ||
            font[c] ||
            ['createlink', 'unlink', 'removeformat', 'backcolor', 'hilitecolor'].includes(c)
        )
            return format(c, value, ctx);
        if (lists[c] || align[c] || ['formatblock', 'indent', 'outdent'].includes(c))
            return blockCommand(c, value, ctx);
        return replace(c, value, ctx);
    }
    function check(receiver, args) {
        if (!(receiver instanceof Document) || !args.length) throw new TypeError('Document and command required');
        if (receiver.contentType !== 'text/html' && receiver.contentType !== 'application/xhtml+xml')
            throw new DOMException('HTML document required', 'InvalidStateError');
        return String(args[0]).toLowerCase();
    }
    const api = {
        queryCommandSupported(command) {
            return commands.has(check(this, arguments));
        },
        queryCommandEnabled(command) {
            const c = check(this, arguments);
            return this === document && commands.has(c) && enabled(c, context());
        },
        queryCommandState(command) {
            const c = check(this, arguments);
            return this === document && commands.has(c) && state(c, context(), false);
        },
        queryCommandIndeterm(command) {
            const c = check(this, arguments);
            return this === document && commands.has(c) && state(c, context(), true);
        },
        queryCommandValue(command) {
            const c = check(this, arguments);
            return this === document && commands.has(c) ? commandValue(c, context()) : '';
        },
        execCommand(command, showUI = false, value = '') {
            const c = check(this, arguments);
            if (this !== document || !commands.has(c) || running) return false;
            running = true;
            try {
                value = value == null ? '' : String(value);
                const ctx = context();
                if (!enabled(c, ctx)) return false;
                let eventCommand = c;
                if (ctx && ctx.plain && c === 'inserthtml') {
                    const template = document.createElement('template');
                    template.innerHTML = value;
                    value = template.content.textContent;
                    if (ctx.control instanceof HTMLInputElement) eventCommand = 'inserttext';
                }
                if (
                    ctx &&
                    ctx.control instanceof HTMLInputElement &&
                    (c === 'insertparagraph' || c === 'insertlinebreak')
                )
                    return true;
                if (ctx && !ctx.plain && c === 'inserttext' && value.includes('\n')) {
                    const lines = value.split('\n');
                    for (let i = 0; i < lines.length; ++i) {
                        for (const part of [i ? null : '', lines[i]]) {
                            if (part === '') continue;
                            const next = context();
                            if (!next || next.host !== ctx.host) return false;
                            if (!execute(part === null ? 'insertparagraph' : 'inserttext', part || '', next))
                                return false;
                            ctx.host.dispatchEvent(
                                new InputEvent('input', {
                                    bubbles: true,
                                    composed: true,
                                    inputType: 'insertText',
                                    data: part,
                                }),
                            );
                        }
                    }
                    return true;
                }
                const changed =
                    ctx &&
                    !settings.has(c) &&
                    c !== 'selectall' &&
                    (ctx.control || !ctx.range.collapsed || (!inline[c] && !font[c]));
                const ok = execute(ctx && ctx.plain && c === 'inserthtml' ? 'inserttext' : c, value, ctx);
                if (ok && changed && !ctx.unchanged) {
                    ctx.host.dispatchEvent(
                        new InputEvent('input', {
                            bubbles: true,
                            composed: true,
                            inputType: inputTypes[eventCommand] || '',
                            data: eventCommand === 'inserttext' || c === 'createlink' ? value : null,
                        }),
                    );
                }
                return ok;
            } finally {
                running = false;
            }
        },
    };
    for (const name of Object.keys(api))
        Object.defineProperty(Document.prototype, name, {
            value: api[name],
            writable: true,
            enumerable: true,
            configurable: true,
        });
    function setRangeText(replacement, start = undefined, end = undefined, mode = undefined) {
        if (
            !(this instanceof HTMLInputElement || this instanceof HTMLTextAreaElement) ||
            !arguments.length ||
            arguments.length === 2
        )
            throw new TypeError('Invalid arguments');
        replacement = '' + replacement;
        const a = this.selectionStart,
            b = this.selectionEnd;
        if (a === null) throw new DOMException('Control has no selection', 'InvalidStateError');
        if (arguments.length === 1) {
            start = a;
            end = b;
        } else {
            start = start >>> 0;
            end = end >>> 0;
        }
        mode = mode === undefined ? 'preserve' : '' + mode;
        if (!['preserve', 'select', 'start', 'end'].includes(mode)) throw new TypeError('Invalid selection mode');
        if (start > end) throw new DOMException('Start exceeds end', 'IndexSizeError');
        const old = this.value;
        start = Math.min(start, old.length);
        end = Math.min(end, old.length);
        this.value = old.slice(0, start) + replacement + old.slice(end);
        const next = start + replacement.length,
            diff = next - end;
        if (mode === 'preserve') {
            this.setSelectionRange(
                a > end ? a + diff : a > start ? start : a,
                b > end ? b + diff : b > start ? next : b,
            );
        } else this.setSelectionRange(mode === 'end' ? next : start, mode === 'start' ? start : next);
    }
    for (const p of [HTMLInputElement.prototype, HTMLTextAreaElement.prototype]) {
        Object.defineProperty(p, 'setRangeText', {
            value: setRangeText,
            writable: true,
            enumerable: true,
            configurable: true,
        });
    }
})();
