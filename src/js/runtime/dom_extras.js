(() => {
    const docProto = Object.getPrototypeOf(document);
    const define = (target, name, value) => {
        Object.defineProperty(target, name, {
            configurable: true,
            enumerable: false,
            writable: true,
            value,
        });
    };
    const defineGlobal = (name, value) => define(globalThis, name, value);

    const NodeFilter = {
        FILTER_ACCEPT: 1,
        FILTER_REJECT: 2,
        FILTER_SKIP: 3,
        SHOW_ALL: 0xffffffff,
        SHOW_ELEMENT: 0x1,
        SHOW_ATTRIBUTE: 0x2,
        SHOW_TEXT: 0x4,
        SHOW_CDATA_SECTION: 0x8,
        SHOW_ENTITY_REFERENCE: 0x10,
        SHOW_ENTITY: 0x20,
        SHOW_PROCESSING_INSTRUCTION: 0x40,
        SHOW_COMMENT: 0x80,
        SHOW_DOCUMENT: 0x100,
        SHOW_DOCUMENT_TYPE: 0x200,
        SHOW_DOCUMENT_FRAGMENT: 0x400,
        SHOW_NOTATION: 0x800,
    };

    const nodeMask = (node) => {
        switch (node.nodeType) {
            case 1: return 1;
            case 2: return 2;
            case 3: return 4;
            case 4: return 8;
            case 7: return 64;
            case 8: return 128;
            case 9: return 256;
            case 10: return 512;
            case 11: return 1024;
            default: return 0;
        }
    };

    class TreeWalker {
        #root;
        #whatToShow;
        #filter;
        #current;

        constructor(root, whatToShow = 0xffffffff, filter = null) {
            if (!root) throw new TypeError("TreeWalker root is required");
            this.#root = root;
            this.#whatToShow = whatToShow >>> 0;
            this.#filter = filter;
            this.#current = root;
        }

        get root() { return this.#root; }
        get whatToShow() { return this.#whatToShow; }
        get filter() { return this.#filter; }
        get currentNode() { return this.#current; }
        set currentNode(value) { this.#current = value; }

        #accept(node) {
            if ((this.#whatToShow & nodeMask(node)) === 0) return NodeFilter.FILTER_SKIP;
            if (!this.#filter) return NodeFilter.FILTER_ACCEPT;
            const accept = typeof this.#filter === "function"
                ? this.#filter
                : this.#filter.acceptNode;
            if (typeof accept !== "function") return NodeFilter.FILTER_ACCEPT;
            return accept.call(this.#filter, node);
        }

        #firstOf(node) {
            return node.firstChild;
        }

        #after(node) {
            if (node === this.#root) return null;
            if (node.nextSibling) return node.nextSibling;
            let parent = node.parentNode;
            while (parent) {
                if (parent === this.#root) return null;
                if (parent.nextSibling) return parent.nextSibling;
                parent = parent.parentNode;
            }
            return null;
        }

        nextNode() {
            let node = this.#current;
            for (;;) {
                const first = this.#firstOf(node);
                if (first) {
                    node = first;
                } else {
                    const next = this.#after(node);
                    if (!next) return null;
                    node = next;
                }
                const verdict = this.#accept(node);
                if (verdict === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
            }
        }

        previousNode() {
            let node = this.#current;
            for (;;) {
                if (node === this.#root) return null;
                const previous = node.previousSibling;
                if (previous) {
                    node = previous;
                    while (node.lastChild) node = node.lastChild;
                } else {
                    node = node.parentNode;
                    if (!node || node === this.#root) return null;
                }
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
            }
        }

        parentNode() {
            let node = this.#current.parentNode;
            while (node && node !== this.#root) {
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
                node = node.parentNode;
            }
            return null;
        }

        firstChild() {
            let node = this.#current.firstChild;
            while (node) {
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
                if (this.#accept(node) !== NodeFilter.FILTER_REJECT && node.firstChild) {
                    node = node.firstChild;
                    continue;
                }
                node = node.nextSibling;
            }
            return null;
        }

        lastChild() {
            let node = this.#current.lastChild;
            while (node) {
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
                if (this.#accept(node) !== NodeFilter.FILTER_REJECT && node.lastChild) {
                    node = node.lastChild;
                    continue;
                }
                node = node.previousSibling;
            }
            return null;
        }

        nextSibling() {
            let node = this.#current.nextSibling;
            while (node) {
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
                node = node.nextSibling;
            }
            return null;
        }

        previousSibling() {
            let node = this.#current.previousSibling;
            while (node) {
                if (this.#accept(node) === NodeFilter.FILTER_ACCEPT) {
                    this.#current = node;
                    return node;
                }
                node = node.previousSibling;
            }
            return null;
        }
    }

    const textOf = (node) => (node.nodeType === 3 ? node.data || "" : "");

    class Range {
        #start;
        #startOffset = 0;
        #end;
        #endOffset = 0;

        constructor() {
            this.#start = document;
            this.#end = document;
        }

        get startContainer() { return this.#start; }
        get startOffset() { return this.#startOffset; }
        get endContainer() { return this.#end; }
        get endOffset() { return this.#endOffset; }
        get collapsed() {
            return this.#start === this.#end && this.#startOffset === this.#endOffset;
        }
        get commonAncestorContainer() {
            let node = this.#start;
            while (node) {
                let other = this.#end;
                while (other) {
                    if (other === node) return node;
                    other = other.parentNode;
                }
                node = node.parentNode;
            }
            return document;
        }

        setStart(node, offset) { this.#start = node; this.#startOffset = offset; }
        setEnd(node, offset) { this.#end = node; this.#endOffset = offset; }
        setStartBefore(node) { this.#start = node.parentNode; this.#startOffset = indexOf(node); }
        setStartAfter(node) { this.#start = node.parentNode; this.#startOffset = indexOf(node) + 1; }
        setEndBefore(node) { this.#end = node.parentNode; this.#endOffset = indexOf(node); }
        setEndAfter(node) { this.#end = node.parentNode; this.#endOffset = indexOf(node) + 1; }
        collapse(toStart = true) {
            if (toStart) {
                this.#end = this.#start;
                this.#endOffset = this.#startOffset;
            } else {
                this.#start = this.#end;
                this.#startOffset = this.#endOffset;
            }
        }
        selectNode(node) { this.setStartBefore(node); this.setEndAfter(node); }
        selectNodeContents(node) {
            this.#start = node;
            this.#end = node;
            this.#startOffset = 0;
            this.#endOffset = node.childNodes.length;
        }
        cloneRange() {
            const copy = new Range();
            copy.setStart(this.#start, this.#startOffset);
            copy.setEnd(this.#end, this.#endOffset);
            return copy;
        }
        detach() {}
        toString() {
            if (this.#start === this.#end && this.#start.nodeType === 3) {
                return textOf(this.#start).slice(this.#startOffset, this.#endOffset);
            }
            return "";
        }
        getClientRects() {
            const rect = this.getBoundingClientRect();
            return rect ? [rect] : [];
        }
        getBoundingClientRect() {
            const element = this.#start && (this.#start.nodeType === 1
                ? this.#start
                : this.#start.parentElement);
            if (!element || typeof element.getBoundingClientRect !== "function") return null;
            return element.getBoundingClientRect();
        }
        insertNode(node) {
            const parent = this.#start && (this.#start.nodeType === 1
                ? this.#start
                : this.#start.parentNode);
            if (parent) parent.insertBefore(node, parent.childNodes[this.#startOffset] || null);
        }
        deleteContents() { this.collapse(true); }
        createContextualFragment(html) {
            const template = document.createElement("template");
            template.innerHTML = html;
            return template.content;
        }
    }

    const indexOf = (node) => {
        const parent = node.parentNode;
        if (!parent) return 0;
        let index = 0;
        let child = parent.firstChild;
        while (child) {
            if (child === node) return index;
            index += 1;
            child = child.nextSibling;
        }
        return index;
    };

    class Selection {
        #range = null;

        get rangeCount() { return this.#range ? 1 : 0; }
        get isCollapsed() { return !this.#range || this.#range.collapsed; }
        get type() { return this.#range ? "Range" : "None"; }
        get anchorNode() { return this.#range ? this.#range.startContainer : null; }
        get anchorOffset() { return this.#range ? this.#range.startOffset : 0; }
        get focusNode() { return this.#range ? this.#range.endContainer : null; }
        get focusOffset() { return this.#range ? this.#range.endOffset : 0; }
        addRange(range) { this.#range = range; }
        removeRange() { this.#range = null; }
        removeAllRanges() { this.#range = null; }
        empty() { this.#range = null; }
        getRangeAt(index) {
            if (index !== 0 || !this.#range) {
                throw new DOMException("the selection has no ranges", "IndexSizeError");
            }
            return this.#range;
        }
        collapse(node, offset) {
            const range = new Range();
            range.setStart(node, offset);
            range.setEnd(node, offset);
            this.#range = range;
        }
        collapseToStart() { if (this.#range) this.#range.collapse(true); }
        collapseToEnd() { if (this.#range) this.#range.collapse(false); }
        selectAllChildren(node) {
            const range = new Range();
            range.selectNodeContents(node);
            this.#range = range;
        }
        containsNode(node, partial = false) {
            if (!this.#range) return false;
            let current = node;
            while (current) {
                if (current === this.#range.commonAncestorContainer) return true;
                current = current.parentNode;
            }
            return false;
        }
        extend(node, offset) { if (this.#range) this.#range.setEnd(node, offset); }
        toString() { return this.#range ? this.#range.toString() : ""; }
    }

    const sharedSelection = new Selection();

    defineGlobal("NodeFilter", NodeFilter);
    defineGlobal("TreeWalker", TreeWalker);
    defineGlobal("Range", Range);
    defineGlobal("Selection", Selection);
    defineGlobal("getSelection", function getSelection() { return sharedSelection; });

    if (!docProto.createRange) {
        define(docProto, "createRange", function createRange() { return new Range(); });
    }
    if (!docProto.importNode) {
        define(docProto, "importNode", function importNode(node, deep) {
            if (!node) throw new TypeError("importNode expects a node");
            return node.cloneNode(Boolean(deep));
        });
    }
    if (!docProto.createTreeWalker) {
        define(docProto, "createTreeWalker", function createTreeWalker(root, whatToShow, filter) {
            return new TreeWalker(root, whatToShow, filter);
        });
    }
    if (!docProto.hasFocus) {
        define(docProto, "hasFocus", function hasFocus() { return true; });
    }
    if (!docProto.getSelection) {
        define(docProto, "getSelection", function getSelection() { return sharedSelection; });
    }
})();