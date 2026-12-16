// Keep the native buffer bridge in this closure, private to the document.
(function (bridge, installKeys) {
    const create = URL.createObjectURL;
    const states = new WeakMap();
    const buffers = new WeakMap();
    const queue = setTimeout;
    const fail = name => { throw new DOMException(name, name); };
    const event = (target, name) => target.dispatchEvent(new Event(name));
    // The decoder currently exposes one contiguous interval. A TimeRanges
    // object is a snapshot, even when the next append extends the interval.
    const ends = new WeakMap();
    const attached = new WeakMap();
    function rangeEnd(object) {
        if (!ends.has(object)) throw new TypeError('Illegal invocation');
        return ends.get(object);
    }
    class TimeRanges {
        constructor(key, end) {
            if (key !== bridge) throw new TypeError('Illegal constructor');
            ends.set(this, Number.isFinite(end) && end > 0 ? end : 0);
        }
        get length() { return rangeEnd(this) > 0 ? 1 : 0; }
        start(index) { return boundary(this, index, arguments.length, false); }
        end(index) { return boundary(this, index, arguments.length, true); }
    }
    function boundary(object, index, count, last) {
        const end = rangeEnd(object);
        if (!count) throw new TypeError('Index required');
        if (!end || (index >>> 0) !== 0) fail('IndexSizeError');
        return last ? end : 0;
    }
    function ranges(element, seek) {
        const source = attached.get(element);
        if (source && source.url === element.currentSrc) {
            const end = bridge('buffered', source.url);
            const duration = bridge('duration', source.url);
            return new TimeRanges(bridge, seek && Number.isFinite(duration) ? duration : end);
        }
        return new TimeRanges(bridge, element.readyState >= 2 ? element.duration : 0);
    }
    Object.defineProperty(globalThis, 'TimeRanges', {value:TimeRanges, configurable:true, writable:true});
    Object.defineProperties(HTMLMediaElement.prototype, {
        buffered: {configurable:true, enumerable:true, get() { return ranges(this, false); }},
        seekable: {configurable:true, enumerable:true, get() { return ranges(this, true); }}
    });
    function list() {
        const value = [];
        const target = new EventTarget();
        for (const key of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
            Object.defineProperty(value, key, {value: target[key].bind(target)});
        }
        return value;
    }
    function check(buffer) {
        const b = buffers.get(buffer);
        if (!b || b.updating || !b.source.sourceBuffers.includes(buffer)) fail('InvalidStateError');
        return b;
    }
    function finish(buffer, b) {
        b.updating = true;
        const id = ++b.serial;
        queue(() => {
            if (b.serial !== id) return;
            event(buffer, 'updatestart');
            if (b.serial !== id) return;
            b.updating = false;
            event(buffer, 'update');
            event(buffer, 'updateend');
        }, 0);
    }
    class SourceBuffer extends EventTarget {
        constructor(key, source, audio) {
            super();
            if (key !== bridge) throw new TypeError('Illegal constructor');
            buffers.set(this, {source, audio, updating:false, serial:0});
            this.mode = 'segments';
            this.timestampOffset = 0;
            this.appendWindowStart = 0;
            this.appendWindowEnd = Infinity;
        }
        get updating() { return buffers.get(this).updating; }
        get buffered() {
            const b = buffers.get(this);
            if (!b.source.sourceBuffers.includes(this)) fail('InvalidStateError');
            return new TimeRanges(bridge, bridge('buffered', states.get(b.source).url, b.audio));
        }
        appendBuffer(data) {
            const b = check(this);
            const s = states.get(b.source);
            if (!bridge('append', s.url, b.audio, data)) fail('QuotaExceededError');
            keys.appended(s, b);
            if (s.ready === 'ended') {
                s.ready = 'open';
                queue(() => event(b.source, 'sourceopen'), 0);
            }
            finish(this, b);
        }
        abort() {
            const b = buffers.get(this);
            if (b.source.readyState !== 'open') fail('InvalidStateError');
            if (b.updating) {
                b.updating = false;
                ++b.serial;
                queue(() => {event(this,'abort'); event(this,'updateend');}, 0);
            }
            this.appendWindowStart = 0;
            this.appendWindowEnd = Infinity;
        }
    }
    class MediaSource extends EventTarget {
        constructor() {
            super();
            states.set(this, {ready:'closed', url:null, list:list()});
        }
        static isTypeSupported(type) { return bridge('support', String(type)); }
        get readyState() { return states.get(this).ready; }
        get sourceBuffers() { return states.get(this).list; }
        get activeSourceBuffers() { return this.sourceBuffers; }
        get duration() {
            const s = states.get(this);
            return s.ready === 'closed' ? NaN : bridge('duration', s.url);
        }
        set duration(seconds) {
            const s = states.get(this);
            if (s.ready !== 'open' || s.list.some(b => b.updating)) fail('InvalidStateError');
            seconds = Number(seconds);
            if (!(seconds >= 0)) throw new TypeError('Invalid duration');
            bridge('duration', s.url, false, seconds);
        }
        addSourceBuffer(type) {
            const s = states.get(this);
            if (!MediaSource.isTypeSupported(type)) fail('NotSupportedError');
            if (s.ready !== 'open') fail('InvalidStateError');
            const audio = String(type).toLowerCase().startsWith('audio/');
            if (s.list.some(b => buffers.get(b).audio === audio)) fail('QuotaExceededError');
            const buffer = new SourceBuffer(bridge, this, audio);
            bridge('add', s.url, audio);
            s.list.push(buffer);
            queue(() => event(s.list, 'addsourcebuffer'), 0);
            return buffer;
        }
        removeSourceBuffer(buffer) {
            const s = states.get(this);
            const i = s.list.indexOf(buffer);
            if (i < 0) fail('NotFoundError');
            if (buffer.updating) buffer.abort();
            bridge('drop', s.url, buffers.get(buffer).audio);
            s.list.splice(i, 1);
            queue(() => event(s.list, 'removesourcebuffer'), 0);
        }
        endOfStream(reason) {
            const s = states.get(this);
            if (s.ready !== 'open' || s.list.some(b => b.updating)) fail('InvalidStateError');
            if (reason !== undefined && reason !== 'network' && reason !== 'decode') throw new TypeError('Invalid error');
            s.ready = 'ended';
            bridge('end', s.url);
            queue(() => event(this, 'sourceended'), 0);
        }
    }
    const keys = installKeys(bridge,states,buffers,queue,fail);
    URL.createObjectURL = function (object) {
        if (!states.has(object)) return create(object);
        const url = create(new Blob([]));
        const s = states.get(object);
        if (!bridge('register', url, (open, element) => {
            queue(() => {
                keys.attach(s,element,open);
                if (open) {
                    s.url = url;
                    attached.set(element, s);
                    s.ready = 'open';
                    event(object, 'sourceopen');
                } else {
                    if (attached.get(element) === s) attached.delete(element);
                    s.ready = 'closed';
                    s.list.length = 0;
                    event(object, 'sourceclose');
                }
            }, 0);
        })) fail('QuotaExceededError');
        return url;
    };
    Object.defineProperty(globalThis, 'MediaSource', {value: MediaSource, configurable:true, writable:true});
    Object.defineProperty(globalThis, 'SourceBuffer', {value: SourceBuffer, configurable:true, writable:true});
})
