// CSS Typed OM. The host supplies the computed value before used-value
// resolution. Inline maps use the same live declaration as element.style.
((computed) => {
  'use strict';
  const define = (o, k, v) => Object.defineProperty(o, k,
      {value:v, configurable:true, writable:true});
  const publish = C => {
    define(globalThis, C.name, C);
    Object.defineProperty(C.prototype, Symbol.toStringTag, {value:C.name, configurable:true});
  };
  if (typeof CSS === 'undefined') define(globalThis, 'CSS', {});
  const namespace = CSS;
  const invalid = () => {throw new TypeError('Invalid CSS value');};
  const syntax = () => {throw new DOMException('Invalid CSS syntax', 'SyntaxError');};
  const needed = (args, n) => {if (args.length < n) invalid();};
  const finite = n => { n = +n; if (!Number.isFinite(n)) invalid(); return n; };
  const lower = s => String(s).toLowerCase();
  const secret = {};
  const slots = new WeakMap();
  const state = (o, type) => {
    const v = slots.get(o);
    if (!v || type && v.kind !== type) invalid();
    return v;
  };
  define(namespace, 'escape', function escape(text) {
    needed(arguments, 1);
    text = String(text);
    let result = '';
    for (let i = 0; i < text.length; i++) {
      const v = text.charCodeAt(i), ch = text[i];
      if (!v) result += '\uFFFD';
      else if (v < 32 || v === 127 || (v >= 48 && v <= 57 && (i === 0 || i === 1 && text[0] === '-')))
        result += '\\' + v.toString(16) + ' ';
      else if (ch === '-' && text.length === 1) result += '\\-';
      else if (v >= 128 || ch === '-' || ch === '_' || v >= 48 && v <= 57 ||
               v >= 65 && v <= 90 || v >= 97 && v <= 122) result += ch;
      else result += '\\' + ch;
    }
    return result;
  });

  class CSSStyleValue {
    constructor(key, kind, text, property) {
      if (key !== secret) invalid();
      slots.set(this, {kind, text, property});
    }
    static parse(property, text) {
      needed(arguments, 2);
      return parseValues(property, String(text), true)[0];
    }
    static parseAll(property, text) {
      needed(arguments, 2);
      return parseValues(property, String(text), true);
    }
    toString() { return state(this).text; }
  }
  class CSSImageValue extends CSSStyleValue {}
  class CSSKeywordValue extends CSSStyleValue {
    constructor(value) {
      super(secret, 'keyword');
      needed(arguments, 1);
      this.value = value;
    }
    get value() { return state(this, 'keyword').text; }
    set value(v) {
      const value = String(v);
      if (!value.length) invalid();
      state(this, 'keyword').text = value;
    }
  }

  const units = Object.create(null);
  const dimensions = ['length','angle','time','frequency','resolution','flex','percent'];
  const unit = (name, type, scale = 1, canonical = lower(name)) => {
    const key = lower(name);
    units[key] = {type, scale, canonical, name};
    const factory = function(value) {
      needed(arguments, 1);
      return new CSSUnitValue(value, key);
    };
    Object.defineProperty(factory, 'name', {value: name, configurable: true});
    define(namespace, name, factory);
  };
  const factor = (type, canonical, table) => {
    for (const name of Object.keys(table)) unit(name, type, table[name], canonical);
  };
  const unitInfo = u => units[lower(u)] || syntax();
  const convert = (n, from, to) => {
    const source = unitInfo(from), target = unitInfo(to);
    if (source.canonical !== target.canonical) invalid();
    return n * source.scale / target.scale;
  };
  function hint(type, key) {
    if (!key) return type;
    if (type.percentHint && type.percentHint !== key) invalid();
    const result = Object.assign({},type,{percentHint:key});
    if (result.percent) {
      result[key] = (result[key] || 0) + result.percent;
      delete result.percent;
    }
    return result;
  }
  function sumType(a,b) {
    const shared = a.percentHint || b.percentHint;
    a = hint(a, shared);
    b = hint(b, shared);
    if (dimensions.every(k => (a[k] || 0) === (b[k] || 0))) return Object.assign({}, a, b);
    if (!shared && (a.percent || b.percent)) {
      for (const key of dimensions) {
        if (key === 'percent' || !a[key] && !b[key]) continue;
        const x = hint(a,key), y = hint(b,key);
        if (dimensions.every(k => (x[k] || 0) === (y[k] || 0))) return Object.assign(x,y);
      }
    }
    invalid();
  }
  function productType(a,b) {
    const shared = a.percentHint || b.percentHint;
    const result = Object.assign({},hint(a,shared));
    b = hint(b, shared);
    for (const key of dimensions) {
      if (b[key] !== undefined) result[key] = (result[key] || 0) + b[key];
    }
    return result;
  }
  const numeric = v => v instanceof CSSNumericValue ? v : new CSSUnitValue(v, 'number');
  function equals(a, b) {
    if (a.constructor !== b.constructor) return false;
    if (a instanceof CSSUnitValue) return a.unit === b.unit && a.value === b.value;
    const x = state(a).items, y = state(b).items;
    return x.length === y.length && x.every((v,i) => equals(v,y[i]));
  }
  const negate = x => x instanceof CSSUnitValue ? new CSSUnitValue(-x.value,x.unit) :
      x instanceof CSSMathNegate ? x.value : new CSSMathNegate(x);
  function invert(x) {
    if (x instanceof CSSUnitValue && x.unit === 'number') {
      if (x.value === 0) throw new RangeError('Division by zero');
      return new CSSUnitValue(1/x.value,'number');
    }
    return x instanceof CSSMathInvert ? x.value : new CSSMathInvert(x);
  }
  function operation(first, rest, C) {
    const values = first instanceof C ? state(first).items.slice() : [first];
    values.push(...rest.map(numeric));
    if (values.length === 1) return values[0];
    if (values.every(v => v instanceof CSSUnitValue)) {
      const v = values.map(x => x.value);
      if (C === CSSMathProduct) {
        const others = values.filter(x => x.unit !== 'number');
        if (others.length < 2)
          return new CSSUnitValue(v.reduce((a,b)=>a*b), others.length ? others[0].unit : 'number');
      } else if (values.every(x => x.unit === values[0].unit)) {
        const n = C === CSSMathSum ? v.reduce((a,b)=>a+b) : C === CSSMathMin ? Math.min(...v) : Math.max(...v);
        return new CSSUnitValue(n,values[0].unit);
      }
    }
    return new C(...values);
  }

  // Convert a numeric tree into its sum of products. Each product carries
  // the exponents of its units. Relative units stay distinct until layout.
  function terms(value) {
    if (value instanceof CSSUnitValue) {
      const u = unitInfo(value.unit);
      const powers = {};
      if (u.canonical !== 'number') powers[u.canonical] = 1;
      return [{n:value.value*u.scale, powers}];
    }
    const model = state(value), lists = model.items.map(terms);
    if (model.kind === 'negate') return lists[0].map(t => ({n:-t.n, powers:t.powers}));
    if (model.kind === 'invert') {
      if (lists[0].length !== 1) invalid();
      const t = lists[0][0], powers = {};
      for (const k of Object.keys(t.powers)) powers[k] = -t.powers[k];
      return [{n:1/t.n, powers}];
    }
    if (model.kind === 'sum') return merge(lists.flat());
    if (model.kind === 'product') {
      let result = [{n:1, powers:{}}];
      for (const list of lists) {
        if (result.length * list.length > 4096) throw new RangeError('CSS calculation too large');
        const next = [];
        for (const a of result) for (const b of list) {
          const powers = Object.assign({}, a.powers);
          for (const k of Object.keys(b.powers)) {
            powers[k] = (powers[k] || 0) + b.powers[k];
            if (powers[k] === 0) delete powers[k];
          }
          next.push({n:a.n*b.n,powers});
        }
        result = merge(next);
      }
      return result;
    }
    if (lists.some(list=>list.length!==1) || merge(lists.flat()).length !== 1) invalid();
    const nums = lists.map(t=>t[0].n);
    const n = model.kind === 'min' ? Math.min(...nums) : model.kind === 'max' ? Math.max(...nums) :
        Math.max(nums[0], Math.min(nums[1],nums[2]));
    return [{n,powers:lists[0][0].powers}];
  }
  function merge(list) {
    const combined = new Map();
    for (const term of list) {
      const key = Object.keys(term.powers).sort().map(k=>k+':'+term.powers[k]).join(' ');
      const old = combined.get(key);
      if (old) old.n += term.n;
      else combined.set(key,{n:term.n,powers:term.powers});
    }
    return Array.from(combined.values());
  }
  function simple(term) {
    const keys = Object.keys(term.powers);
    if (keys.length === 0) return new CSSUnitValue(term.n,'number');
    if (keys.length !== 1 || term.powers[keys[0]] !== 1) invalid();
    return new CSSUnitValue(term.n, keys[0]);
  }
  class CSSNumericValue extends CSSStyleValue {
    static parse(input) {
      needed(arguments,1);
      return parseNumber(String(input));
    }
    add(...args) { return operation(this,args,CSSMathSum); }
    sub(...args) { return operation(this,args.map(numeric).map(negate),CSSMathSum); }
    mul(...args) { return operation(this,args,CSSMathProduct); }
    div(...args) { return operation(this,args.map(numeric).map(invert),CSSMathProduct); }
    min(...args) { return operation(this,args,CSSMathMin); }
    max(...args) { return operation(this,args,CSSMathMax); }
    equals(...args) { return args.map(numeric).every(v=>equals(this,v)); }
    to(unit) {
      needed(arguments,1);
      unit = lower(unit);
      unitInfo(unit);
      const list = terms(this);
      if (list.length !== 1) invalid();
      const only = simple(list[0]);
      return new CSSUnitValue(convert(only.value,only.unit,unit),unit);
    }
    toSum(...args) {
      const targets = args.map(lower);
      targets.forEach(unitInfo);
      const values = terms(this).map(simple);
      if (targets.length === 0) {
        values.sort((a,b)=>a.unit < b.unit ? -1 : a.unit > b.unit ? 1 : 0);
        return new CSSMathSum(...values);
      }
      const result = targets.map(unit => {
        let n = 0;
        for (let i=values.length-1; i>=0; i--) {
          const v = values[i];
          if (unitInfo(v.unit).canonical === unitInfo(unit).canonical) {
            n += convert(v.value, v.unit, unit);
            values.splice(i,1);
          }
        }
        return new CSSUnitValue(n,unit);
      });
      if (values.length) invalid();
      return new CSSMathSum(...result);
    }
    type() {return Object.assign({}, state(this).type);}
  }
  class CSSUnitValue extends CSSNumericValue {
    constructor(value, unit) {
      super(secret, 'unit');
      needed(arguments,2);
      value = finite(value);
      unit = lower(unit);
      if (!units[unit]) invalid();
      const v = state(this), dimension = units[unit].type;
      v.unit = unit;
      v.n = value;
      v.type = dimension ? {[dimension]:1} : {};
    }
    get value() {return state(this,'unit').n;}
    set value(n) {state(this,'unit').n = finite(n);}
    get unit() {return state(this,'unit').unit;}
    toString() {
      const u = this.unit;
      return String(this.value) + (u === 'number' ? '' : u === 'percent' ? '%' : unitInfo(u).name);
    }
  }
  class CSSNumericArray {
    constructor(k, values) {
      if (k !== secret) invalid();
      slots.set(this, {kind:'array', items:values});
      values.forEach((x,i) => Object.defineProperty(this, String(i), {enumerable:true, value:x}));
    }
    get length() {return state(this,'array').items.length;}
    [Symbol.iterator]() {return state(this,'array').items[Symbol.iterator]();}
    entries() {return state(this,'array').items.entries();}
    values() {return this[Symbol.iterator]();}
    keys() {return state(this,'array').items.keys();}
    forEach(callback, thisArg) {state(this,'array').items.forEach((v,i)=>callback.call(thisArg,v,i,this));}
  }
  class CSSMathValue extends CSSNumericValue {
    constructor(k, kind, args) {
      super(k, kind);
      if (!args.length) syntax();
      const v = state(this);
      v.items = args.map(numeric);
      v.array = new CSSNumericArray(secret, v.items);
      v.type = v.items.map(x=>x.type()).reduce(kind === 'product' ? productType : sumType);
      if (kind === 'invert') for (const key of dimensions) if (v.type[key]) v.type[key] *= -1;
    }
    get operator() {return state(this).kind;}
    toString() {return mathString(this,false);}
  }
  class CSSMathSum extends CSSMathValue {
    constructor(...args) {super(secret, 'sum', args);}
    get values() {return state(this,'sum').array;}
  }
  class CSSMathProduct extends CSSMathValue {
    constructor(...args) {super(secret, 'product', args);}
    get values() {return state(this,'product').array;}
  }
  class CSSMathMin extends CSSMathValue {
    constructor(...args) {super(secret, 'min', args);}
    get values() {return state(this,'min').array;}
  }
  class CSSMathMax extends CSSMathValue {
    constructor(...args) {super(secret, 'max', args);}
    get values() {return state(this,'max').array;}
  }
  class CSSMathClamp extends CSSMathValue {
    constructor(lo, value, hi) {needed(arguments,3); super(secret,'clamp',[lo,value,hi]);}
    get lower() {return state(this,'clamp').items[0];}
    get value() {return state(this,'clamp').items[1];}
    get upper() {return state(this,'clamp').items[2];}
  }
  class CSSMathNegate extends CSSMathValue {
    constructor(value) {needed(arguments,1); super(secret,'negate',[value]);}
    get value() {return state(this,'negate').items[0];}
  }
  class CSSMathInvert extends CSSMathValue {
    constructor(value) {needed(arguments,1); super(secret,'invert',[value]);}
    get value() {return state(this,'invert').items[0];}
  }
  function mathString(value, nested) {
    if (value instanceof CSSUnitValue) return String(value);
    const v = state(value);
    const args = v.items.map(x=>mathString(x,true));
    if (['min','max','clamp'].includes(v.kind)) return v.kind + '(' + args.join(', ') + ')';
    let body = '';
    if (v.kind === 'negate') body = '-' + args[0];
    else if (v.kind === 'invert') body = '1 / ' + args[0];
    else {
      body = args[0];
      for (let i=1; i<args.length; i++) {
        const x=v.items[i];
        if (v.kind === 'sum' && x instanceof CSSMathNegate) body += ' - ' + mathString(x.value,true);
        else if (v.kind === 'product' && x instanceof CSSMathInvert) body += ' / ' + mathString(x.value,true);
        else body += (v.kind === 'sum' ? ' + ' : ' * ') + args[i];
      }
    }
    return (nested ? '(' : 'calc(') + body + ')';
  }

  unit('number', null);
  unit('percent', 'percent');
  unit('fr', 'flex');
  factor('length','px',{px:1, cm:96/2.54, mm:96/25.4, Q:96/101.6, in:96, pt:4/3, pc:16});
  factor('angle','deg',{deg:1, grad:0.9, turn:360, rad:180/Math.PI});
  factor('time','s',{s:1, ms:0.001});
  factor('frequency','hz',{Hz:1, kHz:1000});
  factor('resolution','dppx',{dpi:1/96, dpcm:2.54/96, dppx:1});
  for (const u of 'em rem ex rex cap rcap ch rch ic ric lh rlh cqw cqh cqi cqb cqmin cqmax'.split(' ')) unit(u,'length');
  for (const prefix of ['','s','l','d']) for (const suffix of ['vw','vh','vi','vb','vmin','vmax'])
    unit(prefix + suffix,'length');

  [CSSStyleValue,CSSImageValue,CSSKeywordValue,CSSNumericValue,CSSUnitValue,CSSNumericArray,
   CSSMathValue,CSSMathSum,CSSMathProduct,CSSMathMin,CSSMathMax,CSSMathClamp,CSSMathNegate,CSSMathInvert].forEach(publish);

  // CSS math has different precedence and whitespace rules than JavaScript.
  // Consume the entire expression, keeping unresolved relative units in the tree.
  function parseNumber(source) {
    let s = source.trim();
    const eat = token => {
      if (!s.startsWith(token)) return false;
      s = s.slice(token.length).trimStart();
      return true;
    };
    function atomic(depth) {
      if (depth > 32) syntax();
      const num = /^[+-]?(?:[0-9]*\.[0-9]+|[0-9]+)(?:[eE][+-]?[0-9]+)?/.exec(s);
      if (num) {
        s = s.slice(num[0].length);
        const suffix = /^(?:[a-zA-Z]+|%)/.exec(s);
        const u = !suffix ? 'number' : suffix[0] === '%' ? 'percent' : lower(suffix[0]);
        if (!units[u] || suffix && (u === 'number' || suffix[0] !== '%' && u === 'percent')) syntax();
        s = s.slice(suffix ? suffix[0].length : 0).trimStart();
        return new CSSUnitValue(+num[0],u);
      }
      const fn = /^(calc|min|max|clamp)?\(/i.exec(s);
      if (!fn || !fn[1] && !depth) syntax();
      const name = lower(fn[1] || '');
      eat(fn[0]);
      const values = [sum(depth+1)];
      while (eat(',')) values.push(sum(depth+1));
      if (!eat(')')) syntax();
      if (name === 'min') return new CSSMathMin(...values);
      if (name === 'max') return new CSSMathMax(...values);
      if (name === 'clamp' && values.length === 3) return new CSSMathClamp(...values);
      if (values.length !== 1 || name === 'clamp') syntax();
      const item = values[0];
      return item instanceof CSSUnitValue && name === 'calc' ? new CSSMathSum(item) : item;
    }
    function product(depth) {
      const items = [atomic(depth)];
      while (s[0] === '*' || s[0] === '/') {
        const divide = eat('/');
        if (!divide) eat('*');
        const item = atomic(depth);
        items.push(divide ? new CSSMathInvert(item) : item);
      }
      return items.length === 1 ? items[0] : new CSSMathProduct(...items);
    }
    function sum(depth) {
      const items = [product(depth)];
      while (/^[+-]\s/.test(s)) {
        const minus = eat('-');
        if (!minus) eat('+');
        const next = product(depth);
        items.push(minus ? new CSSMathNegate(next) : next);
      }
      if (items.length === 1) return items[0];
      const expression = new CSSMathSum(...items);
      if (items.every(x => x instanceof CSSUnitValue || x instanceof CSSMathNegate && x.value instanceof CSSUnitValue)) {
        const list = terms(expression);
        if (list.length === 1) return simple(list[0]);
      }
      return expression;
    }
    try {
      const result = atomic(0);
      if (s.length) syntax();
      return result;
    } catch(e) {
      if (e instanceof TypeError) syntax();
      throw e;
    }
  }

  // Keep delimiters inside strings and functions out of the top-level list.
  function split(text, delimiter) {
    let quote = '', depth = 0, start = 0;
    const parts = [];
    for (let i=0; i<text.length; i++) {
      const c = text[i];
      if (c === '\\') {i++; continue;}
      if (quote) {
        if (quote === c) quote = '';
      } else if (c === '"' || c === "'") quote = c;
      else if ('([{'.includes(c)) depth++;
      else if (')]}'.includes(c)) depth--;
      else if (depth === 0 && (delimiter === c || delimiter === ' ' && /\s/.test(c))) {
        const part = text.slice(start,i).trim();
        if (part || delimiter !== ' ') parts.push(part);
        start = i+1;
      }
    }
    const last = text.slice(start).trim();
    if (last || delimiter !== ' ') parts.push(last);
    return parts;
  }

  class CSSVariableReferenceValue {
    constructor(variable, fallback = null) {
      needed(arguments,1);
      if (fallback != null && !(fallback instanceof CSSUnparsedValue)) invalid();
      slots.set(this, {kind:'reference',fallback});
      this.variable = variable;
    }
    get variable() {return state(this,'reference').variable;}
    set variable(value) {
      const name = String(value);
      if (!name.startsWith('--') || name.length < 3) invalid();
      state(this,'reference').variable = name;
    }
    get fallback() {return state(this,'reference').fallback;}
  }
  function indexed(owner, items, normalize) {
    const v = state(owner);
    v.items = Array.from(items, normalize);
    function put(i, value) {
      if (i > v.items.length) throw new RangeError('Index exceeds length');
      v.items[i] = value;
      Object.defineProperty(owner, String(i), {configurable:true, enumerable:true, writable:true, value});
    }
    v.items.forEach((value,i) => put(i,value));
    const proxy = new Proxy(owner, {
      set(target, key, value) {
        if (typeof key === 'string' && /^(0|[1-9][0-9]*)$/.test(key)) {
          put(Number(key),normalize(value));
          return true;
        }
        return Reflect.set(target,key,value);
      }
    });
    slots.set(proxy,v);
    return proxy;
  }
  function iterable(C) {
    define(C.prototype,'entries',function entries() {return state(this).items.entries();});
    define(C.prototype,'values',function values() {return state(this).items.values();});
    define(C.prototype,'keys',function keys() {return state(this).items.keys();});
    define(C.prototype,'forEach',function forEach(cb,ctx) {
      state(this).items.forEach((value,index)=>cb.call(ctx,value,index,this));
    });
    define(C.prototype,Symbol.iterator,C.prototype.values);
  }
  function unparsedString(value, stack) {
    if (stack.has(value)) return '';
    stack.add(value);
    let text = '';
    for (const item of state(value,'unparsed').items) {
      if (item instanceof CSSVariableReferenceValue) {
        if (/[\w-]$/.test(text)) text += '/**/';
        text += 'var(' + namespace.escape(item.variable);
        if (item.fallback) text += ',' + unparsedString(item.fallback,stack);
        text += ')';
      } else {
        if (/[\w-]$/.test(text) && /^[\w-]/.test(item)) text += '/**/';
        text += item;
      }
    }
    stack.delete(value);
    return text;
  }
  class CSSUnparsedValue extends CSSStyleValue {
    constructor(items) {
      super(secret,'unparsed');
      needed(arguments,1);
      if (items == null || typeof items[Symbol.iterator] !== 'function') invalid();
      return indexed(this,items,v=>v instanceof CSSVariableReferenceValue ? v : String(v));
    }
    get length() {return state(this,'unparsed').items.length;}
    toString() {return unparsedString(this,new Set());}
  }
  function unparsed(text, depth = 0) {
    if (depth > 32) invalid();
    const items = [];
    while (text) {
      const m = /\bvar\(/i.exec(text);
      if (!m) {items.push(text); break;}
      if (m.index) items.push(text.slice(0,m.index));
      text = text.slice(m.index + 4);
      let level=1, end=0;
      while (end < text.length && level) {
        if (text[end] === '(') level++;
        if (text[end] === ')') level--;
        end++;
      }
      if (level) syntax();
      const parts = split(text.slice(0,end-1),',');
      items.push(new CSSVariableReferenceValue(parts[0],
        parts.length > 1 ? unparsed(parts.slice(1).join(','),depth+1) : null));
      text = text.slice(end);
    }
    return new CSSUnparsedValue(items);
  }
  iterable(CSSUnparsedValue);
  [CSSUnparsedValue,CSSVariableReferenceValue].forEach(publish);


  // CSS transforms retain each component until an absolute matrix is
  // requested. A percentage or a relative unit cannot be converted here.
  function dimension(value, required) {
    if (required === 'number') value = numeric(value);
    if (!(value instanceof CSSNumericValue)) invalid();
    const t = value.type();
    if (required === 'number') {
      if (dimensions.some(k => t[k])) invalid();
    } else {
      const key = required === 'coordinate' ? (t.percent ? 'percent' : 'length') : required;
      if (t[key] !== 1 || dimensions.some(k => k !== key && t[k])) invalid();
    }
    return value;
  }
  function coordinate(C, key, type) {
    Object.defineProperty(C.prototype, key, {
      configurable: true, enumerable: true,
      get() { return state(this, C.name)[key]; },
      set(value) { state(this, C.name)[key] = dimension(value,type); }
    });
  }
  const degrees = value => value.to('deg').value;
  const px = value => value.to('px').value;
  const scalar = value => value.to('number').value;
  class CSSTransformComponent {
    constructor(k, kind, two, variable) {
      if (k !== secret) invalid();
      slots.set(this, {kind,two,variable});
    }
    get is2D() {return state(this).two;}
    set is2D(v) {const d = state(this); if (d.variable) d.two = Boolean(v);}
    toMatrix() {
      const d = state(this);
      const m = new DOMMatrix();
      switch (d.kind) {
        case 'CSSTranslate':
          return m.translateSelf(px(this.x),px(this.y),d.two ? 0 : px(this.z));
        case 'CSSScale':
          return m.scaleSelf(scalar(this.x),scalar(this.y),d.two ? 1 : scalar(this.z));
        case 'CSSRotate':
          if (d.two) return m.rotateSelf(degrees(this.angle));
          return m.rotateAxisAngleSelf(scalar(this.x),scalar(this.y),scalar(this.z),degrees(this.angle));
        case 'CSSSkewX': return m.skewXSelf(degrees(this.ax));
        case 'CSSSkewY': return m.skewYSelf(degrees(this.ay));
        case 'CSSSkew':
          m.c = Math.tan(degrees(this.ax)*Math.PI/180);
          m.b = Math.tan(degrees(this.ay)*Math.PI/180);
          return m;
        case 'CSSPerspective':
          if (this.length instanceof CSSNumericValue) {
            const value = px(this.length);
            if (value < 0) invalid();
            m.m34 = -1/Math.max(value,1);
          }
          return m;
        case 'CSSMatrixComponent': {
          const v = this.matrix;
          return d.two ? new DOMMatrix([v.a,v.b,v.c,v.d,v.e,v.f]) : DOMMatrix.fromMatrix(v);
        }
        default: invalid();
      }
    }
    toString() {
      const d = state(this);
      switch (d.kind) {
        case 'CSSTranslate': return d.two ? 'translate(' + this.x + ', ' + this.y + ')' :
            'translate3d(' + this.x + ', ' + this.y + ', ' + this.z + ')';
        case 'CSSScale': return d.two ? 'scale(' + this.x + ', ' + this.y + ')' :
            'scale3d(' + this.x + ', ' + this.y + ', ' + this.z + ')';
        case 'CSSRotate': return d.two ? 'rotate(' + this.angle + ')' :
            'rotate3d(' + this.x + ', ' + this.y + ', ' + this.z + ', ' + this.angle + ')';
        case 'CSSSkewX': return 'skewX(' + this.ax + ')';
        case 'CSSSkewY': return 'skewY(' + this.ay + ')';
        case 'CSSSkew': return 'skew(' + this.ax +
            (this.ay instanceof CSSUnitValue && this.ay.value === 0 ? '' : ', ' + this.ay) + ')';
        case 'CSSPerspective': {
          const v = this.length;
          return 'perspective(' + (v instanceof CSSUnitValue && v.value < 0 ? 'calc(' + v + ')' : String(v)) + ')';
        }
        case 'CSSMatrixComponent': return this.toMatrix().toString();
        default: invalid();
      }
    }
  }
  class CSSTranslate extends CSSTransformComponent {
    constructor(x,y,z = undefined) {
      super(secret,'CSSTranslate',z === undefined,true);
      this.x=x; this.y=y; this.z = z === undefined ? namespace.px(0) : z;
    }
  }
  coordinate(CSSTranslate,'x','coordinate'); coordinate(CSSTranslate,'y','coordinate');
  coordinate(CSSTranslate,'z','length');
  class CSSScale extends CSSTransformComponent {
    constructor(x,y,z = undefined) {
      super(secret,'CSSScale',z === undefined,true);
      this.x=x; this.y=y; this.z=z === undefined ? 1 : z;
    }
  }
  class CSSRotate extends CSSTransformComponent {
    constructor(x,y,z,angle) {
      super(secret,'CSSRotate',arguments.length === 1,true);
      if (arguments.length === 1) {
        this.x=0; this.y=0; this.z=1; this.angle=x;
      } else {
        this.x=x; this.y=y; this.z=z; this.angle=angle;
      }
    }
  }
  for (const C of [CSSScale,CSSRotate]) for (const key of ['x','y','z']) coordinate(C,key,'number');
  coordinate(CSSRotate,'angle','angle');
  class CSSSkew extends CSSTransformComponent {
    constructor(ax,ay) {super(secret,'CSSSkew',true,false); this.ax=ax; this.ay=ay;}
  }
  class CSSSkewX extends CSSTransformComponent {
    constructor(ax) {super(secret,'CSSSkewX',true,false); this.ax=ax;}
  }
  class CSSSkewY extends CSSTransformComponent {
    constructor(ay) {super(secret,'CSSSkewY',true,false); this.ay=ay;}
  }
  coordinate(CSSSkew,'ax','angle'); coordinate(CSSSkew,'ay','angle');
  coordinate(CSSSkewX,'ax','angle'); coordinate(CSSSkewY,'ay','angle');
  class CSSPerspective extends CSSTransformComponent {
    constructor(length) {super(secret,'CSSPerspective',false,false);this.length=length;}
    get length() {return state(this,'CSSPerspective').length;}
    set length(v) {
      if (v instanceof CSSNumericValue) dimension(v,'length');
      else if (v instanceof CSSKeywordValue ? lower(v.value) !== 'none' : lower(v) !== 'none') invalid();
      state(this,'CSSPerspective').length = v;
    }
  }
  class CSSMatrixComponent extends CSSTransformComponent {
    constructor(matrix, options = {}) {
      if (!(matrix instanceof DOMMatrixReadOnly)) invalid();
      super(secret,'CSSMatrixComponent',options == null || options.is2D === undefined ?
          matrix.is2D : Boolean(options.is2D),true);
      this.matrix = DOMMatrix.fromMatrix(matrix);
    }
    get matrix() {return state(this,'CSSMatrixComponent').matrix;}
    set matrix(m) {
      if (!(m instanceof DOMMatrix)) invalid();
      state(this,'CSSMatrixComponent').matrix = m;
    }
  }
  class CSSTransformValue extends CSSStyleValue {
    constructor(items) {
      super(secret,'transforms');
      if (items == null || typeof items[Symbol.iterator] !== 'function') invalid();
      const list = Array.from(items);
      if (!list.length) invalid();
      return indexed(this,list,v => v instanceof CSSTransformComponent ? v : invalid());
    }
    get length() {return state(this,'transforms').items.length;}
    get is2D() {return state(this,'transforms').items.every(v=>v.is2D);}
    toMatrix() {
      const m = new DOMMatrix();
      for (const part of this) m.multiplySelf(part.toMatrix());
      return m;
    }
    toString() {return state(this,'transforms').items.join(' ');}
  }
  iterable(CSSTransformValue);
  [CSSTransformValue,CSSTransformComponent,CSSTranslate,CSSScale,CSSRotate,CSSSkew,
   CSSSkewX,CSSSkewY,CSSPerspective,CSSMatrixComponent].forEach(publish);
  function transform(text) {
    const components = split(text,' ').map(part => {
      const m = /^([a-z0-9]+)\((.*)\)$/i.exec(part);
      if (!m) syntax();
      const args = split(m[2],',').map(s => s === 'none' ? s : parseNumber(s));
      const [x, y] = args;
      const length = v => v instanceof CSSUnitValue && v.unit === 'number' && !v.value ? namespace.px(0) : v;
      const angle = v => v instanceof CSSUnitValue && v.unit === 'number' && !v.value ? namespace.deg(0) : v;
      switch (lower(m[1])) {
        case 'translate': return new CSSTranslate(length(x),y ? length(y) : namespace.px(0));
        case 'translatex': return new CSSTranslate(length(x),namespace.px(0));
        case 'translatey': return new CSSTranslate(namespace.px(0),length(x));
        case 'translate3d': return new CSSTranslate(...args.map(length));
        case 'scale': return new CSSScale(x,y || x);
        case 'scalex': return new CSSScale(x,1);
        case 'scaley': return new CSSScale(1,x);
        case 'scale3d': return new CSSScale(...args);
        case 'rotate': case 'rotatez': return new CSSRotate(angle(x));
        case 'rotate3d': return new CSSRotate(...args);
        case 'skew': return new CSSSkew(angle(x),y ? angle(y) : namespace.deg(0));
        case 'skewx': return new CSSSkewX(angle(x));
        case 'skewy': return new CSSSkewY(angle(x));
        case 'matrix': case 'matrix3d': return new CSSMatrixComponent(new DOMMatrix(args.map(scalar)));
        case 'perspective': return new CSSPerspective(x);
        default: syntax();
      }
    });
    return new CSSTransformValue(components);
  }


  if (typeof document === 'undefined' || typeof Element === 'undefined') return;
  const supports = namespace.supports;
  const cssComputed = getComputedStyle;
  const inline = new WeakMap(), resolved = new WeakMap();
  const listValues = new Set([
    'background-blend-mode','background-attachment','background-clip','background-image','background-origin',
    'background-position','background-repeat','background-size','mask-image','box-shadow',
    'text-shadow','animation-name','animation-direction','animation-delay','animation-duration',
    'animation-timing-function','animation-iteration-count','animation-play-state','animation-fill-mode',
    'transition-duration','transition-delay','transition-timing-function','transition-property',
    'transition-behavior','will-change','font-family','font-feature-settings','font-variation-settings'
  ]);
  const wide = new Set(['initial','inherit','revert','revert-layer','unset']);
  const colorProperty = name => name === 'color' || name.endsWith('-color');
  let probe;
  function prop(name) {
    name = String(name);
    if (name.startsWith('--') && name.length > 2) return name;
    const key = lower(name);
    if (!probe) probe = document.createElement('div').style;
    if (!/^-?[a-z][a-z0-9-]*$/.test(key) || !(key in probe) || key === 'length' || key === 'item') invalid();
    return key;
  }
  // Shorthands represent several longhands even when serialized as one token.
  const shorthands = new Set(['margin','padding','inset','border-width','border-color','border-style',
    'border','border-top','border-right','border-bottom','border-left','flex','flex-flow','font',
    'font-variant','grid','grid-area','grid-row','grid-column','grid-template','grid-gap','gap',
    'text-decoration','transition','animation','background','outline','list-style','offset',
    'size','min-size','max-size','overscroll-behavior']);
  function opaqueValue(name, text) {
    if (wide.has(lower(text))) return false;
    if (shorthands.has(name) || name === 'font-family' || name === 'vertical-align') return true;
    if (name === 'transition-property') return lower(text) !== 'none';
    if (name === 'font-palette') return !['normal','light','dark'].includes(lower(text));
    if (/^grid-(row|column)-(start|end)$/.test(name)) return lower(text) !== 'auto';
    return false;
  }
  function reify(name, text) {
    if (name.startsWith('--') || /\bvar\(/i.test(text)) return unparsed(text);
    if (opaqueValue(name, text))
      return new CSSStyleValue(secret,'opaque',text,name);
    if (/^[-_a-zA-Z][-_a-zA-Z0-9]*$/.test(text) &&
        (!colorProperty(name) || wide.has(lower(text)) || ['auto','currentcolor'].includes(lower(text))))
      return new CSSKeywordValue(text);
    if (/^(?:[+-.0-9]|(?:calc|min|max|clamp)\()/i.test(text)) {
      try { return parseNumber(text); } catch(e) {}
    }
    if (name === 'transform') {
      try { return transform(text); } catch(e) {}
    }
    if (/^url\(/i.test(text)) return new CSSImageValue(secret,'image',text,name);
    return new CSSStyleValue(secret,'opaque',text,name);
  }
  function parseValues(property, text, validate) {
    const name = prop(property);
    const custom = name.startsWith('--');
    if (validate) {
      if (!supports(name,text)) invalid();
      if (!custom && !/\bvar\(/i.test(text)) {
        probe.removeProperty(name);
        probe.setProperty(name,text);
        const canonical = computed(probe, name);
        if (!canonical) invalid();
        text = canonical;
      }
    }
    if (listValues.has(name) && !/\bvar\(/i.test(text))
      return split(text,',').map(part=>reify(name,part));
    return [reify(name,text)];
  }
  function getValues(map, property) {
    const m = state(map,'map');
    const name = prop(property);
    const text = computed(m.element || m.style, name);
    if (text == null || text === '' && (!name.startsWith('--') || !names(m).includes(name))) return [];
    if (m.element && ['scroll-snap-align','column-rule-style','column-rule-width'].includes(name))
      return [new CSSStyleValue(secret,'opaque',text,name)];
    return parseValues(name, text, false);
  }
  function names(m) {
    const result = [];
    const n = m.style.length;
    for (let i=0; i<n; i++) result.push(m.style.item(i));
    return result.sort((a,b) => {
      const group = s => s.startsWith('--') ? 2 : s.startsWith('-') ? 1 : 0;
      return group(a)-group(b) || (a===b ? 0 : a<b ? -1 : 1);
    });
  }
  const numericProperties = new Set(['opacity','z-index','order','flex-grow','flex-shrink','font-weight',
      'line-height','animation-iteration-count','column-count','tab-size','orphans','widows','zoom',
      'shape-image-threshold','-webkit-line-clamp','line-clamp','scale']);
  function cssText(name, value) {
    const custom = name.startsWith('--');
    if (value instanceof CSSStyleValue) {
      const v = state(value);
      if (v.kind === 'opaque' && v.property !== name) invalid();
      if (custom && v.kind !== 'unparsed') invalid();
      if (value instanceof CSSNumericValue) {
        if (shorthands.has(name)) invalid();
        const type = value.type();
        if (!dimensions.some(k=>type[k]) && !numericProperties.has(name)) invalid();
      }
      if (v.kind === 'transforms' && name !== 'transform') invalid();
      if (v.kind === 'unparsed' && !custom && !/\bvar\(/i.test(String(value))) invalid();
    }
    const text = String(value);
    if (supports(name,text)) return text;
    // Typed values have a range only at computed-value time. calc() keeps
    // an out-of-range typed value intact when passing through CSSOM text.
    if (value instanceof CSSUnitValue && value.value < 0 && supports(name,'calc(' + text + ')'))
      return 'calc(' + text + ')';
    invalid();
  }
  class StylePropertyMapReadOnly {
    constructor(k, style, element) {
      if (k !== secret) invalid();
      slots.set(this,{kind:'map',style,element});
    }
    get size() {return state(this,'map').style.length;}
    get(property) {needed(arguments,1);return getValues(this,property)[0];}
    getAll(property) {needed(arguments,1);return getValues(this,property);}
    has(property) {needed(arguments,1);return getValues(this,property).length !== 0;}
    keys() {return names(state(this,'map')).values();}
    entries() {return names(state(this,'map')).map(name=>[name,getValues(this,name)]).values();}
    values() {return names(state(this,'map')).map(name=>getValues(this,name)).values();}
    forEach(callback,ctx) {
      if (typeof callback !== 'function') invalid();
      for (const [key,value] of this.entries()) callback.call(ctx,value,key,this);
    }
  }
  define(StylePropertyMapReadOnly.prototype, Symbol.iterator, StylePropertyMapReadOnly.prototype.entries);
  const writable = m => {
    const v = state(m,'map');
    if (v.element) invalid();
    return v.style;
  };
  function update(map, property, values, append) {
    const style = writable(map);
    const name = prop(property);
    if (append && !values.length) return;
    if (!values.length || (append || values.length > 1) && !listValues.has(name)) invalid();
    const parts = values.map(v=>cssText(name,v));
    const before = style.getPropertyValue(name);
    if (append && before) parts.unshift(before);
    if (parts.length > 1 && parts.some(p=>wide.has(lower(p)) || /\bvar\(/i.test(p))) invalid();
    const text = parts.join(', ');
    if (!supports(name,text)) invalid();
    style.setProperty(name,text);
  }
  class StylePropertyMap extends StylePropertyMapReadOnly {
    set(property, ...values) {needed(arguments,1);update(this,property,values,false);}
    append(property, ...values) {needed(arguments,1);update(this,property,values,true);}
    delete(property) {needed(arguments,1);writable(this).removeProperty(prop(property));}
    clear() {writable(this).cssText = '';}
  }
  publish(StylePropertyMapReadOnly); publish(StylePropertyMap);
  function attributeStyleMap() {
    if (!inline.has(this)) {
      if (!this.style) invalid();
      inline.set(this,new StylePropertyMap(secret,this.style,null));
    }
    return inline.get(this);
  }
  Object.defineProperty(Element.prototype,'attributeStyleMap',
      {get:attributeStyleMap, enumerable:true, configurable:true});
  define(Element.prototype,'computedStyleMap',function computedStyleMap() {
    if (!resolved.has(this)) resolved.set(this,new StylePropertyMapReadOnly(secret, cssComputed(this),this));
    return resolved.get(this);
  });
  if (typeof CSSStyleRule !== 'undefined') Object.defineProperty(CSSStyleRule.prototype,'styleMap',
      {get:attributeStyleMap, enumerable:true, configurable:true});
});
