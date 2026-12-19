function (sets, initialItem) {
  const catalog = document.querySelector('.catalog');
  if (!catalog) return;
  const cards = Array.from(catalog.querySelectorAll('.module'));
  const buttons = document.querySelectorAll('[data-filter]');
  const picker = document.getElementById('sets');
  const note = document.getElementById('set-note');
  const initial = cards.map(card=>card.querySelector('select').value);
  const back = document.getElementById('detail-bar');
  const items = new Map(cards.map(card=>[card.dataset.item,card]));
  let active = null, listY = 0;
  function setValue(set,key) {
    const p=set.values;
    if (key==='ai_sidebar') return p.ai_sidebar?(p.local_assist?2:1):0;
    return key.startsWith('module_')?p.modules[key.slice(7)]:p[key];
  }
  function enabled(value) {
    return !!value && value!=='0' && value!=='never';
  }
  function show(id) {
    const card=items.get(id);
    if (card && !active) listY=window.scrollY;
    active=card;
    catalog.classList.toggle('inspecting',!!card);
    document.querySelector('.collection').hidden=!!card;
    document.querySelector('.filters').hidden=!!card;
    document.getElementById('link-policy').hidden=!!card && id!=='module_tabs' && id!=='module_windows';
    back.hidden=!card;
    if (card) {
      const names=sets.filter(set=>enabled(setValue(set,id))).map(set=>set.title.replace('おすすめ · ',''));
      card.querySelector('.included').textContent='含まれるセット　'+names.join('　/　');
      const related=card.querySelector('.related');
      related.textContent='';
      const peers=cards.filter(other=>other!==card && other.dataset.category===card.dataset.category);
      for (const peer of peers.slice(0,3)) {
        const link=document.createElement('a');
        link.setAttribute('href','#about-'+peer.dataset.item);
        link.textContent=peer.querySelector('label').textContent;
        related.appendChild(link);
      }
    }
    refresh();
    window.scrollTo(0,card?0:listY);
  }
  function open(event) {
    const link=event.target.closest('a');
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
  let filter = 'すべて';
  function refresh() {
    let count=0, visible=0;
    for (const card of cards) {
      const value=card.querySelector('select').value;
      const on=enabled(value);
      if (on) count++;
      card.classList.toggle('enabled',on);
      card.hidden=active?card!==active:!(filter==='すべて' || filter===card.dataset.category || filter===(on?'オン':'オフ'));
      if (!card.hidden) visible++;
    }
    document.getElementById('total').textContent=count+' / '+cards.length;
    document.getElementById('no-results').hidden=visible!==0;
  }
  for (const button of buttons) button.onclick=()=>{
    filter=button.dataset.filter;
    for (const other of buttons) other.setAttribute('aria-pressed',other===button);
    refresh();
  };
  picker.onchange=()=>{
    const set=sets.find(item=>item.id===picker.value);
    cards.forEach((card,i)=>{
      const select=card.querySelector('select');
      if (!set) { select.value=initial[i]; return; }
      const value=setValue(set,select.id);
      select.value=String(typeof value==='boolean'?Number(value):value);
    });
    note.textContent=set?set.description:'保存済みの組み合わせに戻しました。';
    refresh();
  };
  catalog.addEventListener('change',()=>{
    picker.value='custom';
    note.textContent='個別に調整中です。保存すると反映されます。';
    refresh();
  });
  if (initialItem && items.has(initialItem)) show(initialItem);
  else refresh();
}
