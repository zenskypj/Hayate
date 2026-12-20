function (sets, initialItem, previous) {
  const byId = id => document.getElementById(id);
  const catalog = document.querySelector('.catalog');
  const info = byId('module-info');
  const picker = byId('sets');
  const note = byId('set-note');
  const search = byId('module-query');
  const back = byId('detail-bar');
  const categories = document.querySelectorAll('[data-filter]');
  const states = document.querySelectorAll('[data-state]');
  let active = null, listY = 0, category = 'すべて', state = 'all';
  const items = new Map();
  const entries = Array.from(catalog.querySelectorAll('.module')).map(card => {
    const select = card.querySelector('select');
    const label = card.querySelector('label').textContent;
    const text = (label+' '+card.dataset.search).toLowerCase();
    const toggle = select.nextElementSibling;
    const saved = select.value;
    const entry = {card,select,label,text,toggle,saved,on:enabled(saved)};
    items.set(select.id,entry);
    return entry;
  });

  function setValue(set,key) {
    const p=set.values;
    if (key==='ai_sidebar') return p.ai_sidebar?(p.local_assist?2:1):0;
    return key.startsWith('module_')?p.modules[key.slice(7)]:p[key];
  }
  function enabled(value) {
    return !!value && value!=='0' && value!=='never';
  }
  function refresh() {
    let count=0, visible=0;
    const terms=search.value && search.value.toLowerCase().trim().split(/\s+/);
    for (const entry of entries) {
      const {card,select,toggle}=entry;
      const on=enabled(select.value);
      if (on) count++;
      if (entry.on !== on) {
        entry.on=on;
        if (toggle) toggle.setAttribute('aria-checked',String(on));
      }
      const matches=active ? active===entry :
        (category==='すべて'||category===card.dataset.category) &&
        (state==='all'||state===(on?'on':'off')) &&
        (!terms || terms.every(term=>entry.text.includes(term)));
      if (card.hidden===matches) card.hidden=!matches;
      if (matches) visible++;
    }
    byId('total').textContent=count+' / '+entries.length;
    byId('clear-query').hidden=!search.value;
    byId('reset-filter').hidden=!search.value && state==='all' && category==='すべて';
    byId('result-count').textContent=visible+' 件';
    byId('category-title').textContent=category==='すべて'?'すべての機能':category;
    byId('no-results').hidden=visible!==0;
    byId('link-policy').hidden=active ? !['module_tabs','module_windows'].includes(active.select.id) :
      !byId('reset-filter').hidden;
    for (const button of categories) button.setAttribute('aria-pressed',String(button.dataset.filter===category));
    for (const button of states) button.setAttribute('aria-pressed',String(button.dataset.state===state));
  }

  function show(id) {
    const entry=items.get(id);
    if (entry && !active) listY=window.scrollY;
    active=entry;
    catalog.classList.toggle('inspecting',!!entry);
    document.querySelector('.collection').hidden=!!entry;
    document.querySelector('.filters').hidden=!!entry;
    back.hidden=!entry;
    document.title=entry?entry.label+' · モジュールストア':'モジュールストア';
    if (entry) {
      const card=entry.card;
      // Move the one information table with the active card.
      card.querySelector('.specs').appendChild(info);
      info.querySelector('.group-name').textContent=card.dataset.category;
      info.querySelector('.requirements').textContent=card.dataset.needs+' '+card.dataset.status;
      const parents=info.querySelector('.parents');
      parents.textContent=card.dataset.parents?'':'なし';
      let missing=0;
      if (card.dataset.parents) {
        for (const key of card.dataset.parents.split(' ')) {
          const parent=items.get(key);
          const link=document.createElement('a');
          link.setAttribute('href','#about-'+key);
          link.textContent=parent.label+'　'+(parent.on?'オン　›':'オフ ・ 有効にするには　›');
          if (!parent.on) {
            missing++;
            link.setAttribute('class','inactive');
          }
          parents.appendChild(link);
        }
      }
      const check=missing?'blocked':card.dataset.check;
      const verdict=card.querySelector('.verdict');
      verdict.setAttribute('data-result',check);
      verdict.textContent=check==='blocked'?'条件未達':check==='met'?'条件を満たしています':'要確認';
      card.querySelector('.advice').textContent=missing?
        'オフの親モジュールが '+missing+' 件あります。下のリンクから設定できます。':
        check==='blocked'?'システム要件を確認してください。':
        check==='met'?'機能のオン・オフは上の設定で変更できます。':'機器や利用環境など、下のシステム要件を確認してください。';
      const names=sets.filter(set=>enabled(setValue(set,id))).map(set=>set.title.replace('おすすめ · ',''));
      info.querySelector('.included').textContent=names.join('　/　') || 'なし';
      const related=card.querySelector('.related');
      related.textContent='';
      const peers=entries.filter(other=>other!==entry && other.card.dataset.category===card.dataset.category);
      for (const peer of peers.slice(0,3)) {
        const link=document.createElement('a');
        link.setAttribute('href','#about-'+peer.select.id);
        link.textContent=peer.label;
        related.appendChild(link);
      }
    }
    refresh();
    window.scrollTo(0,entry?0:listY);
  }
  function open(event) {
    const toggle=(event.target.nodeType === 1 ? event.target : event.target.parentElement)?.closest('.switch');
    if (toggle) {
      const select=toggle.previousElementSibling;
      select.value=select.value==='1'?'0':'1';
      select.dispatchEvent(new Event('change',{bubbles:true}));
      return;
    }
    const link=(event.target.nodeType === 1 ? event.target : event.target.parentElement)?.closest('a');
    if (!link || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const hash=link.getAttribute('href');
    if (!hash.startsWith('#')) return;
    event.preventDefault();
    event.stopPropagation();
    history.pushState(null,'',hash);
    show(hash.slice(7));
  }
  catalog.addEventListener('click',open);
  back.addEventListener('click',open);
  window.addEventListener('popstate',()=>show(location.hash.slice(7)));
  search.addEventListener('input',refresh);
  byId('clear-query').onclick=()=>{search.value='';refresh();search.focus();};
  byId('reset-filter').onclick=()=>{search.value='';category='すべて';state='all';refresh();};
  for (const button of categories) button.onclick=()=>{category=button.dataset.filter;refresh();};
  for (const button of states) button.onclick=()=>{state=button.dataset.state;refresh();};
  window.storeSaved = (snapshot, fields) => {
    for (const entry of entries) if (fields.includes(entry.select)) entry.saved=entry.select.value;
    if (snapshot && !previous) {
      const option = document.createElement('option');
      option.setAttribute('value','previous');
      option.textContent='直前の構成に戻す';
      picker.appendChild(option);
    }
    previous = snapshot;
  };
  picker.onchange=()=>{
    const set=picker.value==='previous' && previous
      ? {values:previous,description:'直前の構成に戻しました。'}
      : sets.find(item=>item.id===picker.value);
    for (const {select,saved} of entries) {
      const value=set?setValue(set,select.id):saved;
      select.value=String(typeof value==='boolean'?Number(value):value);
    }
    note.textContent=set?set.description:'機能ごとに調整できます。';
    refresh();
  };
  catalog.addEventListener('change',()=>{
    picker.value='custom';
    note.textContent='機能ごとに調整できます。';
    refresh();
  });
  if (initialItem && items.has(initialItem)) show(initialItem);
  else refresh();
}
