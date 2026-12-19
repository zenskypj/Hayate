use hayate::js::{Limits, ScriptPage, Value};

fn check(source: &str) {
    let mut page = ScriptPage::parse(
        "<!doctype html><html><head></head><body></body></html>",
        Limits::default(),
    );
    let source = format!(
        "function assert(value, message) {{ if (!value) throw new Error(message); }}\nfunction raises(name, fn) {{ try {{ fn(); }} catch (error) {{ return error.name === name; }} return false; }}\n{source}\ntrue;"
    );
    assert_eq!(page.evaluate(&source).unwrap(), Value::Boolean(true));
}

#[test]
fn dom_factories_are_document_methods_and_reject_forged_receivers() {
    check(
        r#"
        assert(!Object.prototype.hasOwnProperty('createRange') && !('createTreeWalker' in {}), 'prototype isolation');
        assert(raises('TypeError', () => Document.prototype.createRange.call({})), 'document receiver');
        assert(raises('TypeError', () => document.createNodeIterator({nodeType:1})), 'node branding');
        assert(raises('TypeError', () => new TreeWalker(document)), 'walker constructor');
        assert(raises('TypeError', () => new NodeIterator(document)), 'iterator constructor');
        assert(raises('TypeError', () => new AbstractRange()), 'abstract constructor');
        assert(raises('TypeError', () => new Selection()), 'selection constructor');
        const range = document.createRange();
        assert(range instanceof Range && range instanceof AbstractRange && range.startContainer === document && range.collapsed, 'range factory');
        const other = document.implementation.createHTMLDocument('other');
        assert(other.createRange().startContainer === other && other.getSelection() === null, 'document ownership and detached document selection');
    "#,
    );
}

#[test]
fn tree_walker_prunes_reject_and_descends_skip_in_both_directions() {
    check(
        r#"
        const root = document.createElement('div');
        root.innerHTML = '<section id="skip"><i id="one"></i><span id="nest"><b id="two"></b></span></section><section id="reject"><b id="hidden"></b></section><u id="three"></u>';
        const calls = [];
        const filter = { acceptNode(node) { calls.push(node.id); return node.id === 'reject' ? 2 : ['skip','nest'].includes(node.id) ? 3 : 1; } };
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, filter);
        const forward = []; let value;
        while ((value = walker.nextNode())) forward.push(value.id);
        assert(forward.join() === 'one,two,three' && !calls.includes('hidden'), 'reject prunes descendants');
        const backward = [];
        while ((value = walker.previousNode())) backward.push(value === root ? 'root' : value.id);
        assert(backward.join() === 'two,one,root', 'reverse tree order and accepted root');
        assert(walker.currentNode === root && walker.parentNode() === null, 'root boundary');
        assert(walker.firstChild().id === 'one' && walker.nextSibling().id === 'two' && walker.nextSibling().id === 'three', 'logical next siblings');
        assert(walker.previousSibling().id === 'two' && walker.previousSibling().id === 'one', 'logical previous siblings');
        assert(walker.parentNode() === root && walker.lastChild().id === 'three', 'logical parent and last child');
        assert(walker.root === root && walker.filter === filter && walker.whatToShow === 1, 'readonly metadata');
        assert(raises('TypeError', () => { walker.currentNode = {}; }), 'currentNode branding');
    "#,
    );
}

#[test]
fn traversal_filters_mask_nodes_propagate_errors_and_guard_reentrancy() {
    check(
        r#"
        const root = document.createElement('div'); root.innerHTML = 'a<i>b</i><!--c-->';
        const seen = [];
        const walker = document.createTreeWalker(root, {valueOf() { return NodeFilter.SHOW_TEXT; }}, node => { seen.push(node.nodeType); return 1; });
        assert(walker.nextNode().data === 'a' && walker.nextNode().data === 'b' && walker.nextNode() === null && seen.join() === '3,3', 'mask before callback');
        let recursive, active = true;
        recursive = document.createTreeWalker(root, 1, () => { if (active) recursive.nextNode(); return 1; });
        assert(raises('InvalidStateError', () => recursive.nextNode()), 'walker recursion');
        active = false; assert(recursive.nextNode().localName === 'i', 'walker flag reset after error');
        let iterator;
        iterator = document.createNodeIterator(root, 1, () => { iterator.nextNode(); return 1; });
        assert(raises('InvalidStateError', () => iterator.nextNode()) && iterator.referenceNode === root && iterator.pointerBeforeReferenceNode, 'iterator recursion preserves pointer');
        const bad = document.createTreeWalker(root, 1, {});
        assert(raises('TypeError', () => bad.nextNode()), 'invalid operation callback');
        assert(raises('TypeError', () => TreeWalker.prototype.nextNode.call({})), 'walker branding');
        assert(raises('TypeError', () => NodeIterator.prototype.nextNode.call({})), 'iterator branding');
    "#,
    );
}

#[test]
fn node_iterator_includes_root_and_does_not_prune_filter_reject() {
    check(
        r#"
        const root = document.createElement('div'); root.id = 'root';
        root.innerHTML = '<i id="skip"><b id="child"></b></i><u id="last"></u>';
        const iterator = document.createNodeIterator(root, 1, node => node.id === 'skip' ? 2 : 1);
        assert(iterator.referenceNode === root && iterator.pointerBeforeReferenceNode, 'initial pointer');
        assert(iterator.nextNode() === root && !iterator.pointerBeforeReferenceNode, 'includes root');
        assert(iterator.nextNode().id === 'child' && iterator.previousNode().id === 'child' && iterator.pointerBeforeReferenceNode, 'same node on reverse direction');
        assert(iterator.previousNode() === root && iterator.previousNode() === null, 'reverse root bound');
        iterator.detach();
        assert(iterator.nextNode() === root && iterator.nextNode().id === 'child' && iterator.nextNode().id === 'last', 'detach is compatible no-op');
        assert(iterator.nextNode() === null && iterator.referenceNode.id === 'last', 'end preserves reference');
    "#,
    );
}

#[test]
fn node_iterator_positions_follow_removals_and_filter_mutations() {
    check(
        r#"
        const root = document.createElement('div');
        root.innerHTML = '<section><i id="one"></i><b id="two"></b></section><u id="last"></u>';
        const section = root.firstChild, one = section.firstChild, last = root.lastChild;
        const it = document.createNodeIterator(root, 1);
        it.nextNode(); it.nextNode(); it.nextNode();
        assert(it.referenceNode === one && !it.pointerBeforeReferenceNode, 'selected descendant');
        section.remove();
        assert(it.referenceNode === root && !it.pointerBeforeReferenceNode && it.nextNode() === last, 'removed subtree relocates after predecessor');
        const before = document.createNodeIterator(root, 1); before.nextNode(); before.nextNode(); before.previousNode();
        const tail = root.appendChild(document.createElement('small'));
        last.remove();
        assert(before.referenceNode === tail && before.pointerBeforeReferenceNode && before.nextNode() === tail, 'before pointer follows next subtree');
        const live = document.createNodeIterator(root, 1, node => { if (node === tail) { node.remove(); return 3; } return 1; });
        assert(live.nextNode() === root && live.nextNode() === null && live.referenceNode === root, 'candidate pointer updated inside filter');
        document.body.appendChild(root);
        const isolated = document.createNodeIterator(root, 1); isolated.nextNode(); root.remove();
        assert(isolated.referenceNode === root, 'removing iterator root preserves root');
    "#,
    );
}

#[test]
fn range_boundaries_compare_and_validate_utf16_offsets() {
    check(
        r#"
        const root = document.createElement('div'); root.innerHTML = '<b>ab😀cd</b><i>ef</i>';
        const a = root.firstChild.firstChild, b = root.lastChild.firstChild;
        const range = new Range(); range.setStart(a, 2); range.setEnd(b, 1);
        assert(range.commonAncestorContainer === root && range.toString() === '😀cde', 'cross-element UTF-16 text');
        assert(range.comparePoint(a, 1) === -1 && range.comparePoint(a, 2) === 0 && range.comparePoint(b, 2) === 1, 'point comparison');
        assert(range.isPointInRange(a, 3) && !range.isPointInRange(root, 0), 'point membership');
        assert(range.intersectsNode(root.firstChild) && range.intersectsNode(root.lastChild), 'intersection');
        const clone = range.cloneRange();
        assert(clone !== range && clone.compareBoundaryPoints(Range.START_TO_START, range) === 0 && range.compareBoundaryPoints(Range.START_TO_END, clone) === 1 && range.compareBoundaryPoints(Range.END_TO_START, clone) === -1, 'boundary comparison modes');
        assert(raises('IndexSizeError', () => range.setStart(a, -1)), 'negative offset wraps');
        assert(raises('IndexSizeError', () => range.setEnd(a, 7)), 'offset past UTF-16 length');
        assert(raises('InvalidNodeTypeError', () => range.setStart(document.doctype, 0)), 'doctype rejected');
        assert(raises('InvalidNodeTypeError', () => range.selectNode(document.createElement('p'))), 'detached node selection');
        assert(raises('NotSupportedError', () => range.compareBoundaryPoints(4, clone)), 'invalid comparison mode');
        const detached = document.createTextNode('x');
        assert(!range.isPointInRange(detached, 0) && raises('WrongDocumentError', () => range.comparePoint(detached, 0)), 'different roots');
        range.setStart(b, 2);
        assert(range.collapsed && range.endContainer === b && range.endOffset === 2, 'crossing start collapses end');
        range.selectNodeContents(a); range.collapse();
        assert(range.startOffset === 6 && range.endOffset === 6, 'collapse defaults to end');
        assert(raises('TypeError', () => Range.prototype.setStart.call({}, a, 0)), 'range receiver');
    "#,
    );
}

#[test]
fn live_ranges_follow_tree_insertion_removal_and_replacement() {
    check(
        r#"
        const root = document.createElement('div'); root.innerHTML = '<i>a</i><b>b</b><u>c</u>';
        const selected = root.children[1], tail = root.lastChild;
        const range = document.createRange(); range.setStart(root, 1); range.setEnd(root, 3);
        const inside = new Range(); inside.selectNodeContents(selected.firstChild);
        root.insertBefore(document.createElement('small'), selected);
        assert(range.startOffset === 1 && range.endOffset === 4, 'insertion only shifts greater offsets');
        root.firstChild.remove();
        assert(range.startOffset === 0 && range.endOffset === 3, 'removal shifts offsets');
        selected.remove();
        assert(inside.collapsed && inside.startContainer === root && inside.startOffset === 1, 'removed descendants relocate');
        const replacement = document.createDocumentFragment(); replacement.append('x', 'y');
        root.replaceChild(replacement, tail);
        assert(range.endOffset === 1 && root.childNodes.length === 3, 'replacement retains a boundary before newly inserted nodes');
        root.replaceChildren('new');
        assert(range.collapsed && range.startOffset === 0 && inside.startContainer === root && inside.startOffset === 0, 'replace all collapses old content');
    "#,
    );
}

#[test]
fn live_ranges_follow_character_data_split_and_normalize() {
    check(
        r#"
        const root = document.createElement('div'); const text = root.appendChild(document.createTextNode('abcdef'));
        const range = new Range(); range.setStart(text, 2); range.setEnd(text, 5);
        text.insertData(1, 'XY');
        assert(range.startOffset === 4 && range.endOffset === 7 && range.toString() === 'cde', 'insertData shifts endpoints');
        text.replaceData(3, 2, 'Z');
        assert(range.startOffset === 3 && range.endOffset === 6 && range.toString() === 'Zde', 'replaceData clips overwritten point');
        const parentEnd = new Range(); parentEnd.setStart(root, 1); parentEnd.collapse(true);
        const tail = text.splitText(4);
        assert(range.startContainer === text && range.startOffset === 3 && range.endContainer === tail && range.endOffset === 2, 'splitText moves tail endpoint');
        assert(parentEnd.startOffset === 2 && root.childNodes.length === 2 && range.toString() === 'Zde', 'splitText adjusts boundary after old text');
        root.normalize();
        assert(range.startContainer === text && range.endContainer === text && range.endOffset === 6 && root.childNodes.length === 1, 'normalize merges live endpoints');
        text.data = 'replacement';
        assert(range.collapsed && range.startOffset === 0, 'full replacement resets endpoints');
        assert(raises('IndexSizeError', () => text.splitText(100)), 'splitText DOM exception');
    "#,
    );
}

#[test]
fn static_ranges_snapshot_boundaries_and_live_clones_remain_live() {
    check(
        r#"
        const text = document.body.appendChild(document.createTextNode('abcd'));
        const live = new Range(); live.setStart(text, 1); live.setEnd(text, 3);
        const clone = live.cloneRange();
        const frozen = new StaticRange({startContainer:text, startOffset:1, endContainer:text, endOffset:3});
        assert(frozen instanceof AbstractRange && Object.prototype.toString.call(frozen) === '[object StaticRange]', 'static interface');
        text.insertData(0, 'xy');
        assert(live.startOffset === 3 && clone.endOffset === 5 && frozen.startOffset === 1 && frozen.endOffset === 3, 'static does not track mutations');
        assert(!frozen.collapsed && raises('TypeError', () => new StaticRange({startContainer:text, endContainer:text})), 'required dictionary offsets');
        assert(raises('InvalidNodeTypeError', () => new StaticRange({startContainer:document.doctype, startOffset:0, endContainer:text, endOffset:0})), 'static rejects doctype');
    "#,
    );
}

#[test]
fn range_clone_extract_delete_preserve_partial_ancestors_and_move_full_nodes() {
    check(
        r#"
        const root = document.createElement('div'); root.innerHTML = '<p>ab<i>cd</i>ef</p><b>GH</b><p>ij<u>kl</u>mn</p>';
        const start = root.firstChild.firstChild, end = root.lastChild.lastChild, middle = root.children[1];
        const range = new Range(); range.setStart(start, 1); range.setEnd(end, 1);
        assert(range.toString() === 'bcdefGHijklm', 'selected text');
        const clone = range.cloneContents();
        function serialize(fragment) {
            const container = document.createElement('div');
            container.appendChild(fragment.cloneNode(true));
            return container.innerHTML;
        }
        const serialized = serialize(clone);
        assert(serialized === '<p>b<i>cd</i>ef</p><b>GH</b><p>ij<u>kl</u>m</p>', 'partial clone structure');
        assert(root.children[1] === middle && clone.children[1] !== middle && !range.collapsed, 'clone preserves source identity');
        const extracted = range.extractContents();
        assert(serialize(extracted) === serialized && extracted.children[1] === middle, 'extract moves complete nodes');
        assert(root.innerHTML === '<p>a</p><p>n</p>' && range.collapsed && range.startContainer === root && range.startOffset === 1, 'source and collapsed extraction boundary');
        range.selectNodeContents(root); range.deleteContents();
        assert(root.childNodes.length === 0 && range.collapsed && range.startOffset === 0, 'delete removes content');
        const text = document.createTextNode('abcdef'); range.setStart(text, 2); range.setEnd(text, 4);
        assert(range.extractContents().textContent === 'cd' && text.data === 'abef' && range.collapsed && range.startOffset === 2, 'same-text extraction');
    "#,
    );
}

#[test]
fn range_insertion_splits_text_and_surrounding_rejects_partial_elements() {
    check(
        r#"
        const root = document.createElement('div'); root.textContent = 'abcd';
        const text = root.firstChild, range = new Range(); range.setStart(text, 2); range.collapse(true);
        const marker = document.createElement('b'); marker.textContent = 'X'; range.insertNode(marker);
        assert(root.innerHTML === 'ab<b>X</b>cd' && range.startContainer === text && range.endContainer === root && range.endOffset === 2, 'insert splits and extends collapsed range');
        const wrap = document.createElement('em'); range.selectNode(marker); range.surroundContents(wrap);
        assert(root.innerHTML === 'ab<em><b>X</b></em>cd' && range.startContainer === root && range.endOffset - range.startOffset === 1, 'surround moves content');
        range.setStart(wrap.firstChild.firstChild, 0); range.setEnd(root.lastChild, 1);
        const before = root.innerHTML;
        assert(raises('InvalidStateError', () => range.surroundContents(document.createElement('u'))) && root.innerHTML === before, 'partial element rejected before mutation');
        const detached = document.createTextNode('detached'); range.selectNodeContents(detached);
        assert(raises('HierarchyRequestError', () => range.insertNode(document.createElement('i'))), 'detached text insertion');
    "#,
    );
}

#[test]
fn contextual_fragments_use_table_and_svg_context_and_owner_document() {
    check(
        r#"
        const range = new Range(); const table = document.createElement('table'); range.selectNodeContents(table);
        const rows = range.createContextualFragment('<tr><td>cell</td></tr>');
        assert(rows.firstChild.localName === 'tbody' && rows.firstChild.firstChild.localName === 'tr' && rows.textContent === 'cell', 'table context');
        const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); range.selectNodeContents(svg);
        const graphics = range.createContextualFragment('<circle cx="3"/>');
        assert(graphics.firstChild.namespaceURI === 'http://www.w3.org/2000/svg', 'SVG context');
        const other = document.implementation.createHTMLDocument('other'); const imported = other.importNode(document.body, false);
        assert(imported.ownerDocument === other, 'importNode adopts into target document');
        const secondary = other.createRange(); secondary.selectNodeContents(other.body);
        const fragment = secondary.createContextualFragment('<p>secondary</p>');
        assert(fragment.ownerDocument === other && fragment.firstChild.ownerDocument === other, 'fragment ownership');
    "#,
    );
}

#[test]
fn selection_tracks_direction_extends_deletes_and_replaces_ranges() {
    check(
        r#"
        const text = document.body.appendChild(document.createTextNode('abcdef'));
        const selection = getSelection(); assert(selection === document.getSelection() && selection.type === 'None', 'empty selection');
        selection.setBaseAndExtent(text, 5, text, 2);
        assert(selection.direction === 'backward' && selection.anchorOffset === 5 && selection.focusOffset === 2 && selection.toString() === 'cde', 'backward selection');
        const old = selection.getRangeAt(0); selection.extend(text, 6);
        assert(selection.direction === 'forward' && selection.anchorOffset === 5 && selection.focusOffset === 6 && selection.toString() === 'f' && old !== selection.getRangeAt(0), 'extend replaces range and preserves anchor');
        selection.deleteFromDocument();
        assert(text.data === 'abcde' && selection.type === 'Caret' && selection.isCollapsed, 'selection deletion');
        selection.setPosition(text, 2); const collapsed = selection.getRangeAt(0);
        selection.collapseToEnd(); assert(selection.getRangeAt(0) !== collapsed && selection.anchorOffset === 2, 'collapse creates a new range');
        selection.selectAllChildren(document.body);
        assert(selection.containsNode(text) && selection.containsNode(document.body) && selection.direction === 'forward', 'full containment');
        const selected = selection.getRangeAt(0), extra = new Range(); extra.selectNodeContents(text);
        selection.addRange(extra); assert(selection.getRangeAt(0) === selected, 'one-range model');
        assert(raises('NotFoundError', () => selection.removeRange(extra)), 'remove wrong range');
        selection.removeRange(selected); assert(selection.rangeCount === 0 && selection.type === 'None', 'remove selected range');
        assert(raises('InvalidStateError', () => selection.collapseToStart()) && raises('IndexSizeError', () => selection.getRangeAt(0)), 'empty errors');
        selection.collapse(null); assert(selection.anchorNode === null && selection.focusNode === null, 'collapse null clears');
    "#,
    );
}

#[test]
fn sibling_indexes_are_invalidated_on_tree_changes() {
    check(
        r#"
    const box = document.createElement("div");
    document.body.appendChild(box);
    box.innerHTML = "<i></i>".repeat(24) + "a<!--x--><b></b>";
    const b = box.lastChild, prev = b.previousElementSibling;
    assert(b.matches("i + b") && prev.matches("i:has(+ b)"),"adjacent");
    assert(b.previousSibling.nodeType === 8 && prev.nextSibling.data === 'a', "all nodes");
    const span = document.createElement("span");
    box.insertBefore(span,b);
    assert(b.previousElementSibling===span && prev.nextElementSibling===span, "insert");
    assert(!b.matches("i + b") && !prev.matches("i:has(+ b)"),"changed adjacent");
    assert(b.matches("i ~ b") && prev.matches("i:has(~ b)"), "non-adjacent sibling");
    assert(!prev.matches("i:has(~ em)") && !b.matches("em ~ b"), "missing sibling");
    assert(box.matches("div:has(> b)") && !box.matches("div:has(> em)"), "direct child");
    box.appendChild(span);
    assert(b.nextElementSibling===span && b.matches("i + b"),"move");
    b.remove();
    assert(b.previousElementSibling===null && prev.nextElementSibling===span, "detach");
    assert(!b.matches("i ~ b") && !prev.matches("i:has(~ b)") &&
        !box.matches("div:has(> b)"), "removed child and sibling");
    "#,
    );
}

#[test]
fn html_direction_tracks_text_controls_and_isolation() {
    check(
        r#"
    const box=document.createElement('div');
    document.body.appendChild(box);
    document.dir='RTL';
    assert(document.dir==='rtl' && box.matches(':dir(rtl)'), 'document direction');
    box.dir='auto'; box.textContent='@123!';
    assert(box.matches(':dir(ltr)'), 'neutral text defaults to ltr');
    document.dir='ltr';
    box.dir='auto';
    box.innerHTML='<bdi>A</bdi><span dir=ltr>B</span><i>123 א</i>';
    assert(box.matches(':dir(RTL)') && box.matches(':has(i:dir(rtl))'), 'first strong');
    box.lastChild.innerText='abc\r\n<br>\n';
    assert(box.matches(':dir(ltr)') && box.lastChild.innerHTML==='abc<br>&lt;br&gt;<br>', 'literal and breaks');
    assert(box.lastChild.innerText==='abc\n<br>\n', 'breaks');
    assert(!box.matches(':dir(auto)') && raises('SyntaxError',()=>box.matches(':dir("ltr")')), 'syntax');
    box.innerHTML='<input dir=auto>';
    box.firstChild.value='23 العربية';
    assert(box.firstChild.matches(':dir(rtl)'), 'live value');
    "#,
    );
}

#[test]
fn inner_text_collects_visible_descendants_in_document_order() {
    check(
        r#"
        const box = document.createElement('div');
        document.body.appendChild(box);
        box.innerHTML = '<style>.concealed {display:none}</style>' +
            '<script type="text/plain">script contents</script><noscript>fallback</noscript>' +
            ' First  <span> part </span><span class=concealed>secret</span>' +
            '<p style="text-transform:uppercase">next</p>' +
            '<div style="visibility:hidden">hidden<span style="visibility:visible">shown</span></div>' +
            '<br>last';
        assert(box.innerText === 'First part\n\nNEXT\n\nshown\nlast', JSON.stringify(box.innerText));
        const concealed = box.querySelector('.concealed');
        assert(concealed.innerText === 'secret' && box.textContent.includes('script contents'),
            'text of a hidden root and raw textContent');
        concealed.className = '';
        assert(box.innerText.startsWith('First part secret'), 'style mutation');
        box.remove();
        assert(box.innerText === box.textContent, 'detached fallback');
        "#,
    );
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn webgl_tracks_attachment_lifetime_and_context_ownership() {
    check(
        r#"
    const gl=document.createElement('canvas').getContext('webgl2');
    const other=document.createElement('canvas').getContext('webgl');
    const p=gl.createProgram(), v=gl.createShader(gl.VERTEX_SHADER);
    assert(gl.isShader(v) && gl.isProgram(p) && !other.isProgram(p) && !other.isShader(v), 'owner');
    gl.attachShader(p,v);
    gl.attachShader(p,v);
    assert(gl.getError()===gl.INVALID_OPERATION && gl.getProgramParameter(p,gl.ATTACHED_SHADERS)===1,'duplicate');
    gl.deleteShader(v);
    assert(gl.getShaderParameter(v,gl.DELETE_STATUS) && gl.isShader(v),'pending');
    gl.detachShader(p,v);
    assert(!gl.isShader(v) && gl.getProgramParameter(p,gl.ATTACHED_SHADERS)===0,'detach');
    const f=gl.createShader(gl.FRAGMENT_SHADER);
    gl.attachShader(p,f);
    gl.deleteShader(f);
    gl.deleteProgram(p);
    gl.deleteProgram(p);
    assert(!gl.isProgram(p) && !gl.isShader(f) && gl.getError()===gl.NO_ERROR, 'delete');
    "#,
    );
}

#[test]
fn bidi_properties_preserve_valid_values_across_invalid_writes() {
    check(
        r#"
        const node = document.createElement('span');
        document.body.appendChild(node);
        node.style.direction = 'rtl';
        node.style.unicodeBidi = 'isolate-override';
        node.style.unicodeBidi = 'wrong';
        const style = getComputedStyle(node);
        assert(style.unicodeBidi === 'isolate-override', 'override');
        assert(style.direction === 'rtl', 'direction');
    "#,
    );
}

#[test]
fn element_scrolling_clamps_preserves_axes_and_coalesces_scroll_events() {
    let mut page = ScriptPage::parse(
        r#"<!doctype html><body>
        <div id="box" style="width:100px;height:80px;overflow:auto">
            <div id="content" style="width:300px;height:500px">item</div>
        </div></body>"#,
        Limits::default(),
    );
    assert_eq!(page.evaluate(r#"
        var box = document.getElementById("box");
        var content = document.getElementById("content");
        var start = content.getBoundingClientRect();
        var events = 0;
        box.addEventListener("scroll", function(e){ if (!e.bubbles && e.target === box) events++; });
        var ok = box.scrollLeft === 0 && box.scrollTop === 0;
        box.scrollTop = 25.5;
        box.scrollTo({left: 35});
        box.scrollBy(5, 4.5);
        var moved = content.getBoundingClientRect();
        ok && events === 0 && box.scrollLeft === 40 && box.scrollTop === 30 &&
           start.left - moved.left === 40 && start.top - moved.top === 30 &&
           document.scrollingElement === document.documentElement;
    "#).unwrap(), Value::Boolean(true));
    assert!(page.poll_timer());
    assert_eq!(
        page.evaluate(
            r#"
        var count = events;
        box.scrollTop = 10000;
        var clamped = box.scrollTop === box.scrollHeight - box.clientHeight;
        box.scroll(-20, Infinity);
        count === 1 && clamped && box.scrollLeft === 0 && box.scrollTop === 0;
    "#
        )
        .unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn shadow_layout_distributes_slots_without_leaking_selectors_or_dom_access() {
    check(
        r#"
        const outside = document.createElement("style");
        outside.textContent = "body {margin:0} .inner {width:400px} .light {height:12px}";
        document.head.append(outside);
        const host = document.createElement("div");
        document.body.append(host);
        const light = document.createElement("div");
        light.className = "light";
        light.setAttribute("slot","main");
        host.append(light);
        const root = host.attachShadow({mode:"closed"});
        root.innerHTML = '<style>:host {display:block;width:240px}.inner {width:50%}.light {height:200px}</style><div class="inner"><slot name="main"><div style="height:20px"></div></slot></div>';
        const inner = root.querySelector(".inner");
        assert(host.shadowRoot === null && !document.querySelector(".inner") &&
            host.firstChild === light && light.parentNode === host, "separate DOM trees");
        assert(host.clientWidth === 240 && inner.clientWidth === 120, "shadow sizes " + host.clientWidth + " " + inner.clientWidth);
        assert(getComputedStyle(inner).display === "block" && light.clientHeight === 12 &&
            host.clientHeight === 12, "distributed child height " + host.clientHeight);
        light.setAttribute("slot","other");
        assert(host.clientHeight === 20 && light.clientHeight === 0, "unassigned node and fallback");
    "#,
    );
}

#[test]
fn mouse_offsets_are_relative_to_the_targets_padding_edge_while_dispatching() {
    check(
        r#"
        const div = document.createElement("div");
        div.style.cssText = "position:absolute;left:40px;top:20px;border:2px solid black;width:120px;height:80px";
        document.body.append(div);
        const mouse = new MouseEvent("mousemove", {clientX:52, clientY:42});
        let coords;
        div.addEventListener("mousemove", event => {
            coords = [event.offsetX, event.offsetY, event.pageX, event.pageY].join();
        });
        div.dispatchEvent(mouse);
        assert(coords === "10,20,52,42", "coordinates " + coords);
        assert(mouse.offsetX === mouse.pageX && mouse.offsetY === mouse.pageY, "outside dispatch");
    "#,
    );
}

#[test]
fn document_all_is_falsy_callable_and_live() {
    check(
        r#"
        let all = document.all;
        assert(all === document.all && all instanceof HTMLAllCollection, "identity");
        assert(!all && typeof all === "undefined" && all == null && all !== null, "legacy equality");
        assert((all ?? 9) === all && all(0) === document.documentElement, "access");
        assert(all() === null && all.item(undefined) === null && all[""] === undefined, "missing");
        assert(raises("TypeError", () => new all()), "not a constructor");
        let a = document.createElement("a");
        let b = document.createElement("img");
        a.setAttribute("name", "group");
        b.id = "group";
        document.body.append(a,b);
        let group = all.group;
        assert(group instanceof HTMLCollection && group.length === 2, "named group");
        a.remove();
        assert(group.length === 1 && group[0] === b, "live");
        assert(all("group") === b && all.namedItem("group") === b, "single name");
        b.id = "0";
        assert(all[0] === document.documentElement && all.namedItem("0") === b, "numeric name");
    "#,
    );
}

#[test]
fn removing_a_filter_candidate_preserves_the_returned_node() {
    check(
        r#"
        const root = document.createElement("div");
        const removed = root.appendChild(document.createElement("span"));
        const after = root.appendChild(document.createTextNode("next"));
        const it = document.createNodeIterator(root, 0xffffffff, node => {
            if (node === removed) removed.remove();
            return NodeFilter.FILTER_ACCEPT;
        });
        assert(it.nextNode() === root && it.nextNode() === removed, "filtered node");
        assert(it.referenceNode === root && it.nextNode() === after, "live position");
        const range = document.createRange();
        range.selectNode(after);
        assert(range.startOffset === 0 && range.endOffset === 1, "text sibling offset");
    "#,
    );
}

#[test]
fn traversal_distinguishes_callback_functions_and_objects() {
    check(
        r#"
        const root = document.createElement('div');
        const child = root.appendChild(document.createTextNode('x'));
        const filter = { acceptNode() { return this === filter ? 1 : 2; } };
        function accept() { 'use strict'; return this === undefined ? 1 : 2; }
        assert(document.createTreeWalker(root, 4, accept).nextNode() === child, 'strict filter');
        assert(document.createNodeIterator(root, 4, filter).nextNode() === child, 'filter object');
    "#,
    );
}
