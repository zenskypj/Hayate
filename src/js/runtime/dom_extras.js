((cursor) => {
    'use strict';
    // DOM traversal/ranges share native live positions with tree mutations.
    // This helper is passed by the embedder and is never installed globally.
    const define = (target, name, value) => Object.defineProperty(target, name, {
        configurable: true, enumerable: false, writable: true, value,
    });
    const global = (name, value) => define(globalThis, name, value);
    const exception = (name, message) => { throw new DOMException(message, name); };
    const required = (count, args) => { if (args.length < count) throw new TypeError('Not enough arguments'); };
    define(NamedNodeMap.prototype, 'item', function(index) {
        required(1, arguments);
        return this[index >>> 0] || null;
    });
    define(NamedNodeMap.prototype, 'getNamedItem', function(name) {
        required(1, arguments);
        name = String(name);
        for (let i = 0; i < this.length; i++) {
            const a = this[i];
            if (a.name === name || (a.ownerElement instanceof HTMLElement &&
                a.name === name.replace(/[A-Z]/g, c => c.toLowerCase()))) return a;
        }
        return null;
    });
    define(NamedNodeMap.prototype, 'getNamedItemNS', function(ns, name) {
        required(2, arguments);
        ns = ns == null || ns === '' ? null : String(ns);
        name = String(name);
        for (let i = 0; i < this.length; i++) {
            const a = this[i];
            if (a.localName === name && a.namespaceURI === ns) return a;
        }
        return null;
    });
    const node = value => cursor(7, value);
    const doc = value => cursor(8, value);
    const indexOf = value => cursor(9, value);
    const rootOf = value => cursor(10, value);
    const contains = (ancestor, value) => !!ancestor && !!value && cursor(11, ancestor, value);
    const character = value => value.nodeType === 3 || value.nodeType === 4 || value.nodeType === 7 || value.nodeType === 8;
    const lengthOf = value => character(value) ? value.length : cursor(12, value);
    const owner = value => value.nodeType === 9 ? value : value.ownerDocument;
    const boundary = (value, offset) => {
        node(value);
        offset = offset >>> 0;
        if (value.nodeType === 10) exception('InvalidNodeTypeError', 'A doctype cannot be a boundary');
        if (offset > lengthOf(value)) exception('IndexSizeError', 'Offset exceeds node length');
        return [value, offset];
    };
    const compare = (a, ao, b, bo) => {
        if (a === b) return ao === bo ? 0 : ao < bo ? -1 : 1;
        if (rootOf(a) !== rootOf(b)) return null;
        if (contains(a, b)) {
            while (b.parentNode !== a) b = b.parentNode;
            return indexOf(b) < ao ? 1 : -1;
        }
        if (contains(b, a)) return -compare(b, bo, a, ao);
        const ancestors = [];
        let current = a;
        while (current) { ancestors.push(current); current = current.parentNode; }
        current = b;
        while (ancestors.indexOf(current.parentNode) < 0) current = current.parentNode;
        while (a.parentNode !== current.parentNode) a = a.parentNode;
        return indexOf(a) < indexOf(current) ? -1 : 1;
    };
    const afterSubtree = (value, root) => {
        while (value && value !== root) {
            if (value.nextSibling) return value.nextSibling;
            value = value.parentNode;
        }
        return null;
    };
    const following = (value, root) => value.firstChild || afterSubtree(value, root);
    const key = {};
    const NodeFilter = {
        FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3,
        SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4,
        SHOW_CDATA_SECTION: 8, SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32,
        SHOW_PROCESSING_INSTRUCTION: 64, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256,
        SHOW_DOCUMENT_TYPE: 512, SHOW_DOCUMENT_FRAGMENT: 1024, SHOW_NOTATION: 2048,
    };
    const filterOptions = (whatToShow, filter) => {
        const mask = whatToShow === undefined ? 0xffffffff : whatToShow >>> 0;
        if (filter !== undefined && filter !== null && typeof filter !== 'function' && typeof filter !== 'object') {
            throw new TypeError('NodeFilter must be an object');
        }
        return [mask, filter == null ? null : filter];
    };
    class TraversalFilter {
        #active = false;
        #mask;
        #filter;
        constructor(mask, filter) { this.#mask = mask; this.#filter = filter; }
        check() { if (this.#active) exception('InvalidStateError', 'A filter cannot recursively traverse'); }
        accept(value) {
            this.check();
            if ((this.#mask & (1 << (value.nodeType - 1))) === 0) return 3;
            if (this.#filter === null) return 1;
            this.#active = true;
            try {
                const filter = this.#filter;
                // A callback function receives undefined as thisArg. A
                // callback interface invokes the method on its owner.
                const result = typeof filter === 'function' ? filter(value) : filter.acceptNode(value);
                return result & 0xffff;
            } finally { this.#active = false; }
        }
    }
    class TreeWalker {
        #root;
        #mask;
        #filter;
        #test;
        #current;
        constructor(token, root, mask, filter) {
            if (token !== key) throw new TypeError('Illegal constructor');
            this.#root = this.#current = root;
            this.#mask = mask; this.#filter = filter;
            this.#test = new TraversalFilter(mask, filter);
        }
        get root() { return this.#root; }
        get whatToShow() { return this.#mask; }
        get filter() { return this.#filter; }
        get currentNode() { return this.#current; }
        set currentNode(value) { this.#current = node(value); }
        parentNode() {
            let value = this.#current;
            while (value && value !== this.#root) {
                value = value.parentNode;
                if (value && this.#test.accept(value) === 1) return this.#current = value;
            }
            return null;
        }
        #child(reverse) {
            let value = reverse ? this.#current.lastChild : this.#current.firstChild;
            while (value) {
                const result = this.#test.accept(value);
                if (result === 1) return this.#current = value;
                const child = reverse ? value.lastChild : value.firstChild;
                if (result === 3 && child) { value = child; continue; }
                while (value) {
                    const sibling = reverse ? value.previousSibling : value.nextSibling;
                    if (sibling) { value = sibling; break; }
                    const parent = value.parentNode;
                    if (!parent || parent === this.#root || parent === this.#current) return null;
                    value = parent;
                }
            }
            return null;
        }
        firstChild() { return this.#child(false); }
        lastChild() { return this.#child(true); }
        #sibling(reverse) {
            let value = this.#current;
            if (value === this.#root) return null;
            for (;;) {
                let sibling = reverse ? value.previousSibling : value.nextSibling;
                while (sibling) {
                    value = sibling;
                    const result = this.#test.accept(value);
                    if (result === 1) return this.#current = value;
                    sibling = reverse ? value.lastChild : value.firstChild;
                    if (result === 2 || !sibling) sibling = reverse ? value.previousSibling : value.nextSibling;
                }
                value = value.parentNode;
                if (!value || value === this.#root || this.#test.accept(value) === 1) return null;
            }
        }
        nextSibling() { return this.#sibling(false); }
        previousSibling() { return this.#sibling(true); }
        nextNode() {
            let value = this.#current;
            let result = 1;
            for (;;) {
                while (result !== 2) {
                    const child = value.firstChild;
                    if (!child) break;
                    value = child;
                    result = this.#test.accept(value);
                    if (result === 1) return this.#current = value;
                }
                value = afterSubtree(value, this.#root);
                if (!value) return null;
                result = this.#test.accept(value);
                if (result === 1) return this.#current = value;
            }
        }
        previousNode() {
            let value = this.#current;
            while (value !== this.#root) {
                let sibling = value.previousSibling;
                while (sibling) {
                    value = sibling;
                    let result = this.#test.accept(value);
                    while (result !== 2 && value.lastChild) {
                        value = value.lastChild;
                        result = this.#test.accept(value);
                    }
                    if (result === 1) return this.#current = value;
                    sibling = value.previousSibling;
                }
                value = value.parentNode;
                if (!value) return null;
                if (this.#test.accept(value) === 1) return this.#current = value;
            }
            return null;
        }
    }
    class NodeIterator {
        #state;
        #mask;
        #filter;
        #test;
        constructor(token, root, mask, filter) {
            if (token !== key) throw new TypeError('Illegal constructor');
            this.#state = cursor(1, root);
            this.#mask = mask; this.#filter = filter;
            this.#test = new TraversalFilter(mask, filter);
        }
        get root() { return cursor(2, this.#state, 4); }
        get referenceNode() { return cursor(2, this.#state, 0); }
        get pointerBeforeReferenceNode() { return cursor(2, this.#state, 1); }
        get whatToShow() { return this.#mask; }
        get filter() { return this.#filter; }
        #traverse(reverse) {
            this.#test.check();
            cursor(4, this.#state);
            let accepted = false;
            try {
                for (;;) {
                    let value = cursor(2, this.#state, 2);
                    const before = cursor(2, this.#state, 3);
                    if (before === reverse) {
                        value = cursor(13, value, this.root, reverse);
                        if (!value) return null;
                    }
                    cursor(5, this.#state, value, reverse);
                    if (this.#test.accept(value) === 1) {
                        accepted = true;
                        // Removal can retarget the live position while filtering.
                        return value;
                    }
                }
            } finally { cursor(6, this.#state, accepted); }
        }
        nextNode() { return this.#traverse(false); }
        previousNode() { return this.#traverse(true); }
        detach() { this.#state; }
    }

    const read = (state, index) => Array.isArray(state) ? state[index] : cursor(2, state, index);
    class AbstractRange {
        #state;
        constructor(token, state) {
            if (token !== key) throw new TypeError('Illegal constructor');
            this.#state = state;
        }
        get startContainer() { return read(this.#state, 0); }
        get startOffset() { return read(this.#state, 1); }
        get endContainer() { return read(this.#state, 2); }
        get endOffset() { return read(this.#state, 3); }
        get collapsed() { return read(this.#state, 0) === read(this.#state, 2) && read(this.#state, 1) === read(this.#state, 3); }
    }
    class StaticRange extends AbstractRange {
        constructor(init) {
            if (!init || typeof init !== 'object') throw new TypeError('StaticRangeInit is required');
            const start = node(init.startContainer);
            const so = init.startOffset;
            const end = node(init.endContainer);
            const eo = init.endOffset;
            if (so === undefined || eo === undefined) throw new TypeError('Range offsets are required');
            if (start.nodeType === 10 || start.nodeType === 2 || end.nodeType === 10 || end.nodeType === 2) {
                exception('InvalidNodeTypeError', 'Invalid StaticRange container');
            }
            super(key, [start, so >>> 0, end, eo >>> 0]);
        }
    }
    const snapshot = range => [range.startContainer, range.startOffset, range.endContainer, range.endOffset];
    const commonAncestor = (start, end) => {
        while (!contains(start, end)) start = start.parentNode;
        return start;
    };
    // Boxes of the outermost selected elements and of all selected text.
    const rangeRects = range => {
        const [start, so, end, eo] = snapshot(range);
        if (start === end && so === eo) return start.nodeType === 3 ? cursor(14, start, so, eo) : [];
        const root = rootOf(start);
        let value = character(start) ? start : start.childNodes[so] || afterSubtree(start, root);
        const stop = character(end) ? afterSubtree(end, root) : end.childNodes[eo] || afterSubtree(end, root);
        const rects = [];
        let outer = null;
        while (value && value !== stop) {
            if (value.nodeType === 3) {
                const from = value === start ? so : 0;
                const to = value === end ? eo : value.length;
                if (from < to) for (const rect of cursor(14, value, from, to)) rects.push(rect);
            } else if (value.nodeType === 1 && !contains(outer, value) && !contains(value, end)) {
                outer = value;
                for (const rect of value.getClientRects()) rects.push(rect);
            }
            value = following(value, root);
        }
        return rects;
    };
    const collapsePoint = (start, offset, end) => {
        if (contains(start, end)) return [start, offset];
        let reference = start;
        while (!contains(reference.parentNode, end)) reference = reference.parentNode;
        return [reference.parentNode, indexOf(reference) + 1];
    };
    // A stable plan lets custom-element reactions and live range updates happen
    // during extraction without changing which original nodes were selected.
    const contentPlan = (start, so, end, eo) => {
        const build = value => {
            const parent = value.parentNode;
            const index = indexOf(value);
            if (compare(parent, index + 1, start, so) <= 0 || compare(parent, index, end, eo) >= 0) return null;
            if (compare(parent, index, start, so) >= 0 && compare(parent, index + 1, end, eo) <= 0) {
                return {value, full: true};
            }
            if (character(value)) {
                const from = value === start ? so : 0;
                const to = value === end ? eo : lengthOf(value);
                return {value, from, to, text: value.data.slice(from, to)};
            }
            const children = [];
            for (const child of Array.from(value.childNodes)) {
                const item = build(child);
                if (item) children.push(item);
            }
            return {value, children};
        };
        if (start === end && character(start)) return [{value: start, from: so, to: eo, text: start.data.slice(so, eo)}];
        const plan = [];
        for (const child of Array.from(commonAncestor(start, end).childNodes)) {
            const item = build(child);
            if (item) plan.push(item);
        }
        return plan;
    };
    const realize = (plan, target, mode) => {
        for (const item of plan) {
            const value = item.value;
            if (item.full) {
                if (mode === 'delete') value.parentNode.removeChild(value);
                else target.appendChild(mode === 'clone' ? value.cloneNode(true) : value);
            } else if (item.children) {
                const clone = mode === 'delete' ? null : value.cloneNode(false);
                if (clone) target.appendChild(clone);
                realize(item.children, clone, mode);
            } else {
                if (mode !== 'delete') {
                    const clone = value.cloneNode(false);
                    clone.data = item.text;
                    target.appendChild(clone);
                }
                if (mode !== 'clone') value.deleteData(item.from, item.to - item.from);
            }
        }
    };
    class Range extends AbstractRange {
        #state;
        constructor() {
            const state = cursor(0, document);
            super(key, state);
            this.#state = state;
        }
        #write(start, so, end, eo) { cursor(3, this.#state, start, so, end, eo); }
        get commonAncestorContainer() { this.#state; return commonAncestor(this.startContainer, this.endContainer); }
        setStart(value, offset) {
            this.#state; required(2, arguments);
            [value, offset] = boundary(value, offset);
            let end = this.endContainer, eo = this.endOffset;
            const order = compare(value, offset, end, eo);
            if (order === null || order > 0) { end = value; eo = offset; }
            this.#write(value, offset, end, eo);
        }
        setEnd(value, offset) {
            this.#state; required(2, arguments);
            [value, offset] = boundary(value, offset);
            let start = this.startContainer, so = this.startOffset;
            const order = compare(value, offset, start, so);
            if (order === null || order < 0) { start = value; so = offset; }
            this.#write(start, so, value, offset);
        }
        #relative(value, end, after) {
            node(value);
            if (!value.parentNode) exception('InvalidNodeTypeError', 'Node has no parent');
            if (end) this.setEnd(value.parentNode, indexOf(value) + (after ? 1 : 0));
            else this.setStart(value.parentNode, indexOf(value) + (after ? 1 : 0));
        }
        setStartBefore(value) { this.#relative(value, false, false); }
        setStartAfter(value) { this.#relative(value, false, true); }
        setEndBefore(value) { this.#relative(value, true, false); }
        setEndAfter(value) { this.#relative(value, true, true); }
        collapse(toStart = false) {
            const value = toStart ? this.startContainer : this.endContainer;
            const offset = toStart ? this.startOffset : this.endOffset;
            this.#write(value, offset, value, offset);
        }
        selectNode(value) {
            this.#state; node(value);
            const parent = value.parentNode;
            if (!parent) exception('InvalidNodeTypeError', 'Node has no parent');
            const index = indexOf(value);
            this.#write(parent, index, parent, index + 1);
        }
        selectNodeContents(value) {
            this.#state; boundary(value, 0);
            this.#write(value, 0, value, lengthOf(value));
        }
        compareBoundaryPoints(how, source) {
            this.#state; required(2, arguments);
            how = (how >>> 0) & 0xffff;
            source.#state;
            if (how > 3) exception('NotSupportedError', 'Unknown boundary comparison mode');
            const a = snapshot(this), b = snapshot(source);
            const ai = how === 1 || how === 2 ? 2 : 0;
            const bi = how === 2 || how === 3 ? 2 : 0;
            const result = compare(a[ai], a[ai + 1], b[bi], b[bi + 1]);
            if (result === null) exception('WrongDocumentError', 'Ranges have different roots');
            return result;
        }
        cloneRange() {
            this.#state;
            const copy = new Range();
            copy.#write(...snapshot(this));
            return copy;
        }
        detach() { this.#state; }
        isPointInRange(value, offset) {
            this.#state; required(2, arguments); node(value); offset = offset >>> 0;
            if (rootOf(value) !== rootOf(this.startContainer)) return false;
            boundary(value, offset);
            return compare(value, offset, this.startContainer, this.startOffset) >= 0 && compare(value, offset, this.endContainer, this.endOffset) <= 0;
        }
        comparePoint(value, offset) {
            this.#state; required(2, arguments); node(value); offset = offset >>> 0;
            if (rootOf(value) !== rootOf(this.startContainer)) exception('WrongDocumentError', 'Point has a different root');
            boundary(value, offset);
            if (compare(value, offset, this.startContainer, this.startOffset) < 0) return -1;
            if (compare(value, offset, this.endContainer, this.endOffset) > 0) return 1;
            return 0;
        }
        intersectsNode(value) {
            this.#state; node(value);
            if (rootOf(value) !== rootOf(this.startContainer)) return false;
            if (!value.parentNode) return true;
            const index = indexOf(value);
            return compare(value.parentNode, index, this.endContainer, this.endOffset) < 0 && compare(value.parentNode, index + 1, this.startContainer, this.startOffset) > 0;
        }
        toString() {
            this.#state;
            const [start, so, end, eo] = snapshot(this);
            const root = commonAncestor(start, end);
            const parts = [];
            let value = root;
            while (value) {
                if ((value.nodeType === 3 || value.nodeType === 4) && compare(value, lengthOf(value), start, so) > 0 && compare(value, 0, end, eo) < 0) {
                    parts.push(value.data.slice(value === start ? so : 0, value === end ? eo : lengthOf(value)));
                }
                value = following(value, root);
            }
            return parts.join('');
        }
        #contents(mode) {
            const [start, so, end, eo] = snapshot(this);
            const fragment = mode === 'delete' ? null : owner(start).createDocumentFragment();
            if (this.collapsed) return fragment;
            const plan = contentPlan(start, so, end, eo);
            if (mode !== 'delete' && plan.some(item => item.value.nodeType === 10)) exception('HierarchyRequestError', 'Cannot put a doctype in a fragment');
            if (mode !== 'clone') {
                const [value, offset] = collapsePoint(start, so, end);
                this.#write(value, offset, value, offset);
            }
            realize(plan, fragment, mode);
            return fragment;
        }
        cloneContents() { return this.#contents('clone'); }
        extractContents() { return this.#contents('extract'); }
        deleteContents() { this.#contents('delete'); }
        insertNode(value) {
            this.#state; node(value);
            const start = this.startContainer, offset = this.startOffset;
            if (start.nodeType === 7 || start.nodeType === 8 || (start.nodeType === 3 && !start.parentNode) || start === value) {
                exception('HierarchyRequestError', 'Cannot insert at this boundary');
            }
            let reference = start.nodeType === 3 ? start : start.childNodes[offset] || null;
            const parent = reference ? reference.parentNode : start;
            if (value.nodeType === 9 || value.nodeType === 2 || value instanceof ShadowRoot || contains(value, parent) || (value.nodeType === 10 && parent.nodeType !== 9)) {
                exception('HierarchyRequestError', 'Invalid node insertion');
            }
            // Validate a document insertion before splitting or moving anything.
            if (parent.nodeType === 9) {
                const moving = value.nodeType === 11 ? Array.from(value.childNodes) : [value];
                const final = Array.from(parent.childNodes).filter(child => moving.indexOf(child) < 0);
                let at = reference ? final.indexOf(reference) : final.length;
                if (at < 0) at = final.length;
                final.splice(at, 0, ...moving);
                let seenElement = false, seenDoctype = false;
                for (const child of final) {
                    if (child.nodeType === 1 && !seenElement) seenElement = true;
                    else if (child.nodeType === 10 && !seenDoctype && !seenElement) seenDoctype = true;
                    else if (child.nodeType !== 7 && child.nodeType !== 8) exception('HierarchyRequestError', 'Invalid document children');
                }
            }
            const collapsed = this.collapsed;
            if (start.nodeType === 3) reference = start.splitText(offset);
            if (value === reference) reference = reference.nextSibling;
            if (value.parentNode) value.parentNode.removeChild(value);
            let newOffset = reference ? indexOf(reference) : lengthOf(parent);
            newOffset += value.nodeType === 11 ? value.childNodes.length : 1;
            parent.insertBefore(value, reference);
            if (collapsed) this.setEnd(parent, newOffset);
        }
        surroundContents(value) {
            this.#state; node(value);
            const [start, so, end, eo] = snapshot(this);
            const root = commonAncestor(start, end);
            let current = root;
            while (current) {
                if (current !== root && current.nodeType !== 3 && current.nodeType !== 4 && contains(current, start) !== contains(current, end)) {
                    exception('InvalidStateError', 'Range partially contains a non-Text node');
                }
                current = following(current, root);
            }
            if (value.nodeType === 9 || value.nodeType === 10 || value.nodeType === 11) exception('InvalidNodeTypeError', 'Invalid surrounding node');
            const contents = this.extractContents();
            while (value.firstChild) value.removeChild(value.firstChild);
            this.insertNode(value);
            value.appendChild(contents);
            this.selectNode(value);
        }
        createContextualFragment(html) {
            this.#state; required(1, arguments);
            html = '' + html;
            let context = this.startContainer.nodeType === 1 ? this.startContainer : this.startContainer.parentElement;
            if (!context || (context.namespaceURI === 'http://www.w3.org/1999/xhtml' && context.localName === 'html')) context = owner(this.startContainer).createElement('body');
            const container = context.cloneNode(false);
            container.innerHTML = html;
            const fragment = owner(this.startContainer).createDocumentFragment();
            const source = container.localName === 'template' ? container.content : container;
            while (source.firstChild) fragment.appendChild(source.firstChild);
            return fragment;
        }
        getBoundingClientRect() {
            this.#state;
            const rects = rangeRects(this);
            const solid = rects.filter(rect => rect.width > 0 || rect.height > 0);
            if (!solid.length) return rects[0] || new DOMRect();
            let {left, top, right, bottom} = solid[0];
            for (const rect of solid) {
                left = Math.min(left, rect.left);
                top = Math.min(top, rect.top);
                right = Math.max(right, rect.right);
                bottom = Math.max(bottom, rect.bottom);
            }
            return new DOMRect(left, top, right - left, bottom - top);
        }
        getClientRects() { this.#state; return rangeRects(this); }
    }
    for (const [name, value] of [['START_TO_START', 0], ['START_TO_END', 1], ['END_TO_END', 2], ['END_TO_START', 3]]) {
        Object.defineProperty(Range, name, {value, enumerable: true});
        Object.defineProperty(Range.prototype, name, {value, enumerable: true});
    }
    class Selection {
        #document;
        #range = null;
        #backwards = false;
        #direction = 'none';
        constructor(token, document) {
            if (token !== key) throw new TypeError('Illegal constructor');
            this.#document = document;
        }
        get rangeCount() { return this.#range ? 1 : 0; }
        get isCollapsed() { return !this.#range || this.#range.collapsed; }
        get type() { return !this.#range ? 'None' : this.#range.collapsed ? 'Caret' : 'Range'; }
        get direction() { return this.#range ? this.#direction : 'none'; }
        get anchorNode() { return !this.#range ? null : this.#backwards ? this.#range.endContainer : this.#range.startContainer; }
        get anchorOffset() { return !this.#range ? 0 : this.#backwards ? this.#range.endOffset : this.#range.startOffset; }
        get focusNode() { return !this.#range ? null : this.#backwards ? this.#range.startContainer : this.#range.endContainer; }
        get focusOffset() { return !this.#range ? 0 : this.#backwards ? this.#range.startOffset : this.#range.endOffset; }
        addRange(range) {
            this.#document; required(1, arguments);
            Range.prototype.cloneRange.call(range);
            if (!this.#range && rootOf(range.startContainer) === this.#document) {
                this.#range = range; this.#backwards = false; this.#direction = 'none';
            }
        }
        removeRange(range) {
            this.#document; required(1, arguments);
            Range.prototype.cloneRange.call(range);
            if (range !== this.#range) exception('NotFoundError', 'Range is not in this selection');
            this.removeAllRanges();
        }
        removeAllRanges() { this.#range = null; this.#backwards = false; this.#direction = 'none'; }
        empty() { this.removeAllRanges(); }
        getRangeAt(index) {
            this.#document; required(1, arguments); index = index >>> 0;
            if (index !== 0 || !this.#range) exception('IndexSizeError', 'Selection has no such range');
            return this.#range;
        }
        collapse(value, offset = 0) {
            this.#document; required(1, arguments);
            if (value === null) { this.removeAllRanges(); return; }
            [value, offset] = boundary(value, offset);
            if (rootOf(value) !== this.#document) return;
            const range = new Range(); range.setStart(value, offset); range.collapse(true);
            this.#range = range; this.#backwards = false; this.#direction = 'none';
        }
        setPosition(value, offset = 0) { required(1, arguments); this.collapse(value, offset); }
        collapseToStart() {
            if (!this.#range) exception('InvalidStateError', 'Selection has no range');
            this.collapse(this.#range.startContainer, this.#range.startOffset);
        }
        collapseToEnd() {
            if (!this.#range) exception('InvalidStateError', 'Selection has no range');
            this.collapse(this.#range.endContainer, this.#range.endOffset);
        }
        selectAllChildren(value) {
            this.#document; boundary(value, 0);
            if (rootOf(value) !== this.#document) return;
            const range = new Range(); range.setStart(value, 0); range.setEnd(value, value.childNodes.length);
            this.#range = range; this.#backwards = false; this.#direction = 'forward';
        }
        setBaseAndExtent(anchor, anchorOffset, focus, focusOffset) {
            this.#document; required(4, arguments);
            [anchor, anchorOffset] = boundary(anchor, anchorOffset);
            [focus, focusOffset] = boundary(focus, focusOffset);
            if (rootOf(anchor) !== this.#document || rootOf(focus) !== this.#document) return;
            const backwards = compare(anchor, anchorOffset, focus, focusOffset) > 0;
            const range = new Range();
            if (backwards) { range.setStart(focus, focusOffset); range.setEnd(anchor, anchorOffset); }
            else { range.setStart(anchor, anchorOffset); range.setEnd(focus, focusOffset); }
            this.#range = range; this.#backwards = backwards;
            this.#direction = backwards ? 'backward' : 'forward';
        }
        extend(value, offset = 0) {
            this.#document; required(1, arguments);
            [value, offset] = boundary(value, offset);
            if (rootOf(value) !== this.#document) return;
            if (!this.#range) exception('InvalidStateError', 'Selection has no range');
            this.setBaseAndExtent(this.anchorNode, this.anchorOffset, value, offset);
        }
        containsNode(value, partial = false) {
            this.#document; node(value);
            if (!this.#range || rootOf(value) !== this.#document) return false;
            if (partial) return compare(value, lengthOf(value), this.#range.startContainer, this.#range.startOffset) >= 0 && compare(value, 0, this.#range.endContainer, this.#range.endOffset) <= 0;
            return compare(value, 0, this.#range.startContainer, this.#range.startOffset) >= 0 && compare(value, lengthOf(value), this.#range.endContainer, this.#range.endOffset) <= 0;
        }
        deleteFromDocument() { this.#document; if (this.#range) this.#range.deleteContents(); }
        toString() { return this.#range ? this.#range.toString() : ''; }
    }
    const selection = new Selection(key, document);
    const selectionFor = value => {
        doc(value);
        // Documents created by DOMImplementation/DOMParser have no browsing
        // context. The owning frame realm supplies its own main selection.
        return value === document ? selection : null;
    };
    for (const [name, value] of [['NodeFilter', NodeFilter], ['TreeWalker', TreeWalker], ['NodeIterator', NodeIterator], ['AbstractRange', AbstractRange], ['StaticRange', StaticRange], ['Range', Range], ['Selection', Selection]]) {
        global(name, value);
        if (value.prototype) Object.defineProperty(value.prototype, Symbol.toStringTag, {value: name, configurable: true});
    }
    const proto = Document.prototype;
    define(proto, 'createRange', function createRange() {
        doc(this);
        const range = new Range(); range.setStart(this, 0); range.collapse(true); return range;
    });
    define(proto, 'createTreeWalker', function createTreeWalker(root, whatToShow, filter) {
        doc(this); required(1, arguments); node(root);
        const [mask, callback] = filterOptions(whatToShow, filter);
        return new TreeWalker(key, root, mask, callback);
    });
    define(proto, 'createNodeIterator', function createNodeIterator(root, whatToShow, filter) {
        doc(this); required(1, arguments); node(root);
        const [mask, callback] = filterOptions(whatToShow, filter);
        return new NodeIterator(key, root, mask, callback);
    });
    define(proto, 'getSelection', function getSelection() { return selectionFor(this); });
    global('getSelection', function getSelection() { return selectionFor(document); });
    if (!proto.importNode) define(proto, 'importNode', function importNode(value, deep = false) {
        doc(this); node(value);
        if (value.nodeType === 9) exception('NotSupportedError', 'Cannot import a document');
        return this.adoptNode(value.cloneNode(Boolean(deep)));
    });
    if (!proto.hasFocus) define(proto, 'hasFocus', function hasFocus() { doc(this); return true; });
})
