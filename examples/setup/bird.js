{
  const mark = $('.mark');
  const bird = $('.mark .bird');
  let drag;

  // Keep the original clipped PNG intact throughout the tilt.
  function tilt(dx,dy) {
    mark.classList.add('dragging');
    const yaw = Math.tanh(dx*2)*32;
    const pitch = -Math.tanh(dy*2)*24;
    bird.style.transform = builtin ? builtin.tilt(yaw,pitch) : `perspective(460px) rotateY(${yaw}deg) rotateX(${pitch}deg)`;
  }
  function release() {
    drag = null;
    mark.classList.remove('dragging');
    bird.style.transform = '';
  }
  mark.addEventListener('pointerdown',e=>{
    if (!e.isPrimary || e.button !== 0) return;
    if (!builtin) mark.setPointerCapture(e.pointerId);
    drag = {id:e.pointerId,x:e.clientX,y:e.clientY};
  });
  const surface = builtin ? document : mark;
  surface.addEventListener('pointermove',e=>{
    if (!drag || e.pointerId !== drag.id) return;
    tilt((e.clientX-drag.x)/mark.offsetWidth,(e.clientY-drag.y)/mark.offsetWidth);
  });
  surface.addEventListener('pointerup',release);
  surface.addEventListener('pointercancel',release);
  mark.addEventListener('lostpointercapture',release);
  mark.addEventListener('blur',release);
  window.addEventListener('blur',release);
  const keys = {ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]};
  mark.addEventListener('keydown',e=>{
    if (drag || !keys[e.key]) return;
    e.preventDefault();
    tilt(...keys[e.key]);
  });
  mark.addEventListener('keyup',e=>{ if (keys[e.key]) release(); });
  mark.addEventListener('click',e=>{
    if (!e.detail && !root.classList.contains('still')) {
      bird.animate([{transform:'none'},{transform:builtin ? builtin.tilt(24,0) : 'perspective(460px) rotateY(24deg)'},{transform:'none'}],
        {duration:460,easing:'ease-in-out'});
    }
  });

  // Carry the bird across the page change, independently of the outgoing text.
  const welcome = $('#welcome');
  $('#start').onclick = ()=>{
    if (welcome.inert || welcome.hidden) return;
    playSound("flight");
    if (root.classList.contains('still')) return go(1);
    release();
    const bounds = bird.getBoundingClientRect();
    const flight = document.createElement('div');
    flight.className = 'flight';
    flight.setAttribute('aria-hidden','true');
    const flyer = builtin ? builtin.flyer() : bird.cloneNode(true);
    flyer.style.width = bounds.width+'px';
    const [far,,near] = flyer.querySelectorAll('.folds > *');
    flight.append(flyer);
    document.body.append(flight);
    welcome.inert = true;
    welcome.classList.add('launching');

    // Pan a continuous strip of bubbles while the camera follows the bird.
    const scenery = $('.scenery');
    const arrival = scenery.cloneNode(true);
    arrival.classList.add('arrival');
    const wind = document.createElement('div');
    wind.className = 'wind';
    for (const [x,y,size] of [[148,30,6],[167,73,12],[183,14,3],[204,51,4],[229,84,7]]) {
      const orb = document.createElement('div');
      orb.className = 'orb';
      orb.style.cssText = `left:${x}%;top:${y}%;--size:${size}vw;--r:-35deg`;
      wind.append(orb);
    }
    for (let i=0;i<14;i++) {
      const streak = document.createElement('i');
      streak.style.cssText = `left:${108+i*13}%;top:${10+i*31%80}%;width:${8+i%4*4}vw`;
      wind.append(streak);
    }
    scenery.append(arrival,wind);

    const start = performance.now();
    const duration = 2140;
    let arrived = false;
    function ease(t,from,to) {
      const u = Math.max(0,Math.min(1,(t-from)/(to-from)));
      return u*u*(3-2*u);
    }
    function fly() {
      const t = root.classList.contains('still') ? 1 : Math.min(1,(performance.now()-start)/duration);
      const zoom = ease(t,0,.27);
      const exit = ease(t,.70,.97);
      const focus = zoom*(1-exit);
      const chase = ease(t,.14,1);
      const beat = Math.PI*2*(4.8*t+.2*t*t);
      const flap = (1-Math.cos(beat))/2;
      // The texture of each wing is a clipped part of the original PNG.
      if (builtin) {
        far.style.transform = `rotate(${-28*flap}deg) scale(1,${1-.52*flap})`;
        near.style.transform = `rotate(${35*flap}deg) scale(1,${1-.47*flap})`;
      } else {
        far.setAttribute('transform',`translate(136 112) rotate(${-28*flap}) scale(1 ${1-.52*flap}) translate(-136 -112)`);
        near.setAttribute('transform',`translate(136 112) rotate(${35*flap}) scale(1 ${1-.47*flap}) translate(-136 -112)`);
      }
      near.style.filter = `brightness(${1-.075*flap}) drop-shadow(0 ${2*flap}px 1px rgb(55 87 182 / ${.24*flap}))`;

      const size = Math.min(innerWidth*.64,innerHeight*.59,bounds.width*2.55);
      const scale = 1+focus*(size/bounds.width-1)-.2*exit;
      const track = -.07+.15*ease(t,.20,.78);
      const x = bounds.left+innerWidth*track*focus+(innerWidth-bounds.left+bounds.width*.25)*exit;
      const center = (innerHeight-bounds.height)/2;
      const y = bounds.top+(center-bounds.top)*focus-innerHeight*.10*exit
        +Math.sin(beat)*bounds.height*scale*.047-Math.sin(2*Math.PI*chase)*innerHeight*.037;
      const roll = 9*focus-6*Math.sin(beat);
      flyer.style.transform = `translate(${x}px,${y}px) rotate(${roll}deg) scale(${scale})`;
      scenery.style.transform = `translateX(${-240*chase}%)`;
      scenery.parentElement.style.setProperty('--light',focus);
      wind.style.opacity = focus;

      if (t>=.86 && !arrived) {
        arrived = true;
        go(1,true);
      }
      if (t<1) return requestAnimationFrame(fly);
      flight.remove();
      arrival.remove();
      wind.remove();
      scenery.style.transform = '';
      scenery.parentElement.style.removeProperty('--light');
      welcome.inert = false;
      welcome.classList.remove('launching');
    }
    fly();
  };
}
