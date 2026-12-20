// Profile writes remain GET form submissions from the trusted settings document.
const fontList = '';
(function(host) {
  const form = document.getElementById('settings-edit');
  const initial = JSON.stringify(host.settings);
  // Orthographic projection of the folded paper onto the 2D compositor.
  host.tilt=(yaw,pitch)=>{
    const axis=Math.atan2(-pitch,yaw)*180/Math.PI;
    const scale=Math.cos(Math.hypot(yaw,pitch)*Math.PI/180);
    return `rotate(${axis+yaw*.14}deg) scale(${scale},1) rotate(${-axis}deg)`;
  };
  host.slider=(key,label,min,max)=>
    `<div class="rail" id="${key}" role="slider" tabindex="0" aria-label="${label}" aria-valuemin="${min}" aria-valuemax="${max}"><i></i><b></b></div>`;
  host.updateSliders=()=>{
    for (const rail of document.querySelectorAll('.rail')) {
      const [min,max]=widths[rail.id];
      const value=host.settings[rail.id];
      const position=(value-min)*100/(max-min)+'%';
      rail.setAttribute('aria-valuenow',value);
      rail.querySelector('i').style.width=position;
      rail.querySelector('b').style.left=position;
    }
  };
  let dragging;
  function adjust(rail,value) {
    const field=document.querySelector('[data-number="'+rail.id+'"]');
    const [min,max]=widths[rail.id];
    field.value=String(Math.max(min,Math.min(max,Math.round(value))));
    field.dispatchEvent(new Event('input',{bubbles:true}));
  }
  function move(e) {
    if (!dragging) return;
    const rect=dragging.getBoundingClientRect();
    const [min,max]=widths[dragging.id];
    if (rect.width) adjust(dragging,min+(max-min)*(e.clientX-rect.left)/rect.width);
  }
  document.addEventListener('pointerdown',e=>{
    dragging=(e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('.rail');
    move(e);
  });
  document.addEventListener('pointermove',move);
  document.addEventListener('pointerup',()=>{
    if (dragging) playTouch();
    dragging=null;
  });
  window.addEventListener('blur',()=>{dragging=null});
  document.addEventListener('keydown',e=>{
    const rail=(e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('.rail');
    if (!rail) return;
    const [min,max]=widths[rail.id];
    const value=host.settings[rail.id];
    const next={Home:min,End:max,ArrowRight:value+1,ArrowUp:value+1,ArrowDown:value-1,ArrowLeft:value-1};
    if (!Object.hasOwn(next,e.key)) return;
    e.preventDefault();
    adjust(rail,next[e.key]);
  });
  const picture = id=>'<img alt="" draggable="false" data-art="'+id+'">';
  host.portraits = [0,1,2].map(i=>picture('avatar-'+i));
  host.logo = '<img class="bird" alt="" data-art="logo">';
  host.flyer = ()=>{
    const bird=document.createElement('div');
    bird.className='bird';
    bird.innerHTML='<div class="folds">'+['far','body','near'].map(picture).join('')+'</div>';
    return bird;
  };
  host.track = ()=>{
    form.toggleAttribute('data-unsaved',!!host.error || JSON.stringify(host.settings)!==initial);
  };
  let original;
  host.moduleOptions = ()=>{
    if (!original || !host.settings.module_set) {
      original={};
      for (const key of Object.keys(host.sets[0].values)) original[key]=host.settings[key];
    }
    const options=[{id:'custom',title:'今の選択を維持',description:'ここまでに選んだ項目をそのまま使います。'},...host.sets];
    return '<p class="note">セットを選ぶとバーや AI なども切り替わります。後からストアで変更できます。</p><div id="sets">'+
      options.map(set=>`<button data-key="module_set" data-value="${set.id}"><b>${set.title}</b><span>${set.description}</span></button>`).join('')+'</div>';
  };
  host.chooseSet = id=>{
    const set=host.sets.find(item=>item.id===id);
    Object.assign(host.settings,set?set.values:original);
    if (set) host.settings.module_set=id;
    else delete host.settings.module_set;
  };
  host.save = ()=>{
    const p=host.settings;
    const values={...p,ui_font:p.ui_font.source||'noto',ui_font_family:p.ui_font.family,
      ai_sidebar:p.ai_sidebar?(p.local_assist?2:1):0,hesearch_method:p.hesearch_post?'post':'get'};
    for (const key of Object.keys(p.modules)) values['module_'+key]=p.modules[key];
    for (const field of form.querySelectorAll('[name]')) {
      const key=field.getAttribute('name');
      if (!Object.hasOwn(values,key)) continue;
      const v=values[key];
      field.value=typeof v==='boolean'?(v?'1':'0'):String(v??'');
    }
    playSound('glow');
    form.requestSubmit(document.getElementById('setup-save'));
  };
  host.open = ()=>{
    if (host.finished) {
      go(steps.length+1);
      return;
    }
    if (host.error) {
      go(host.errorStep);
      message(host.error);
    }
  };
  host.fontFamily = ({source,family})=>{
    const presets={'':'Noto Sans JP',biz:'BIZ UDPGothic',line:'LINE Seed JP'};
    if (source==='local' && host.localFonts.includes(family)) return '"'+family.replace(/["\\]/g,'')+'"';
    return presets[source] || 'system-ui';
  };
  host.fontPicker = ()=>{
    const list=document.createElement('div');
    list.id='setup-font-options';
    document.getElementById('picker').append(list);
  };
  host.suggest = ()=>{
    const {source,family}=host.settings.ui_font;
    const list=document.getElementById('setup-font-options');
    list.textContent='';
    if (source!=='google' && source!=='local') return;
    const choices=source==='google'?host.googleFonts:host.localFonts;
    const query=family.toLowerCase();
    for(const name of choices) {
      if (!name.toLowerCase().includes(query)) continue;
      const button=document.createElement('button');
      button.className='chip';
      button.textContent=name;
      button.onclick=()=>{
        const field=document.getElementById('family');
        field.value=name;
        field.dispatchEvent(new Event('input',{bubbles:true}));
      };
      list.append(button);
      if(list.children.length>=5) break;
    }
  };

  // The bundled PCM clips use the engine's Web Audio mixer on Linux and Windows.
  let context;
  const buffers=new Map();
  const voices=new Map();
  host.play=async id=>{
    if (!host.settings.modules.setup_sound || typeof hayateSounds==='undefined') return;
    try {
      context ||= new AudioContext();
      if (context.state==='suspended') await context.resume();
      if (!buffers.has(id)) {
        buffers.set(id,context.decodeAudioData(hayateSounds[id]));
      }
      const buffer=await buffers.get(id);
      if (document.getElementById('audio').getAttribute('aria-pressed')!=='true') return;
      voices.get(id)?.stop();
      const source=context.createBufferSource();
      source.buffer=buffer;
      source.connect(context.destination);
      source.start();
      voices.set(id,source);
    } catch(error) {
      document.getElementById('audio').title='効果音を再生できません';
      console.warn(error.message);
    }
  };
  host.mute=()=>{
    for(const voice of voices.values()) voice.stop();
    voices.clear();
  };
})(globalThis.hayateSetup);
