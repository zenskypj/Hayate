((secure,position) => {
  const expose = (name,value) => Object.defineProperty(globalThis,name,{value,writable:true,configurable:true});
  const priorities = ["user-blocking","user-visible","background"];
  const tasks = priorities.map(()=>[]);
  let scheduled = false;
  const pump = () => {
    scheduled = false;
    for (const queue of tasks) {
      while (queue.length) {
        const task = queue.shift();
        if (task.cancelled) continue;
        task.run();
        if (tasks.some(q=>q.length)) schedule();
        return;
      }
    }
  };
  const schedule = () => {
    if(!scheduled) { scheduled=true; setTimeout(pump,0); }
  };
  const postTask = (callback,options={}) => new Promise((resolve,reject)=>{
    if(typeof callback !== "function") throw new TypeError("Expected task callback");
    const priority = priorities.indexOf(options.priority || "user-visible");
    const delay = options.delay === undefined ? 0 : +options.delay;
    if(priority<0 || delay<0 || !Number.isFinite(delay)) throw new TypeError("Invalid task options");
    const signal = options.signal;
    if(signal && signal.aborted) { reject(signal.reason); return; }
    let timer;
    const abort = () => {
      task.cancelled=true;
      if(timer!==undefined) clearTimeout(timer);
      reject(signal.reason);
    };
    const task = {run() {
      if(signal) signal.removeEventListener("abort",abort);
      try {resolve(callback());} catch(e){reject(e);}
    }};
    if(signal) signal.addEventListener("abort",abort,{once:true});
    const enqueue = ()=>{tasks[priority].push(task);schedule();};
    if(delay) timer=setTimeout(enqueue,delay);
    else enqueue();
  });
  expose("scheduler",{postTask,yield(){return postTask(()=>{});}});

  const names=["protocol","username","password","hostname","port","pathname","search","hash"];
  function components(input,base,pattern) {
    if(typeof input==="object") {
      const fields={};
      if(input.baseURL) Object.assign(fields,components(String(input.baseURL),undefined,false));
      for(const key of names) if(input[key]!==undefined) fields[key]=String(input[key]);
      if(input.baseURL && input.pathname && !input.pathname.startsWith("/"))
        fields.pathname=new URL(input.pathname,input.baseURL).pathname;
      return fields;
    }
    if(pattern) {
      const parts=/^([^:]+):\/\/([^/]*)(.*)$/.exec(String(input));
      const fields={};
      let path=String(input);
      if(parts) {
        fields.protocol=parts[1];
        const host=parts[2].split(/:(?=[0-9]+$)/);
        fields.hostname=host[0]; fields.port=host[1]||"";
        path=parts[3];
      } else {
        if(!base) throw new TypeError("Relative pattern requires a base URL");
        const url=new URL(base);
        fields.protocol=url.protocol.slice(0,-1); fields.hostname=url.hostname; fields.port=url.port;
        if(!path.startsWith("/")) path=url.pathname.slice(0,url.pathname.lastIndexOf("/")+1)+path;
      }
      const hash=path.indexOf("#");
      if(hash>=0){fields.hash=path.slice(hash+1);path=path.slice(0,hash);}
      const query=path.indexOf("?");
      if(query>=0 && query<path.length-1){fields.search=path.slice(query+1);path=path.slice(0,query);}
      if(path) fields.pathname=path;
      return fields;
    }
    const url=base===undefined ? new URL(input) : new URL(input,base);
    return {protocol:url.protocol.slice(0,-1),username:url.username,password:url.password,
      hostname:url.hostname,port:url.port,pathname:url.pathname,search:url.search.slice(1),hash:url.hash.slice(1)};
  }
  function compile(pattern,key,ignoreCase) {
    const labels=[];
    let source="^",count=0,custom=false;
    const literal=c=>"\\^$.*+?()[]{}|".includes(c) ? "\\"+c : c;
    for(let i=0;i<pattern.length;) {
      const c=pattern[i++];
      if(c==="\\") {if(i===pattern.length)throw new TypeError("Invalid escape");source+=literal(pattern[i++]);continue;}
      if(c==="*") {source+="(.*)";labels.push(String(count++));continue;}
      if(c!==":") {source+=literal(c);continue;}
      const token=/^[A-Za-z_$][\w$]*/.exec(pattern.slice(i));
      if(!token || labels.includes(token[0])) throw new TypeError("Invalid parameter");
      labels.push(token[0]); i+=token[0].length;
      let expr=key==="pathname"?"[^/]+?":key==="hostname"?"[^.]+?":".+?";
      if(pattern[i]==="(") {
        const end=pattern.indexOf(")",i+1);
        if(end<0 || pattern.slice(i+1,end).includes("(")) throw new TypeError("Invalid regexp");
        expr=pattern.slice(i+1,end); i=end+1; custom=true;
      }
      const mod=pattern[i];
      if(mod==="?" || mod==="+" || mod==="*") {
        i++;
        const slash=source.endsWith("/")?"/":"";
        if(slash) source=source.slice(0,-1);
        if(mod!=="?") expr+="(?:"+slash+expr+")*";
        source+="(?:"+slash+"("+expr+"))"+(mod==="+"?"":"?");
      } else source+="("+expr+")";
    }
    return {labels,custom,re:new RegExp(source+"$",ignoreCase?"i":"")};
  }
  class URLPattern {
    #patterns={};
    constructor(input={},base,options={}) {
      if(typeof base==="object"){ options=base; base=undefined; }
      const fields=components(input,base,true);
      for(const key of names) {
        const pattern=fields[key]===undefined?"*":fields[key];
        Object.defineProperty(this,key,{value:pattern,enumerable:true});
        this.#patterns[key]=compile(pattern,key,options.ignoreCase || key==="hostname" || key==="protocol");
      }
    }
    get hasRegExpGroups(){return names.some(k=>this.#patterns[k].custom);}
    exec(input={},base) {
      let fields;
      try{fields=components(input,base,false);}catch(e){return null;}
      const result={inputs:base===undefined?[input]:[input,base]};
      for(const key of names) {
        const value=fields[key]||"", pattern=this.#patterns[key], m=pattern.re.exec(value);
        if(!m)return null;
        const groups=Object.create(null);
        pattern.labels.forEach((label,i)=>{groups[label]=m[i+1];});
        result[key]={input:value,groups};
      }
      return result;
    }
    test(input,base){return this.exec(input,base)!==null;}
  }
  expose("URLPattern",URLPattern);
  if(typeof document==="undefined") return;
  if(secure) {
    class CookieStore extends EventTarget {
      onchange=null;
      async getAll(options={}) {
        const name=typeof options==="string"?options:options.name;
        if(options.url && new URL(options.url,location.href).href!==location.href) throw new TypeError("Invalid cookie URL");
        const matches=[];
        for(const part of document.cookie.split(";")) {
          const eq=part.indexOf("=");
          if(eq<0) continue;
          const key=part.slice(0,eq).trim();
          if(name===undefined || key===name) matches.push({name:key,value:part.slice(eq+1)});
        }
        return matches;
      }
      async get(options){return (await this.getAll(options))[0]||null;}
      async set(input,value) {
        const options=typeof input==="string"?{name:input,value}:input;
        const name=String(options.name), v=String(options.value), path=String(options.path||"/");
        const sameSite=options.sameSite||"strict";
        if(options.name===undefined || options.value===undefined || !name || /[=;\s\x00-\x1f]/.test(name) ||
           /[;\x00-\x1f]/.test(v+path) || !path.startsWith("/") || !["strict","lax","none"].includes(sameSite))
          throw new TypeError("Invalid cookie");
        let cookie=name+"="+v+"; Path="+path+"; SameSite="+sameSite;
        cookie+="; Secure";
        if(options.domain) {
          const domain=String(options.domain).toLowerCase();
          if(!/^[a-z0-9-]+(\.[a-z0-9-]+)*$/.test(domain) || !(location.hostname===domain || location.hostname.endsWith("."+domain)))
            throw new TypeError("Invalid domain");
          cookie+="; Domain="+domain;
        }
        if(options.expires!=null) cookie+="; Expires="+new Date(options.expires).toUTCString();
        const before=await this.get(name);
        document.cookie=cookie;
        const after=await this.get(name);
        if((before && before.value)!==(after && after.value)){
          const event=new Event("change");
          event.changed=after?[after]:[];event.deleted=after?[]:[{name}];
          this.dispatchEvent(event);
        }
      }
      async delete(input) {
        const options=typeof input==="string"?{name:input}:input;
        await this.set({...options,value:"",expires:0});
      }
    }
    expose("CookieStore",CookieStore);
    expose("cookieStore",new CookieStore());
  }
  const entryStates=new WeakMap();
  const changes=new WeakMap();
  class NavigationCurrentEntryChangeEvent extends Event {
    constructor(type,init) {
      super(type,init);
      const from=init.from;
      if(!entryStates.has(from)) throw new TypeError("Navigation history entry required");
      const kind=init.navigationType;
      const navigationType=kind==null?null:String(kind);
      if(navigationType!==null && !["push","replace","reload","traverse"].includes(navigationType))
        throw new TypeError("Invalid navigation type");
      changes.set(this,{from,navigationType});
    }
    get from(){return changes.get(this).from;}
    get navigationType(){return changes.get(this).navigationType;}
  }
  expose("NavigationCurrentEntryChangeEvent",NavigationCurrentEntryChangeEvent);
  const entries=new Map();
  let serial=0;
  function current() {
    const index=position();
    let entry=entries.get(index);
    if(!entry || entry.url!==location.href) {
      const state=history.state;
      entry=Object.freeze({url:location.href,index,key:String(index),id:String(++serial),sameDocument:true,
        getState(){return structuredClone(entryStates.get(this));}});
      entryStates.set(entry,state);
      entries.set(index,entry);
    }
    return entry;
  }
  class Navigation extends EventTarget {
    oncurrententrychange=null;
    get currentEntry(){return current();}
    get canGoBack(){return position()>0;}
    get canGoForward(){return position()+1<history.length;}
    entries(){current();return Array.from(entries.values()).sort((a,b)=>a.index-b.index);}
    updateCurrentEntry(options) {
      const from=current();
      history.replaceState(options.state,"");
      entryStates.set(from,history.state);
      this.dispatchEvent(new NavigationCurrentEntryChangeEvent("currententrychange",{from}));
    }
    traverseTo(key) {
      const delta=Number(key)-position();
      const committed=new Promise((resolve,reject)=>{
        if(!Number.isInteger(delta) || Number(key)<0 || Number(key)>=history.length)
          throw new DOMException("Unknown entry","InvalidStateError");
        if(!delta){resolve(current());return;}
        addEventListener("popstate",()=>resolve(current()),{once:true});
        history.go(delta);
      });
      return {committed,finished:committed};
    }
    back(){return this.traverseTo(position()-1);}
    forward(){return this.traverseTo(position()+1);}
    navigate(url,options={}) {
      const committed=new Promise((resolve,reject)=>{
        const target=new URL(url,document.baseURI);
        const from=current();
        if(target.href.split("#")[0]===location.href.split("#")[0]) {
          if(options.history==="replace") history.replaceState(options.state,"",target.href);
          else history.pushState(options.state,"",target.href);
          entries.delete(position());
          this.dispatchEvent(new NavigationCurrentEntryChangeEvent("currententrychange",{
            from,navigationType:options.history==="replace"?"replace":"push"
          }));
          resolve(current());
        } else {
          if(options.history==="replace") location.replace(target.href);
          else location.assign(target.href);
        }
      });
      return {committed,finished:committed};
    }
  }
  expose("navigation",new Navigation());
})
