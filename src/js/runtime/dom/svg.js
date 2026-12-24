((native) => {
  'use strict';
  const define = (target, name, value) => Object.defineProperty(target, name, {value, writable: true, enumerable: true, configurable: true});
  const getter = (target, name, get) => Object.defineProperty(target, name, {get, enumerable: true, configurable: true});
  const query = (operation, subject, ...extra) => native(20 + operation, subject, ...extra);
  const matrix = values => values && new DOMMatrix(values);
  const Graphics = SVGGraphicsElement.prototype;
  const Geometry = SVGGeometryElement.prototype;
  const Root = SVGSVGElement.prototype;
  const TextContent = SVGTextContentElement.prototype;

  // Lengths in the units of the attribute. `value` is in user units.
  const factors = {'': 1, px: 1, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, pt: 4 / 3, pc: 16};
  const units = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'];
  class SVGLength {
    #owner; #name; #axis; #initial;
    constructor(owner, name, axis, initial) { this.#owner = owner; this.#name = name; this.#axis = axis; this.#initial = initial; }
    #parts() {
      const text = this.#owner.getAttribute(this.#name) ?? this.#initial;
      const found = /^\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)\s*([a-z%]*)\s*$/i.exec(text);
      return found ? [Number(found[1]), found[2].toLowerCase()] : [0, ''];
    }
    #scale(unit) {
      if (unit === '%') {
        const viewport = this.#owner.ownerSVGElement;
        let size = [innerWidth, innerHeight];
        if (viewport) {
          const box = viewport.viewBox.baseVal;
          size = box && box.width ? [box.width, box.height] : [viewport.clientWidth, viewport.clientHeight];
        } else if (this.#owner.parentElement) size = [this.#owner.parentElement.clientWidth, this.#owner.parentElement.clientHeight];
        return (this.#axis === 2 ? Math.hypot(...size) / Math.SQRT2 : size[this.#axis]) / 100;
      }
      if (unit === 'em' || unit === 'ex') return parseFloat(getComputedStyle(this.#owner).fontSize) * (unit === 'em' ? 1 : 0.5);
      return factors[unit] ?? 1;
    }
    get unitType() { return Math.max(1, units.indexOf(this.#parts()[1], 1)); }
    get value() { const [number, unit] = this.#parts(); return number * this.#scale(unit); }
    set value(value) { const [, unit] = this.#parts(); this.valueInSpecifiedUnits = Number(value) / this.#scale(unit); }
    get valueInSpecifiedUnits() { return this.#parts()[0]; }
    set valueInSpecifiedUnits(value) { this.#owner.setAttribute(this.#name, Number(value) + this.#parts()[1]); }
    get valueAsString() { return this.#parts().join(''); }
    set valueAsString(value) { this.#owner.setAttribute(this.#name, value); }
    newValueSpecifiedUnits(type, value) { this.#owner.setAttribute(this.#name, Number(value) + (units[type] || '')); }
    convertToSpecifiedUnits(type) { this.newValueSpecifiedUnits(type, this.value / this.#scale(units[type] || '')); }
  }
  class SVGAnimatedLength {
    #length;
    constructor(length) { this.#length = length; }
    get baseVal() { return this.#length; }
    get animVal() { return this.#length; }
  }
  for (const [name, value] of ['UNKNOWN', 'NUMBER', 'PERCENTAGE', 'EMS', 'EXS', 'PX', 'CM', 'MM', 'IN', 'PT', 'PC'].entries()) {
    define(SVGLength, 'SVG_LENGTHTYPE_' + value, name);
    define(SVGLength.prototype, 'SVG_LENGTHTYPE_' + value, name);
  }

  // One object per element and attribute, as pages compare and keep them.
  const cache = new WeakMap();
  const cached = (element, name, make) => {
    let entries = cache.get(element);
    if (!entries) cache.set(element, entries = new Map());
    if (!entries.has(name)) entries.set(name, make());
    return entries.get(name);
  };
  const lengths = (interfaces, entries) => {
    for (const type of interfaces) for (const [name, axis, initial = '0'] of entries) {
      getter(globalThis[type].prototype, name, function() {
        return cached(this, name, () => new SVGAnimatedLength(new SVGLength(this, name, axis, initial)));
      });
    }
  };
  const place = [['x', 0], ['y', 1]], extent = [['width', 0], ['height', 1]];
  lengths(['SVGRectElement'], [...place, ...extent, ['rx', 0], ['ry', 1]]);
  lengths(['SVGSVGElement'], [...place, ['width', 0, '100%'], ['height', 1, '100%']]);
  lengths(['SVGImageElement', 'SVGUseElement', 'SVGForeignObjectElement'], [...place, ...extent]);
  lengths(['SVGCircleElement'], [['cx', 0], ['cy', 1], ['r', 2]]);
  lengths(['SVGEllipseElement'], [['cx', 0], ['cy', 1], ['rx', 0], ['ry', 1]]);
  lengths(['SVGLineElement'], [['x1', 0], ['y1', 1], ['x2', 0], ['y2', 1]]);

  class SVGAnimatedString {
    #element; #read; #write;
    constructor(element, read, write) { this.#element = element; this.#read = read; this.#write = write; }
    get baseVal() { return this.#read.call(this.#element); }
    set baseVal(value) { this.#write.call(this.#element, String(value)); }
    get animVal() { return this.baseVal; }
    toString() { return this.baseVal; }
  }
  for (const type of ['SVGAElement', 'SVGUseElement', 'SVGImageElement', 'SVGGradientElement', 'SVGPatternElement', 'SVGTextPathElement']) {
    getter(globalThis[type].prototype, 'href', function() {
      return cached(this, 'href', () => new SVGAnimatedString(this,
        function() { return this.getAttribute('href') ?? this.getAttribute('xlink:href') ?? ''; },
        function(value) { this.setAttribute('href', value); }));
    });
  }

  const numbers = text => (text || '').trim().split(/[\s,]+/).filter(Boolean).map(Number);
  class SVGAnimatedRect {
    #element;
    constructor(element) { this.#element = element; }
    get baseVal() {
      const element = this.#element, values = numbers(element.getAttribute('viewBox'));
      if (values.length !== 4 || values.some(Number.isNaN)) return element.hasAttribute('viewBox') ? null : new DOMRect();
      const rect = {};
      ['x', 'y', 'width', 'height'].forEach((name, index) => Object.defineProperty(rect, name, {
        enumerable: true,
        get: () => values[index],
        set(value) { values[index] = Number(value); element.setAttribute('viewBox', values.join(' ')); },
      }));
      return Object.setPrototypeOf(rect, DOMRect.prototype);
    }
    get animVal() { return this.baseVal; }
  }
  for (const type of ['SVGSVGElement', 'SVGSymbolElement', 'SVGPatternElement', 'SVGMarkerElement']) {
    getter(globalThis[type].prototype, 'viewBox', function() { return cached(this, 'viewBox', () => new SVGAnimatedRect(this)); });
  }

  // transform.baseVal reads and writes the attribute.
  const kinds = ['unknown', 'matrix', 'translate', 'scale', 'rotate', 'skewX', 'skewY'];
  const format = m => `matrix(${[m.a, m.b, m.c, m.d, m.e, m.f].join(' ')})`;
  class SVGTransform {
    #text = 'matrix(1 0 0 1 0 0)'; #changed = () => {};
    constructor(text, changed) { if (text) this.#text = text; if (changed) this.#changed = changed; }
    #set(text) { this.#text = text; this.#changed(); }
    get type() { return Math.max(0, kinds.indexOf(this.#text.split('(')[0].trim())); }
    get angle() { return this.type >= 4 ? numbers(this.#text.split('(')[1].replace(')', ''))[0] : 0; }
    get matrix() { return matrix(query(5, this.#text)) || new DOMMatrix(); }
    setMatrix(value) { this.#set(format(value)); }
    setTranslate(x, y) { this.#set(`translate(${+x} ${+y})`); }
    setScale(x, y) { this.#set(`scale(${+x} ${+y})`); }
    setRotate(angle, x, y) { this.#set(`rotate(${+angle} ${+x} ${+y})`); }
    setSkewX(angle) { this.#set(`skewX(${+angle})`); }
    setSkewY(angle) { this.#set(`skewY(${+angle})`); }
    toString() { return this.#text; }
  }
  kinds.forEach((name, index) => { define(SVGTransform, 'SVG_TRANSFORM_' + name.toUpperCase(), index); define(SVGTransform.prototype, 'SVG_TRANSFORM_' + name.toUpperCase(), index); });
  class SVGTransformList {
    #owner; #name; #text = null; #items = [];
    constructor(owner, name) { this.#owner = owner; this.#name = name; }
    #read() {
      const text = this.#owner.getAttribute(this.#name) || '';
      if (text !== this.#text) {
        this.#text = text;
        this.#items = query(5, text) ? (text.match(/[a-zA-Z]+\s*\([^)]*\)/g) || []).map(part => this.#adopt(part)) : [];
      }
      return this.#items;
    }
    #adopt(value) { return new SVGTransform(String(value), () => this.#write()); }
    #write() { this.#text = this.#items.join(' '); this.#owner.setAttribute(this.#name, this.#text); }
    #index(index) {
      index >>>= 0;
      if (index >= this.#read().length) throw new DOMException('Index out of range', 'IndexSizeError');
      return index;
    }
    get numberOfItems() { return this.#read().length; }
    get length() { return this.numberOfItems; }
    getItem(index) { return this.#read()[this.#index(index)]; }
    clear() { this.#read(); this.#items = []; this.#write(); }
    initialize(item) { this.clear(); return this.appendItem(item); }
    appendItem(item) { return this.insertItemBefore(item, this.numberOfItems); }
    insertItemBefore(item, index) {
      const items = this.#read(), own = this.#adopt(item);
      items.splice(Math.min(index >>> 0, items.length), 0, own);
      this.#write();
      return own;
    }
    replaceItem(item, index) { index = this.#index(index); const own = this.#adopt(item); this.#items[index] = own; this.#write(); return own; }
    removeItem(index) { index = this.#index(index); const [item] = this.#items.splice(index, 1); this.#write(); return item; }
    createSVGTransformFromMatrix(value) { return new SVGTransform(format(value)); }
    consolidate() {
      if (!this.numberOfItems) return null;
      const whole = matrix(query(5, this.#text));
      return this.initialize(new SVGTransform(format(whole)));
    }
    *[Symbol.iterator]() { yield* this.#read(); }
  }
  class SVGAnimatedTransformList {
    #list;
    constructor(list) { this.#list = list; }
    get baseVal() { return this.#list; }
    get animVal() { return this.#list; }
  }
  getter(Graphics, 'transform', function() { return cached(this, 'transform', () => new SVGAnimatedTransformList(new SVGTransformList(this, 'transform'))); });
  getter(SVGGradientElement.prototype, 'gradientTransform', function() { return cached(this, 'transform', () => new SVGAnimatedTransformList(new SVGTransformList(this, 'gradientTransform'))); });

  const viewport = element => {
    for (let parent = element.parentElement; parent && parent.namespaceURI === element.namespaceURI; parent = parent.parentElement) {
      if (parent.localName === 'svg') return parent;
      if (parent.localName === 'foreignObject') return null;
    }
    return null;
  };
  getter(SVGElement.prototype, 'ownerSVGElement', function() { return viewport(this); });
  getter(SVGElement.prototype, 'viewportElement', function() { return viewport(this); });
  getter(Graphics, 'nearestViewportElement', function() { return viewport(this); });
  getter(Graphics, 'farthestViewportElement', function() {
    let result = null;
    for (let next = viewport(this); next; next = viewport(next)) result = next;
    return result;
  });

  define(Graphics, 'getBBox', function getBBox() { return new DOMRect(...(query(0, this) || [])); });
  define(Graphics, 'getScreenCTM', function getScreenCTM() { return matrix(query(1, this)); });
  define(Graphics, 'getCTM', function getCTM() { return matrix(query(2, this)); });

  // Lengths of the flattened outline, kept until the shape changes.
  const measured = new WeakMap();
  const outline = element => {
    const key = Array.from(element.attributes, a => a.name + '=' + a.value).join('\n');
    let entry = measured.get(element);
    if (!entry || entry.key !== key) {
      const points = [];
      let total = 0;
      for (const polygon of query(3, element) || []) {
        for (let i = 0; i < polygon.length; i += 2) {
          if (i) total += Math.hypot(polygon[i] - polygon[i - 2], polygon[i + 1] - polygon[i - 1]);
          points.push([polygon[i], polygon[i + 1], total]);
        }
      }
      measured.set(element, entry = {key, points, total});
    }
    return entry;
  };
  define(Geometry, 'getTotalLength', function getTotalLength() { return outline(this).total; });
  define(Geometry, 'getPointAtLength', function getPointAtLength(distance) {
    if (!arguments.length) throw new TypeError('A distance is required');
    const {points, total} = outline(this);
    if (!points.length) throw new DOMException('The path is empty', 'InvalidStateError');
    distance = Math.min(Math.max(Number(distance) || 0, 0), total);
    let low = 0, high = points.length - 1;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (points[middle][2] < distance) low = middle + 1; else high = middle;
    }
    const to = points[low], from = points[low - 1];
    if (!from || to[2] === from[2]) return new DOMPoint(to[0], to[1]);
    const share = (distance - from[2]) / (to[2] - from[2]);
    return new DOMPoint(from[0] + (to[0] - from[0]) * share, from[1] + (to[1] - from[1]) * share);
  });
  const probe = (element, point, reach) => query(3, element, Number(point?.x) || 0, Number(point?.y) || 0, reach) === true;
  define(Geometry, 'isPointInFill', function isPointInFill(point) { return probe(this, point, null); });
  define(Geometry, 'isPointInStroke', function isPointInStroke(point) {
    return probe(this, point, (parseFloat(getComputedStyle(this).strokeWidth) || parseFloat(this.getAttribute('stroke-width')) || 1) / 2);
  });
  getter(Geometry, 'pathLength', function() {
    const element = this;
    return {get baseVal() { return Number(element.getAttribute('pathLength')) || 0; }, set baseVal(value) { element.setAttribute('pathLength', value); }, get animVal() { return this.baseVal; }};
  });

  define(TextContent, 'getComputedTextLength', function getComputedTextLength() { return query(4, this) || 0; });
  define(TextContent, 'getNumberOfChars', function getNumberOfChars() { return this.textContent.replace(/\s+/g, ' ').trim().length; });

  define(Root, 'createSVGPoint', function createSVGPoint() { return new DOMPoint(); });
  define(Root, 'createSVGRect', function createSVGRect() { return new DOMRect(); });
  define(Root, 'createSVGMatrix', function createSVGMatrix() { return new DOMMatrix(); });
  define(Root, 'createSVGTransform', function createSVGTransform() { return new SVGTransform(); });
  define(Root, 'createSVGTransformFromMatrix', function createSVGTransformFromMatrix(value) { return new SVGTransform(format(value)); });
  define(Root, 'createSVGNumber', function createSVGNumber() { return {value: 0}; });
  define(Root, 'getElementById', function getElementById(id) { return this.querySelector('#' + CSS.escape(id)); });
  define(Root, 'suspendRedraw', function suspendRedraw() { return 1; });
  define(Root, 'unsuspendRedraw', function unsuspendRedraw() {});
  define(Root, 'unsuspendRedrawAll', function unsuspendRedrawAll() {});
  define(Root, 'forceRedraw', function forceRedraw() {});

  const point = (x, y) => { const p = new DOMPoint(x, y); return p; };
  for (const type of ['SVGPolygonElement', 'SVGPolylineElement']) {
    getter(globalThis[type].prototype, 'points', function() {
      const values = numbers(this.getAttribute('points')), list = [];
      for (let i = 0; i + 1 < values.length; i += 2) list.push(point(values[i], values[i + 1]));
      define(list, 'numberOfItems', list.length);
      define(list, 'getItem', index => list[index]);
      return list;
    });
  }

  for (const type of [SVGLength, SVGAnimatedLength, SVGAnimatedString, SVGAnimatedRect, SVGTransform, SVGTransformList, SVGAnimatedTransformList]) {
    Object.defineProperty(type.prototype, Symbol.toStringTag, {value: type.name, configurable: true});
    Object.defineProperty(globalThis, type.name, {value: type, writable: true, enumerable: false, configurable: true});
  }
  for (const [old, current] of [['SVGMatrix', DOMMatrix], ['SVGPoint', DOMPoint], ['SVGRect', DOMRect]]) {
    Object.defineProperty(globalThis, old, {value: current, writable: true, enumerable: false, configurable: true});
  }
})
