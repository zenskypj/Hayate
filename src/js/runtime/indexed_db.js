// Indexed Database API. The host owns origin isolation, durable snapshots,
// structured cloning and event dispatch. The per-database queues below run on
// the realm's event loop and never keep a database lock across JS callbacks.
(function (host) {
  "use strict";
  const secret = {}, slots = new WeakMap(), databases = new Map();
  const timer = setTimeout;
  const task = fn => timer(fn, 0);
  const clone = value => host("clone", value);
  const has = (object, name) => Object.prototype.hasOwnProperty.call(object, name);
  const exception = name => new DOMException(name, name);
  function fail(name) { throw exception(name); }
  function requireArgs(n, count) { if (n < count) throw new TypeError("Missing required argument"); }
  function init(object, token, data) {
    if (token !== secret) throw new TypeError("Illegal constructor");
    slots.set(object, data);
  }
  function state(o) {
    const s = slots.get(o);
    if (!s) throw new TypeError("Illegal invocation");
    return s;
  }
  function uint(value, limit) {
    const n = Math.trunc(+value);
    if (!(n >= 0 && n < limit)) throw new TypeError("Value is out of range");
    return n;
  }
  function toText(value) {
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol to a string");
    return String(value);
  }
  function normalizedKey(value, stack) {
    if (typeof value === "number" && !Number.isNaN(value)) return value === 0 ? 0 : value;
    if (typeof value === "string") return value;
    if (value instanceof Date) {
      const time = Date.prototype.getTime.call(value);
      if (!Number.isNaN(time)) return new Date(time);
    }
    if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) {
      const buffer = value instanceof ArrayBuffer ? value : value.buffer;
      if (!(buffer instanceof ArrayBuffer)) fail("DataError");
      try {
        const start = value === buffer ? 0 : value.byteOffset;
        return ArrayBuffer.prototype.slice.call(buffer, start, start + value.byteLength);
      } catch (_) { fail("DataError"); }
    }
    if (Array.isArray(value)) {
      if (!stack) stack = new Set();
      if (stack.has(value) || stack.size >= 128) fail("DataError");
      stack.add(value);
      const copy = [], length = value.length;
      for (let i = 0; i < length; ++i) {
        if (!has(value, i)) fail("DataError");
        copy.push(normalizedKey(value[i], stack));
      }
      stack.delete(value);
      return copy;
    }
    fail("DataError");
  }
  function order(k) {
    if (typeof k === "number") return 0;
    if (k instanceof Date) return 1;
    if (typeof k === "string") return 2;
    return k instanceof ArrayBuffer ? 3 : 4;
  }
  function compare(a, b) {
    const t = order(a), u = order(b);
    if (t !== u) return t < u ? -1 : 1;
    if (t === 1) { a = a.getTime(); b = b.getTime(); }
    if (t === 3) { a = new Uint8Array(a); b = new Uint8Array(b); }
    if (t >= 3) {
      for (let i = 0; i < a.length && i < b.length; ++i) {
        const cmp = compare(a[i], b[i]);
        if (cmp !== 0) return cmp;
      }
      return compare(a.length, b.length);
    }
    return a === b ? 0 : a < b ? -1 : 1;
  }
  function inside(range, value) {
    if (range === null) return true;
    if (range.lower !== undefined) {
      const cmp = compare(value, range.lower);
      if (cmp < 0 || (cmp === 0 && range.lowerOpen)) return false;
    }
    if (range.upper !== undefined) {
      const cmp = compare(value, range.upper);
      if (cmp > 0 || (cmp === 0 && range.upperOpen)) return false;
    }
    return true;
  }
  function toRange(query, optional) {
    if (query == null && optional) return null;
    if (query instanceof IDBKeyRange) return state(query);
    const key = normalizedKey(query);
    return {lower:key, upper:key, lowerOpen:false, upperOpen:false};
  }
  class IDBKeyRange {
    constructor(token, data) { init(this, token, data); }
    static only(value) {
      requireArgs(arguments.length, 1);
      const k = normalizedKey(value);
      return new IDBKeyRange(secret, {lower:k, upper:k, lowerOpen:false, upperOpen:false});
    }
    static lowerBound(lower, open=false) {
      requireArgs(arguments.length, 1);
      return new IDBKeyRange(secret, {lower:normalizedKey(lower), lowerOpen:!!open, upperOpen:true});
    }
    static upperBound(upper, open=false) {
      requireArgs(arguments.length, 1);
      return new IDBKeyRange(secret, {upper:normalizedKey(upper), lowerOpen:true, upperOpen:!!open});
    }
    static bound(lower, upper, lowerOpen=false, upperOpen=false) {
      requireArgs(arguments.length, 2);
      lower = normalizedKey(lower); upper = normalizedKey(upper);
      const c = compare(lower, upper);
      if (c > 0 || (c === 0 && (lowerOpen || upperOpen))) fail("DataError");
      return new IDBKeyRange(secret, {lower,upper,lowerOpen:!!lowerOpen,upperOpen:!!upperOpen});
    }
    get lower() {
      const s = state(this);
      if (!has(s, "cachedLower")) s.cachedLower = clone(s.lower);
      return s.cachedLower;
    }
    get upper() {
      const s = state(this);
      if (!has(s, "cachedUpper")) s.cachedUpper = clone(s.upper);
      return s.cachedUpper;
    }
    get lowerOpen() { return state(this).lowerOpen; }
    get upperOpen() { return state(this).upperOpen; }
    includes(key) {
      requireArgs(arguments.length, 1);
      return inside(state(this), normalizedKey(key));
    }
  }

  class DOMStringList {
    constructor(token) { init(this, token, []); }
    get length() { return state(this).length; }
    item(index) {
      requireArgs(arguments.length, 1);
      const value = state(this)[index >>> 0];
      return value === undefined ? null : value;
    }
    contains(name) { requireArgs(arguments.length, 1); return state(this).includes(toText(name)); }
    [Symbol.iterator]() { return state(this)[Symbol.iterator](); }
  }
  function updateNames(list, names) {
    names.sort();
    const items = state(list);
    for (let i = names.length; i < items.length; ++i) delete list[i];
    for (let i = 0; i < names.length; ++i) {
      Object.defineProperty(list, i, {value:names[i], enumerable:true, configurable:true});
    }
    slots.set(list, names);
    return list;
  }
  function namesOf(items) { return items.map(item => item.name); }
  function nameList(items) { return updateNames(new DOMStringList(secret), namesOf(items)); }

  class IDBVersionChangeEvent extends Event {
    constructor(type, options = {}) {
      requireArgs(arguments.length, 1);
      if (options == null) options = {};
      super(type, options);
      slots.set(this, {old:options.oldVersion === undefined ? 0 : Math.trunc(+options.oldVersion),
                       next:options.newVersion == null ? null : Math.trunc(+options.newVersion)});
    }
    get oldVersion() { return state(this).old; }
    get newVersion() { return state(this).next; }
  }
  class IDBRequest extends EventTarget {
    constructor(token, source, transaction) {
      super();
      init(this, token, {source, transaction, done:false, result:undefined, error:null});
      this.onsuccess = null;
      this.onerror = null;
    }
    get result() { const s = state(this); if (!s.done) fail("InvalidStateError"); return s.result; }
    get error() { const s = state(this); if (!s.done) fail("InvalidStateError"); return s.error; }
    get readyState() { return state(this).done ? "done" : "pending"; }
    get source() { return state(this).source; }
    get transaction() { return state(this).transaction; }
  }
  class IDBOpenDBRequest extends IDBRequest {
    constructor(token) {
      super(token, null, null);
      this.onupgradeneeded = null;
      this.onblocked = null;
    }
  }
  function send(target, event, transaction, db) {
    return host("dispatch", event, target, transaction, db);
  }
  function finish(request, value, error) {
    const s = state(request);
    s.done = true; s.result = value; s.error = error || null;
    const tx = s.transaction;
    const event = error ? new Event("error", {bubbles:true,cancelable:true}) : new Event("success");
    return send(request, event, tx, tx && state(tx).db);
  }
  function changed(target, type, oldVersion, newVersion) {
    return send(target, new IDBVersionChangeEvent(type, {oldVersion,newVersion}));
  }
  function storage(name) {
    if (!databases.has(name)) databases.set(name, {
      name, generation:null, data:null, connections:[], opens:[], transactions:[], opening:false, busy:false
    });
    return databases.get(name);
  }
  function load(pool) {
    const record = host("read", pool.name);
    pool.generation = record && record[0];
    pool.data = record ? host("decode",record[1]) : null;
  }
  function commit(pool, data) {
    if (data) pool.generation = host("write",pool.name,pool.generation,data.version,host("encode",data));
    else { host("delete",pool.name,pool.generation); pool.generation = null; }
    pool.data = data;
  }
  class IDBFactory {
    constructor(token) { init(this, token, {}); }
    cmp(first, second) {
      state(this); requireArgs(arguments.length, 2);
      return compare(normalizedKey(first), normalizedKey(second));
    }
    open(name, version=undefined) {
      state(this); requireArgs(arguments.length, 1);
      name = toText(name);
      if (version !== undefined) {
        version = uint(version, 18446744073709551616);
        if (!version) throw new TypeError("The version must be positive");
      }
      return openRequest(name, version);
    }
    deleteDatabase(name) {
      state(this); requireArgs(arguments.length, 1);
      return openRequest(toText(name), null);
    }
    databases() {
      state(this);
      return new Promise((resolve, reject) => task(() => {
        try { resolve(host("names").map(pair => ({name:pair[0], version:pair[1]}))); }
        catch (e) { reject(e); }
      }));
    }
  }

  function openRequest(name, version) {
    if (!host("access")) fail("SecurityError");
    const pool = storage(name);
    const request = new IDBOpenDBRequest(secret);
    pool.opens.push({request,version,notified:false,blocked:false});
    processOpens(pool);
    return request;
  }
  function doneOpen(pool) {
    pool.opens.shift();
    pool.opening = false;
    processOpens(pool);
  }
  function processOpens(pool) {
    if (pool.opening || !pool.opens.length) return;
    pool.opening = true;
    task(() => {
      const op = pool.opens[0], request = op.request;
      try {
        if (pool.connections.length === 0 && !pool.busy) load(pool);
        const before = pool.data ? pool.data.version : 0;
        const version = op.version === undefined ? before || 1 : op.version;
        if (version !== null && version < before) fail("VersionError");
        if (version !== before && pool.connections.length) {
          if (!op.notified) {
            op.notified = true;
            for (const db of pool.connections.slice()) {
              if (!state(db).closing) changed(db, "versionchange", before, version);
            }
          }
          if (pool.connections.length) {
            if (!op.blocked) {
              op.blocked = true;
              changed(request, "blocked", before, version);
            }
            pool.opening = false;
            if (!pool.connections.length) processOpens(pool);
            return;
          }
        }
        if (version === null) {
          if (pool.data) commit(pool, null);
          state(request).done = true;
          changed(request, "success", before, null);
        } else {
          const db = new IDBDatabase(secret, pool, version);
          pool.connections.push(db);
          if (version > before) {
            startUpgrade(db, request, before);
            return;
          }
          finish(request, db);
        }
      } catch (error) { finish(request, undefined, error); }
      doneOpen(pool);
    });
  }
  function closeConnection(db) {
    const s = state(db);
    if (!s.closing || s.pending || s.closed) return;
    s.closed = true;
    const i = s.pool.connections.indexOf(db);
    if (i >= 0) s.pool.connections.splice(i,1);
    processOpens(s.pool);
  }

  function pathValue(input, nullable) {
    if (input == null && nullable) return null;
    if (input && typeof input === "object" && input[Symbol.iterator]) {
      const result = Array.from(input, toText);
      if (!result.length) fail("SyntaxError");
      for (const p of result) checkPath(p);
      return result;
    }
    const text = toText(input);
    checkPath(text);
    return text;
  }
  function checkPath(path) {
    if (path === "") return;
    for (const word of path.split(".")) {
      if (!/^[$_\p{ID_Start}][$\u200C\u200D_\p{ID_Continue}]*$/u.test(word)) fail("SyntaxError");
    }
  }
  const missing = {};
  function extract(value, path) {
    if (Array.isArray(path)) {
      const out = [];
      for (const item of path) {
        const part = extract(value, item);
        if (part === missing) return missing;
        out.push(part);
      }
      return out;
    }
    if (path === "") return value;
    for (const part of path.split(".")) {
      if (typeof value === "string" && part === "length") value = value.length;
      else if (value !== null && typeof value === "object" && has(value, part)) value = value[part];
      else return missing;
    }
    return value;
  }
  function inject(value, path, key) {
    const names = path.split(".");
    for (let i = 0; i < names.length; ++i) {
      if (!value || typeof value !== "object") fail("DataError");
      const field = names[i];
      if (i === names.length - 1 || !has(value, field)) {
        Object.defineProperty(value, field, {value:i === names.length-1 ? key : {}, writable:true, enumerable:true, configurable:true});
      }
      value = value[field];
    }
  }
  function currentUpgrade(db) {
    const tx = state(db).upgrade;
    if (!tx || state(tx).finished) fail("InvalidStateError");
    active(tx);
    return tx;
  }
  function updateSchema(tx) {
    const data = state(tx);
    updateNames(data.names, namesOf(data.work.stores));
    updateNames(state(data.db).names, namesOf(data.work.stores));
  }
  class IDBDatabase extends EventTarget {
    constructor(token, pool, version) {
      super();
      init(this, token, {pool,version,names:nameList(pool.data ? pool.data.stores : []),
                         closing:false,closed:false,pending:0,upgrade:null});
      this.onabort = null; this.onerror = null; this.onclose = null; this.onversionchange = null;
    }
    get name() { return state(this).pool.name; }
    get version() { return state(this).version; }
    get objectStoreNames() { return state(this).names; }
    close() { state(this).closing = true; closeConnection(this); }
    createObjectStore(name, options={}) {
      requireArgs(arguments.length, 1);
      name = toText(name);
      const tx = currentUpgrade(this), s = state(tx);
      if (options == null) options = {};
      const auto = !!options.autoIncrement, path = pathValue(options.keyPath, true);
      if (s.names.contains(name)) fail("ConstraintError");
      if (auto && (path === "" || Array.isArray(path))) fail("InvalidAccessError");
      const store = {name, keyPath:path, autoIncrement:auto, next:1, indexes:[], records:[], id:++s.work.sequence};
      s.work.stores.push(store);
      updateSchema(tx);
      return objectStore(tx,store);
    }
    deleteObjectStore(name) {
      requireArgs(arguments.length,1);
      name = toText(name);
      const tx = currentUpgrade(this), s = state(tx);
      const index = s.work.stores.findIndex(store => store.name === name);
      if (index < 0) fail("NotFoundError");
      const store = s.work.stores.splice(index,1)[0];
      if (s.handles.has(store.id)) {
        const data = state(s.handles.get(store.id));
        data.deleted = true;
        for (const idx of data.handles.values()) state(idx).deleted = true;
      }
      updateSchema(tx);
    }
    transaction(names, mode="readonly", options={}) {
      requireArgs(arguments.length,1);
      const s = state(this);
      if (typeof names === "object" && names && names[Symbol.iterator]) names = Array.from(names,toText);
      else names = [toText(names)];
      mode = toText(mode);
      if (!["readonly","readwrite","versionchange"].includes(mode)) throw new TypeError("Invalid transaction mode");
      const durability = options && options.durability !== undefined ? toText(options.durability) : "default";
      if (!["strict","relaxed","default"].includes(durability)) throw new TypeError("Invalid durability");
      if (s.upgrade || s.closing) fail("InvalidStateError");
      for (const name of names) if (!s.names.contains(name)) fail("NotFoundError");
      if (!names.length) fail("InvalidAccessError");
      if (mode === "versionchange") throw new TypeError("Invalid mode");
      const tx = new IDBTransaction(secret,this,mode,durability,Array.from(new Set(names)));
      s.pool.transactions.push(tx);
      task(() => { if (!state(tx).started) state(tx).active = false; });
      pump(s.pool);
      return tx;
    }
  }
  class IDBTransaction extends EventTarget {
    constructor(token, db, mode, durability, names) {
      super();
      init(this,token,{db,mode,durability,names:updateNames(new DOMStringList(secret),names),
                       active:true,started:false,finished:false,committing:false,aborting:false,error:null,
                       handles:new Map(),work:null,requests:[],upgradeRequest:null});
      ++state(db).pending;
      this.onabort = null; this.onerror = null; this.oncomplete = null;
    }
    get objectStoreNames() { return state(this).names; }
    get mode() { return state(this).mode; }
    get durability() { return state(this).durability; }
    get db() { return state(this).db; }
    get error() { return state(this).error; }
    objectStore(name) {
      requireArgs(arguments.length,1);
      name = toText(name);
      const s = state(this);
      if (s.finished || s.aborting || s.committing) fail("InvalidStateError");
      if (!s.names.contains(name)) fail("NotFoundError");
      const data = s.work || state(s.db).pool.data;
      return objectStore(this, data.stores.find(st => st.name === name));
    }
    abort() {
      const s = state(this);
      if (s.finished || s.committing || s.aborting) fail("InvalidStateError");
      abort(this,null);
    }
    commit() {
      const s = state(this);
      if (!s.active || s.finished || s.committing || s.aborting) fail("InvalidStateError");
      s.active = false;
      s.committing = true;
    }
  }
  function active(tx) {
    const s = state(tx);
    if (!s.active || s.committing || s.aborting || s.finished) fail("TransactionInactiveError");
  }
  function transactionStore(tx, id) {
    const s = state(tx);
    const db = s.work || state(s.db).pool.data;
    return db && db.stores.find(st => st.id === id);
  }
  function objectStore(tx, store) {
    const handles = state(tx).handles;
    if (!handles.has(store.id)) handles.set(store.id,new IDBObjectStore(secret,tx,store));
    return handles.get(store.id);
  }
  function startUpgrade(db, request, previous) {
    const d = state(db), pool = d.pool;
    const tx = new IDBTransaction(secret,db,"versionchange","default",Array.from(d.names));
    const s = state(tx), r = state(request);
    s.started = true;
    s.work = pool.data ? clone(pool.data) : {version:0, sequence:0, stores:[]};
    s.work.version = d.version;
    s.upgradeRequest = request;
    d.upgrade = tx;
    r.transaction = tx; r.done = true; r.result = db;
    pool.busy = true;
    if (changed(request,"upgradeneeded",previous,d.version) < 0 && !s.committing) abort(tx,exception("AbortError"));
    task(() => step(tx));
  }
  function pump(pool) {
    if (pool.busy || !pool.transactions.length) return;
    pool.busy = true;
    const tx = pool.transactions.shift();
    task(() => {
      const s = state(tx);
      s.started = true;
      try {
        // Read the latest committed version when this transaction gets its
        // turn, including writes from other realms that share the origin.
        const before = pool.data.version;
        load(pool);
        if (!pool.data || pool.data.version !== before) {
          state(s.db).closing = true;
          fail("AbortError");
        }
        s.work = s.mode === "readonly" ? pool.data : clone(pool.data);
      } catch (error) { abort(tx,error); }
      step(tx);
    });
  }
  function enqueue(tx,source,operation,previous) {
    active(tx);
    const request = previous || new IDBRequest(secret,source,tx);
    state(tx).requests.push({request,operation});
    return request;
  }
  function abort(tx,error) {
    const s = state(tx);
    if (s.finished || s.aborting) return;
    s.active = false; s.aborting = true; s.error = error;
    if (s.upgradeRequest) {
      const d = state(s.db), old = d.pool.data;
      d.version = old ? old.version : 0;
      s.work = old || {version:0,sequence:0,stores:[]};
      updateSchema(tx);
      for (const [id, handle] of s.handles) {
        const data = state(handle);
        const store = transactionStore(tx,id);
        data.deleted = !store;
        if (store) {
          data.meta = store;
          updateNames(data.names,namesOf(store.indexes));
        }
        for (const [indexId, idx] of data.handles) {
          const meta = store && store.indexes.find(i => i.id === indexId);
          state(idx).deleted = !meta;
          if (meta) state(idx).meta = meta;
        }
      }
    }
  }
  function step(tx) {
    const s = state(tx);
    if (s.finished) return;
    s.active = false;
    if (s.requests.length) {
      const {request,operation} = s.requests.shift();
      if (s.aborting) {
        if (request) finish(request,undefined,exception("AbortError"));
      } else {
        let result, error;
        try { result = operation(); } catch (e) { error = e; }
        s.active = !s.committing;
        if (!request) {
          if (error) abort(tx,error);
        } else {
          const sent = finish(request,result,error);
          if (sent < 0 && !s.committing) abort(tx,exception("AbortError"));
          else if (error && sent !== 0) abort(tx,error);
        }
      }
      task(() => step(tx));
      return;
    }
    const d = state(s.db), pool = d.pool;
    if (!s.aborting && s.mode !== "readonly") {
      try { commit(pool,s.work); } catch (error) { abort(tx,error); }
    }
    s.finished = true;
    const request = s.upgradeRequest;
    if (request) {
      d.upgrade = null;
      state(request).transaction = null;
      if (s.aborting) {
        d.closing = true;
        state(request).result = undefined;
        state(request).done = false;
      }
    }
    --d.pending;
    send(tx, new Event(s.aborting ? "abort" : "complete", {bubbles:s.aborting}), null, s.db);
    closeConnection(s.db);
    pool.busy = false;
    if (request) {
      task(() => {
        if (s.aborting || d.closing) finish(request,undefined,exception("AbortError"));
        else finish(request,s.db);
        doneOpen(pool);
      });
    }
    s.work = null;
    pump(pool);
  }
  function storeData(store, write) {
    const s = state(store);
    if (s.deleted) fail("InvalidStateError");
    active(s.tx);
    if (write && state(s.tx).mode === "readonly") fail("ReadOnlyError");
    return s;
  }
  function getStore(store) {
    const s = state(store);
    return transactionStore(s.tx,s.meta.id) || s.meta;
  }
  function lowerBound(rows, key) {
    let first = 0, end = rows.length;
    while (first < end) {
      const mid = (first + end) >>> 1;
      if (compare(rows[mid].key,key) < 0) first = mid+1;
      else end = mid;
    }
    return first;
  }
  function indexKeys(index, value) {
    const candidate = extract(value,index.keyPath);
    if (candidate === missing) return [];
    const keys = [];
    for (const v of (index.multiEntry && Array.isArray(candidate) ? candidate : [candidate])) {
      let key;
      try { key = normalizedKey(v); } catch (error) {
        if (error.name === "DataError") continue;
        throw error;
      }
      if (!keys.some(prev => compare(prev,key) === 0)) keys.push(key);
    }
    return keys;
  }
  function checkUnique(index,rows,value,primary) {
    const keys = indexKeys(index,value);
    if (!keys.length) return;
    for (const row of rows) {
      if (primary !== missing && compare(primary,row.key) === 0) continue;
      for (const other of indexKeys(index,row.value)) {
        if (keys.some(k => compare(k,other) === 0)) fail("ConstraintError");
      }
    }
  }
  function writeRecord(store, value, key, add, cursor) {
    const s = storeData(store,true), tx = state(s.tx);
    const inline = s.meta.keyPath !== null;
    if (!cursor && ((inline && key !== undefined) ||
        (!inline && key === undefined && !s.meta.autoIncrement))) fail("DataError");
    if (key !== undefined) key = normalizedKey(key);
    tx.active = false;
    try { value = clone(value); } finally { tx.active = !tx.aborting && !tx.committing; }
    if (inline) {
      const extracted = extract(value,s.meta.keyPath);
      if (extracted === missing) {
        if (!s.meta.autoIncrement || cursor) fail("DataError");
        inject(value,s.meta.keyPath,0);
      } else {
        const actual = normalizedKey(extracted);
        if (cursor && compare(key,actual) !== 0) fail("DataError");
        key = actual;
      }
    }
    return enqueue(s.tx,cursor || store,() => {
      const data = getStore(store), rows = data.records;
      if (key === undefined) {
        if (data.next > 9007199254740992) fail("ConstraintError");
        key = data.next;
        if (inline) inject(value,data.keyPath,key);
      }
      const i = lowerBound(rows,key);
      const present = i < rows.length && compare(rows[i].key,key) === 0;
      if (add && present) fail("ConstraintError");
      for (const idx of data.indexes) if (idx.unique) checkUnique(idx,rows,value,key);
      if (data.autoIncrement && typeof key === "number" && key >= data.next) {
        data.next = key >= 9007199254740992 ? Infinity : Math.floor(key)+1;
      }
      if (i === rows.length) rows.push({key,value});
      else rows.splice(i,present ? 1 : 0,{key,value});
      return clone(key);
    });
  }
  function rename(handle, name, isIndex) {
    name = toText(name);
    const s = state(handle), store = isIndex ? s.store : handle, info = state(store);
    if (s.deleted || info.deleted) fail("InvalidStateError");
    const tx = state(info.tx);
    if (tx.mode !== "versionchange") fail("InvalidStateError");
    active(info.tx);
    if (name === s.meta.name) return;
    const names = isIndex ? info.names : tx.names;
    if (names.contains(name)) fail("ConstraintError");
    s.meta.name = name;
    if (isIndex) updateNames(names,namesOf(getStore(store).indexes));
    else updateSchema(info.tx);
  }
  function makeIndex(store,meta) {
    const s = state(store);
    if (!s.handles.has(meta.id)) s.handles.set(meta.id,new IDBIndex(secret,store,meta));
    return s.handles.get(meta.id);
  }
  class IDBObjectStore {
    constructor(token,tx,meta) {
      init(this,token,{tx,meta,path:clone(meta.keyPath),names:nameList(meta.indexes),handles:new Map(),deleted:false});
    }
    get name() { return state(this).meta.name; }
    set name(value) { rename(this,value,false); }
    get keyPath() { return state(this).path; }
    get autoIncrement() { return state(this).meta.autoIncrement; }
    get transaction() { return state(this).tx; }
    get indexNames() { return state(this).names; }
    add(value,key=undefined) { requireArgs(arguments.length,1); return writeRecord(this,value,key,true); }
    put(value,key=undefined) { requireArgs(arguments.length,1); return writeRecord(this,value,key,false); }
    delete(query) {
      requireArgs(arguments.length,1);
      const s = storeData(this,true), range = toRange(query,false);
      return enqueue(s.tx,this,() => {
        const store = getStore(this);
        store.records = store.records.filter(row => !inside(range,row.key));
      });
    }
    clear() {
      const s = storeData(this,true);
      return enqueue(s.tx,this,() => { getStore(this).records = []; });
    }
    index(name) {
      requireArgs(arguments.length,1);
      name = toText(name);
      const s = state(this);
      if (s.deleted || state(s.tx).finished) fail("InvalidStateError");
      const meta = getStore(this).indexes.find(i => i.name === name);
      if (!meta) fail("NotFoundError");
      return makeIndex(this,meta);
    }
    createIndex(name,keyPath,options={}) {
      requireArgs(arguments.length,2);
      name = toText(name);
      const s = state(this), tx = state(s.tx);
      if (tx.mode !== "versionchange" || s.deleted) fail("InvalidStateError");
      active(s.tx);
      if (s.names.contains(name)) fail("ConstraintError");
      const path = pathValue(keyPath,false);
      if (options == null) options = {};
      const multi = !!options.multiEntry;
      if (multi && Array.isArray(path)) fail("InvalidAccessError");
      const meta = {name,keyPath:path,unique:!!options.unique,multiEntry:multi,id:++tx.work.sequence};
      const store = getStore(this);
      store.indexes.push(meta);
      updateNames(s.names,namesOf(store.indexes));
      if (meta.unique) tx.requests.push({request:null,operation:() => {
        const seen = [];
        for (const row of store.records) {
          for (const key of indexKeys(meta,row.value)) {
            const i = lowerBound(seen,key);
            if (i < seen.length && compare(seen[i].key,key) === 0) fail("ConstraintError");
            seen.splice(i,0,{key});
          }
        }
      }});
      return makeIndex(this,meta);
    }
    deleteIndex(name) {
      requireArgs(arguments.length,1);
      name = toText(name);
      const s = state(this);
      if (state(s.tx).mode !== "versionchange" || s.deleted) fail("InvalidStateError");
      active(s.tx);
      const indexes = getStore(this).indexes;
      const index = indexes.findIndex(idx => idx.name === name);
      if (index < 0) fail("NotFoundError");
      const meta = indexes.splice(index,1)[0];
      if (s.handles.has(meta.id)) state(s.handles.get(meta.id)).deleted = true;
      updateNames(s.names,namesOf(indexes));
    }
  }
  class IDBIndex {
    constructor(token,store,meta) { init(this,token,{store,meta,path:clone(meta.keyPath),deleted:false}); }
    get name() { return state(this).meta.name; }
    set name(value) { rename(this,value,true); }
    get objectStore() { return state(this).store; }
    get keyPath() { return state(this).path; }
    get multiEntry() { return state(this).meta.multiEntry; }
    get unique() { return state(this).meta.unique; }
  }
  class IDBRecord {
    constructor(token,row) { init(this,token,clone(row)); }
    get key() { return state(this).key; }
    get primaryKey() { return state(this).primaryKey; }
    get value() { return state(this).value; }
  }

  function direction(value) {
    const dir = value === undefined ? "next" : toText(value);
    if (!["next","nextunique","prev","prevunique"].includes(dir)) throw new TypeError("Invalid direction");
    return dir;
  }
  function storeOf(source) { return state(source).store || source; }
  function sourceTransaction(source) {
    if (state(source).deleted) fail("InvalidStateError");
    return storeData(storeOf(source),false).tx;
  }
  function sorted(source,range,dir) {
    const store = storeOf(source), records = getStore(store).records;
    let rows = [];
    if (store === source) {
      for (const row of records) {
        if (inside(range,row.key)) rows.push({key:row.key,primaryKey:row.key,value:row.value});
      }
    } else {
      const index = state(source).meta;
      for (const row of records) {
        for (const key of indexKeys(index,row.value)) {
          if (inside(range,key)) rows.push({key,primaryKey:row.key,value:row.value});
        }
      }
      rows.sort((a,b) => compare(a.key,b.key) || compare(a.primaryKey,b.primaryKey));
      if (dir.endsWith("unique")) rows = rows.filter((r,i) => !i || compare(rows[i-1].key,r.key) !== 0);
    }
    if (dir.startsWith("prev")) rows.reverse();
    return rows;
  }
  function getOne(source,query,keys) {
    const tx = sourceTransaction(source), range = toRange(query,false);
    return enqueue(tx,source,() => {
      const row = sorted(source,range,"next")[0];
      if (row) return clone(keys ? row.primaryKey : row.value);
    });
  }
  function getMany(source,query,limit,mode) {
    let dir = "next";
    if (mode === "records" || (query && typeof query === "object" &&
        !(query instanceof IDBKeyRange) && !Array.isArray(query) && !(query instanceof Date) &&
        !(query instanceof ArrayBuffer) && !ArrayBuffer.isView(query))) {
      const options = query || {};
      if (typeof options !== "object") throw new TypeError("Expected options");
      limit = options.count; dir = direction(options.direction); query = options.query;
    }
    if (limit !== undefined) limit = uint(limit,4294967296);
    const tx = sourceTransaction(source), range = toRange(query,true);
    return enqueue(tx,source,() => {
      let rows = sorted(source,range,dir);
      if (limit) rows = rows.slice(0,limit);
      if (mode === "records") return rows.map(row => new IDBRecord(secret,row));
      return rows.map(row => clone(mode === "keys" ? row.primaryKey : row.value));
    });
  }
  const operations = {
    get(query) { requireArgs(arguments.length,1); return getOne(this,query,false); },
    getKey(query) { requireArgs(arguments.length,1); return getOne(this,query,true); },
    getAll(query=undefined,count=undefined) { return getMany(this,query,count,"values"); },
    getAllKeys(query=undefined,count=undefined) { return getMany(this,query,count,"keys"); },
    getAllRecords(options={}) { return getMany(this,options,undefined,"records"); },
    count(query=undefined) {
      const tx = sourceTransaction(this), range = toRange(query,true);
      return enqueue(tx,this,() => sorted(this,range,"next").length);
    },
    openCursor(query=undefined,dir=undefined) { return openCursor(this,query,dir,true); },
    openKeyCursor(query=undefined,dir=undefined) { return openCursor(this,query,dir,false); }
  };
  for (const proto of [IDBObjectStore.prototype,IDBIndex.prototype]) {
    for (const name of Object.keys(operations)) Object.defineProperty(proto,name,
      {value:operations[name],writable:true,configurable:true,enumerable:true});
  }

  function openCursor(source,query,dir,values) {
    dir = direction(dir);
    const tx = sourceTransaction(source), range = toRange(query,true);
    const data = {source, tx, dir, range, values, row:null, current:null, got:false};
    const cursor = values ? new IDBCursorWithValue(secret,data) : new IDBCursor(secret,data);
    data.request = enqueue(tx,source,() => move(cursor,1));
    return data.request;
  }
  function move(cursor,count,key,primary) {
    const s = state(cursor), sign = s.dir.startsWith("prev") ? -1 : 1;
    for (const row of sorted(s.source,s.range,s.dir)) {
      if (s.row) {
        const cmp = compare(row.key,s.row.key) || (s.dir.endsWith("unique") ? 0 : compare(row.primaryKey,s.row.primaryKey));
        if (cmp*sign <= 0) continue;
      }
      if (key !== undefined) {
        const cmp = compare(row.key,key) || (primary === undefined ? 0 : compare(row.primaryKey,primary));
        if (cmp*sign < 0) continue;
      }
      if (--count === 0) {
        s.got = true; s.row = row;
        s.current = {key:clone(row.key),primaryKey:clone(row.primaryKey),value:s.values ? clone(row.value) : undefined};
        return cursor;
      }
    }
    s.got = false; s.row = null; s.current = null;
    return null;
  }
  function cursorState(cursor,write,paired) {
    const s = state(cursor);
    active(s.tx);
    if (write && state(s.tx).mode === "readonly") fail("ReadOnlyError");
    if (state(s.source).deleted || state(storeOf(s.source)).deleted) fail("InvalidStateError");
    if (paired && (s.source === storeOf(s.source) || s.dir.endsWith("unique"))) fail("InvalidAccessError");
    if (!s.got || (write && !s.values)) fail("InvalidStateError");
    return s;
  }
  function advance(cursor,count,key,primary,paired) {
    const s = cursorState(cursor,false,paired);
    if (key !== undefined || paired) {
      key = normalizedKey(key);
      if (paired) primary = normalizedKey(primary);
      const cmp = compare(key,s.row.key) || (paired ? compare(primary,s.row.primaryKey) : 0);
      if (s.dir.startsWith("prev") ? cmp >= 0 : cmp <= 0) fail("DataError");
    }
    s.got = false;
    state(s.request).done = false;
    enqueue(s.tx,s.source,() => move(cursor,count,key,primary),s.request);
  }
  class IDBCursor {
    constructor(token, data) { init(this,token,data); }
    get source() { return state(this).source; }
    get direction() { return state(this).dir; }
    get request() { return state(this).request; }
    get key() { const row = state(this).current; return row ? row.key : undefined; }
    get primaryKey() { const row = state(this).current; return row ? row.primaryKey : undefined; }
    advance(count) {
      requireArgs(arguments.length,1);
      count = uint(count,4294967296);
      if (!count) throw new TypeError("A positive count is required");
      advance(this,count);
    }
    continue(key=undefined) { advance(this,1,key); }
    continuePrimaryKey(key,primaryKey) {
      requireArgs(arguments.length,2);
      advance(this,1,key,primaryKey,true);
    }
    update(value) {
      requireArgs(arguments.length,1);
      const s = cursorState(this,true);
      return writeRecord(storeOf(s.source),value,s.row.primaryKey,false,this);
    }
    delete() {
      const s = cursorState(this,true), key = s.row.primaryKey;
      return enqueue(s.tx,this,() => {
        const data = getStore(storeOf(s.source)), i = lowerBound(data.records,key);
        if (i < data.records.length && compare(data.records[i].key,key) === 0) data.records.splice(i,1);
      });
    }
  }
  class IDBCursorWithValue extends IDBCursor {
    get value() { const row = state(this).current; return row ? row.value : undefined; }
  }
  for (const type of [IDBFactory, IDBKeyRange, IDBVersionChangeEvent, IDBRequest, IDBOpenDBRequest,
      IDBDatabase, IDBTransaction, IDBObjectStore, IDBIndex, IDBCursor, IDBCursorWithValue,
      IDBRecord, DOMStringList]) {
    Object.defineProperty(type.prototype,Symbol.toStringTag,{value:type.name,configurable:true});
    Object.defineProperty(globalThis,type.name,{value:type, configurable:true,writable:true});
  }
  const factory = new IDBFactory(secret);
  Object.defineProperty(globalThis,"indexedDB",{enumerable:true, configurable:true,get() {return factory;}});
});
