// The persisted and exported values follow src/browser/settings.rs.
const storageKey = 'hayate.setup.preview.v1';
const defaults = {
  theme:'light', ui_font:{source:'',family:''}, appearance_style:'modern', show_full_url:false,
  tab_bar_position:'top', horizontal_tab_width:180, vertical_tab_width:240, assistant_width:380,
  zoom:100, language:null, time_zone:null, platform:'system', social_embeds:false, https_only:false,
  video_acceleration:true, tab_limit:64, prewarm_tabs:true, discard_after_minutes:0,
  ai_sidebar:false, local_assist:false, assistant_ctrl_enter:false, setup_character:true,
  assistant_character:true, assistant_name:'ソラ', assistant_avatar:0, bookmarks_bar:'home',
  bookmark_bar_compact:false, bookmark_label_width:24, search_engine:'duckduckgo',
  hesearch_post:false, setup_complete:false, custom_search_url:null
};
const providers = {
  duckduckgo:['DuckDuckGo','https://duckduckgo.com/html/?q='],
  google:['Google','https://www.google.com/search?q='],
  bing:['Bing','https://www.bing.com/search?q='],
  yahoojapan:['Yahoo! JAPAN','https://search.yahoo.co.jp/search?p='],
  brave:['Brave Search','https://search.brave.com/search?q='],
  ecosia:['Ecosia','https://www.ecosia.org/search?q='],
  wikipedia:['Wikipedia','https://ja.wikipedia.org/w/index.php?search='],
  hesearch:['HeSearch','https://makingsquare.com/?q='],
  custom:['カスタム','']
};
const platformNames = {system:'自動（この端末）',windows:'Windows',mac:'macOS',linux:'Linux',
  android:'Android スマートフォン','android-tablet':'Android タブレット',iphone:'iPhone',ipad:'iPad'};
const fonts = {'':'Noto Sans JP',biz:'BIZ UDPGothic',line:'LINE Seed JP',system:'システム標準',
  local:'端末のフォント',google:'Google Fonts'};
const guides = ['ソラ','コハク','ミオ'];
const species = ['シマエナガ','キツネ','アザラシ'];
const tabLabels = {top:'上',left:'左',right:'右'};
const bookmarkLabels = {home:'新規タブのみ',always:'常に表示',never:'表示しない'};
const widths = {horizontal_tab_width:[120,420],vertical_tab_width:[160,480],assistant_width:[290,520]};
const steps = ['案内役を選ぶ','ブラウザの外観','文字のスタイル','ページの表示倍率','タブの位置',
  'アドレスバー','ブックマークバー','検索エンジン','Hayate AI','タブと動画再生','プライバシー',
  '言語と端末情報','設定の確認'];

function loadProfile() {
  const result = structuredClone(defaults);
  try {
    const stored = JSON.parse(localStorage.getItem(storageKey));
    if (!stored?.setup_complete) return result;
    for (const [key,value] of Object.entries(result)) {
      if (key==='ui_font') {
        const font = stored.ui_font;
        if (font && Object.hasOwn(fonts,font.source) && typeof font.family==='string') {
          result.ui_font = {source:font.source,family:font.family};
        }
      } else if (value===null ? typeof stored[key]==='string' : typeof stored[key]===typeof value) {
        result[key] = stored[key];
      }
    }
    if (!Object.hasOwn(providers,result.search_engine)) result.search_engine = 'duckduckgo';
    if (![0,1,2].includes(result.assistant_avatar)) result.assistant_avatar = 0;
  } catch { /* Storage may be disabled for local files. */ }
  return result;
}
// The bundled wizard is seeded from the active profile by SettingsView.
const builtin = globalThis.hayateSetup;
if (builtin) steps.splice(12,0,'モジュールを選ぶ');
const prefs = builtin ? builtin.settings : loadProfile();

function validTemplate(text) {
  if (!text) return true;
  if (new TextEncoder().encode(text).length>4096 || /[\s\\\u0000-\u001f\u007f]/.test(text)
      || text.split('%s').length!==2) return false;
  try {
    const url = new URL(text);
    return ['http:','https:'].includes(url.protocol) && !url.username && !url.password &&
      url.search.slice(1).split('&').some(pair=>/^[^=]*=.*%s/.test(pair));
  } catch {return false}
}
function searchPreview(term) {
  const custom = prefs.search_engine==='custom';
  if (custom && !validTemplate(prefs.custom_search_url)) return '';
  const encoded = new URLSearchParams({q:term}).toString().slice(2);
  if (custom && prefs.custom_search_url) return 'GET · '+prefs.custom_search_url.replace('%s',encoded);
  if (prefs.search_engine==='hesearch' && prefs.hesearch_post) {
    return 'POST · https://makingsquare.com/  本文 q='+encoded;
  }
  return 'GET · '+providers[custom?'duckduckgo':prefs.search_engine][1]+encoded;
}
function cleanName() {
  const name = prefs.assistant_name.trim().replace(/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g,'');
  return [...name].slice(0,16).join('') || guides[prefs.assistant_avatar];
}
function normalizeLocale() {
  if (prefs.language) {
    try { prefs.language = new Intl.Locale(prefs.language).toString(); }
    catch { return '言語は ja-JP や en-US の形式で入力してください。'; }
  }
  if (prefs.time_zone) {
    try {
      if (/^[+-]/.test(prefs.time_zone)) throw new Error();
      prefs.time_zone = new Intl.DateTimeFormat('en',{timeZone:prefs.time_zone}).resolvedOptions().timeZone;
    } catch {return 'タイムゾーンは Asia/Tokyo などの地域名で入力してください。'}
  }
  return '';
}

// Fetch a font only after the user chooses it, verifying the same Git blob ID as Hayate.
const [fontRevision,...fontRows] = fontList.split('\n');
const googleFonts = builtin ? new Map(builtin.googleFonts.map(name=>[name,null])) : new Map(fontRows.map(row=>{
  const [name,path,id] = row.split('\t');
  return [name,{path,id}];
}));
const loadedFonts = new Map();
let localNames = builtin ? builtin.localFonts : [];
const localFaces = new Map();
function fontKey() {return prefs.ui_font.source+':'+prefs.ui_font.family}
function previewFont() {
  if (builtin) return builtin.fontFamily(prefs.ui_font);
  return loadedFonts.get(fontKey()) || ({'':'NotoJP',biz:'BIZ',line:'LINE'})[prefs.ui_font.source] || 'system-ui';
}
async function loadChosenFont() {
  const {source,family} = prefs.ui_font;
  const key = fontKey();
  if (!['local','google'].includes(source) || loadedFonts.has(key)) return;
  if (!family) throw new Error('書体名を入力するか、候補から選んでください。');
  if (builtin) {
    const available = source==='google' ? googleFonts.has(family) : localNames.includes(family);
    if (!available) throw new Error('書体名を確認してください。');
    return; // Hayate verifies and installs catalog fonts as part of the save transaction.
  }
  let src;
  if (source==='google') {
    const record = googleFonts.get(family);
    if (!record) throw new Error('Google Fonts の候補から選んでください。');
    const response = await fetch(`https://raw.githubusercontent.com/google/fonts/${fontRevision}/${record.path}`,
      {credentials:'omit',referrerPolicy:'no-referrer',signal:AbortSignal.timeout(18000)});
    if (!response.ok) throw new Error('フォントを取得できません。接続を確認してください。');
    src = await response.arrayBuffer();
    if (src.byteLength>16*1024*1024) throw new Error('フォントが大きすぎます。');
    const blob = new Blob([`blob ${src.byteLength}\0`,src]);
    const digest = await crypto.subtle.digest('SHA-1',await blob.arrayBuffer());
    const hash = [...new Uint8Array(digest)].map(n=>n.toString(16).padStart(2,'0')).join('');
    if (hash!==record.id) throw new Error('カタログと異なるフォントは使用できません。');
  } else {
    const candidates = [localFaces.get(family),family,family+' Regular',family+'-Regular'].filter(Boolean);
    src = candidates.map(name=>'local("'+CSS.escape(name)+'")').join(',');
  }
  const font = new FontFace('Selected'+loadedFonts.size,src);
  await font.load();
  document.fonts.add(font);
  loadedFonts.set(key,font.family);
}

function summary() {
  const p = prefs;
  return [
    p.setup_character ? cleanName()+' · '+species[p.assistant_avatar] : '案内役なし',
    (p.theme==='dark'?'ダーク':'ライト')+' · '+(p.appearance_style==='modern'?'標準':'従来'),
    p.ui_font.family || fonts[p.ui_font.source],p.zoom+'%',
    tabLabels[p.tab_bar_position]+' · 横 '+p.horizontal_tab_width+' / 縦 '+p.vertical_tab_width+' px',
    p.show_full_url?'URL 全体':'ホスト名のみ',
    bookmarkLabels[p.bookmarks_bar]+(p.bookmarks_bar==='never'?'':' · '+(p.bookmark_bar_compact?'コンパクト':'標準')+' · '+p.bookmark_label_width+'文字'),
    providers[p.search_engine][0]+(p.search_engine==='hesearch' && p.hesearch_post?' · POST':' · GET'),
    p.ai_sidebar ? (p.local_assist?'端末内':'AI')+' · '+(p.assistant_ctrl_enter?'Ctrl + Enter':'Enter')+' · '+p.assistant_width+' px' : '使わない',
    p.tab_limit+' タブ · '+(p.discard_after_minutes?p.discard_after_minutes+'分で休止':'休止なし'),
    (p.https_only?'HTTPS のみ':'HTTP も許可')+' · SNS '+(p.social_embeds?'許可':'オフ'),
    (p.language||'自動')+' · '+(p.time_zone||'自動')+' · '+platformNames[p.platform]
  ];
}
