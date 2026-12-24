((codec,controllerOf) => {
  function transform(format, decompress) {
    format = String(format);
    if (!["gzip","deflate","deflate-raw"].includes(format)) throw new TypeError("Invalid compression format");
    const state = codec((decompress ? "-" : "") + format);
    const push = (chunk, controller) => {
      const bytes = codec.call(state,chunk);
      if (bytes.length) controller.enqueue(bytes);
    };
    return new TransformStream({
      transform(chunk, controller) {
        if (!ArrayBuffer.isView(chunk) && !(chunk instanceof ArrayBuffer)) throw new TypeError("Expected bytes");
        push(chunk,controller);
      },
      flush(controller) { push(undefined,controller); }
    });
  }
  class CompressionStream {
    #stream;
    constructor(format) { this.#stream = transform(format,false); }
    get readable() { return this.#stream.readable; }
    get writable() { return this.#stream.writable; }
  }
  class DecompressionStream {
    #stream;
    constructor(format) { this.#stream = transform(format,true); }
    get readable() { return this.#stream.readable; }
    get writable() { return this.#stream.writable; }
  }
  const acquire = ReadableStream.prototype.getReader;
  const remainder = new WeakMap(), requests = new WeakMap();
  const token = {};
  class ReadableStreamBYOBRequest {
    #controller;
    #view;
    constructor(key,controller,view) {
      if (key!==token) throw new TypeError("Illegal constructor");
      this.#controller=controller;
      this.#view=view;
    }
    get view(){return requests.get(this.#controller)===this ? this.#view : null;}
    respond(count) {
      if (!this.view) throw new TypeError("Inactive request");
      if (!Number.isInteger(count) || count<0 || count>this.view.byteLength) throw new RangeError("Invalid byte count");
      const bytes=this.view.subarray(0,count);
      requests.delete(this.#controller);
      if (count) this.#controller.enqueue(bytes);
    }
    respondWithNewView(view) {
      if (!this.view || view.buffer!==this.view.buffer || view.byteOffset!==this.view.byteOffset)
        throw new RangeError("Invalid BYOB response");
      this.respond(view.byteLength);
    }
  }
  Object.defineProperty(ReadableStreamDefaultController.prototype,"byobRequest",{
    configurable:true,get(){return requests.get(this)||null;}
  });
  class ReadableStreamBYOBReader {
    #reader;
    #stream;
    #tail = Promise.resolve();
    constructor(stream) {
      this.#reader = acquire.call(stream,{mode:"byob"});
      this.#stream = stream;
    }
    get closed() { return this.#reader.closed; }
    cancel(reason) { remainder.delete(this.#stream); return this.#reader.cancel(reason); }
    releaseLock() { this.#reader.releaseLock(); this.#stream = null; }
    read(view, options = {}) {
      if (!this.#stream || !ArrayBuffer.isView(view) || !view.byteLength)
        return Promise.reject(new TypeError("Invalid BYOB read"));
      const width = view.BYTES_PER_ELEMENT || 1, min = options.min === undefined ? 1 : +options.min;
      if (!Number.isInteger(min) || min < 1 || min * width > view.byteLength)
        return Promise.reject(new RangeError("Invalid minimum"));
      const controller=controllerOf(this.#stream);
      const offset=view.byteOffset, size=view.byteLength, ctor=view.constructor;
      let buffer;
      try { buffer=structuredClone(view.buffer,{transfer:[view.buffer]}); }
      catch(e) { return Promise.reject(e); }
      const read = async () => {
        const sink = new Uint8Array(buffer,offset,size);
        let used = 0;
        while (used < min * width || used % width) {
          let bytes = remainder.get(this.#stream);
          if (!bytes) {
            if(controller) requests.set(controller,new ReadableStreamBYOBRequest(token,controller,sink.subarray(used)));
            let next;
            try { next = await this.#reader.read(); }
            finally { if(controller) requests.delete(controller); }
            if (next.done) {
              if (used % width) throw new TypeError("Incomplete element");
              break;
            }
            if (!ArrayBuffer.isView(next.value)) throw new TypeError("Expected byte chunk");
            bytes = new Uint8Array(next.value.buffer,next.value.byteOffset,next.value.byteLength);
          }
          const count = Math.min(sink.length-used,bytes.length);
          sink.set(bytes.subarray(0,count),used);
          used += count;
          if (count < bytes.length) remainder.set(this.#stream,bytes.subarray(count));
          else remainder.delete(this.#stream);
        }
        return {value:new ctor(buffer,offset,used/width),done:used===0};
      };
      const result = this.#tail.then(read,read);
      this.#tail = result.then(()=>{},()=>{});
      return result;
    }
  }
  ReadableStream.prototype.getReader = function(options) {
    if (options && options.mode === "byob") return new ReadableStreamBYOBReader(this);
    const reader = acquire.call(this,options);
    if (remainder.has(this)) {
      const stream = this, read = reader.read;
      reader.read = function() {
        const value = remainder.get(stream);
        if (!value) return read.call(this);
        remainder.delete(stream);
        return Promise.resolve({value,done:false});
      };
    }
    return reader;
  };
  for (const ctor of [CompressionStream,DecompressionStream,ReadableStreamBYOBReader,ReadableStreamBYOBRequest])
    Object.defineProperty(globalThis,ctor.name,{value:ctor,writable:true,configurable:true});
})
