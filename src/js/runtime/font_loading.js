// CSS Font Loading. Fetch through the realm's normal network stack. The
// embedder validates decoded bytes and owns document-specific font resources.
((host) => {
  'use strict';
  const faces = new WeakMap(), sets = new WeakMap(), connected = new WeakMap();
  let serial = 0, documentSet;
  function capability() {
    let resolve, reject;
    const promise = new Promise((r,j) => { resolve = r; reject = j; });
    return {promise, resolve, reject};
  }
  function unquote(text) {
    text = text.trim();
    if (/^["']/.test(text)) text = text.slice(1, -1);
    return text.replace(/\\(["'\\])/g, '$1');
  }
  function faceData(face) {
    const data = faces.get(face);
    if (!data) throw new TypeError('Expected a FontFace');
    return data;
  }
  function register(face, source) {
    const d = faceData(face);
    const weight = face.weight === 'bold' ? 700 : parseFloat(face.weight) || 400;
    return host(d.id, unquote(face.family), weight, face.style !== 'normal', source);
  }
  function finish(face, bytes, existing) {
    const d = faceData(face);
    d.bytes = bytes;
    if (!existing && sets.get(documentSet).members.has(face) && !register(face, bytes))
      throw new DOMException('Invalid font data', 'NetworkError');
    d.status = 'loaded';
    d.cap.resolve(face);
  }
  async function download(face) {
    const d = faceData(face);
    try {
      if (typeof d.source !== 'string') {
        finish(face, d.source, false);
        return;
      }
      if (register(face, undefined)) {
        finish(face, null, true);
        return;
      }
      const urls = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\)/ig;
      let match;
      while ((match = urls.exec(d.source)) !== null) {
        try {
          const url = new URL(match[1] || match[2] || match[3], document.baseURI);
          const response = await fetch(url.href, {mode:'cors', credentials:'same-origin'});
          if (!response.ok) continue;
          const bytes = await response.arrayBuffer();
          finish(face, bytes, false);
          return;
        } catch (_) {
          // The next URL in the descriptor can supply the same face.
        }
      }
      throw new DOMException('Unable to load font', 'NetworkError');
    } catch (error) {
      d.status = 'error';
      d.cap.reject(error);
    }
  }
  class FontFace {
    constructor(family, source, descriptors = {}) {
      if (arguments.length < 2) throw new TypeError('Font family and source required');
      const d = {id:++serial, source, status:'unloaded', cap:capability(), bytes:null};
      faces.set(this, d);
      this.family = String(family);
      for (const key of ['style','weight','stretch','variant','featureSettings','variationSettings',
                         'ascentOverride','descentOverride','lineGapOverride']) {
        this[key] = String(descriptors[key] || 'normal');
      }
      this.display = String(descriptors.display || 'auto');
      this.unicodeRange = String(descriptors.unicodeRange || 'U+0-10FFFF');
      if (typeof source !== 'string') Promise.resolve().then(() => this.load());
    }
    get status() { return faceData(this).status; }
    get loaded() { return faceData(this).cap.promise; }
    load() {
      const d = faceData(this);
      if (d.status === 'unloaded') {
        d.status = 'loading';
        download(this);
      }
      return d.cap.promise;
    }
  }
  function update(set) {
    const data = sets.get(set);
    if (!data) throw new TypeError('Expected a FontFaceSet');
    if (set !== documentSet) return data;
    const live = new Set();
    function visit(rules) {
      for (let i = 0; i < rules.length; ++i) {
        const rule = rules[i];
        if (rule instanceof CSSFontFaceRule) {
          const style = rule.style, source = style.getPropertyValue('src');
          if (!source || !style.fontFamily) continue;
          let face = connected.get(rule);
          if (!face || faceData(face).source !== source || face.family !== style.fontFamily) {
            face = new FontFace(style.fontFamily, source, {
              style:style.fontStyle, weight:style.fontWeight, stretch:style.fontStretch,
              display:style.fontDisplay, unicodeRange:style.unicodeRange
            });
            connected.set(rule, face);
          }
          live.add(face);
          data.members.add(face);
        } else if (rule.cssRules) visit(rule.cssRules);
      }
    }
    for (const sheet of document.styleSheets) {
      if (!sheet.disabled) visit(sheet.cssRules);
    }
    for (const face of data.linked) {
      if (!live.has(face)) {
        data.members.delete(face);
        register(face, null);
      }
    }
    data.linked = live;
    return data;
  }
  function matches(set, font, text) {
    const style = document.createElement('span').style;
    style.font = String(font);
    if (!style.fontFamily) throw new DOMException('Invalid font shorthand', 'SyntaxError');
    const names = style.fontFamily.split(',').map(name => unquote(name).toLowerCase());
    const result = [];
    if (text === '') return result;
    for (const face of update(set).members) {
      if (names.includes(unquote(face.family).toLowerCase())) result.push(face);
    }
    return result;
  }
  class FontFaceSet extends EventTarget {
    constructor(initial = []) {
      super();
      const data = {members:new Set(), linked:new Set(), pending:0, ready:Promise.resolve(this)};
      sets.set(this, data);
      for (const face of initial) this.add(face);
    }
    get ready() { return sets.get(this).ready; }
    get status() { return sets.get(this).pending ? 'loading' : 'loaded'; }
    get size() { return update(this).members.size; }
    has(face) { return update(this).members.has(face); }
    values() { return update(this).members.values(); }
    keys() { return this.values(); }
    [Symbol.iterator]() { return this.values(); }
    entries() { return update(this).members.entries(); }
    forEach(fn, receiver) { for (const face of this) fn.call(receiver,face,face,this); }
    add(face) {
      const d = faceData(face);
      const data = update(this);
      data.members.add(face);
      if (this === documentSet && d.status === 'loaded' && d.bytes) register(face, d.bytes);
      return this;
    }
    delete(face) {
      const data = update(this);
      if (data.linked.has(face) || !data.members.delete(face)) return false;
      if (this === documentSet) register(face, null);
      return true;
    }
    clear() {
      const data = update(this);
      for (const face of data.members) if (!data.linked.has(face)) this.delete(face);
    }
    check(font, text = ' ') {
      if (!arguments.length) throw new TypeError('Font required');
      return matches(this, font, String(text)).every(face => face.status === 'loaded');
    }
    async load(font, text = ' ') {
      if (!arguments.length) throw new TypeError('Font required');
      const list = matches(this, font, String(text));
      if (!list.length) return list;
      const data = sets.get(this);
      if (!data.pending++) {
        data.done = capability();
        data.ready = data.done.promise;
        this.dispatchEvent(new Event('loading'));
      }
      let failed = false;
      try {
        return await Promise.all(list.map(face => face.load()));
      } catch (error) {
        failed = true;
        throw error;
      } finally {
        if (!--data.pending) {
          data.done.resolve(this);
          this.dispatchEvent(new Event('loadingdone'));
          if (failed) this.dispatchEvent(new Event('loadingerror'));
        }
      }
    }
  }
  for (const type of [FontFace, FontFaceSet]) {
    Object.defineProperty(type.prototype, Symbol.toStringTag, {value:type.name, configurable:true});
    Object.defineProperty(globalThis, type.name, {value:type, configurable:true, writable:true});
  }
  documentSet = new FontFaceSet();
  return documentSet;
})
