// WHATWG Streams integration. Private state lives in WeakMaps, so user
// properties cannot manufacture writers/controllers or retain released locks.
(() => {
  const define = (owner, name, value) => Object.defineProperty(owner, name,
    {value, writable: true, configurable: true});
  const getter = (owner, name, get) => Object.defineProperty(owner, name,
    {get, enumerable: true, configurable: true});
  const tag = (prototype, name) => Object.defineProperty(prototype, Symbol.toStringTag,
    {value: name, configurable: true});
  const capability = () => {
    let resolve, reject;
    const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
    return {promise, resolve, reject};
  };
  const fulfilled = () => { const c = capability(); c.resolve(); return c; };
  const rejected = reason => { const c = capability(); c.reject(reason); return c; };
  const invalid = () => new TypeError('Invalid stream receiver or state');
  const dictionary = value => {
    if (value === undefined || value === null) return {};
    if (typeof value !== 'object' && typeof value !== 'function') throw new TypeError('Expected an options object');
    return value;
  };
  const underlyingObject = value => {
    if (value === null || (typeof value !== 'object' && typeof value !== 'function')) throw new TypeError('Expected an underlying source object');
    return value;
  };
  const callback = (object, name) => {
    const fn = object[name];
    if (fn !== undefined && typeof fn !== 'function') throw new TypeError(name + ' must be callable');
    return fn;
  };
  const invoke = (fn, receiver, args) => {
    try { return Promise.resolve(fn === undefined ? undefined : fn.apply(receiver, args)); }
    catch (error) { return Promise.reject(error); }
  };
  const watermark = (strategy, fallback) => {
    const value = strategy.highWaterMark;
    const hwm = value === undefined ? fallback : +value;
    if (Number.isNaN(hwm) || hwm < 0) throw new RangeError('Invalid highWaterMark');
    return hwm;
  };
  const streams = new WeakMap(), writers = new WeakMap(), controllers = new WeakMap();
  const streamState = stream => { if (!streams.has(stream)) throw invalid(); return streams.get(stream); };
  const writerState = writer => { if (!writers.has(writer)) throw invalid(); return writers.get(writer); };
  const writerStream = writer => { const w = writerState(writer); if (!w.stream) throw invalid(); return w; };
  const desired = s => s.state === 'errored' || s.state === 'erroring' ? null : s.state === 'closed' ? 0 : s.hwm - s.total;
  const setBackpressure = s => {
    const pressure = !s.closing && desired(s) <= 0;
    if (pressure !== s.pressure) {
      s.pressure = pressure;
      if (s.writer) {
        const w = writerState(s.writer);
        if (pressure) w.ready = capability(); else w.ready.resolve();
      }
    }
  };
  const finishError = s => {
    if (s.state !== 'erroring' || !s.started || s.inFlight) return;
    s.state = 'errored';
    const entries = s.queue; s.queue = []; s.total = 0;
    for (const entry of entries) entry.result.reject(s.error);
    if (s.writer) writerState(s.writer).closed.reject(s.error);
    const abort = s.pendingAbort;
    if (abort) {
      s.pendingAbort = null;
      if (abort.wasErroring) abort.result.reject(s.error);
      else invoke(s.abort, s.sink, [abort.reason]).then(() => abort.result.resolve(), abort.result.reject);
    }
  };
  const errorWritable = (s, error) => {
    if (s.state === 'writable') {
      s.state = 'erroring'; s.error = error;
      if (s.writer) {
        const w = writerState(s.writer);
        w.ready.reject(error);
        w.ready = rejected(error);
      }
    }
    finishError(s);
  };
  const advance = s => {
    if (!s.started || s.inFlight) return;
    if (s.state === 'erroring') { finishError(s); return; }
    if (s.state !== 'writable' || !s.queue.length) return;
    const entry = s.queue.shift(); s.inFlight = entry;
    const closing = entry.kind === 'close';
    invoke(closing ? s.close : s.write, s.sink,
      closing ? [] : [entry.chunk, s.controller]).then(() => {
      s.inFlight = null;
      if (closing) {
        s.state = 'closed';
        entry.result.resolve();
        if (s.writer) { const w = writerState(s.writer); w.ready.resolve(); w.closed.resolve(); }
        if (s.pendingAbort) { s.pendingAbort.result.resolve(); s.pendingAbort = null; }
      } else {
        s.total = Math.max(0, s.total - entry.size);
        entry.result.resolve();
        if (s.state === 'writable' && !s.closing) setBackpressure(s);
        advance(s);
      }
    }, error => {
      s.inFlight = null; entry.result.reject(error);
      errorWritable(s, error);
    });
  };
  const closeWritable = s => {
    if (s.state !== 'writable' || s.closing) return Promise.reject(s.state === 'errored' || s.state === 'erroring' ? s.error : invalid());
    const result = capability(); s.closing = true;
    s.queue.push({kind: 'close', result});
    if (s.writer) writerState(s.writer).ready.resolve();
    advance(s); return result.promise;
  };
  const abortWritable = (s, reason) => {
    if (s.state === 'closed' || s.state === 'errored') return Promise.resolve();
    if (s.pendingAbort) return s.pendingAbort.result.promise;
    const result = capability();
    s.pendingAbort = {result, reason, wasErroring: s.state === 'erroring'};
    s.abortController.abort(reason);
    errorWritable(s, reason);
    return result.promise;
  };
  class WritableStreamDefaultController {
    constructor() { throw new TypeError('Illegal constructor'); }
    error(reason) {
      if (!controllers.has(this)) throw invalid();
      errorWritable(controllers.get(this), reason);
    }
    get signal() {
      if (!controllers.has(this)) throw invalid();
      return controllers.get(this).abortController.signal;
    }
  }
  class WritableStreamDefaultWriter {
    constructor(stream) {
      const s = streamState(stream);
      if (s.writer) throw new TypeError('WritableStream is locked');
      const w = {stream: s, ready: s.pressure && !s.closing ? capability() : fulfilled(), closed: capability()};
      writers.set(this, w); s.writer = this;
      if (s.state === 'closed') { w.ready.resolve(); w.closed.resolve(); }
      if (s.state === 'errored' || s.state === 'erroring') {
        w.ready = rejected(s.error);
        if (s.state === 'errored') w.closed.reject(s.error);
      }
    }
    get closed() { try { return writerState(this).closed.promise; } catch (e) { return Promise.reject(e); } }
    get ready() { try { return writerState(this).ready.promise; } catch (e) { return Promise.reject(e); } }
    get desiredSize() { return desired(writerStream(this).stream); }
    write(chunk) {
      let w, s, size;
      try {
        w = writerStream(this); s = w.stream;
        size = s.size === undefined ? 1 : +s.size.call(undefined, chunk);
        if (!Number.isFinite(size) || size < 0) throw new RangeError('Invalid chunk size');
      } catch (error) { if (s) errorWritable(s, error); return Promise.reject(error); }
      if (w.stream !== s) return Promise.reject(invalid());
      if (s.state === 'errored' || s.state === 'erroring') return Promise.reject(s.error);
      if (s.state !== 'writable' || s.closing) return Promise.reject(invalid());
      const result = capability();
      s.total += size; s.queue.push({kind: 'write', chunk, size, result});
      setBackpressure(s); advance(s); return result.promise;
    }
    close() { try { return closeWritable(writerStream(this).stream); } catch (e) { return Promise.reject(e); } }
    abort(reason) { try { return abortWritable(writerStream(this).stream, reason); } catch (e) { return Promise.reject(e); } }
    releaseLock() {
      const w = writerState(this), s = w.stream;
      if (!s) return;
      const error = invalid();
      w.ready.reject(error); w.closed.reject(error);
      w.ready = rejected(error); w.closed = rejected(error);
      s.writer = null; w.stream = null;
    }
  }
  class WritableStream {
    constructor(underlyingSink = {}, strategy = {}) {
      const sink = underlyingObject(underlyingSink); strategy = dictionary(strategy);
      if (sink.type !== undefined) throw new RangeError('Unsupported writable stream type');
      const start = callback(sink, 'start'), write = callback(sink, 'write');
      const close = callback(sink, 'close'), abort = callback(sink, 'abort');
      const size = callback(strategy, 'size'), hwm = watermark(strategy, 1);
      const controller = Object.create(WritableStreamDefaultController.prototype);
      const s = {state: 'writable', sink, write, close, abort, size, hwm, total: 0,
        controller, started: false, inFlight: null, queue: [], writer: null,
        closing: false, error: undefined, pressure: hwm <= 0, pendingAbort: null,
        abortController: new AbortController()};
      streams.set(this, s); controllers.set(controller, s);
      const started = start === undefined ? undefined : start.call(sink, controller);
      Promise.resolve(started).then(() => { s.started = true; advance(s); },
        error => { s.started = true; errorWritable(s, error); });
    }
    get locked() { return streamState(this).writer !== null; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    close() {
      try { const s = streamState(this); return s.writer ? Promise.reject(invalid()) : closeWritable(s); }
      catch (e) { return Promise.reject(e); }
    }
    abort(reason) {
      try { const s = streamState(this); return s.writer ? Promise.reject(invalid()) : abortWritable(s, reason); }
      catch (e) { return Promise.reject(e); }
    }
  }
  const byteStrategySlots = new WeakMap(), countStrategySlots = new WeakMap();
  const byteLengthSize = chunk => chunk.byteLength;
  const countSize = () => 1;
  class ByteLengthQueuingStrategy {
    constructor(options) {
      options = dictionary(options);
      const hwm = options.highWaterMark;
      if (hwm === undefined) throw new TypeError('highWaterMark is required');
      byteStrategySlots.set(this, +hwm);
    }
    get highWaterMark() { if (!byteStrategySlots.has(this)) throw invalid(); return byteStrategySlots.get(this); }
    get size() { if (!byteStrategySlots.has(this)) throw invalid(); return byteLengthSize; }
  }
  class CountQueuingStrategy {
    constructor(options) {
      options = dictionary(options);
      const hwm = options.highWaterMark;
      if (hwm === undefined) throw new TypeError('highWaterMark is required');
      countStrategySlots.set(this, +hwm);
    }
    get highWaterMark() { if (!countStrategySlots.has(this)) throw invalid(); return countStrategySlots.get(this); }
    get size() { if (!countStrategySlots.has(this)) throw invalid(); return countSize; }
  }
  const transforms = new WeakMap(), transformControllers = new WeakMap();
  const transformState = value => { if (!transformControllers.has(value)) throw invalid(); return transformControllers.get(value); };
  const failTransform = (s, reason) => {
    if (s.errorSet) return;
    s.errorSet = true; s.error = reason;
    s.readController.error(reason);
    if (s.writeController) s.writeController.error(reason);
    if (s.pressure) { s.pressure.resolve(); s.pressure = null; }
  };
  class TransformStreamDefaultController {
    constructor() { throw new TypeError('Illegal constructor'); }
    get desiredSize() { return transformState(this).readController.desiredSize; }
    enqueue(chunk) {
      const s = transformState(this);
      try { s.readController.enqueue(chunk); }
      catch (error) { failTransform(s, error); throw error; }
      if (s.readController.desiredSize <= 0 && !s.pressure) s.pressure = capability();
    }
    error(reason) { failTransform(transformState(this), reason); }
    terminate() {
      const s = transformState(this);
      try { s.readController.close(); } catch (_) {}
      const reason = new TypeError('TransformStream has been terminated');
      s.errorSet = true; s.error = reason;
      s.writeController.error(reason);
      if (s.pressure) { s.pressure.resolve(); s.pressure = null; }
    }
  }
  class TransformStream {
    constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
      transformer = underlyingObject(transformer);
      writableStrategy = dictionary(writableStrategy); readableStrategy = dictionary(readableStrategy);
      if (transformer.readableType !== undefined || transformer.writableType !== undefined)
        throw new RangeError('Unsupported transform stream type');
      const start = callback(transformer, 'start'), transform = callback(transformer, 'transform');
      const flush = callback(transformer, 'flush'), cancel = callback(transformer, 'cancel');
      const controller = Object.create(TransformStreamDefaultController.prototype);
      const started = capability();
      const s = {readController: null, writeController: null, controller,
        pressure: capability(), errorSet: false, error: undefined, finishPromise: null, readCancelled: false};
      const cancelTransform = (reason, fromReadable) => {
        if (fromReadable) s.readCancelled = true;
        if (s.finishPromise) return s.finishPromise;
        const finish = capability(); s.finishPromise = finish.promise;
        // The opposite side is errored only after the transformer finishes
        // cancellation; a rejected cancellation supplies its own error.
        invoke(cancel, transformer, [reason]).then(() => {
          const writable = streamState(s.writable);
          if (fromReadable && writable.state === 'errored') { finish.reject(writable.error); return; }
          if (!fromReadable && s.errorSet) { finish.reject(s.error); return; }
          failTransform(s, reason); finish.resolve();
        }, error => { failTransform(s, error); finish.reject(error); });
        return finish.promise;
      };
      transformControllers.set(controller, s);
      s.readable = new ReadableStream({
        start(c) { s.readController = c; return started.promise; },
        pull() {
          if (s.pressure) { s.pressure.resolve(); s.pressure = null; }
          return undefined;
        },
        cancel(reason) { return cancelTransform(reason, true); }
      }, {highWaterMark: watermark(readableStrategy, 0), size: callback(readableStrategy, 'size')});
      s.writable = new WritableStream({
        start(c) { s.writeController = c; return started.promise; },
        write(chunk) {
          const wait = s.pressure ? s.pressure.promise : Promise.resolve();
          return wait.then(() => {
            if (s.errorSet) throw s.error;
            return transform === undefined ? controller.enqueue(chunk) : transform.call(transformer, chunk, controller);
          }).catch(error => { failTransform(s, error); throw error; });
        },
        close() {
          if (s.finishPromise) return s.finishPromise;
          const finish = capability(); s.finishPromise = finish.promise;
          invoke(flush, transformer, [controller]).then(() => {
            if (s.errorSet) { finish.reject(s.error); return; }
            if (!s.readCancelled) s.readController.close();
            finish.resolve();
          }, error => { failTransform(s, error); finish.reject(error); });
          return finish.promise;
        },
        abort(reason) { return cancelTransform(reason, false); }
      }, writableStrategy);
      transforms.set(this, s);
      // A synchronous start exception is observable at construction time.
      const result = start === undefined ? undefined : start.call(transformer, controller);
      started.resolve(result);
    }
    get readable() { if (!transforms.has(this)) throw invalid(); return transforms.get(this).readable; }
    get writable() { if (!transforms.has(this)) throw invalid(); return transforms.get(this).writable; }
  }
  const apply = Reflect.apply;
  const get = (prototype, name) => Object.getOwnPropertyDescriptor(prototype, name).get;
  const readable = ReadableStream.prototype;
  const readerPrototype = ReadableStreamDefaultReader.prototype;
  const writerPrototype = WritableStreamDefaultWriter.prototype;
  const signalPrototype = AbortSignal.prototype;
  const readableLocked = get(readable, 'locked');
  const acquireReader = readable.getReader;
  const readerClosed = get(readerPrototype, 'closed');
  const read = readerPrototype.read;
  const cancelReader = readerPrototype.cancel;
  const releaseReader = readerPrototype.releaseLock;
  const releaseWriter = writerPrototype.releaseLock;
  const write = writerPrototype.write;
  const signalAborted = get(signalPrototype, 'aborted');
  const signalReason = get(signalPrototype, 'reason');
  const addListener = signalPrototype.addEventListener;
  const removeListener = signalPrototype.removeEventListener;
  const checkReadable = value => apply(readableLocked, value, []);
  const pipeOptions = options => {
    options = dictionary(options);
    const preventAbort = !!options.preventAbort, preventCancel = !!options.preventCancel;
    const preventClose = !!options.preventClose, signal = options.signal;
    if (signal !== undefined) apply(signalAborted, signal, []);
    return {preventAbort, preventCancel, preventClose, signal};
  };
  const checkPipe = (source, destination) => {
    const locked = checkReadable(source), writable = streamState(destination);
    if (locked || writable.writer) throw new TypeError('Cannot pipe a locked stream');
  };
  const pipe = (source, destination, {signal, preventClose, preventAbort, preventCancel}) => {
    const reader = apply(acquireReader, source, []);
    let writer;
    try { writer = new WritableStreamDefaultWriter(destination); }
    catch (error) {
      apply(releaseReader, reader, []);
      throw error;
    }
    const writable = streamState(destination), writerSlots = writerState(writer);
    const result = capability();
    let stopped = false, reading = false, sourceClosed = false, writing = Promise.resolve();
    const cleanup = (ok, value) => {
      try {
        if (signal) apply(removeListener, signal, ['abort', onAbort]);
      } finally {
        try { apply(releaseReader, reader, []); }
        finally { apply(releaseWriter, writer, []); }
      }
      if (ok) result.resolve(); else result.reject(value);
    };
    const shutdown = (kind, reason) => {
      if (stopped) return; stopped = true;
      writing.catch(() => {}).then(() => {
        if (kind === 'close') return preventClose ? undefined : closeWritable(writable);
        if (kind === 'source') return preventAbort ? undefined : abortWritable(writable, reason);
        if (kind === 'destination') return preventCancel ? undefined : apply(cancelReader, reader, [reason]);
        const actions = [];
        if (!preventAbort) actions.push(abortWritable(writable, reason));
        if (!preventCancel) actions.push(apply(cancelReader, reader, [reason]));
        return Promise.all(actions);
      }).then(() => cleanup(kind === 'close', reason), error => cleanup(false, error));
    };
    const onAbort = () => shutdown('abort', apply(signalReason, signal, []));
    try {
      if (signal) {
        apply(addListener, signal, ['abort', onAbort]);
        if (apply(signalAborted, signal, [])) onAbort();
      }
    } catch (error) {
      cleanup(false, error);
      return result.promise;
    }
    apply(readerClosed, reader, []).then(() => {
      sourceClosed = true;
      // The last chunk can already have been removed by an in-flight read.
      // Let that read start its write before waiting for writes to finish.
      if (!reading) shutdown('close');
    }, error => shutdown('source', error));
    writerSlots.closed.promise.then(() => {
      if (!stopped) shutdown('destination', new TypeError('Destination closed before the source'));
    }, error => shutdown('destination', error));
    const pump = () => {
      if (stopped) return;
      writerSlots.ready.promise.then(() => {
        if (stopped) return;
        reading = true;
        return apply(read, reader, []).then(item => {
          reading = false;
          if (stopped) return;
          if (item.done) { shutdown('close'); return; }
          writing = apply(write, writer, [item.value]);
          writing.then(() => { if (sourceClosed) shutdown('close'); else pump(); },
            error => shutdown('destination', error));
        }, error => { reading = false; shutdown('source', error); });
      }, error => shutdown('destination', error));
    };
    pump(); return result.promise;
  };
  define(readable, 'pipeTo', function pipeTo(destination, options = {}) {
    try {
      options = pipeOptions(options);
      checkPipe(this, destination);
      return pipe(this, destination, options);
    } catch (error) { return Promise.reject(error); }
  });
  define(readable, 'pipeThrough', function pipeThrough(transform, options) {
    if (transform === null || transform === undefined) throw new TypeError('Expected a readable/writable pair');
    const output = transform.readable, destination = transform.writable;
    checkReadable(output);
    options = pipeOptions(options);
    checkPipe(this, destination);
    pipe(this, destination, options).catch(() => {});
    return output;
  });
  define(ReadableStream.prototype, 'values', function values(options = {}) {
    options = dictionary(options);
    const preventCancel = !!options.preventCancel, reader = this.getReader();
    let finished = false, ongoing = Promise.resolve();
    const serialize = fn => {
      const result = ongoing.then(fn); ongoing = result.catch(() => {}); return result;
    };
    return {
      next() { return serialize(() => {
        if (finished) return {value: undefined, done: true};
        return reader.read().then(item => {
          if (item.done) { finished = true; reader.releaseLock(); }
          return item;
        }, error => { finished = true; reader.releaseLock(); throw error; });
      }); },
      return(value) { return serialize(() => {
        if (finished) return {value, done: true};
        finished = true;
        const result = preventCancel ? Promise.resolve() : reader.cancel(value);
        reader.releaseLock();
        return result.then(() => ({value, done: true}));
      }); },
      [Symbol.asyncIterator]() { return this; }
    };
  });
  define(ReadableStream.prototype, Symbol.asyncIterator, ReadableStream.prototype.values);
  define(ReadableStream, 'from', function from(iterable) {
    if (iterable === null || iterable === undefined) throw new TypeError('Expected an iterable');
    let method = iterable[Symbol.asyncIterator], synchronous = false;
    if (method === undefined || method === null) { method = iterable[Symbol.iterator]; synchronous = true; }
    if (typeof method !== 'function') throw new TypeError('Expected an iterable');
    const iterator = method.call(iterable);
    if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) throw new TypeError('Invalid iterator');
    const next = callback(iterator, 'next');
    if (!next) throw new TypeError('Iterator has no next method');
    const objectResult = value => {
      if (value === null || (typeof value !== 'object' && typeof value !== 'function')) throw new TypeError('Invalid iterator result');
      return value;
    };
    return new ReadableStream({
      pull(controller) {
        const result = next.call(iterator);
        const emitResult = item => {
          const done = !!item.done;
          if (done && !synchronous) { controller.close(); return; }
          const value = item.value;
          const emit = value => { if (done) controller.close(); else controller.enqueue(value); };
          return synchronous ? Promise.resolve(value).then(emit, error => {
            // Async-from-sync iterators close on a rejected yielded value.
            try { const close = done ? undefined : callback(iterator, 'return'); if (close) close.call(iterator); }
            catch (_) {}
            throw error;
          }) : emit(value);
        };
        return synchronous ? emitResult(objectResult(result)) : Promise.resolve(result).then(objectResult).then(emitResult);
      },
      cancel(reason) {
        const close = callback(iterator, 'return');
        if (close === undefined) return undefined;
        const result = close.call(iterator, reason);
        return synchronous ? Promise.resolve(objectResult(result).value).then(() => {})
          : Promise.resolve(result).then(objectResult).then(() => {});
      }
    }, {highWaterMark: 0});
  });
  define(ReadableStream.prototype, 'tee', function tee() {
    const reader = this.getReader(), cancelled = [false, false], reasons = [], controllers = [];
    const cancellation = capability();
    let reading = false, ended = false;
    const fail = error => {
      if (ended) return;
      ended = true;
      for (let i = 0; i < 2; i++) if (!cancelled[i]) controllers[i].error(error);
      cancellation.resolve();
    };
    const pull = () => {
      if (reading || ended) return;
      reading = true;
      return reader.read().then(item => {
        reading = false;
        if (ended) return;
        if (item.done) {
          ended = true;
          for (let i = 0; i < 2; i++) if (!cancelled[i]) controllers[i].close();
          cancellation.resolve();
        } else {
          for (let i = 0; i < 2; i++) if (!cancelled[i]) controllers[i].enqueue(item.value);
        }
      }, fail);
    };
    const branches = [];
    for (let i = 0; i < 2; i++) branches.push(new ReadableStream({
      start(c) { controllers[i] = c; }, pull,
      cancel(reason) {
        cancelled[i] = true; reasons[i] = reason;
        if (cancelled[0] && cancelled[1] && !ended) {
          ended = true;
          reader.cancel(reasons).then(cancellation.resolve, cancellation.reject);
        }
        return cancellation.promise;
      }
    }));
    reader.closed.catch(fail);
    return branches;
  });
  const encoders = new WeakMap(), decoders = new WeakMap();
  class TextEncoderStream {
    constructor() {
      const encoder = new TextEncoder(); let pending = '';
      const stream = new TransformStream({
        transform(chunk, controller) {
          if (typeof chunk === 'symbol') throw new TypeError('Cannot encode a Symbol');
          let text = pending + String(chunk); pending = '';
          if (text.length) {
            const last = text.charCodeAt(text.length - 1);
            if (last >= 0xD800 && last <= 0xDBFF) { pending = text.slice(-1); text = text.slice(0, -1); }
          }
          const bytes = encoder.encode(text);
          if (bytes.length) controller.enqueue(bytes);
        },
        flush(controller) { if (pending) controller.enqueue(encoder.encode(pending)); }
      });
      encoders.set(this, stream);
    }
    get encoding() { if (!encoders.has(this)) throw invalid(); return 'utf-8'; }
    get readable() { if (!encoders.has(this)) throw invalid(); return encoders.get(this).readable; }
    get writable() { if (!encoders.has(this)) throw invalid(); return encoders.get(this).writable; }
  }
  class TextDecoderStream {
    constructor(label = 'utf-8', options = {}) {
      const decoder = new TextDecoder(label, options);
      const stream = new TransformStream({
        transform(chunk, controller) {
          if (!(chunk instanceof ArrayBuffer) && !ArrayBuffer.isView(chunk)) throw new TypeError('Expected a BufferSource');
          const text = decoder.decode(chunk, {stream: true});
          if (text.length) controller.enqueue(text);
        },
        flush(controller) { const text = decoder.decode(); if (text.length) controller.enqueue(text); }
      });
      decoders.set(this, {decoder, stream});
    }
    get encoding() { if (!decoders.has(this)) throw invalid(); return decoders.get(this).decoder.encoding; }
    get fatal() { if (!decoders.has(this)) throw invalid(); return decoders.get(this).decoder.fatal; }
    get ignoreBOM() { if (!decoders.has(this)) throw invalid(); return decoders.get(this).decoder.ignoreBOM; }
    get readable() { if (!decoders.has(this)) throw invalid(); return decoders.get(this).stream.readable; }
    get writable() { if (!decoders.has(this)) throw invalid(); return decoders.get(this).stream.writable; }
  }
  for (const Constructor of [WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController,
    TransformStream, TransformStreamDefaultController, ByteLengthQueuingStrategy, CountQueuingStrategy,
    TextEncoderStream, TextDecoderStream]) {
    tag(Constructor.prototype, Constructor.name); define(globalThis, Constructor.name, Constructor);
  }
  tag(ReadableStream.prototype, 'ReadableStream');
  tag(ReadableStreamDefaultReader.prototype, 'ReadableStreamDefaultReader');
  tag(ReadableStreamDefaultController.prototype, 'ReadableStreamDefaultController');
})();
