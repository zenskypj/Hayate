const english = document.documentElement.lang === 'en'
const t = (ja, en) => english ? en : ja
const $=id=>document.getElementById(id)
const paths={
tab:'M2 5h20v15H2zM3 9h9V5',top:'M3 4h18v16H3zM3 9h18',right:'M3 4h18v16H3zM15 4v16',
bookmark:'M6 3h12v18l-6-4-6 4Z',plus:'M5 12h14M12 5v14',minus:'M6 12h12',
more:'M12 5h.1M12 12h.1M12 19h.1',maximize:'M6 13V6h7M18 11v7h-7',close:'M6 6l12 12M18 6 6 18',
home:'M2 11 12 3l10 8M5 9v12h5v-7h4v7h5V9',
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
// Keep the star field stable across tab changes.
const stars = repeat(610, () => {
  const x = random() * 1440
  const y = random() * 780
  const r = .35 + random() ** 5 * 1.25
  const alpha = (.2 + random() * .78) * (Math.abs(x - 720) < 330 ? .67 : 1)
  return `<circle cx="${x}" cy="${y}" r="${r}" opacity="${alpha}"/>`
})
document.querySelector('.stars').innerHTML = stars
const landscape=`<defs>
  <linearGradient id="air" x2="0" y2="1">
    <stop stop-color="#080e22"/><stop offset=".34" stop-color="#354a88"/>
    <stop offset=".61" stop-color="#b1a8e8"/><stop offset=".74" stop-color="#ffd7c7"/>
  </linearGradient>
  <radialGradient id="halo"><stop stop-color="#dde8ff" stop-opacity=".85"/><stop offset="1" stop-color="#91bcff" stop-opacity="0"/></radialGradient>
</defs>
<rect width="500" height="255" fill="url(#air)"/>
<g fill="white" transform="scale(.35 .2)">${stars}</g>
<circle cx="358" cy="65" r="46" fill="url(#halo)"/>

`+
path('M0 123 80 82 103 99 150 73 280 139 400 68 500 125V200H0Z','#424d89')+
path('M40 154 180 85 197 90 254 36 269 55 280 49 317 87 336 79 453 154Z','#293863')+
path('M254 36 269 55 280 49 317 87 336 79 370 103 339 93 343 104 308 91 306 104 271 72 277 93 254 61 242 90 229 78 193 123 199 100 168 116Z','#b7ccff')+
path('M254 36 233 90 229 78 187 129 201 92ZM280 49 302 83 284 75 277 85 269 55Z','#708adb')+
path('M0 98 66 112 93 108 222 163 326 134 392 104 422 110 500 68V203H0Z','#17274b')+
path('M0 112Q118 164 218 169L500 110V202H0Z','#141f3f')+
path('M0 168H500V255H0Z','#5267a7')+
path('M67 168H453L327 192 296 185 249 219 170 187Z','#354c8c')+
repeat(60,()=>path('M'+random()*500+' '+(170+random()*85)+'h'+random()*65+'l-15 1Z','#849be0'))+
trees(0,167,67,2,30,'#0d1830',.3)+trees(347,188,80,2,40,'#0d1830',-.35)+
path('M0 155 147 190 0 198ZM500 145 338 192 500 195Z','#0d1830')+
trees(0,225,26,4,88,'#060d20',1.2)+trees(388,248,31,4,85,'#060d20',-1.4)+path('M0 213 165 255H0ZM500 222 344 255H500Z','#060d20')
const mapArt=`<svg viewBox="38 68 324 300" preserveAspectRatio="xMidYMid meet" role="img" aria-label="${t('湖の周りを歩くルートのイメージ', 'Walking route around the lake')}">
<rect width="400" height="410" fill="#d7ebd4"/>
<path fill="#b9deb9" d="M0 0h180Q100 122 10 142T0 200ZM410 120Q307 230 328 270T205 410H410Z"/>
${repeat(20,i=>'<path d="M-10 '+(i*24)+'q55 -64 98 -55t70 -30 130 12 122 -41" fill="none" stroke="#8fc496" opacity=".5"/>')}
<path d="M-10 340C70 340 60 228 114 228S146 105 221 105 312 55 413 64M-10 200Q54 240 123 228T290 322L410 356" fill="none" stroke="#fff" stroke-width="8"/>
<path d="M145 179C153 139 234 96 263 136S312 179 275 201 271 274 221 263 205 212 168 216 122 205 145 179" fill="#82c8f4"/>
<path d="M99 310Q135 289 117 251T119 182 153 123 220 106 296 138 308 198 275 251 219 290 153 250 99 310" fill="none" stroke="#2263ef" stroke-width="5" stroke-linejoin="round"/>
<g text-anchor="middle" fill="#254e58" font-size="14" font-weight="bold" stroke="#fff" stroke-width="4" paint-order="stroke"><text x="216" y="189">${t('青葉湖', 'Lake Aoba')}</text><text x="98" y="345">${t('ビジターセンター', 'Visitor center')}</text><text x="297" y="101">${t('展望台', 'Lookout')}</text></g>
<circle cx="99" cy="310" r="9" fill="#2564ed" stroke="white" stroke-width="4"/>
<path fill="#285cf0" d="M296 145Q264 110 296 108Q328 110 296 145"/><circle cx="296" cy="122" r="5" fill="white"/>
</svg><span class="maplabel">TRAIL MAP</span>`
// All navigation stays inside this sample library.
const groups = [t('旅の計画', 'Travel'), t('仕事', 'Work'), t('読書', 'Reading')]
const library = [
  {group:0, name:t('青葉湖の歩き方', 'Lake Aoba guide'), url:'trail.example/aoba', site:'Trail Notes', tag:'TRAVEL   /   HIKING',
   title:t('星降る青葉湖を歩く。', 'Lake Aoba under the stars'), text:t('夕暮れの湖畔から森を抜け、山並みを望む展望台へ。約2時間で一周できる散策コースを歩きます。', 'At dusk, follow the trail from the lakeshore through the woods to a lookout over the mountains. The loop takes about two hours.'), next:1},
  {group:0, name:t('トレイルマップ', 'Trail map'), url:'trail.example/map', site:'Trail Notes', tag:'ROUTE   /   6.4 KM',
   title:t('青葉湖一周ルート', 'Around Lake Aoba'), text:t('ビジターセンターから湖を時計回りに歩きます。展望台までは約50分です。', 'Walk clockwise around the lake from the visitor center. The lookout is about 50 minutes away.'), next:2},
  {group:0, name:t('週末の持ち物', 'Packing list'), url:'trail.example/packing', site:'Trail Notes', tag:'TRAVEL   /   EQUIPMENT',
   title:t('夜の散策の準備。', 'An evening walk'), text:t('日が沈むと湖畔の風が冷たくなります。防寒着とヘッドライトを忘れずに。', 'The breeze off the lake turns chilly after sunset. Pack a warm jacket and a headlamp.'), next:0},
  {group:1, name:t('展示の企画書', 'Exhibition plans'), url:'studio.example/design', site:'Studio Journal', tag:'DESIGN   /   FIELD NOTES',
   title:t('風景から、色を集める。', 'Colors from the landscape'), text:t('次の展示のテーマは自然の色。湖の青と森の緑を基調に、金曜までにポスターを2案用意します。', 'Our next exhibition explores colors in nature. Prepare two poster designs by Friday using blues from the lake and greens from the forest.'), next:4},
  {group:1, name:t('今週のタスク', 'Weekly tasks'), url:'studio.example/tasks', site:'Studio Journal', tag:'PROJECT   /   WEEK 02',
   title:t('金曜日までに。', 'Due Friday'), text:t('水曜までに展示用の写真を選びます。木曜は配色を決めて、金曜の朝に試し刷りをします。', 'Choose photos for the show by Wednesday. Pick a palette on Thursday and print a proof on Friday morning.'), next:3},
  {group:2, name:t('湖のほとりで', 'By the lake'), url:'books.example/lake', site:t('夜の文庫', 'Night Library'), tag:'ESSAY   /   01',
   title:t('湖のほとりで。', 'By the lake'), text:t('日が沈むと、湖畔の灯りがひとつずつ消えていった。静かな水面に、ひときわ明るい星が浮かんだ。', 'As the sun set, the lights along the shore went out one by one. A single bright star floated on the still water.'), next:6},
  {group:2, name:t('読書メモ', 'Reading notes'), url:'books.example/notes', site:t('夜の文庫', 'Night Library'), tag:'NOTES   /   01',
   title:t('灯りが消えたあと。', 'After the lights go out'), text:t('第一章では、音のない夜の風景が描かれる。水面の星は第二章にも登場する。', 'The first chapter describes a silent night. The star on the water returns in chapter two.'), next:5}
]
const switches = [...document.querySelectorAll('.settings input')]
const edges = [...document.querySelectorAll('.placement button')]
const frame = document.querySelector('#preview .window')
const newTab = (id, group) => ({group, history:[id], index:0})
const pageId = tab => tab.history[tab.index]
const page = tab => library[pageId(tab)]
const say = message => { $('feedback').textContent = message }
let tabs, active, saved, splitTab, assistOpen, summaryFor, popup
const grouped = () => $('tabs').checked && $('workspaces').checked
const visibleTabs = () => tabs.filter(tab => !grouped() || tab.group === active.group)
function nextTab() {
  const list = visibleTabs()
  return list.length > 1 ? list[(list.indexOf(active)+1) % list.length] : null
}

function illustration(id) {
  if (id === 1) return '<div class="route">'+mapArt+'</div>'
  if (id === 2 || id === 4) {
    const tasks = id === 2 ? [t('防寒着', 'Warm jacket'),t('ヘッドライト', 'Headlamp'),t('飲み物', 'Water')] : [t('写真を選ぶ', 'Choose photos'),t('配色を決める', 'Pick colors'),t('試し刷り', 'Print a proof')]
    return '<div class="checklist">'+tasks.map((task,i) =>
      '<label><input type="checkbox" data-task="'+id+'-'+i+'"><span>'+task+'</span></label>'
    ).join('')+'</div>'
  }
  if (id === 3) {
    const colors = ['163F47','33877A','ABCDB4','F6D095','EA8565']
    return '<div class="palette" aria-label="'+t('配色の見本', 'Color palette')+'">'+colors.map(color =>
      '<span style="background:#'+color+'">#'+color+'</span>').join('')+'</div>'
  }
  if (id >= 5) return '<div class="book-cover"><small>'+t('水辺の随筆集', 'Lakeside essays')+'</small><b>'+t('静かな夜のこと', 'A quiet night')+'</b></div>'
  return '<div class="scenery"><svg viewBox="0 0 500 255" preserveAspectRatio="none" aria-hidden="true">'+landscape+'</svg></div>'
}

const completed = new Set()
$('preview').addEventListener('change', event => {
  const key = event.target.dataset.task
  if (!key) return
  if (event.target.checked) completed.add(key)
  else completed.delete(key)
  for (const input of document.querySelectorAll('[data-task="'+key+'"]')) input.checked = completed.has(key)
})

function showPage(pane, tab) {
  const id = pageId(tab)
  if (pane.dataset.page === String(id)) return
  const data = page(tab)
  pane.dataset.page = id
  pane.dataset.group = data.group
  pane.innerHTML = '<div class="mag"><b>'+data.site+'</b><span>'+data.tag+'</span></div>'+
    illustration(id)+
    '<div class="copy"><h3>'+data.title+'</h3><p>'+data.text+'</p>'+
    '<button data-next="'+data.next+'">'+library[data.next].name+icon('next')+'</button></div>'
  for (const input of pane.querySelectorAll('[data-task]')) input.checked = completed.has(input.dataset.task)
  pane.scrollTop = 0
}

function render() {
  const hasTabs = $('tabs').checked
  for (const input of [$('workspaces'), $('splitView')]) input.disabled = !hasTabs
  for (const button of edges) {
    button.disabled = !hasTabs
    button.setAttribute('aria-pressed', frame.dataset.edge === button.dataset.edge)
  }
  const count = switches.filter(input => input.checked && !input.disabled).length
  $('count').textContent = count+' / '+switches.length+t(' 有効', ' on')
  $('all').disabled = count === switches.length
  $('minimal').disabled = !switches.some(input => input.checked)
  $('tabstrip').hidden = !hasTabs
  frame.classList.toggle('single-page', !hasTabs)
  frame.classList.toggle('bare', !count)
  $('cycle').hidden = !grouped()
  $('groupName').textContent = groups[active.group]
  $('cycle').title = t('ワークスペースを切り替え（現在は「'+groups[active.group]+'」）', 'Switch workspaces (current: '+groups[active.group]+')')
  $('split').hidden = !hasTabs || !$('splitView').checked
  $('split').disabled = !nextTab()
  if ($('split').hidden || $('split').disabled || !visibleTabs().includes(splitTab)) splitTab = null
  $('split').title = splitTab ? t('分割表示を解除', 'Exit split view') : nextTab() ? t('並べるタブを選ぶ', 'Choose a tab for split view') : t('もう1つタブを追加してください', 'Open another tab first')
  $('split').setAttribute('aria-label', $('split').title)
  $('split').setAttribute('aria-pressed', !!splitTab)
  $('assist').hidden = !$('assistant').checked
  if ($('assist').hidden) assistOpen = false
  $('assist').setAttribute('aria-pressed', assistOpen)
  const visible = visibleTabs()
  $('pages').innerHTML = visible.map(tab => {
    const index = tabs.indexOf(tab)
    return '<div class="browser-tab"><button data-tab="'+index+'" aria-label="'+page(tab).name+'" title="'+page(tab).name+'" aria-pressed="'+(active === tab)+'">'+
      icon(['mount','work','book'][page(tab).group])+'<span>'+page(tab).name+'</span></button>'+
      (visible.length > 1 ? '<button data-close="'+index+'" aria-label="'+t(page(tab).name+'を閉じる', 'Close '+page(tab).name)+'">'+icon('close')+'</button>' : '')+'</div>'
  }).join('')
  const selected = $('pages').querySelector('[aria-pressed="true"]')
  if (hasTabs) {
    $('pages').scrollLeft = selected.offsetLeft - $('pages').clientWidth / 2
    $('pages').scrollTop = selected.offsetTop - $('pages').clientHeight / 2
  }
  $('address').textContent = page(active).url
  $('back').disabled = !active.index
  $('forward').disabled = active.index === active.history.length - 1
  const marked = saved.has(pageId(active))
  $('savePage').setAttribute('aria-pressed', marked)
  $('savePage').title = marked ? t('ブックマークから削除', 'Remove bookmark') : t('ブックマークに追加', 'Add bookmark')
  $('savePage').setAttribute('aria-label', $('savePage').title)
  $('favorites').hidden = !$('bookmarks').checked
  $('favorites').innerHTML = [...saved].map(id =>
    '<button data-visit="'+id+'">'+icon('bookmark')+library[id].name+'</button>').join('') || t('アドレスバーのしおりから追加できます', 'Use the bookmark icon in the address bar to add a page')
  showPage($('primary'), active)
  $('divider').hidden = $('secondary').hidden = !splitTab
  if (splitTab) showPage($('secondary'), splitTab)
  $('answer').hidden = !assistOpen
  if (assistOpen) {
    const done = summaryFor === pageId(active)
    $('response').innerHTML = done ? '<b>'+t('要点（原文から抜粋）', 'Key excerpts')+'</b><p>'+page(active).text.split(t('。', '. ')).filter(Boolean).map(line=>t('・'+line+'。', '• '+line.replace(/\.$/, '')+'.')).join('</p><p>')+'</p>'
      : '<b>'+page(active).name+'</b><p>'+t('このページから大切な文を抜き出します。', 'Extract key sentences from this page.')+'</p>'
    $('summarize').textContent = done ? t('要約をクリア', 'Clear summary') : t('このページを要約', 'Summarize this page')
  }
}

function closePopup() {
  if (popup) $(popup).setAttribute('aria-expanded', false)
  $('chooser').hidden = true
  popup = null
}
function choose(source) {
  const previous = popup
  closePopup()
  if (previous === source) return
  popup = source
  $(source).setAttribute('aria-expanded', true)
  $('chooser').hidden = false
  if (source === 'cycle' || source === 'split') {
    const chooser = $('chooser')
    const heading = document.createElement('b')
    heading.textContent = source === 'cycle' ? t('ワークスペース', 'Workspaces') : t('右側に並べるタブ', 'Show on the right')
    chooser.replaceChildren(heading)
    function option(value, label, title) {
      const button = document.createElement('button')
      button.dataset.choice = value
      button.textContent = label
      button.title = title
      chooser.append(button)
    }
    if (source === 'cycle') {
      groups.forEach((name, i) => {
        const count = tabs.filter(tab => tab.group === i).length
        option(i, (i === active.group ? '✓ ' : '') + name + t('（', ' (') + count + t('）', ')'), name)
      })
    } else {
      for (const tab of visibleTabs()) {
        if (tab !== active) option(tabs.indexOf(tab), page(tab).name, page(tab).url)
      }
    }
  } else $('chooser').innerHTML = source === 'more'
    ? '<button data-action="locations">'+t('ページを開く', 'Open a page')+'</button>'+
      ['back','forward','home','savePage'].map(id =>
        '<button data-action="'+id+'"'+($(id).disabled ? ' disabled' : '')+'>'+$(id).title+'</button>'
      ).join('')+'<button data-action="restore">'+t('最初の状態に戻す', 'Reset demo')+'</button>'
    : '<b>'+(source === 'addTab' ? t('新しいタブで開く', 'Open in a new tab') : t('ページを開く', 'Open a page'))+'</b>'+
      library.map((item,id) => '<button data-choice="'+id+'">'+icon(['mount','work','book'][item.group])+item.name+'</button>').join('')
  $('chooser').querySelector('button').focus({preventScroll:true})
}
function visit(id, tab = active) {
  tab.history.splice(tab.index+1, Infinity, id)
  tab.index++
  summaryFor = null
  render()
  say(t(library[id].name+'を開きました。', 'Opened '+library[id].name+'.'))
}
function resetDemo() {
  closePopup()
  resizeSplit(50)
  completed.clear()
  completed.add('2-0')
  completed.add('4-0')
  for (const pane of [$('primary'),$('secondary')]) delete pane.dataset.page
  tabs = library.map((item, id) => newTab(id, item.group))
  active = tabs[0]
  saved = new Set([0, 1, 2])
  switches.forEach(input => { input.checked = input.defaultChecked })
  frame.dataset.edge = 'top'
  splitTab = summaryFor = null
  assistOpen = false
  render()
  say(t('タブを選ぶか、かばんのボタンでワークスペースを切り替えてみてください。', 'Choose a tab or use the briefcase to switch workspaces.'))
}

$('pages').onclick = event => {
  const button = event.target.closest('button')
  if (!button) return
  if (button.hasAttribute('data-close')) {
    const tab = tabs[button.dataset.close]
    if (active === tab) active = nextTab()
    tabs.splice(tabs.indexOf(tab),1)
    say(t(page(tab).name+'を閉じました。', 'Closed '+page(tab).name+'.'))
  } else {
    active = tabs[button.dataset.tab]
    say(t(page(active).name+'を表示しています。', 'Showing '+page(active).name+'.'))
  }
  splitTab = null
  render()
  $('pages').querySelector('[aria-pressed="true"]').focus({preventScroll:true})
}
for (const id of ['locations','more','addTab']) $(id).onclick = () => choose(id)
$('chooser').onclick = event => {
  const button = event.target.closest('button')
  if (!button) return
  event.stopPropagation()
  const source = popup
  closePopup()
  $(source).focus({preventScroll:true})
  if (button.dataset.action === 'restore') return resetDemo()
  if (button.dataset.action === 'locations') return choose('locations')
  if (button.dataset.action) return $(button.dataset.action).click()
  const id = Number(button.dataset.choice)
  if (source === 'cycle') return switchGroup(id)
  if (source === 'split') {
    splitTab = tabs[id]
    render()
    say(t('仕切りをドラッグするか、仕切りにフォーカスして左右キーで幅を調整できます。', 'Drag the divider or focus it and use the left and right arrow keys.'))
    return
  }
  if (source !== 'addTab') return visit(id)
  const added = newTab(id, active.group)
  tabs.splice(tabs.indexOf(active)+1, 0, added)
  active = added
  splitTab = null
  render()
  say(t(page(active).name+'を新しいタブで開きました。', 'Opened '+page(active).name+' in a new tab.'))
}
document.addEventListener('click', event => {
  if (popup && !event.target.closest('#chooser,#locations,#addTab,#more,#cycle,#split')) closePopup()
})
document.addEventListener('keydown', event => {
  if (popup && event.key === 'Escape') {
    $(popup).focus({preventScroll:true})
    closePopup()
  }
})
for (const id of ['back','forward']) $(id).onclick = () => {
  active.index += id === 'back' ? -1 : 1
  render()
  say(t(page(active).name+'を表示しています。', 'Showing '+page(active).name+'.'))
}
$('home').onclick = () => visit(0)
$('favorites').onclick = event => {
  const button = event.target.closest('button')
  if (button) visit(Number(button.dataset.visit))
}
$('savePage').onclick = () => {
  const id = pageId(active)
  if (saved.has(id)) saved.delete(id)
  else saved.add(id)
  render()
  say(saved.has(id) ? t('ブックマークに追加しました。', 'Bookmark added.') : t('ブックマークから削除しました。', 'Bookmark removed.'))
}
for (const pane of [$('primary'),$('secondary')]) pane.onclick = event => {
  const link = event.target.closest('[data-next]')
  if (link) visit(Number(link.dataset.next), pane === $('primary') ? active : splitTab)
}
$('cycle').onclick = () => choose('cycle')
function switchGroup(group) {
  if (active.group === group) return
  // Recreate a group from its sample if all its tabs were closed while ungrouped.
  let next = tabs.find(tab => tab.group === group)
  if (!next) {
    next = newTab(library.findIndex(item => item.group === group), group)
    tabs.push(next)
  }
  active = next
  splitTab = null
  render()
  say(t('「'+groups[group]+'」のタブに切り替えました。', 'Switched to '+groups[group]+'.'))
}
$('split').onclick = () => {
  if (!splitTab) return choose('split')
  splitTab = null
  render()
  say(t('分割表示を解除しました。', 'Split view closed.'))
}
const divider = $('divider')
function resizeSplit(value) {
  const percent = Math.min(80, Math.max(20, Math.round(value)))
  divider.setAttribute('aria-valuenow', percent)
  $('primary').style.flexGrow = percent
  $('secondary').style.flexGrow = 100 - percent
}
divider.onpointerdown = event => divider.setPointerCapture(event.pointerId)
divider.onpointermove = event => {
  if (!divider.hasPointerCapture(event.pointerId)) return
  const left = $('primary').getBoundingClientRect()
  const right = $('secondary').getBoundingClientRect()
  resizeSplit(100 * (event.clientX - left.left - divider.offsetWidth / 2) / (left.width + right.width))
}
divider.onkeydown = event => {
  if (!['ArrowLeft', 'ArrowRight'].includes(event.key)) return
  event.preventDefault()
  resizeSplit(Number(divider.getAttribute('aria-valuenow')) + (event.key === 'ArrowLeft' ? -5 : 5))
}
$('assist').onclick = $('closeAssist').onclick = () => {
  assistOpen = !assistOpen
  if (!assistOpen) $('assist').focus({preventScroll:true})
  render()
  say(assistOpen ? t('「このページを要約」で本文の抜粋を確認できます。', 'Select “Summarize this page” to see an excerpt.') : t('アシストを閉じました。', 'Assist closed.'))
}
$('summarize').onclick = () => {
  summaryFor = summaryFor === pageId(active) ? null : pageId(active)
  render()
}
for (const button of edges) button.onclick = () => {
  frame.dataset.edge = button.dataset.edge
  render()
  say(t('タブバーを'+button.textContent+'に移しました。', 'Tab bar moved to the '+button.textContent.trim().toLowerCase()+'.'))
}
for (const input of switches) input.onchange = () => {
  // The two child settings remain selected while their parent is off.
  closePopup()
  if (input.id === 'assistant') assistOpen = input.checked
  render()
  say(input.id === 'tabs' && !input.checked ? t('タブバーを戻すと、ワークスペースと分割表示の選択も復元されます。', 'Turn the tab bar back on to restore your workspace and split view settings.') :
      input.id === 'splitView' && input.checked ? (nextTab() ? t('分割ボタンから並べるタブを選べます。', 'Use the split view button to choose a second tab.') : t('＋から同じグループにタブを追加してください。', 'Use + to add another tab to this workspace.')) :
      input.parentElement.textContent.trim()+(input.checked ? t('をオンにしました。', ' enabled.') : t('をオフにしました。', ' disabled.')))
}
function preset(on) {
  switches.forEach(input => { input.checked = on })
  splitTab = on ? nextTab() : null
  assistOpen = false
  render()
  say(on ? t('かばんで作業を切り替え、星のボタンでアシストを開けます。', 'Use the briefcase to switch workspaces and the star to open Assist.') : t('単一ページで閲覧できます。タブを戻すと作業を再開できます。', 'Browse a single page. Turn tabs back on to resume your work.'))
}
$('minimal').onclick = () => preset(false)
$('all').onclick = () => preset(true)
$('resetDemo').onclick = resetDemo
document.querySelectorAll('[data-view]').forEach(link => {
  link.addEventListener('click', event => {
    event.stopPropagation()
    resetDemo()
    if (link.dataset.view === 'work') choose('cycle')
    else {
      $('splitView').checked = true
      render()
      choose('split')
    }
  })
})
resetDemo()

const menu = $('menu')
function toggleMenu(open) {
  menu.setAttribute('aria-expanded', String(open))
  menu.textContent = open ? t('閉じる ×', 'Close ×') : t('メニュー ☰', 'Menu ☰')
}
menu.onclick = () => toggleMenu(menu.getAttribute('aria-expanded') !== 'true')
$('links').onclick = () => toggleMenu(false)
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    toggleMenu(false)
    menu.focus()
  }
})

const search = $('feature-search')
const featureGroups = [...document.querySelectorAll('.catalog details')]
let previousOpen
search.parentElement.hidden = false
search.addEventListener('input', filterFeatures)
function filterFeatures() {
  const query = search.value.trim().normalize('NFKC').toLowerCase()
  if (query && !previousOpen) previousOpen = featureGroups.map(group => group.open)
  let total = 0
  featureGroups.forEach((group, index) => {
    let count = 0
    for (const item of group.querySelectorAll('li')) {
      item.hidden = !item.textContent.normalize('NFKC').toLowerCase().includes(query)
      if (!item.hidden) count++
    }
    group.hidden = !count
    group.querySelector('summary span').textContent = count + t(' 件', '')
    if (previousOpen) group.open = query ? count > 0 : previousOpen[index]
    total += count
  })
  if (!query) previousOpen = null
  $('matches').textContent = total ? total + t(' 件', total === 1 ? ' match' : ' matches') : t('該当なし', 'No matches')
}
filterFeatures()
