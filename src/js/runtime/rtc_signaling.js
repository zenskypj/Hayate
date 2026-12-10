// WebRTC signaling value objects. No ICE gathering, sockets or peer transport.
(() => {
  const dict = value => {
    if (value == null) return {};
    if (typeof value !== 'object' && typeof value !== 'function') throw new TypeError('Expected a dictionary');
    return value;
  };
  const string = v => { if (typeof v === 'symbol') throw new TypeError('Expected a string'); return String(v); };
  const nullable = v => v == null ? null : string(v);
  const state = new WeakMap();
  const read = (o, name) => {
    const s = state.get(o);
    if (!s || s.brand !== name) throw new TypeError('Illegal invocation');
    return s;
  };
  function expose(C, name, fields) {
    for (const field of fields) Object.defineProperty(C.prototype, field, {
      get() { return read(this, name)[field]; }, enumerable:true, configurable:true
    });
    Object.defineProperty(C.prototype, Symbol.toStringTag, {value:name, configurable:true});
    Object.defineProperty(globalThis, name, {value:C, writable:true, configurable:true});
  }
  class RTCSessionDescription {
    constructor(options) {
      const d = dict(options);
      const sdp = d.sdp === undefined ? '' : string(d.sdp);
      const type = d.type === undefined ? null : string(d.type);
      if (type !== null && !['offer','pranswer','answer','rollback'].includes(type)) throw new TypeError('Unknown SDP type');
      state.set(this, {brand:'RTCSessionDescription', sdp, type});
    }
    toJSON() { const s = read(this, 'RTCSessionDescription'); return {type:s.type, sdp:s.sdp}; }
  }
  expose(RTCSessionDescription, 'RTCSessionDescription', ['type','sdp']);
  const decimal = (v, max) => /^[0-9]+$/.test(v) && Number(v) <= max;
  function parse(s) {
    const p = s.candidate.split(/ +/);
    if (!/^candidate:[a-zA-Z0-9+/]{1,32}$/.test(p[0]) || p.length < 8 || p.length % 2 ||
        !decimal(p[1],256) || Number(p[1]) < 1 || !decimal(p[3],4294967295) ||
        !decimal(p[5],65535) || p[6] !== 'typ' || !['host','srflx','prflx','relay'].includes(p[7])) return;
    const protocol = p[2].toLowerCase();
    if (protocol !== 'udp' && protocol !== 'tcp') return;
    s.foundation = p[0].slice(10);
    s.component = Number(p[1]) === 1 ? 'rtp' : Number(p[1]) === 2 ? 'rtcp' : null;
    s.protocol = protocol; s.priority = Number(p[3]); s.address = p[4]; s.port = Number(p[5]); s.type = p[7];
    for (let i=8;i<p.length;i+=2) {
      if (p[i] === 'raddr') s.relatedAddress = p[i+1];
      if (p[i] === 'rport' && decimal(p[i+1],65535)) s.relatedPort = Number(p[i+1]);
      if (p[i] === 'tcptype' && ['active','passive','so'].includes(p[i+1])) s.tcpType = p[i+1];
    }
  }
  class RTCIceCandidate {
    constructor(options) {
      const d = dict(options);
      const s = {brand:'RTCIceCandidate', candidate:d.candidate === undefined ? '' : string(d.candidate),
        sdpMLineIndex:d.sdpMLineIndex == null ? null : (Number(d.sdpMLineIndex) >>> 0) % 65536,
        sdpMid:nullable(d.sdpMid), usernameFragment:nullable(d.usernameFragment),
        foundation:null, component:null, priority:null, address:null, protocol:null, port:null, type:null,
        tcpType:null, relatedAddress:null, relatedPort:null};
      if (s.sdpMid === null && s.sdpMLineIndex === null) throw new TypeError('Expected sdpMid or sdpMLineIndex');
      parse(s); state.set(this,s);
    }
    toJSON() {
      const s=read(this,'RTCIceCandidate');
      return {candidate:s.candidate,sdpMid:s.sdpMid,sdpMLineIndex:s.sdpMLineIndex,usernameFragment:s.usernameFragment};
    }
  }
  expose(RTCIceCandidate, 'RTCIceCandidate', ['candidate','sdpMid','sdpMLineIndex','usernameFragment',
    'foundation','component','priority','address','protocol','port','type','tcpType','relatedAddress','relatedPort']);
})();
