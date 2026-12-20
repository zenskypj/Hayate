// All positions are in CSS pixels. The canvas sleeps between interactions.
const canvas = $('#water');
const ctx = canvas.getContext('2d');
const cursor = $('#cursor');
const motion = $('#motion');
const audio = $('#audio');
const sounds = {};
const touches = ['touch','touch-b','touch-c'];
let touchIndex = 0;
if (!builtin) for (const id of [...touches,'flight','glow']) {
  sounds[id] = new Audio('audio/'+id+'.ogg');
  sounds[id].preload = 'auto';
}
let frame;
let drops = [];
let last;
function resize() {
  if (builtin) {
    canvas.hidden = true;
    return;
  }
  const ratio = Math.min(devicePixelRatio,2);
  canvas.width = innerWidth * ratio;
  canvas.height = innerHeight * ratio;
  canvas.style.width = innerWidth+'px';
  canvas.style.height = innerHeight+'px';
  ctx.setTransform(ratio,0,0,ratio,0,0);
}
resize();
window.addEventListener('resize',resize);

function reduce(value) {
  motion.setAttribute('aria-pressed',value);
  root.classList.toggle('still',value);
  if (value) {
    drops = [];
    document.getAnimations().forEach(a=>a.cancel());
  }
}
const reduced = matchMedia('(prefers-reduced-motion: reduce)');
const motionDisabled = builtin && !builtin.settings.modules.setup_motion;
motion.disabled = !!motionDisabled;
if (builtin && !builtin.settings.modules.setup_sound) {
  audio.disabled = true;
  audio.setAttribute('aria-pressed','false');
}
reduce(motionDisabled || reduced.matches);
reduced.onchange = e=>reduce(motionDisabled || e.matches);
motion.onclick = ()=>reduce(!root.classList.contains('still'));
function playSound(id) {
  if (audio.getAttribute('aria-pressed') !== 'true') return;
  if (builtin) return builtin.play(id);
  const clip = sounds[id];
  clip.currentTime = 0;
  clip.play().catch(error=>{
    if (error.name !== 'AbortError') {
      audio.title = '効果音を再生できません';
      console.warn(error.message);
    }
  });
}
audio.onclick = ()=>{
  const enabled = audio.getAttribute('aria-pressed') !== 'true';
  audio.setAttribute('aria-pressed',enabled);
  if (enabled) playSound('glow');
  else if (builtin) builtin.mute();
  else Object.values(sounds).forEach(clip=>clip.pause());
};

// A top-down wave. All crests share the click point and expand in screen space.
function ring(x,y,t,radius) {
  if (t<0 || t>=1) return;
  const r = 3+radius*(1-(1-t)**2);
  const tint = ctx.createRadialGradient(x,y,0,x,y,r);
  tint.addColorStop(0,'#a3f1ff00');
  tint.addColorStop(.76,'#5cabff08');
  tint.addColorStop(.94,'#409bff29');
  tint.addColorStop(1,'#a5e7ff06');
  ctx.globalAlpha = (1-t)**1.25;
  ctx.beginPath();
  ctx.arc(x,y,r,0,Math.PI*2);
  ctx.fillStyle = tint;
  ctx.fill();
  ctx.lineWidth = .8+1.5*(1-t);
  ctx.strokeStyle = '#3699ffe0';
  ctx.stroke();
  ctx.lineWidth *= .55;
  ctx.strokeStyle = '#f3ffff';
  ctx.stroke();
}
function splash(x,y,t) {
  ring(x,y,t/.52,36);
  ring(x,y,(t-.085)/.40,24);
}
// The desktop renderer snapshots the canvas for each paint. Keep only the
// active water in that bitmap and retain its size while the pointer moves.
function positionWater() {
  let left=innerWidth, top=innerHeight, right=0, bottom=0;
  for (const d of drops) {
    const r = d.trail ? 4 : 42;
    left = Math.min(left, d.x-r);
    top = Math.min(top, d.y-r);
    right = Math.max(right, d.x+r);
    bottom = Math.max(bottom, d.y+r);
  }
  left = Math.max(0, Math.floor(left));
  top = Math.max(0, Math.floor(top));
  const span = (size,limit)=>Math.min(limit,Math.max(64,Math.ceil(size/64)*64));
  const w = span(right-left,innerWidth-left);
  const h = span(bottom-top,innerHeight-top);
  if (w<=0 || h<=0) {
    canvas.hidden = true;
    return;
  }
  if (canvas.width!==w) canvas.width=w;
  if (canvas.height!==h) canvas.height=h;
  canvas.hidden = false;
  canvas.style.transform = `translate(${left}px,${top}px)`;
  ctx.setTransform(1,0,0,1,-left,-top);
  ctx.clearRect(left,top,w,h);
}
function draw() {
  const now = performance.now();
  drops = drops.filter(d=>now-d.start < (d.trail ? 310 : 520));
  if (builtin) {
    if (!drops.length) {
      canvas.hidden = true;
      frame = null;
      return;
    }
    positionWater();
  } else ctx.clearRect(0,0,innerWidth,innerHeight);
  for (const d of drops) {
    const t = (now-d.start)/1000;
    if (d.trail) {
      ctx.globalAlpha = .64-t*2;
      ctx.beginPath();
      ctx.arc(d.x,d.y,2-t*6,0,Math.PI*2);
      ctx.fillStyle = '#56aaff';
      ctx.fill();
    } else splash(d.x,d.y,t);
  }
  frame = drops.length ? requestAnimationFrame(draw) : null;
}
function spawn(x,y,trail=false) {
  if (root.classList.contains('still')) return;
  drops.push({x,y,start:performance.now(),trail});
  if (!frame) frame = requestAnimationFrame(draw);
}
function hideCursor() {
  cursor.hidden = true;
  root.classList.remove('pointer');
  last = null;
}
document.addEventListener('pointermove',e=>{
  if (e.pointerType !== 'mouse' || (e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('input:not([type=range]),textarea')) return hideCursor();
  const x=e.clientX,y=e.clientY;
  cursor.hidden = false;
  root.classList.add('pointer');
  cursor.style.transform = `translate(${x-3}px,${y-3}px)`;
  cursor.classList.toggle('hover',!!(e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('button,select,input,a,[role=slider]'));
  if (press && e.pointerId === press.id) {
    const dx = Math.tanh((x-press.x)/80),dy = Math.tanh((y-press.y)/80);
    cursor.firstElementChild.style.transform = builtin ? builtin.tilt(dx*43,-dy*43) :
      'perspective(90px) rotateY('+dx*43+'deg) rotateX('+-dy*43+'deg)';
    last = null;
    return;
  }
  if (last && Math.hypot(x-last.x,y-last.y)<32) return;
  if (last) spawn(last.x+4,last.y+8,true);
  last = {x,y};
});
document.addEventListener('pointerleave',hideCursor);
let press;
document.addEventListener('pointerdown',e=>{
  if (!e.isPrimary || e.button !== 0) return;
  press = {id:e.pointerId,x:e.clientX,y:e.clientY};
  cursor.classList.add('down');
  spawn(e.clientX,e.clientY);
});
function resetPress(e) {
  if (e.pointerId !== undefined && e.pointerId !== press?.id) return;
  press = null;
  cursor.classList.remove('down');
  cursor.firstElementChild.style.transform = '';
}
document.addEventListener('pointerup',resetPress);
document.addEventListener('pointercancel',resetPress);
window.addEventListener('blur',resetPress);
document.addEventListener('click',e=>{
  const button = (e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('button');
  if (!button) return;
  if (!button.matches('#audio,#start,#save')) playTouch();
  if (!e.detail) {
    const pos = e.target.getBoundingClientRect();
    spawn(pos.x+pos.width/2,pos.y+pos.height/2);
  }
});

function playTouch() {
  playSound(touches[touchIndex++ % touches.length]);
}
document.addEventListener('change',e=>{
  if (e.target.matches('select,input[type=range]')) playTouch();
});
