(function () {
    'use strict';

    // `Text`, `Comment`, `CharacterData` and the element interfaces are created
    // natively; this prelude adds the data manipulation surface that sites and
    // editors use on text nodes.
    var text = Text.prototype;
    var characterData = Object.getPrototypeOf(text);

    function content(node) {
        var value = node.data;
        return value === null || value === undefined ? '' : String(value);
    }

    Object.defineProperty(characterData, 'length', {
        get: function () {
            return content(this).length;
        },
        enumerable: false,
        configurable: true
    });

    // substringData/appendData/insertData/deleteData/replaceData are native
    // (CharacterData in src/js/runtime/dom.rs) so their WebIDL argument checks
    // and IndexSizeError behaviour match the DOM standard.

    // splitText is native too: it moves live Range boundaries into the new
    // Text node before shortening the original data.
    Object.defineProperty(text, 'wholeText', {
        get: function () {
            var start = this;
            while (start.previousSibling && start.previousSibling.nodeType === 3) {
                start = start.previousSibling;
            }
            var parts = [];
            var node = start;
            while (node && node.nodeType === 3) {
                parts.push(content(node));
                node = node.nextSibling;
            }
            return parts.join('');
        },
        enumerable: false,
        configurable: true
    });
})();
