const $=id=>document.getElementById(id)
const paths={
download:'M12 3v12m-5-5 5 5 5-5M4 16v5h16v-5',down:'M12 3v18m-7-7 7 7 7-7',play:'M6 3v18l14-9Z',
side:'M3 4h18v16H3zM9 4v16',split:'M2 4h20v16H2zM12 4v16',mount:'M1 20 9 5l5 9 3-5 6 11zM7 10l2 2 2-2',
work:'M2 7h20v14H2zM8 7V3h8v4M2 12q10 4 20 0M12 13v3',book:'M12 6Q8 3 2 4v15q6-1 10 2 4-3 10-2V4q-6-1-10 2v15',
spark:'M10 3Q11 12 19 13Q11 14 10 22Q9 14 1 13Q9 12 10 3ZM19 2v6m-3-3h6',
back:'M20 12H4m7-7-7 7 7 7',next:'M4 12h16m-7-7 7 7-7 7',refresh:'M20 10a8 8 0 1 0 0 5M20 4v6h-6',
menu:'M3 6h18M3 12h18M3 18h18',lock:'M5 10h14v11H5zM8 10V7a4 4 0 0 1 8 0v3',
globe:'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M2 12h20M12 2q-9 10 0 20 9-10 0-20'
}
function icon(name){return '<svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d="'+paths[name]+'"/></svg>'}
document.querySelectorAll('i[data-i]').forEach(i=>i.outerHTML=icon(i.dataset.i))
const path=(d,color)=>'<path d="'+d+'" fill="'+color+'"/>'
const repeat=(n,draw)=>Array.from({length:n},(_,i)=>draw(i)).join('')
let seed=23
function random(){seed=seed*16807%2147483647;return seed/2147483647}
function trees(x,y,n,step,size,color,slope){
return repeat(n,i=>{
const h=size*(.25+random()),a=x+i*step,b=y+i*slope
return path('M'+a+' '+(b-h)+'l'+(-h*.2)+' '+h+'h'+(h*.4)+'Z',color)
})}
function cloud(x,y,s){
return '<g transform="translate('+x+' '+y+') scale('+s+')" fill="white" opacity=".72"><path d="M0 75Q20 50 60 55Q68 12 115 28C146 -29 223 3 221 47Q267 32 284 65L373 77Z"/><path d="M80 92l197-4 41 5z"/></g>'
}
const landscape=`<defs><linearGradient id="air" x2="0" y2="1"><stop stop-color="#4cacf0"/><stop offset="1" stop-color="#e6fafb"/></linearGradient></defs>
<rect width="500" height="255" fill="url(#air)"/>`+cloud(-60,50,.56)+cloud(344,28,.54)+
path('M0 123 80 82 103 99 150 73 280 139 400 68 500 125V200H0Z','#739ec0')+
path('M40 154 180 85 197 90 254 36 269 55 280 49 317 87 336 79 453 154Z','#396996')+
path('M254 36 269 55 280 49 317 87 336 79 370 103 339 93 343 104 308 91 306 104 271 72 277 93 254 61 242 90 229 78 193 123 199 100 168 116Z','#f4fcff')+
path('M254 36 233 90 229 78 187 129 201 92ZM280 49 302 83 284 75 277 85 269 55Z','#afccdf')+
path('M0 98 66 112 93 108 222 163 326 134 392 104 422 110 500 68V203H0Z','#277483')+
path('M0 112Q118 164 218 169L500 110V202H0Z','#19565a')+
path('M0 168H500V255H0Z','#5ccecd')+
path('M67 168H453L327 192 296 185 249 219 170 187Z','#48b5bd')+
repeat(60,()=>path('M'+random()*500+' '+(170+random()*85)+'h'+random()*65+'l-15 1Z','#c0faff'))+
trees(0,167,67,2,30,'#12494b',.3)+trees(347,188,80,2,40,'#12494b',-.35)+
path('M0 155 147 190 0 198ZM500 145 338 192 500 195Z','#12494b')+
trees(0,225,26,4,88,'#103e42',1.2)+trees(388,248,31,4,85,'#103e42',-1.4)+path('M0 213 165 255H0ZM500 222 344 255H500Z','#103e42')
const mapArt=`<svg viewBox="0 0 400 410" preserveAspectRatio="xMidYMid slice" role="img" aria-label="湖の周りを歩くルートのイメージ">
<rect width="400" height="410" fill="#d7ebd4"/>
<path fill="#b9deb9" d="M0 0h180Q100 122 10 142T0 200ZM410 120Q307 230 328 270T205 410H410Z"/>
${repeat(20,i=>'<path d="M-10 '+(i*24)+'q55 -64 98 -55t70 -30 130 12 122 -41" fill="none" stroke="#8fc496" opacity=".5"/>')}
<path d="M-10 340C70 340 60 228 114 228S146 105 221 105 312 55 413 64M-10 200Q54 240 123 228T290 322L410 356" fill="none" stroke="#fff" stroke-width="8"/>
<path d="M145 179C153 139 234 96 263 136S312 179 275 201 271 274 221 263 205 212 168 216 122 205 145 179" fill="#82c8f4"/>
<path d="M99 310Q135 289 117 251T119 182 153 123 220 106 296 138 308 198 275 251 219 290 153 250 99 310" fill="none" stroke="#2263ef" stroke-width="5" stroke-linejoin="round"/>
<g text-anchor="middle" fill="#254e58" font-size="14" font-weight="bold" stroke="#fff" stroke-width="4" paint-order="stroke"><text x="216" y="189">青葉湖</text><text x="98" y="345">ビジターセンター</text><text x="297" y="101">展望台</text></g>
<circle cx="99" cy="310" r="9" fill="#2564ed" stroke="white" stroke-width="4"/>
<path fill="#285cf0" d="M296 145Q264 110 296 108Q328 110 296 145"/><circle cx="296" cy="122" r="5" fill="white"/>
</svg><span class="maplabel">TRAIL MAP</span>`
const spaces=[
['trail.example / aoba','Trail Notes','TRAVEL   /   HIKING','夏の青葉湖を歩く。','朝の湖畔から森を抜け、山並みを望む展望台へ。約2時間で一周できる散策コースを歩きます。','青葉湖の散策は一周約2時間。朝に湖畔を出発し、森の先の展望台へ向かいます。','青葉湖の歩き方','トレイルマップ','週末の持ち物'],
['studio.example / design','Studio Journal','DESIGN   /   FIELD NOTES','風景から、色を集める。','次の展示のテーマは自然の色。湖の青と森の緑を基調に、金曜までにポスターを2案用意します。','金曜までに展示ポスターを2案制作。湖の青と森の緑を使います。','展示の企画書','今週のタスク','デザイン資料'],
['books.example / lake','夜の文庫','ESSAY   /   01','湖のほとりで。','日が沈むと、湖畔の灯りがひとつずつ消えていった。静かな水面に、ひときわ明るい星が浮かんだ。','日没後の湖畔を描いた随筆。灯りが消え、水面の星が際立ちます。','湖のほとりで','読書メモ','次に読む本']
]
const buttons=document.querySelectorAll('.side button')
const switches = [...document.querySelectorAll('.settings input')]
let current = 0
let mode = 'single'

function render() {
  const count = switches.filter(input => input.checked).length
  $('count').textContent = count + ' / ' + switches.length + ' オン'
  $('minimal').disabled = count === 0
  $('all').disabled = count === switches.length
  document.querySelector('.side').hidden = !$('workspaces').checked
  $('favorites').hidden = !$('bookmarks').checked
  $('assist').hidden = !$('assistant').checked
  $('split').hidden = !$('splitView').checked
  if (mode !== 'single' && $(mode).hidden) mode = 'single'
  const data=spaces[current]
  buttons.forEach((b,i)=>b.setAttribute('aria-pressed',i===current))
  ;['address','magName','topic','title','desc','summary'].forEach((key,i)=>$(key).textContent=data[i])
  $('art').innerHTML=landscape
  $('art').style.filter=['','sepia(.65)','brightness(.55) hue-rotate(44deg)'][current]
  $('pages').innerHTML=!$('workspaces').checked ? '' : data.slice(6).map((name,i)=>'<div class="page">'+icon(['mount','globe','book'][i])+name+'</div>').join('')
  $('map').innerHTML=mode !== 'split' ? '' : current===0?mapArt:'<div class="copy"><b>'+data[7]+'</b><h3>'+['','金曜日まで','第一章'][current]+'</h3><p>'+['','01　写真を選ぶ<br>02　配色を決める<br>03　ポスターを2案作る','「静かな水面に、ひときわ明るい星が浮かんだ。」<br><br>灯りが消えたあとに見えるもの。'][current]+'</p></div>'
  $('map').hidden=mode!=='split'
  $('answer').hidden=mode!=='assist'
  for(const m of ['split','assist'])$(m).setAttribute('aria-pressed',mode===m)
}
buttons.forEach((b,i)=>b.onclick=()=>{current=i;render()})
for(const m of ['split','assist'])$(m).onclick=()=>{mode=mode===m?'single':m;render()}

const skipped = {
  workspaces: 'ワークスペースの一覧更新を停止',
  bookmarks: 'ブックマークバーの読み込みと描画を停止',
  assistant: 'アシストの初期化と待機処理を停止',
  splitView: '分割表示用の画面を解放'
}
for (const input of switches) {
  input.onchange = () => {
    if (input.id === 'splitView' && input.checked) mode = 'split'
    if (input.id === 'assistant' && input.checked) mode = 'assist'
    render()
    $('feedback').textContent = input.checked
      ? input.parentElement.textContent.trim() + ' をオンにしました。'
      : skipped[input.id] + 'します。'
  }
}
function preset(on) {
  switches.forEach(input => { input.checked = on })
  mode = on ? 'split' : 'single'
  render()
  $('feedback').textContent = on
    ? '4つの機能を有効にしました。画面上部の Assist で要約を開けます。'
    : '閲覧だけのシンプルな画面に。4つの機能の読み込みを省きます。'
}
$('minimal').onclick = () => preset(false)
$('all').onclick = () => preset(true)
document.querySelectorAll('[data-view]').forEach(link => {
  link.addEventListener('click', () => {
    const work = link.dataset.view === 'work'
    $(work ? 'workspaces' : 'assistant').checked = true
    current = work ? 1 : 0
    mode = work ? 'single' : 'assist'
    render()
    $('feedback').textContent = work
      ? '「旅の計画」「仕事」「読書」を選んで、作業を切り替えられます。'
      : '記事と要約のサンプルです。Assist を押すと要約を閉じられます。'
  })
})
render()
$('feedback').textContent = 'スイッチで、使いたい機能を選んでください。'

const menu = $('menu')
function toggleMenu(open) {
  menu.setAttribute('aria-expanded', String(open))
  menu.textContent = open ? '閉じる ×' : 'メニュー ☰'
}
menu.onclick = () => toggleMenu(menu.getAttribute('aria-expanded') !== 'true')
$('links').onclick = () => toggleMenu(false)
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    toggleMenu(false)
    menu.focus()
  }
})

const movie = document.querySelector('#movie video')
const chapters = document.querySelector('.film-chapters')
chapters.hidden = false
chapters.addEventListener('click', event => {
  const button = event.target.closest('[data-time]')
  if (!button) return
  movie.currentTime = Number(button.dataset.time)
  movie.play().catch(() => movie.focus())
  movie.scrollIntoView({block:'center'})
})
