const $ = selector=>document.querySelector(selector);
const root = document.documentElement;
const logo = builtin ? builtin.logo : '<svg class="bird" viewBox="30 46 199 165" aria-hidden="true"><use href="#original"/></svg>';
const slide = $('#slide');
const next = $('#next');
const onOff = {false:'オフ',true:'オン'};
let step = 0, editing = false, home = false;

function portrait(i) {
  if (builtin) return builtin.portraits[i];
  return `<img src="../../src/assets/guide-${i}.png" alt="" draggable="false">`;
}
function group(key,label,values,type='') {
  const choices = Object.entries(values).map(([value,text])=>
    `<button data-key="${key}" data-value="${value}">${text}</button>`);
  return `<div class="choices ${type}" role="group" aria-label="${label}">${choices.join('')}</div>`;
}
function row(key,label,values=onOff) {
  return `<div class="row">${label}${group(key,label,values)}</div>`;
}
function select(key,label,values) {
  const opts = Object.entries(values).map(([k,v])=>`<option value="${k}">${v}</option>`);
  return `<label class="row">${label}<select id="${builtin?'choice-':''}${key}" data-pref="${key}">${opts.join('')}</select></label>`;
}
function slider(key,label) {
  const [min,max] = widths[key];
  const range = `min="${min}" max="${max}" step="1" value="${prefs[key]}"`;
  return `<div class="row slider"><label for="${key}">${label}</label>
    ${builtin ? builtin.slider(key,label,min,max) : `<input type="range" id="${key}" ${range}>`}
    <label><input type="number" aria-label="${label}（px）" data-number="${key}" ${range} required> px</label></div>`;
}
function companions() {
  return group('assistant_avatar','案内役',guides.map((name,i)=>
    `${portrait(i)}<b>${name}</b><small>${species[i]}</small>`),'companions')+
    `<div class="name"><label>案内役の名前<input id="name" maxlength="16" autocomplete="off"></label>
      <button id="alone" class="quiet">案内役なしで進める</button></div>`;
}
function themes() {
  const mini = night=>`<span class="mini ${night?'night':''}"><i></i>${logo}</span>`;
  return group('theme','配色',{light:mini(false)+'ライト',dark:mini(true)+'ダーク'},'themes')+
    row('appearance_style','外観スタイル',{modern:'標準',classic:'従来'});
}
function preview() {
  return `<div id="window" class="glass" aria-label="ブラウザのプレビュー">
    <div class="bar"><i></i><span id="address"></span></div>
    <div id="marks"><span>Hayate の使い方と設定ガイド</span><span>週末に訪れたい場所のリスト</span></div>
    <div class="viewport"><div id="tabs"><span></span><span>もう一つのタブ</span></div>
    <div id="page">${logo}<b></b></div></div>
    </div>`+group('preview','プレビュー',{site:'ウェブページ',home:'新しいタブ'},'view-switch');
}
function options() {
  switch (step) {
    case 1: return companions();
    case 2: return themes();
    case 3: return `<div class="glass" id="sample">風の吹くままに、新しい景色を探しに行こう。<br>Hayate　あいうえお　Aa 123</div>`+
      group('font','フォント',fonts,'fonts')+
      `<div id="picker"><div class="row"><input id="family" list="families" placeholder="書体名を入力" aria-label="書体名" maxlength="96">
      <datalist id="families"></datalist><button class="chip" id="local-list">端末の一覧</button>
      <button class="chip" id="font-load">試し読み</button></div><p class="note" id="font-info"></p></div>`;
    case 4: return preview()+group('zoom','表示倍率',Object.fromEntries([80,90,100,110,125,150].map(n=>[n,n+'%'])));
    case 5: return preview()+group('tab_bar_position','タブの位置',tabLabels)+
      slider('horizontal_tab_width','横置きのタブ幅')+slider('vertical_tab_width','縦置きのバー幅');
    case 6: return preview()+group('show_full_url','URL の表示',{false:'ホスト名のみ',true:'URL 全体'});
    case 7: return preview()+row('bookmarks_bar','表示する場所',bookmarkLabels)+
      `<div id="density">${row('bookmark_bar_compact','表示密度',{false:'標準',true:'コンパクト'})}
      ${row('bookmark_label_width','タイトルの幅',{16:'短め',24:'標準',36:'長め'})}</div>`;
    case 8: return select('search_engine','既定の検索',Object.fromEntries(Object.entries(providers).map(([k,v])=>[k,v[0]])))+
      `<div id="method">${row('hesearch_post','検索方式',{false:'GET',true:'POST'})}</div>
      <label id="custom">検索語の位置に %s を1つ。空欄の場合は DuckDuckGo を使います。
        <input id="template" type="url" maxlength="4096" placeholder="https://example.com/search?q=%s"></label>
      <div class="glass search-example">
        <input id="term" aria-label="試しに入力する検索語" value="星空">
        <output id="request"></output><small>プレビューのみ。検索語は送信されません。</small></div>`;
    case 9: return group('ai','アシスト',{off:'使わない',online:'AI',local:'簡易アシスト（端末内）'})+
      `<div id="assistant"><div class="glass ai-sample"><div id="face"></div>
        <div><b id="task"></b><p class="note" id="task-note"></p></div></div>
        ${row('assistant_ctrl_enter','送信キー',{false:'Enter',true:'Ctrl + Enter'})}
        ${row('assistant_character','キャラクター',{false:'表示しない',true:'表示する'})}
        ${slider('assistant_width','サイドバー幅')}</div>`;
    case 10: return row('discard_after_minutes','背景タブの休止',{0:'なし',5:'5分',15:'15分',30:'30分',60:'60分'})+
      row('tab_limit','タブの上限',{12:12,32:32,64:64,128:128,256:256})+
      row('prewarm_tabs','新規タブの事前起動')+row('video_acceleration','動画のハードウェア支援');
    case 11: return row('https_only','HTTPS のみを使用')+
      row('social_embeds','外部 SNS の埋め込み',{false:'許可しない',true:'許可する'})+
      '<p class="note">埋め込みを許可すると、外部の SNS から投稿を読み込みます。</p>';
    case 12: return `<label class="row">サイトに提示する言語<input id="language" maxlength="128" placeholder="ja-JP"></label>
      <label class="row">タイムゾーン<input id="time_zone" list="zones" maxlength="128" placeholder="Asia/Tokyo"></label>
      <datalist id="zones"></datalist>`+select('platform','サイトに提示する端末',platformNames)+
      '<p class="note">言語とタイムゾーンは空欄で端末の設定を使います。</p>';
    case 13:
      if (builtin) return builtin.moduleOptions();
      // fall through for the standalone preview
    case 14: return '<div id="review"></div><p class="note">各項目から修正できます。</p>';
  }
}
function message(text='') {
  $('#feedback').hidden = !text;
  $('#feedback').textContent = text;
}
function previewBrowser() {
  const box = $('#window');
  const p = prefs;
  const side = p.tab_bar_position!=='top';
  box.classList.toggle('classic',p.appearance_style==='classic');
  box.style.fontFamily = previewFont()+',sans-serif';
  $('#address').textContent = home?'URL または検索語を入力':p.show_full_url?'https://example.org/guide/start':'example.org';
  $('#marks').hidden = !(p.bookmarks_bar==='always' || (home && p.bookmarks_bar==='home'));
  $('#marks').classList.toggle('compact',p.bookmark_bar_compact);
  box.style.setProperty('--label-width',p.bookmark_label_width*.43+'em');
  $('.viewport').style.flexDirection = side?(p.tab_bar_position==='left'?'row':'row-reverse'):'column';
  $('#tabs').classList.toggle('side',side);
  box.style.setProperty('--tab-width',(side?p.vertical_tab_width*.35:p.horizontal_tab_width*.45)+'px');
  $('#tabs span').textContent = home?'新しいタブ':'星空ガイド';
  $('#page b').textContent = home?'今日は何を探す？':'星空を見に、少し遠くへ。';
  $('#page b').style.fontSize = prefs.zoom*.15+'px';
}
function renderReview() {
  const items=summary();
  if (builtin) {
    const set=builtin.sets.find(item=>item.id===prefs.module_set);
    items.push(set?set.title:'今の選択を維持');
    if (!prefs.modules.tabs) items[4]=items[9]='単一ページ';
  }
  items.forEach((value,i)=>{
    const item = document.createElement('button');
    item.dataset.edit = i+1;
    const label = document.createElement('small');
    label.textContent = steps[i];
    const detail = document.createElement('span');
    detail.textContent = value;
    item.append(label,detail);
    $('#review').append(item);
  });
}
function fillList(id,items) {
  const fragment = document.createDocumentFragment();
  for (const name of items) fragment.append(new Option(name,name));
  $(id).replaceChildren(fragment);
}
function sync() {
  root.classList.toggle('dark',prefs.theme==='dark');
  const selected = {module_set:"custom",...prefs,font:prefs.ui_font.source,preview:home?'home':'site',
    ai:!prefs.ai_sidebar?'off':prefs.local_assist?'local':'online'};
  for (const b of slide.querySelectorAll('[data-key]')) {
    const active = String(selected[b.dataset.key])===b.dataset.value;
    b.setAttribute('aria-pressed',active && (b.dataset.key!=='assistant_avatar'||prefs.setup_character));
  }
  for (const select of slide.querySelectorAll('select')) select.value = prefs[select.dataset.pref];
  if (builtin) builtin.track();
  if ($('#window')) previewBrowser();
  switch (step) {
    case 1:
      $('#name').value = prefs.assistant_name;
      $('#name').placeholder = guides[prefs.assistant_avatar];
      $('#name').disabled = !prefs.setup_character;
      $('#alone').textContent = prefs.setup_character?'案内役なしで進める':'案内役を使う';
      break;
    case 2: $('.themes').classList.toggle('classic',prefs.appearance_style==='classic'); break;
    case 3: {
      const source = prefs.ui_font.source, remote = source==='google';
      $('#sample').style.fontFamily = previewFont()+',sans-serif';
      $('#picker').hidden = !remote && source!=='local';
      $('#local-list').hidden = remote || !window.queryLocalFonts;
      $('#family').value = prefs.ui_font.family;
      if (!builtin && $('#families').dataset.source!==source) {
        fillList('#families', remote?googleFonts.keys():localNames);
        $('#families').dataset.source = source;
      }
      if (builtin) {
        $('#font-load').textContent = remote ? '書体名を確認' : '試し読み';
        builtin.suggest();
      }
      $('#font-info').textContent = remote && builtin ? 'Google Fonts は設定の保存時に取得します。' : remote?'選択した書体は試し読みまたは「次へ」で GitHub から取得します。':'端末にある書体名を入力してください。';
      break;
    }
    case 7: $('#density').hidden = prefs.bookmarks_bar==='never'; break;
    case 8:
      $('#method').hidden = prefs.search_engine!=='hesearch';
      $('#custom').hidden = prefs.search_engine!=='custom';
      $('#request').textContent = searchPreview($('#term').value)||'検索 URL を確認してください。';
      break;
    case 9:
      $('#assistant').hidden = !prefs.ai_sidebar;
      $('#face').innerHTML = prefs.assistant_character && (!builtin || prefs.modules.character)?portrait(prefs.assistant_avatar):'';
      $('#face').hidden = !prefs.assistant_character || !!(builtin && !prefs.modules.character);
      $('#task').textContent = prefs.local_assist?'右のタブを2つ閉じて':'このページの要点を教えて';
      $('#task-note').textContent = prefs.local_assist?'端末内で指示を解析します。':'接続先はサイドバーで選べます。';
      break;
  }
}
async function go(to,flying=false) {
  const setup = $('#setup');
  if (setup.inert) return;
  const betweenSteps = !setup.hidden && to>=1 && to<=steps.length && to!==step;
  const offset = Math.sign(to-step)*Math.min(innerWidth*.34,210);
  if (betweenSteps && !root.classList.contains('still')) {
    // Swap at the end of the exit so only one set of form controls exists.
    const pane = slide.querySelector('.pane');
    const {transform,opacity} = getComputedStyle(pane);
    setup.inert = true;
    if (builtin) setup.setAttribute('inert','');
    const exit = pane.animate([
      {transform,opacity},
      {transform:`translateX(${-offset}px)`,opacity:0}
    ],{duration:120,easing:'cubic-bezier(.45,0,.85,.55)'});
    try {
      await exit.finished;
    } catch (error) {
      // Switching to reduced motion cancels the slide but still commits the step.
      if (error.name!=='AbortError') throw error;
    } finally {
      setup.inert = false;
      if (builtin) setup.removeAttribute('inert');
    }
  }
  step = to;
  message();
  const current = !step?$('#welcome'):step>steps.length?$('#done'):$('#setup');
  for (const section of document.querySelectorAll('section')) section.hidden = section!==current;
  if (current===$('#setup')) {
    $('#dots').setAttribute('aria-valuenow',step);
    $('#dots').innerHTML = steps.map((_,i)=>`<i class="${i+1===step?'active':i<step?'past':''}"></i>`).join('');
    const guide = step>1 && prefs.setup_character && (!builtin || prefs.modules.character) ? portrait(prefs.assistant_avatar) : '';
    slide.innerHTML = `<h2 tabindex="-1"><span>${guide}${steps[step-1]}</span></h2><div class="pane"><div>${options()}</div></div>`;
    if (builtin) builtin.updateSliders();
    if (builtin && step===3) builtin.fontPicker();
    if (guide) $('h2 img').title = cleanName();
    home = step===7;
    if (step===8) $('#template').value = prefs.custom_search_url||'';
    if (step===12) {
      $('#language').value = prefs.language||'';
      $('#time_zone').value = prefs.time_zone||'';
      fillList('#zones',builtin?builtin.zones:['UTC',...Intl.supportedValuesOf('timeZone')]);
    }
    if (step===steps.length) renderReview();
    next.hidden = step===steps.length;
    $('#save').hidden = !next.hidden;
    $('#next span').textContent = editing?'確認に戻る':step===steps.length-1?'設定を確認':'次へ';
    sync();
  }
  window.scrollTo(0,0);
  if (!document.activeElement.closest('.tools')) current.querySelector('h1,h2').focus({preventScroll:true});
  if (root.classList.contains('still')) return;
  if (betweenSteps) {
    slide.querySelector('.pane').animate([
      {transform:`translateX(${offset}px)`,opacity:0},
      {transform:'translateX(0)',opacity:1}
    ],{duration:220,easing:'cubic-bezier(.16,.8,.28,1)'});
  } else {
    current.animate([{opacity:0},{opacity:1}],{duration:flying?420:150,easing:'ease-out'});
  }
}

slide.addEventListener('click',async e=>{
  const button = (e.target.nodeType === 1 ? e.target : e.target.parentElement)?.closest('button');
  if (!button) return;
  message();
  if (button.dataset.edit) {
    editing = true;
    go(Number(button.dataset.edit));
    return;
  }
  if (button.id==='alone') {
    prefs.setup_character = !prefs.setup_character;
    prefs.assistant_character = prefs.setup_character;
    if (!prefs.setup_character) advance();
    else sync();
    return;
  }
  if (button.id==='local-list') {
    try {
      for (const face of await queryLocalFonts()) {
        if (!localFaces.has(face.family) || face.style==='Regular') localFaces.set(face.family,face.postscriptName);
      }
      localNames = [...localFaces.keys()].sort();
      if (step===3 && prefs.ui_font.source==='local') {
        fillList('#families',localNames);
        $('#family').focus();
        $('#font-info').textContent = localNames.length+'書体から検索できます。';
      }
    } catch {message('一覧を取得できません。書体名を直接入力してください。')}
    return;
  }
  if (button.id==='font-load') return checkFont();
  const {key,value} = button.dataset;
  if (!key) return;
  if (key==='module_set') builtin.chooseSet(value);
  else if (key==='assistant_avatar') {
    if (!prefs.assistant_name.trim() || prefs.assistant_name===guides[prefs.assistant_avatar]) {
      prefs.assistant_name = guides[value];
    }
    if (!prefs.setup_character) prefs.assistant_character = true;
    prefs.setup_character = true;
    prefs.assistant_avatar = Number(value);
  } else if (key==='preview') home = value==='home';
  else if (key==='ai') {
    prefs.ai_sidebar = value!=='off';
    prefs.local_assist = value==='local';
  } else if (key==='font') {
    if (prefs.ui_font.source!==value) prefs.ui_font = {source:value,family:''};
  } else {
    prefs[key] = typeof defaults[key]==='boolean'?value==='true':typeof defaults[key]==='number'?Number(value):value;
    if (key==='bookmarks_bar') home = value==='home';
    if (key==='show_full_url') home = false;
  }
  sync();
});

slide.addEventListener('input',({target})=>{
  message();
  const value = target.value.trim();
  if (target.id==='name') prefs.assistant_name = target.value;
  if (target.id==='family') {
    prefs.ui_font.family = value;
    if (builtin) builtin.suggest();
    $('#sample').style.fontFamily = previewFont()+',sans-serif';
  }
  if (target.id==='template') prefs.custom_search_url = value || null;
  if (target.id==='language'||target.id==='time_zone') prefs[target.id] = value||null;
  if (target.tagName==='SELECT') prefs[target.dataset.pref] = value;
  if (target.type==='range'||target.type==='number') {
    const key = target.dataset.number||target.id;
    if (!target.validity.valid) return;
    prefs[key] = Number(value);
    if (target.type==='range') $(`[data-number="${key}"]`).value = target.value;
    else if (builtin) builtin.updateSliders();
    else $('#'+key).value = target.value;
    if ($('#window')) previewBrowser();
  }
  if (step===8 || target.tagName==='SELECT') sync();
  else if (builtin) builtin.track();
});

async function checkFont() {
  const key = fontKey();
  const picker = $('#picker');
  const remember = $('#font-info');
  if (prefs.ui_font.source==='google') {
    const exact = [...googleFonts.keys()].find(f=>f.toLowerCase()===prefs.ui_font.family.toLowerCase());
    if (exact) prefs.ui_font.family = exact;
  }
  const selected = fontKey();
  if (!picker.hidden) remember.textContent = '書体を読み込んでいます…';
  try {
    await loadChosenFont();
    if (!picker.isConnected || selected!==fontKey()) return false;
    sync();
    remember.textContent = builtin && prefs.ui_font.source==='google'
      ? 'カタログにある書体です。設定の保存時に取得します。' : '表示に反映しました。';
    return true;
  } catch (error) {
    if (picker.isConnected && (key===fontKey() || selected===fontKey())) {
      remember.textContent = '';
      message(error.name==='Error'?error.message:'書体を読み込めません。名前や接続を確認してください。');
    }
    return false;
  }
}
let loading = false;
async function advance() {
  if (loading) return;
  const invalid = slide.querySelector('input[type=number]:invalid');
  if (invalid) {
    if (builtin) {
      message(invalid.getAttribute('min')+' 〜 '+invalid.getAttribute('max')+' の整数を入力してください。');
      return invalid.focus();
    }
    return invalid.reportValidity();
  }
  if (step===3) {
    loading = true;
    const ok = await checkFont();
    loading = false;
    if (!ok) return;
  }
  if (step===1) prefs.assistant_name = cleanName();
  if (step===8) {
    if (prefs.search_engine==='custom') {
      if (!validTemplate(prefs.custom_search_url)) {
        message('HTTP または HTTPS の URL を入力し、検索パラメータの値に %s を1つ指定してください。');
        $('#template').focus();
        return;
      }
      if (!prefs.custom_search_url) prefs.search_engine = 'duckduckgo';
    } else if (!validTemplate(prefs.custom_search_url)) prefs.custom_search_url = null;
  }
  if (step===12) {
    const error = normalizeLocale();
    if (error) return message(error);
  }
  const destination = editing ? steps.length : step+1;
  editing = false;
  go(destination);
}
$('#back').onclick = ()=>{
  editing = false;
  go(step-1);
};
next.onclick = advance;
$('#save').onclick = event=>{
  if (builtin) {
    event.preventDefault();
    return builtin.save();
  }
  prefs.setup_complete = true;
  try {
    localStorage.setItem(storageKey,JSON.stringify(prefs));
    $('#saved-state').textContent = 'このモックに設定を保存しました。';
  } catch {
    $('#saved-state').textContent = '保存できませんでした。設定ファイルを書き出せます。';
  }
  $('#export').hidden = false;
  playSound('glow');
  go(steps.length+1);
};
if (!builtin) $('#export').onclick = ()=>{
  const file = new Blob([JSON.stringify(prefs,null,2)+'\n'],{type:'application/json'});
  const link = document.createElement('a');
  link.href = URL.createObjectURL(file);
  link.download = 'settings.json';
  link.click();
  setTimeout(()=>URL.revokeObjectURL(link.href),5000);
};
const skip = $('#skip');
skip.addEventListener('pointerdown',e=>{
  if (e.pointerType!=='mouse') skip.classList.add('touched');
});
for (const event of ['pointercancel','pointerup']) {
  skip.addEventListener(event,()=>skip.classList.remove('touched'));
}
if (!builtin) skip.onclick = ()=>{
  const hint = $('#settings-path').cloneNode(true);
  hint.removeAttribute('id');
  hint.className = 'hint';
  $('#done h1').textContent = 'あとで設定できます';
  $('#done h1').after(hint);
  $('#saved-state').textContent = '';
  $('#export').hidden = true;
  go(steps.length+1);
};
if (!builtin) $('#restart').onclick = ()=>{
  $('#done .hint')?.remove();
  $('#done h1').textContent = '準備ができました';
  Object.assign(prefs,loadProfile());
  root.classList.toggle('dark',prefs.theme==='dark');
  go(0);
};
root.classList.toggle('dark',prefs.theme==='dark');
