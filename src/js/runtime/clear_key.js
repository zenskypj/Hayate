// Temporary Clear Key sessions for MSE, scoped to this document.
(function (bridge, states, buffers, queue, fail) {
    const associated = new WeakMap(), sources = new WeakMap();
    const records = new WeakMap(), sessions = new WeakMap();
    let serial = 0;
    const encode = o => new TextEncoder().encode(JSON.stringify(o)).buffer;
    const parse = bytes => JSON.parse(new TextDecoder().decode(bytes));
    function base64(bytes) {
        let raw = '';
        for (const n of bytes) raw += String.fromCharCode(n);
        return btoa(raw).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    }
    function binary(value) {
        if (typeof value !== 'string' || !/^[A-Za-z0-9_-]{22}$/.test(value)) throw new TypeError('Invalid Clear Key data');
        const raw = atob(value.replace(/-/g,'+').replace(/_/g,'/') + '==');
        const bytes = new Uint8Array(16);
        for (let i = 0; i < 16; i++) bytes[i] = raw.charCodeAt(i);
        return bytes;
    }
    function notify(target, type, values) {
        const e = new Event(type);
        for (const k of Object.keys(values)) Object.defineProperty(e,k,{value:values[k]});
        queue(() => target.dispatchEvent(e),0);
    }
    function sync(element) {
        const source = sources.get(element);
        if (!source) return;
        const set = records.get(associated.get(element));
        for (const buf of source.list) {
            const b = buffers.get(buf);
            if (!b.kid) continue;
            let key = null;
            if (set) for (const session of set.active) {
                const record = sessions.get(session);
                if (record.id === b.kid && record.key) key = record.key;
            }
            bridge('key',source.url,b.audio,key);
        }
    }
    class MediaKeySession extends EventTarget {
        constructor(token, owner) {
            super();
            if (token !== bridge) throw new TypeError('Illegal constructor');
            let finish;
            const closed = new Promise(resolve => { finish = resolve; });
            sessions.set(this,{owner,closed,finish,status:new Map(),name:''});
        }
        get expiration() { return NaN; }
        get sessionId() { return sessions.get(this).name; }
        get keyStatuses() { return sessions.get(this).status; }
        get closed() { return sessions.get(this).closed; }
        async generateRequest(type, init) {
            const r = sessions.get(this);
            if (r.name || r.done) fail('InvalidStateError');
            if (type !== 'keyids') fail('NotSupportedError');
            const ids = parse(init).kids;
            if (!Array.isArray(ids) || ids.length !== 1) fail('NotSupportedError');
            binary(ids[0]);
            r.id = ids[0];
            r.name = String(++serial);
            notify(this,'message',{messageType:'license-request',message:encode({kids:ids,type:'temporary'})});
        }
        async update(data) {
            const r = sessions.get(this);
            if (!r.id || r.done) fail('InvalidStateError');
            const result = parse(data);
            const entry = result.keys && result.keys[0];
            if (!entry || entry.kty !== 'oct' || entry.kid !== r.id ||
                (result.type && result.type !== 'temporary')) throw new TypeError('Invalid Clear Key license');
            r.key = binary(entry.k);
            r.status.clear();
            r.status.set(binary(r.id).buffer,'usable');
            sync(r.owner.element);
            notify(this,'keystatuseschange',{});
        }
        async close() {
            const r = sessions.get(this);
            if (r.done) return;
            r.done = true;
            if (r.key) r.key.fill(0);
            r.key = null;
            r.owner.active.delete(this);
            r.status.clear();
            sync(r.owner.element);
            r.finish('closed-by-application');
        }
        async remove() { return this.close(); }
        async load() { fail('NotSupportedError'); }
    }
    class MediaKeys {
        constructor(token) {
            if (token !== bridge) throw new TypeError('Illegal constructor');
            records.set(this,{active:new Set()});
        }
        createSession(type='temporary') {
            if (type !== 'temporary') fail('NotSupportedError');
            const r = records.get(this);
            if (r.active.size >= 32) fail('QuotaExceededError');
            const session = new MediaKeySession(bridge,r);
            r.active.add(session);
            return session;
        }
        async setServerCertificate() { return false; }
    }
    class MediaKeySystemAccess {
        constructor(token, config) {
            if (token !== bridge) throw new TypeError('Illegal constructor');
            this.config = config;
        }
        get keySystem() { return 'org.w3.clearkey'; }
        getConfiguration() { return JSON.parse(JSON.stringify(this.config)); }
        async createMediaKeys() { return new MediaKeys(bridge); }
    }
    async function requestMediaKeySystemAccess(name, configs) {
        if (!name || !configs || !configs.length) throw new TypeError('Expected key system and configurations');
        if (!bridge('secure','') || name !== 'org.w3.clearkey') fail('NotSupportedError');
        for (const c of configs) {
            if (c.persistentState === 'required' || c.distinctiveIdentifier === 'required' ||
                (c.sessionTypes && c.sessionTypes.some(t=>t !== 'temporary')) ||
                (c.initDataTypes && c.initDataTypes.length && !c.initDataTypes.includes('keyids'))) continue;
            const select = (caps,kind) => (caps || []).filter(v => !v.robustness &&
                (!v.encryptionScheme || v.encryptionScheme === 'cenc') &&
                String(v.contentType).split(';')[0].trim().toLowerCase() === kind+'/mp4' &&
                bridge('support',v.contentType));
            const audioCapabilities = select(c.audioCapabilities,'audio');
            const videoCapabilities = select(c.videoCapabilities,'video');
            if (!audioCapabilities.length && !videoCapabilities.length) continue;
            if (c.audioCapabilities && c.audioCapabilities.length && !audioCapabilities.length) continue;
            if (c.videoCapabilities && c.videoCapabilities.length && !videoCapabilities.length) continue;
            return new MediaKeySystemAccess(bridge,{label:c.label || '',initDataTypes:['keyids'],
                audioCapabilities,videoCapabilities,sessionTypes:['temporary'],
                persistentState:'not-allowed',distinctiveIdentifier:'not-allowed'});
        }
        fail('NotSupportedError');
    }
    Object.defineProperty(navigator,'requestMediaKeySystemAccess',{value:requestMediaKeySystemAccess,configurable:true,writable:true});
    Object.defineProperties(HTMLMediaElement.prototype,{
        mediaKeys:{configurable:true,get(){return associated.get(this) || null;}},
        setMediaKeys:{configurable:true,writable:true,value:async function(keys) {
            if (keys !== null && !records.has(keys)) throw new TypeError('MediaKeys required');
            const r = records.get(keys);
            if (r && r.element && r.element !== this) fail('QuotaExceededError');
            const old = records.get(associated.get(this));
            if (old) old.element = null;
            if (r) r.element = this;
            associated.set(this,keys);
            sync(this);
        }}
    });
    for (const ctor of [MediaKeys,MediaKeySession,MediaKeySystemAccess])
        Object.defineProperty(globalThis,ctor.name,{value:ctor,writable:true,configurable:true});
    return {
        attach(source, element, open) {
            if (open) {sources.set(element,source);source.element=element;}
            else {sources.delete(element);source.element=null;}
        },
        appended(source, b) {
            const kid = bridge('kid',source.url,b.audio);
            if (!kid || b.kid === base64(kid)) return;
            b.kid = base64(kid);
            notify(source.element,'encrypted',{initDataType:'keyids',initData:encode({kids:[b.kid]})});
            sync(source.element);
        }
    };
})
