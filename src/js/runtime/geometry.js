// Geometry Interfaces. Store matrices column-major as specified for the
// m11...m44 attributes, typed arrays, and CSS matrix3d().
(() => {
  'use strict';
  const define = (o, k, v) => Object.defineProperty(o, k, {
    configurable: true, writable: true, value: v
  });
  const publish = C => {
    define(globalThis, C.name, C);
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
  };
  const dict = v => {
    if (v == null) return {};
    if (typeof v !== 'object' && typeof v !== 'function') throw new TypeError('Expected a dictionary');
    return v;
  };
  const slots = new WeakMap();
  const data = (self, brand) => {
    const d = slots.get(self);
    if (!d || d.brand !== brand) throw new TypeError('Illegal invocation');
    return d;
  };
  const attribute = (C, name, get, set) => Object.defineProperty(C.prototype, name,
      {get, set, configurable: true, enumerable: true});

  class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) {
      slots.set(this, {brand: 'rect', x: +x, y: +y, width: +width, height: +height});
    }
    static fromRect(rect = {}) {
      const {x, y, width, height} = dict(rect);
      return new DOMRectReadOnly(x, y, width, height);
    }
    get left() { const v = data(this, 'rect'); return Math.min(v.x, v.x + v.width); }
    get right() { const v = data(this, 'rect'); return Math.max(v.x, v.x + v.width); }
    get top() { const v = data(this, 'rect'); return Math.min(v.y, v.y + v.height); }
    get bottom() { const v = data(this, 'rect'); return Math.max(v.y, v.y + v.height); }
    toJSON() {
      const v = data(this, 'rect');
      return {x: v.x, y: v.y, width: v.width, height: v.height,
              top: this.top, right: this.right, bottom: this.bottom, left: this.left};
    }
  }
  class DOMRect extends DOMRectReadOnly {
    static fromRect(rect = {}) {
      const {x, y, width, height} = dict(rect);
      return new DOMRect(x, y, width, height);
    }
  }
  for (const name of ['x','y','width','height']) {
    const get = function() { return data(this, 'rect')[name]; };
    attribute(DOMRectReadOnly, name, get);
    attribute(DOMRect, name, get, function(value) { data(this, 'rect')[name] = +value; });
  }
  class DOMQuad {
    constructor(p1 = {}, p2 = {}, p3 = {}, p4 = {}) {
      slots.set(this, { brand: 'quad', points: [p1,p2,p3,p4].map(v => DOMPoint.fromPoint(dict(v))) });
    }
    get p1() { return data(this, 'quad').points[0]; }
    get p2() { return data(this, 'quad').points[1]; }
    get p3() { return data(this, 'quad').points[2]; }
    get p4() { return data(this, 'quad').points[3]; }
    static fromRect(rect = {}) {
      const {x,y,width,height} = DOMRect.fromRect(rect);
      return new DOMQuad({x,y}, {x:x+width,y}, {x:x+width,y:y+height}, {x,y:y+height});
    }
    static fromQuad(quad = {}) {
      const {p1,p2,p3,p4} = dict(quad);
      return new DOMQuad(p1,p2,p3,p4);
    }
    getBounds() {
      const p = data(this, 'quad').points;
      const xs = p.map(v => v.x), ys = p.map(v => v.y);
      const x = Math.min(...xs), y = Math.min(...ys);
      return new DOMRect(x, y, Math.max(...xs)-x, Math.max(...ys)-y);
    }
    toJSON() { return {p1: this.p1, p2: this.p2, p3: this.p3, p4: this.p4}; }
  }

  const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
  const aliases = [0,1,4,5,12,13];
  const keys = identity.map((_, i) => 'm' + (1 + Math.floor(i/4)) + (1 + i%4));
  const matrix = target => data(target, 'matrix');
  const set = (target, values, two) => {
    slots.set(target, {brand:'matrix', values, two});
    return target;
  };
  const copy = (to, from) => {
    const m = matrix(from);
    return set(to, m.values.slice(), m.two);
  };
  const from = (target, init) => {
    init = dict(init);
    const values = identity.slice();
    const short = {};
    for (let i = 0; i < 6; i++) {
      const v = init['abcdef'[i]];
      if (v !== undefined) short[aliases[i]] = +v;
    }
    const two = init.is2D;
    let flat = true;
    for (let i = 0; i < 16; i++) {
      const long = init[keys[i]], alias = short[i];
      if (long !== undefined) {
        values[i] = +long;
        if (alias !== undefined && values[i] !== alias && !(Number.isNaN(values[i]) && Number.isNaN(alias)))
          throw new TypeError('Inconsistent matrix aliases');
      } else if (alias !== undefined) values[i] = alias;
      if (!aliases.includes(i) && values[i] !== identity[i]) flat = false;
    }
    if (two && !flat) throw new TypeError('Invalid 2D matrix');
    return set(target, values, two === undefined ? flat : Boolean(two));
  };
  const syntax = () => { throw new DOMException('Invalid transform list', 'SyntaxError'); };
  const seq = (target, values) => {
    if (values.length === 16) return set(target, values, false);
    if (values.length !== 6) syntax();
    const m = identity.slice();
    for (let i = 0; i < 6; i++) m[aliases[i]] = values[i];
    return set(target, m, true);
  };
  const mul = (target, a, b) => {
    const out = [];
    for (let c = 0; c < 16; c += 4) for (let r = 0; r < 4; r++)
      out.push(a.values[r]*b.values[c] + a.values[r+4]*b.values[c+1] +
               a.values[r+8]*b.values[c+2] + a.values[r+12]*b.values[c+3]);
    return set(target, out, a.two && b.two);
  };
  const append = (target, values, two) => mul(target, matrix(target), {values,two});
  const parse = (target, text) => {
    const value = text.trim();
    if (!value || value.toLowerCase() === 'none') return set(target, identity.slice(), true);
    if (typeof document === 'undefined') throw new TypeError('A transform string needs a document');
    const el = document.createElement('div');
    el.style.transform = text;
    if (!el.style.transform) syntax();
    // A disconnected element has no resolved style. Parse the component
    // list here and reject relative lengths, which need a layout box.
    const temp = new DOMMatrix();
    let rest = value;
    while (rest.length) {
      const f = /^([a-z0-9]+)\(([^()]*)\)\s*/i.exec(rest);
      if (!f) syntax();
      rest = rest.slice(f[0].length);
      const name = f[1].toLowerCase();
      const nums = f[2].split(',').map(t => {
        const m = /^([+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:e[+-]?[0-9]+)?)([a-z]*)$/i.exec(t.trim());
        if (!m) syntax();
        const ratio = {px:1, in:96, cm:96/2.54, mm:96/25.4, pt:4/3, pc:16, q:96/101.6,
                       deg:1, rad:180/Math.PI, grad:0.9, turn:360};
        const unit = m[2].toLowerCase();
        if (unit && !Object.hasOwn(ratio, unit)) syntax();
        return Number(m[1]) * (unit ? ratio[unit] : 1);
      });
      const [a,b] = nums;
      if (name === 'matrix' || name === 'matrix3d') temp.multiplySelf(new DOMMatrix(nums));
      else if (name === 'translate' || name === 'translate3d') temp.translateSelf(...nums);
      else if (name === 'translatex') temp.translateSelf(a,0);
      else if (name === 'translatey') temp.translateSelf(0,a);
      else if (name === 'scale' || name === 'scale3d') temp.scaleSelf(...nums);
      else if (name === 'scalex') temp.scaleSelf(a,1);
      else if (name === 'scaley') temp.scaleSelf(1,a);
      else if (name === 'rotate' || name === 'rotatez') temp.rotateSelf(a);
      else if (name === 'skewx') temp.skewXSelf(a);
      else if (name === 'skewy') temp.skewYSelf(a);
      else if (name === 'skew') temp.multiplySelf(new DOMMatrix([1,Math.tan((b || 0)*Math.PI/180), Math.tan(a*Math.PI/180),1,0,0]));
      else syntax();
      if (name.endsWith('3d') || name === 'rotatez') matrix(temp).two = false;
    }
    return copy(target, temp);
  };
  class DOMMatrixReadOnly {
    constructor(init = undefined) {
      if (init === undefined) set(this, identity.slice(), true);
      else if (init != null && typeof init[Symbol.iterator] === 'function' && typeof init !== 'string')
        seq(this, Array.from(init, value => +value));
      else parse(this, String(init));
    }
    static fromMatrix(init = {}) { return from(new DOMMatrixReadOnly(), init); }
    get is2D() { return matrix(this).two; }
    get isIdentity() { return matrix(this).values.every((v,i) => v === identity[i]); }
    multiply(other = {}) { return copy(new DOMMatrix(), this).multiplySelf(other); }
    translate(tx = 0, ty = 0, tz = 0) { return copy(new DOMMatrix(), this).translateSelf(tx, ty, tz); }
    scale(...args) { return copy(new DOMMatrix(), this).scaleSelf(...args); }
    scaleNonUniform(x = 1, y = 1) { return this.scale(x,y); }
    scale3d(...args) { return copy(new DOMMatrix(), this).scale3dSelf(...args); }
    rotate(...args) { return copy(new DOMMatrix(), this).rotateSelf(...args); }
    rotateFromVector(...args) { return copy(new DOMMatrix(), this).rotateFromVectorSelf(...args); }
    rotateAxisAngle(...args) { return copy(new DOMMatrix(), this).rotateAxisAngleSelf(...args); }
    skewX(x = 0) { return copy(new DOMMatrix(), this).skewXSelf(x); }
    skewY(y = 0) { return copy(new DOMMatrix(), this).skewYSelf(y); }
    flipX() { return this.scale(-1,1); }
    flipY() { return this.scale(1,-1); }
    inverse() { return copy(new DOMMatrix(), this).invertSelf(); }
    transformPoint(point = {}) { return DOMPoint.fromPoint(dict(point)).matrixTransform(this); }
    toFloat32Array() { return new Float32Array(matrix(this).values); }
    toFloat64Array() { return new Float64Array(matrix(this).values); }
    toJSON() {
      const result = {};
      for (const key of ['a','b','c','d','e','f', ...keys,'is2D','isIdentity']) result[key] = this[key];
      return result;
    }
    toString() {
      const m = matrix(this);
      if (!m.values.every(Number.isFinite)) throw new DOMException('Non-finite matrix', 'InvalidStateError');
      return m.two ? 'matrix(' + aliases.map(i => m.values[i]).join(', ') + ')' :
                     'matrix3d(' + m.values.join(', ') + ')';
    }
  }
  class DOMMatrix extends DOMMatrixReadOnly {
    static fromMatrix(init = {}) { return from(new DOMMatrix(), init); }
    multiplySelf(other = {}) { return mul(this, matrix(this), matrix(DOMMatrix.fromMatrix(other))); }
    preMultiplySelf(other = {}) { return mul(this, matrix(DOMMatrix.fromMatrix(other)), matrix(this)); }
    translateSelf(x = 0, y = 0, z = 0) {
      const t = identity.slice();
      t[12] = +x; t[13] = +y; t[14] = +z;
      return append(this, t, t[14] === 0);
    }
    scaleSelf(x = 1, y = undefined, z = 1, ox = 0, oy = 0, oz = 0) {
      const s = identity.slice();
      s[0] = +x; s[5] = y === undefined ? s[0] : +y; s[10] = +z;
      this.translateSelf(ox,oy,oz);
      append(this, s, s[10] === 1);
      return this.translateSelf(-ox,-oy,-oz);
    }
    scale3dSelf(scale = 1, x = 0, y = 0, z = 0) { return this.scaleSelf(scale,scale,scale,x,y,z); }
    rotateSelf(x = 0, y = undefined, z = undefined) {
      if (y === undefined && z === undefined) return this.rotateAxisAngleSelf(0,0,1,x);
      return this.rotateAxisAngleSelf(0,0,1,z).rotateAxisAngleSelf(0,1,0,y).rotateAxisAngleSelf(1,0,0,x);
    }
    rotateFromVectorSelf(x = 0, y = 0) {
      return this.rotateSelf(Math.atan2(+y,+x) * 180/Math.PI);
    }
    rotateAxisAngleSelf(x = 0, y = 0, z = 0, angle = 0) {
      x = +x; y = +y; z = +z; angle = +angle;
      const len = Math.hypot(x,y,z);
      if (len === 0 || angle === 0) return this;
      x /= len; y /= len; z /= len;
      const t = angle * Math.PI / 180, c = Math.cos(t), s = Math.sin(t), k = 1-c;
      return append(this, [
        x*x*k+c, y*x*k+z*s, z*x*k-y*s, 0,
        x*y*k-z*s, y*y*k+c, z*y*k+x*s, 0,
        x*z*k+y*s, y*z*k-x*s, z*z*k+c, 0,
        0,0,0,1
      ], x === 0 && y === 0);
    }
    skewXSelf(angle = 0) {
      const m = identity.slice(); m[4] = Math.tan(+angle*Math.PI/180);
      return append(this, m, true);
    }
    skewYSelf(angle = 0) {
      const m = identity.slice(); m[1] = Math.tan(+angle*Math.PI/180);
      return append(this, m, true);
    }
    invertSelf() {
      const m = matrix(this);
      // Gauss-Jordan elimination with partial pivoting.
      const rows = [0,1,2,3].map(r => [m.values[r],m.values[r+4],m.values[r+8],m.values[r+12],
                                     ...identity.slice(r*4, r*4+4)]);
      for (let i = 0; i < 4; i++) {
        let pivot = i;
        for (let j = i+1; j < 4; j++) if (Math.abs(rows[j][i]) > Math.abs(rows[pivot][i])) pivot = j;
        const tmp = rows[i]; rows[i] = rows[pivot]; rows[pivot] = tmp;
        const div = rows[i][i];
        if (div === 0 || !Number.isFinite(div)) return set(this, identity.map(() => NaN), false);
        for (let j = 0; j < 8; j++) rows[i][j] /= div;
        for (let r = 0; r < 4; r++) if (r !== i) {
          const mult = rows[r][i];
          for (let j = 0; j < 8; j++) rows[r][j] -= mult * rows[i][j];
        }
      }
      return set(this, identity.map((_,i) => rows[i%4][4+Math.floor(i/4)]), m.two);
    }
    setMatrixValue(text) {
      if (!arguments.length) throw new TypeError('Missing transform');
      return parse(this, String(text));
    }
  }
  for (const C of [DOMMatrixReadOnly, DOMMatrix]) {
    for (const A of [Float32Array, Float64Array]) {
      define(C, 'from' + A.name, function(array) {
        if (!(array instanceof A)) throw new TypeError('Expected ' + A.name);
        return new C(array);
      });
    }
  }
  function member(name, i) {
    const get = function() { return matrix(this).values[i]; };
    attribute(DOMMatrixReadOnly, name, get);
    attribute(DOMMatrix, name, get, function(value) {
      const m = matrix(this);
      m.values[i] = +value;
      if (!aliases.includes(i) && m.values[i] !== identity[i]) m.two = false;
    });
  }
  keys.forEach(member);
  aliases.forEach((i,j) => member('abcdef'[j], i));
  [DOMRectReadOnly, DOMRect, DOMQuad, DOMMatrixReadOnly, DOMMatrix].forEach(publish);
  return (x,y,w,h,readonly) => readonly ? new DOMRectReadOnly(x,y,w,h) : new DOMRect(x,y,w,h);
})();
