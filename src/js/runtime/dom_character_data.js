(function () {
    'use strict';

    function define(object, name, value) {
        Object.defineProperty(object, name, {
            value: value,
            writable: true,
            enumerable: false,
            configurable: true
        });
    }

    // `Text`, `Comment`, `CharacterData` and the element interfaces are created
    // natively; this prelude adds the data manipulation surface that sites and
    // editors use on text nodes.
    var text = Text.prototype;
    var characterData = Object.getPrototypeOf(text);

    function content(node) {
        var value = node.data;
        return value === null || value === undefined ? '' : String(value);
    }

    function offset(value, length) {
        var number = Number(value);
        if (number !== number) number = 0;
        number = number < 0 ? Math.ceil(number) : Math.floor(number);
        if (number < 0 || number > length) throw new RangeError('The offset is not valid');
        return number;
    }

    function count(value) {
        var number = Number(value);
        if (number !== number) return 0;
        number = number < 0 ? Math.ceil(number) : Math.floor(number);
        return number < 0 ? 0 : number;
    }

    Object.defineProperty(characterData, 'length', {
        get: function () {
            return content(this).length;
        },
        enumerable: false,
        configurable: true
    });

    define(characterData, 'appendData', function appendData(data) {
        this.data = content(this) + String(data);
    });

    define(characterData, 'insertData', function insertData(position, data) {
        var value = content(this);
        var index = offset(position, value.length);
        this.data = value.slice(0, index) + String(data) + value.slice(index);
    });

    define(characterData, 'deleteData', function deleteData(position, length) {
        var value = content(this);
        var index = offset(position, value.length);
        this.data = value.slice(0, index) + value.slice(index + count(length));
    });

    define(characterData, 'replaceData', function replaceData(position, length, data) {
        var value = content(this);
        var index = offset(position, value.length);
        this.data = value.slice(0, index) + String(data) + value.slice(index + count(length));
    });

    define(characterData, 'substringData', function substringData(position, length) {
        var value = content(this);
        var index = offset(position, value.length);
        return value.slice(index, index + count(length));
    });

    define(text, 'splitText', function splitText(position) {
        var value = content(this);
        var index = offset(position, value.length);
        var tail = document.createTextNode(value.slice(index));
        Object.setPrototypeOf(tail, Object.getPrototypeOf(this));
        this.data = value.slice(0, index);
        if (this.parentNode) {
            this.parentNode.insertBefore(tail, this.nextSibling);
        }
        return tail;
    });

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