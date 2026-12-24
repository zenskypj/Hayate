((update) => {
  'use strict';
  const define = (o, key, value) => Object.defineProperty(o, key, {value, writable:true, configurable:true});
  const publish = C => {
    define(globalThis,C.name,C);
    Object.defineProperty(C.prototype,Symbol.toStringTag,{value:C.name,configurable:true});
  };
  const token = {};
  class Touch {
    constructor(init) {
      if (!init || !('identifier' in init) || !(init.target instanceof EventTarget)) throw new TypeError('Touch target and identifier required');
      this.identifier = init.identifier|0;
      this.target = init.target;
      for (const name of ['clientX','clientY','pageX','pageY','screenX','screenY','radiusX','radiusY','rotationAngle','force']) this[name] = Number(init[name] || 0);
      Object.freeze(this);
    }
  }
  publish(Touch);
  class DataTransferItem {
    constructor(key,data,type) {
      if (key !== token) throw new TypeError('Illegal constructor');
      this.kind = typeof data === 'string' ? 'string' : 'file';
      this.type = type;
      this._data = data;
      Object.freeze(this);
    }
    getAsFile() { return this.kind === 'file' ? this._data : null; }
    getAsString(callback) {
      if (callback && this.kind === 'string') setTimeout(()=>callback(this._data),0);
    }
  }
  publish(DataTransferItem);
  const lists = new WeakMap();
  function sync(list) {
    const {items,files} = lists.get(list);
    for (const [out,values] of [[list,items],[files,items.filter(x=>x.kind==='file').map(x=>x.getAsFile())]]) {
      for (let i=values.length;i<out.length;i++) delete out[i];
      for (let i=0;i<values.length;i++) Object.defineProperty(out,i,{value:values[i],configurable:true,enumerable:true});
      Object.defineProperty(out,'length',{value:values.length,configurable:true});
    }
  }
  class DataTransferItemList {
    constructor(key) {
      if(key!==token) throw new TypeError('Illegal constructor');
      lists.set(this,{items:[],files:Object.create(FileList.prototype)});
      sync(this);
    }
    add(data,type) {
      const items=lists.get(this).items;
      if(data instanceof File) type=data.type;
      else {
        if(arguments.length<2) throw new TypeError('File or string and type required');
        data=String(data);
        type=String(type).toLowerCase();
        if(items.some(x=>x.kind==='string' && x.type===type)) throw new DOMException('Duplicate type','NotSupportedError');
      }
      const item=new DataTransferItem(token,data,type);
      items.push(item);
      sync(this);
      return item;
    }
    remove(index) { lists.get(this).items.splice(index>>>0,1); sync(this); }
    clear() { lists.get(this).items.length=0; sync(this); }
    [Symbol.iterator]() { return lists.get(this).items.values(); }
  }
  publish(DataTransferItemList);
  const format = s => {
    const type=String(s).toLowerCase();
    return type==='text'?'text/plain':type==='url'?'text/uri-list':type;
  };
  class DataTransfer {
    constructor() {
      this.dropEffect='none';
      this.effectAllowed='none';
      Object.defineProperty(this,'items',{value:new DataTransferItemList(token)});
    }
    get files(){return lists.get(this.items).files;}
    get types(){
      const types=lists.get(this.items).items.filter(x=>x.kind==='string').map(x=>x.type);
      if(this.files.length) types.push('Files');
      return Object.freeze(types);
    }
    getData(type){
      const item=lists.get(this.items).items.find(x=>x.kind==='string' && x.type===format(type));
      return item?item._data:'';
    }
    setData(type,data){
      type=format(type);
      const items=lists.get(this.items).items;
      const i=items.findIndex(x=>x.kind==='string' && x.type===type);
      if(i<0) this.items.add(String(data),type);
      else { items[i]=new DataTransferItem(token,String(data),type); sync(this.items); }
    }
    clearData(type){
      for(let i=this.items.length-1;i>=0;i--){
        const item=this.items[i];
        if(item.kind==='string' && (type===undefined || item.type===format(type)))this.items.remove(i);
      }
    }
  }
  publish(DataTransfer);

  const hosts=new WeakMap(), attached=new WeakSet();
  class CustomStateSet extends Set {
    constructor(key,element){
      if(key!==token)throw new TypeError('Illegal constructor');
      super();
      hosts.set(this,element);
    }
    add(key){super.add(String(key)); update(hosts.get(this),'states',Array.from(this)); return this;}
    delete(key){const removed=super.delete(String(key)); if(removed)update(hosts.get(this),'states',Array.from(this)); return removed;}
    clear(){super.clear();update(hosts.get(this),'states',[]);}
  }
  publish(CustomStateSet);
  const flags=['badInput','customError','patternMismatch','rangeOverflow','rangeUnderflow','stepMismatch','tooLong','tooShort','typeMismatch','valueMissing'];
  const internals=new WeakMap();
  function associated(self) {
    const element=hosts.get(self);
    if (!element.constructor.formAssociated) throw new DOMException('Not form-associated','NotSupportedError');
    return element;
  }
  class ElementInternals {
    constructor(key,element){
      if(key!==token) throw new TypeError('Illegal constructor');
      hosts.set(this,element);
      Object.defineProperty(this,'states',{value:new CustomStateSet(token,element)});
      const validity={valid:true};
      for(const flag of flags)validity[flag]=false;
      internals.set(this,{validity,message:''});
    }
    get shadowRoot(){return update(hosts.get(this),'shadow');}
    get form(){return update(associated(this),'form');}
    get labels(){return update(associated(this),'labels');}
    get willValidate(){return update(associated(this),'willValidate');}
    get validity(){associated(this);return internals.get(this).validity;}
    get validationMessage(){return this.willValidate?internals.get(this).message:'';}
    setFormValue(value){update(associated(this),'value',value===null?null:String(value));}
    setValidity(options={},message='',anchor){
      const host=associated(this);
      const errors=flags.filter(key=>options[key]);
      if(errors.length && !message)throw new TypeError('Validation message required');
      if(anchor && !host.contains(anchor) && !(this.shadowRoot && this.shadowRoot.contains(anchor)))throw new DOMException('Invalid validation anchor','NotFoundError');
      const state=internals.get(this);
      for(const key of flags)state.validity[key]=errors.includes(key);
      state.validity.valid=!errors.length;
      state.message=errors.length?String(message):'';
      update(host,'validity',errors,state.message);
    }
    checkValidity(){
      if(!this.willValidate || this.validity.valid)return true;
      associated(this).dispatchEvent(new Event('invalid',{cancelable:true}));
      return false;
    }
    reportValidity(){return this.checkValidity();}
  }
  publish(ElementInternals);
  define(HTMLElement.prototype,'attachInternals',function attachInternals(){
    if(!this.localName.includes('-') || !customElements.get(this.localName) || attached.has(this))
      throw new DOMException('Element cannot attach internals','NotSupportedError');
    attached.add(this);
    return new ElementInternals(token,this);
  });
  function installSearch() {
    const texts = root => {
      const result=[];
      const walker=document.createTreeWalker(root,4);
      let node;
      while((node=walker.nextNode())) if(node.data && !node.parentElement.closest('script,style,template')) result.push(node);
      return result;
    };
    define(globalThis,'find',function find(text,caseSensitive=false,backwards=false,wrap=false,wholeWord=false){
      const nodes=texts(document.body || document.documentElement);
      const needle=caseSensitive?String(text):String(text).toLowerCase();
      if(!needle)return false;
      const selection=getSelection();
      let start=nodes.indexOf(selection.focusNode);
      if(backwards)nodes.reverse();
      if(start>=0 && backwards)start=nodes.length-1-start;
      for(let i=0;i<nodes.length+(wrap && start>=0?start+1:0);i++){
        if(i<start)continue;
        const node=nodes[i%nodes.length];
        const data=caseSensitive?node.data:node.data.toLowerCase();
        let pos=i===start?selection.focusOffset:(backwards?data.length:0);
        while(pos>=0 && pos<=data.length){
          if(backwards && pos<needle.length)break;
          const k=backwards?data.lastIndexOf(needle,pos-needle.length):data.indexOf(needle,pos);
          if(k<0)break;
          if(!wholeWord || !(/\w/.test(data.charAt(k-1)) || /\w/.test(data.charAt(k+needle.length)))){
            const range=document.createRange();
            range.setStart(node,k);
            range.setEnd(node,k+needle.length);
            selection.removeAllRanges();
            selection.addRange(range);
            node.parentElement.scrollIntoView({block:'nearest'});
            return true;
          }
          pos=backwards?k:k+needle.length;
        }
      }
      return false;
    });
    class CaretPosition {
      constructor(key,node,offset){
        if(key!==token)throw new TypeError('Illegal constructor');
        this.offsetNode=node;
        this.offset=offset;
      }
      getClientRect(){
        const r=document.createRange();
        r.setStart(this.offsetNode,this.offset);
        r.collapse(true);
        return r.getBoundingClientRect();
      }
    }
    publish(CaretPosition);
    define(Document.prototype,'caretPositionFromPoint',function caretPositionFromPoint(x,y){
      const element=this.elementFromPoint(x,y);
      if(!element)return null;
      const r=this.createRange();
      let best=new CaretPosition(token,element,0), score=Infinity;
      for(const node of texts(element)){
        r.selectNodeContents(node);
        const rect=r.getBoundingClientRect();
        const dy=Math.max(rect.top-y,y-rect.bottom,0);
        const d=dy*dy+Math.max(rect.left-x,x-rect.right,0)**2;
        if(d>=score)continue;
        score=d;
        let low=0, high=node.length;
        while(low<high){
          const mid=(low+high)>>>1;
          r.setStart(node,mid);
          r.setEnd(node,mid+1);
          const c=r.getBoundingClientRect();
          if(y>c.bottom || (y>=c.top && x>(c.left+c.right)/2)) low=mid+1;
          else high=mid;
        }
        best=new CaretPosition(token,node,low);
      }
      return best;
    });
    define(Document.prototype,'caretRangeFromPoint',function caretRangeFromPoint(x,y){
      const p=this.caretPositionFromPoint(x,y);
      if(!p)return null;
      const range=this.createRange();
      range.setStart(p.offsetNode,p.offset);
      range.collapse(true);
      return range;
    });
  }

  function installXPath(){
    const names=['ANY_TYPE','NUMBER_TYPE','STRING_TYPE','BOOLEAN_TYPE','UNORDERED_NODE_ITERATOR_TYPE','ORDERED_NODE_ITERATOR_TYPE','UNORDERED_NODE_SNAPSHOT_TYPE','ORDERED_NODE_SNAPSHOT_TYPE','ANY_UNORDERED_NODE_TYPE','FIRST_ORDERED_NODE_TYPE'];
    const invalid=()=>{throw new DOMException('Unsupported or malformed XPath expression','SyntaxError');};
    class XPathResult {
      constructor(key,nodes,type,scalar){
        if(key!==token)throw new TypeError('Illegal constructor');
        this.resultType=type;
        this._nodes=nodes;
        this._index=0;
        this.invalidIteratorState=false;
        if(type===1)this.numberValue=Number(scalar);
        else if(type===2)this.stringValue=String(scalar);
        else if(type===3)this.booleanValue=Boolean(scalar);
        else if(type>=8)this.singleNodeValue=nodes[0]||null;
        else if(type>=6)this.snapshotLength=nodes.length;
      }
      iterateNext(){
        if(this.resultType!==4 && this.resultType!==5)throw new TypeError('Not an iterator');
        return this._nodes[this._index++]||null;
      }
      snapshotItem(i){
        if(this.resultType!==6 && this.resultType!==7)throw new TypeError('Not a snapshot');
        return this._nodes[i>>>0]||null;
      }
    }
    names.forEach((name,i)=>{
      Object.defineProperty(XPathResult,name,{value:i,enumerable:true});
      Object.defineProperty(XPathResult.prototype,name,{value:i,enumerable:true});
    });
    function predicate(nodes,condition) {
      if(/^\d+$/.test(condition))return nodes.slice(+condition-1,+condition);
      if(condition==='last()')return nodes.slice(-1);
      const match=/^(@[\w:.-]+|text\(\)|\.)(?:\s*(!?=)\s*(['"])(.*?)\3)?$/.exec(condition);
      const fn=/^(contains|starts-with)\(\s*(@[\w:.-]+|text\(\)|\.)\s*,\s*(['"])(.*?)\3\s*\)$/.exec(condition);
      if(!match && !fn)invalid();
      const key=match?match[1]:fn[2];
      return nodes.filter(node=>{
        const v=key[0]==='@'?node.getAttribute(key.slice(1)):node.textContent;
        if(v===null)return false;
        if(fn)return fn[1]==='contains'?v.includes(fn[4]):v.startsWith(fn[4]);
        return !match[2] || (match[2]==='='?v===match[4]:v!==match[4]);
      });
    }
    function path(source,context,resolver){
      let nodes=[source[0]==='/'?context.ownerDocument||context:context];
      if(source==='/')return nodes;
      if(source.startsWith('./'))source=source.slice(1);
      while(source.length){
        const step=/^(\/\/|\/)?(\.\.|\.|node\(\)|text\(\)|\*|@?[\w:.-]+)((?:\[[^\]]+\])*)/.exec(source);
        if(!step)invalid();
        source=source.slice(step[0].length);
        if(source && source[0]!=='/')invalid();
        const name=step[2];
        const out=[];
        for(const root of nodes){
          let items=[];
          if(name==='.')items=[root];
          else if(name==='..')items=root.parentNode?[root.parentNode]:[];
          else if(name[0]==='@'){
            const a=root.getAttributeNode(name.slice(1));
            if(a)items=[a];
          } else {
            if(step[1]==='//'){
              const walker=document.createTreeWalker(root,0xffffffff);
              let n;
              while((n=walker.nextNode()))items.push(n);
            }else items=Array.from(root.childNodes);
            items=items.filter(n=>{
              if(name==='node()')return true;
              if(name==='text()')return n.nodeType===3;
              if(n.nodeType!==1)return false;
              if(name.includes(':')){
                const p=name.split(':');
                const uri=typeof resolver==='function'?resolver(p[0]):resolver.lookupNamespaceURI(p[0]);
                return n.namespaceURI===uri && n.localName===p[1];
              }
              return name==='*'||n.localName===name;
            });
          }
          for(const test of step[3].match(/\[[^\]]+\]/g)||[])items=predicate(items,test.slice(1,-1).trim());
          for(const item of items)if(!out.includes(item))out.push(item);
        }
        nodes=out;
      }
      return nodes;
    }
    class XPathExpression {
      constructor(key,expression,resolver){
        if(key!==token)throw new TypeError('Illegal constructor');
        this.source=String(expression).trim();
        this.resolver=resolver;
        if(!this.source)invalid();
      }
      evaluate(context,type=0){
        const fn=/^(count|string|number|boolean|normalize-space)\((.*)\)$/.exec(this.source);
        const nodes=path(fn?fn[2].trim():this.source,context,this.resolver);
        let value=nodes.length?nodes[0].textContent:'';
        if(fn){
          if(fn[1]==='count')value=nodes.length;
          if(fn[1]==='number')value=Number(value);
          if(fn[1]==='boolean')value=!!nodes.length;
          if(fn[1]==='normalize-space')value=value.trim().replace(/\s+/g,' ');
          if(!type)type=typeof value==='number'?1:typeof value==='boolean'?3:2;
        }else if(type===3)value=!!nodes.length;
        if(type<0 || type>9 || (fn && type>3))throw new TypeError('Invalid XPath result type');
        return new XPathResult(token,nodes,type||4,value);
      }
    }
    class XPathEvaluator {
      createExpression(expression,resolver){return new XPathExpression(token,expression,resolver);}
      createNSResolver(node){return node;}
      evaluate(expression,context,resolver,type,result){return new XPathExpression(token,expression,resolver).evaluate(context,type,result);}
    }
    for(const C of [XPathResult,XPathExpression,XPathEvaluator])publish(C);
    for(const name of ['createExpression','createNSResolver','evaluate'])define(Document.prototype,name,XPathEvaluator.prototype[name]);
  }
  installSearch();
  installXPath();
})
