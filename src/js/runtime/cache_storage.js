(backend => {
  // A single generation-checked write publishes every entry of addAll.
  const read = () => {
    const snapshot = backend("cache-read");
    return snapshot ? [snapshot[0],JSON.parse(snapshot[1])] : [null,[]];
  };
  const change = fn => {
    const [generation,stores] = read();
    const result = fn(stores);
    backend("cache-write",generation,JSON.stringify(stores));
    return result;
  };
  const rows = (stores,name) => {
    const store = stores.find(s=>s.name===name);
    if (!store) throw new DOMException("Cache was deleted","InvalidStateError");
    return store.rows;
  };
  const asRequest = input => input instanceof Request ? input : new Request(input);
  const address = (input,ignoreSearch) => {
    const url = new URL(input);
    url.hash = "";
    if (ignoreSearch) url.search = "";
    return url.href;
  };
  const matches = (row,q,options) => {
    if (q === undefined) return true;
    if (q.method !== "GET" && !options.ignoreMethod) return false;
    if (address(q.url,options.ignoreSearch) !== address(row.url,options.ignoreSearch)) return false;
    if (options.ignoreVary) return true;
    const headers = new Headers(row.request);
    return row.vary.every(k=>headers.get(k)===q.headers.get(k));
  };
  const restore = row => {
    if (row.type === "opaque") return backend("cache-opaque");
    const bytes = row.body === null ? null : backend("cache-decode",row.body);
    return new Response(bytes,{status:row.status,statusText:row.text,headers:row.headers});
  };
  const capture = async (q,res) => {
    if (q.method !== "GET" || !/^https?:/.test(q.url) || !(res instanceof Response) ||
        res.status === 206 || (res.status === 0 && res.type !== "opaque") || res.bodyUsed || (res.body && res.body.locked))
      throw new TypeError("Uncacheable request or response");
    const vary = (res.headers.get("vary")||"").split(",").map(k=>k.trim()).filter(Boolean);
    if (vary.includes("*")) throw new TypeError("Vary wildcard");
    const body = res.body === null ? null : backend("cache-encode",await res.arrayBuffer());
    return {url:address(q.url,false), request:Array.from(q.headers), vary, body,
      type:res.type,status:res.status,text:res.statusText,headers:Array.from(res.headers)};
  };
  const insert = (entries,q,row) => {
    for (let i=entries.length-1;i>=0;i--) if (matches(entries[i],q,{})) entries.splice(i,1);
    entries.push(row);
  };
  const secret = {};
  class Cache {
    #name;
    constructor(token,name) {
      if (token !== secret) throw new TypeError("Illegal constructor");
      this.#name = name;
    }
    async match(input,options={}) {
      const q = asRequest(input);
      const row = rows(read()[1],this.#name).find(r=>matches(r,q,options));
      return row && restore(row);
    }
    async matchAll(input,options={}) {
      const q = input===undefined ? undefined : asRequest(input);
      return rows(read()[1],this.#name).filter(r=>matches(r,q,options)).map(restore);
    }
    async keys(input,options={}) {
      const q = input===undefined ? undefined : asRequest(input);
      return rows(read()[1],this.#name).filter(r=>matches(r,q,options)).map(r=>new Request(r.url,{headers:r.request}));
    }
    async put(input,response) {
      const q = asRequest(input), row = await capture(q,response);
      change(stores=>insert(rows(stores,this.#name),q,row));
    }
    async delete(input,options={}) {
      const q=asRequest(input);
      return change(stores=>{
        const entries=rows(stores,this.#name), count=entries.length;
        for(let i=count-1;i>=0;i--) if(matches(entries[i],q,options)) entries.splice(i,1);
        return entries.length!==count;
      });
    }
    add(input) { return this.addAll([input]); }
    async addAll(inputs) {
      const requests=Array.from(inputs,asRequest);
      const batch=await Promise.all(requests.map(async q=>{
        if(q.method!=="GET" || !/^https?:/.test(q.url)) throw new TypeError("Invalid request");
        const res=await fetch(q);
        if(!res.ok) throw new TypeError("Fetch failed");
        return capture(q,res);
      }));
      change(stores=>{
        const entries=rows(stores,this.#name);
        for(let i=0;i<batch.length;i++) {
          if(batch.slice(0,i).some(row=>matches(row,requests[i],{}))) throw new DOMException("Duplicate request","InvalidStateError");
          insert(entries,requests[i],batch[i]);
        }
      });
    }
  }
  class CacheStorage {
    constructor(token) { if (token!==secret) throw new TypeError("Illegal constructor"); }
    async open(name) {
      name=String(name);
      if(!read()[1].some(s=>s.name===name)) change(stores=>stores.push({name,rows:[]}));
      return new Cache(secret,name);
    }
    async has(name) { return read()[1].some(s=>s.name===String(name)); }
    async keys() { return read()[1].map(s=>s.name); }
    async delete(name) {
      return change(stores=>{
        const i=stores.findIndex(s=>s.name===String(name));
        if(i<0) return false;
        stores.splice(i,1);
        return true;
      });
    }
    async match(input,options={}) {
      const q=asRequest(input);
      for(const store of read()[1]) {
        if(options.cacheName!==undefined && store.name!==String(options.cacheName)) continue;
        const row=store.rows.find(r=>matches(r,q,options));
        if(row) return restore(row);
      }
    }
  }
  globalThis.Cache=Cache;
  globalThis.CacheStorage=CacheStorage;
  globalThis.caches=new CacheStorage(secret);
})
