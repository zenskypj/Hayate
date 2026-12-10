// Privileged install returns one host-only closure, NOT a global bridge. All queued
// operations remain untrusted input at the browser-process boundary. Desktop opt-in only.
(trackKind => {
  const peers=new Map(), states=new WeakMap(), channels=new WeakMap(), pending=new Map();
  const queue=[]; let peerId=0, operation=0;
  const error=(name,why)=> {const e=new Error(why); e.name=name; return e;};
  const limit=()=>error("OperationError","RTC operation limit reached");
  const serial=d=>{if(!d || (d.type!=="offer"&&d.type!=="answer"))throw new TypeError("Expected offer or answer");
    const sdp=String(d.sdp);if(sdp.length>65536)throw limit();return {type:d.type,sdp};};
  const enqueue=(s,op,arg,id)=>{if(s.closed)throw error("InvalidStateError","Peer closed");
    if(queue.length>=32)throw limit();queue.push({peer:s.id,op,arg,id});};
  const request=(s,op,arg,apply)=>new Promise((yes,no)=>{
    if(pending.size>=16){no(limit());return;}const id=++operation;enqueue(s,op,arg,id);
    pending.set(id,{s,yes,no,apply});
  });
  function close(s,notify) {
    if(s.closed)return;s.closed=true;s.connection="closed";peers.delete(s.id);
    for(let i=queue.length-1;i>=0;i--){if(queue[i].peer===s.id)queue.splice(i,1);}
    for(const [id,x] of pending){if(x.s===s){pending.delete(id);x.no(error("InvalidStateError","Peer closed"));}}
    if(notify && s.delivered)queue.push({peer:s.id,op:"close",id:0,arg:null});
    if(s.dc){const d=channels.get(s.dc);d.state="closed";s.dc.dispatchEvent(new Event("close"));}
  }
  function makeChannel(s,label) {
    const c=new LocalDataChannel(s,label);s.dc=c;return c;
  }
  class LocalDataChannel extends EventTarget {
    constructor(s,label){super();channels.set(this,{s,label,state:"connecting"});}
    get label(){return channels.get(this).label;}
    get readyState(){return channels.get(this).state;}
    get binaryType(){return "arraybuffer";}
    send(value){
      const d=channels.get(this);
      if(d.state!=="open")throw error("InvalidStateError","Channel not open");
      if(typeof value==="string"){if(value.length>16384)throw limit();enqueue(d.s,"text",value,0);return;}
      let view;
      if(value instanceof ArrayBuffer)view=new Uint8Array(value);
      else if(ArrayBuffer.isView(value))view=new Uint8Array(value.buffer,value.byteOffset,value.byteLength);
      else throw new TypeError("Expected string or ArrayBuffer");
      if(view.byteLength>16384)throw limit();enqueue(d.s,"binary",Array.from(view),0);
    }
    close(){const d=channels.get(this);if(d.state==="closed"||d.state==="closing")return;
      enqueue(d.s,"closeChannel",null,0);d.state="closing";}
  }
  class RTCPeerConnection extends EventTarget {
    constructor(config){super();if(config && Object.keys(config).length)throw error("NotSupportedError","RTC configuration not supported by this transport");
      if(peers.size>=4||queue.length>=28)throw limit();const s={id:++peerId,peer:this,closed:false,delivered:false,dc:null,local:null,remote:null,connection:"new",gathering:"new",lastGather:null,senders:[],bound:Promise.resolve()};
      states.set(this,s);peers.set(s.id,s);enqueue(s,"new",null,0);}
    createOffer(){const s=states.get(this);return s.bound.then(()=>request(s,"offer",null));}
    createAnswer(){const s=states.get(this);return s.bound.then(()=>request(s,"answer",null));}
    setLocalDescription(d){const s=states.get(this);return request(s,"local",serial(d),v=>{s.local=v;publishGathered(s);});}
    setRemoteDescription(d){const s=states.get(this);const sd=serial(d);return request(s,"remote",sd,()=>{s.remote=sd;});}
    get connectionState(){return states.get(this).connection;}
    get iceGatheringState(){return states.get(this).gathering;}
    get localDescription(){const v=states.get(this).local;return v?new RTCSessionDescription(v):null;}
    get remoteDescription(){const v=states.get(this).remote;return v?new RTCSessionDescription(v):null;}
    addTrack(track,...streams){
      const s=states.get(this);
      if(s.closed)throw error("InvalidStateError","Peer closed");
      const kind=trackKind(track);
      if(kind!=="camera"&&kind!=="microphone")throw new TypeError("Expected a live local MediaStreamTrack");
      if(s.senders.some(x=>x.track===track))throw error("InvalidAccessError","Track already added");
      if(s.senders.length>=2)throw error("NotSupportedError","Only one audio and one video sender are supported");
      if(s.senders.some(x=>trackKind(x.track)===kind))throw error("NotSupportedError","Duplicate track kind");
      const sender=Object.freeze({track});s.senders.push(sender);
      const binding=request(s,"bindTrack",track);s.bound=Promise.all([s.bound,binding]);return sender;
    }
    getSenders(){return states.get(this).senders.slice();}
    createDataChannel(label,options){const s=states.get(this);label=String(label);
      if(s.dc||label.length>256||(options && Object.keys(options).length))throw error("NotSupportedError","Only one ordered in-band data channel is supported");
      enqueue(s,"channel",label,0);return makeChannel(s,label);}
    close(){close(states.get(this),true);}
  }
  Object.defineProperty(globalThis,"RTCPeerConnection",{value:RTCPeerConnection,writable:true,configurable:true});
  function emit(owner,name,detail){
    const ev=new Event(name);if(detail)for(const k of Object.keys(detail))Object.defineProperty(ev,k,{value:detail[k]});
    owner.dispatchEvent(ev);
  }
  // The broker only accepts complete gathered descriptions. Surface candidates
  // from that exact local SDP, not inferred remote hosts or guessed addresses.
  function publishGathered(s){
    if(s.gathering!=="complete"||!s.local||s.closed||s.lastGather!==null)return;
    // ICE restart is not exposed by this bounded transport. Renegotiation does
    // not mint a second candidate stream for an existing ICE generation.
    s.lastGather=true;
    const lines=s.local.sdp.split(/\r?\n/), sections=[];let section=null,sessionUfrag=null;
    for(const line of lines){
      if(line.startsWith("m=")){section={mid:null,ufrag:sessionUfrag,candidates:[]};sections.push(section);}
      else if(line.startsWith("a=mid:") && section)section.mid=line.slice(6);
      else if(line.startsWith("a=ice-ufrag:")){if(section)section.ufrag=line.slice(12);else sessionUfrag=line.slice(12);}
      else if(section&&line.startsWith("a=candidate:"))section.candidates.push(line.slice(2));
    }
    for(let i=0;i<sections.length;i++){const m=sections[i];
      for(const c of m.candidates){if(s.closed)return;emit(s.peer,"icecandidate",{candidate:new RTCIceCandidate({candidate:c,sdpMid:m.mid,sdpMLineIndex:i,usernameFragment:m.ufrag})});}
    }
    if(!s.closed)emit(s.peer,"icecandidate",{candidate:null});
  }
  return function(input,peer,track,stream){
    if(input==="hasPeer")return peers.has(peer);
    if(input==="remoteTrack"){const s=peers.get(peer);if(s)emit(s.peer,"track",{track,streams:Object.freeze([stream]),receiver:Object.freeze({track})});return;}
    if(input==="playout"){const s=peers.get(peer);if(!s)return Promise.reject(error("InvalidStateError","Unknown RTC peer"));return request(s,"playout",!!track);}

    if(input==="has"){for(const x of queue){const p=peers.get(x.peer);if(!p||!p.inflight)return true;}return false;}
    if(input===undefined){let n=-1;
      for(let i=0;i<queue.length;i++){const p=peers.get(queue[i].peer);if(!p||!p.inflight){n=i;break;}}
      if(n<0)return null;const x=queue.splice(n,1)[0];const p=peers.get(x.peer);if(p && x.id)p.inflight=x.id;if(x && x.op==="new"){const s=peers.get(x.peer);if(s)s.delivered=true;}
      if(x && x.op==="bindTrack")return [JSON.stringify({peer:x.peer,id:x.id,op:x.op,arg:null}),x.arg];
      return x?JSON.stringify(x):null;}
    const e=JSON.parse(input);const s=peers.get(e.peer);if(!s)return;
    if(e.id){const x=pending.get(e.id);if(!x||x.s!==s||s.inflight!==e.id)return;s.inflight=0;pending.delete(e.id);
      if(e.kind==="error")x.no(error("OperationError",String(e.value)));else if(x.apply){x.apply(e.value);x.yes();}else x.yes(e.value);return;}
    if(e.kind==="connectionState"){if(s.connection!==e.value){s.connection=e.value;emit(s.peer,"connectionstatechange");}return;}
    if(e.kind==="iceGatheringState"){if(s.gathering!==e.value){s.gathering=e.value;emit(s.peer,"icegatheringstatechange");}
      publishGathered(s);return;}
    if(e.kind==="fatal"){s.connection="failed";emit(s.peer,"connectionstatechange");close(s,false);return;}
    if(e.kind==="channel"){if(!s.dc)emit(s.peer,"datachannel",{channel:makeChannel(s,String(e.value))});return;}
    if(!s.dc)return;const d=channels.get(s.dc);
    if(e.kind==="open"){d.state="open";emit(s.dc,"open");}
    else if(e.kind==="channelClosed"){d.state="closed";emit(s.dc,"close");}
    else if(e.kind==="text"||e.kind==="binary")emit(s.dc,"message",{data:e.kind==="text"?e.value:new Uint8Array(e.value).buffer});
  };
})
