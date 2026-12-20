(() => {
  const posts = document.getElementById('misskey-posts')
  if (!posts) return
  const frame = posts.querySelector('iframe')
  posts.addEventListener('toggle', () => {
    // Keep the iframe registered with embed.js without adding history entries.
    const url = new URL(frame.dataset.src)
    url.searchParams.set('refresh', Date.now())
    frame.contentWindow.location.replace(posts.open ? url.href : 'about:blank')
  })
  posts.hidden = false
})();

(() => {
  const form = document.getElementById('contact-form')
  const topic = document.getElementById('contact-topic')
  const message = document.getElementById('contact-body')
  const email = document.getElementById('contact-email')

  const ja = document.documentElement.lang === 'ja'
  function normalize(text) {
    return text.normalize('NFKD').toLowerCase()
      .replace(/[\u0300-\u036f\s._!+-]/g, '')
      .replace(/[ぁ-ゖ]/g, char => String.fromCharCode(char.charCodeAt(0) + 96))
  }

  function setupPicker(id, entries) {
    const fields = document.getElementById(id + '-fields')
    const search = document.getElementById(id + '-search')
    const list = document.getElementById(id + '-list')
    const count = document.getElementById(id + '-count')
    const other = document.getElementById(id + '-other')
    const custom = document.getElementById(id + '-name')
    const prompt = list.options[0].text
    const items = entries.map(({entry, group}) => ({
      name: entry.split('|')[0], key: normalize(entry), group,
      aliases: (entry.split('|')[1] || '').split(' ').map(normalize)
    }))

    function filter() {
      const query = normalize(search.value)
      const matches = items.filter(item => item.key.includes(query))
      const previous = list.value
      const options = document.createDocumentFragment()
      let parent = options
      for (const {name, group} of matches) {
        if (group && group !== parent.label) {
          parent = document.createElement('optgroup')
          parent.label = group
          options.append(parent)
        }
        parent.append(new Option(name, name))
      }
      list.replaceChildren(list.options[0], options)
      list.options[0].text = matches.length ? prompt : (ja ? '該当なし' : 'No matches')
      count.textContent = ja ? matches.length + '件' : String(matches.length)
      const exact = matches.find(item => normalize(item.name) === query)
        || (query && matches.find(item => item.aliases.includes(query)))
      if (exact) list.value = exact.name
      else if (matches.length === 1) list.selectedIndex = 1
      else if (matches.some(item => item.name === previous)) list.value = previous
      else list.selectedIndex = 0
    }

    function update() {
      fields.hidden = fields.disabled = topic.selectedOptions[0].dataset.picker !== id
      if (fields.disabled) return
      document.getElementById(id + '-picker').hidden = search.disabled = list.disabled = other.checked
      document.getElementById('custom-' + id).hidden = custom.disabled = !other.checked
      if (other.checked && !custom.value) custom.value = search.value.trim().slice(0, custom.maxLength)
      if (!other.checked) filter()
    }

    topic.addEventListener('change', update)
    other.addEventListener('change', update)
    search.addEventListener('input', filter)
    search.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault()
        list.focus()
      }
    })
    custom.addEventListener('input', () => {
      if (!custom.value.trim()) custom.value = ''
    })
    window.addEventListener('pageshow', update)
    update()
    return () => {
      const name = other.checked ? custom.value.trim() : list.value
      return fields.querySelector('legend').textContent + (ja ? '：' : ': ') + name
    }
  }

  const pickers = {
    browser: setupPicker('browser', contactBrowserNames.map(entry => ({entry}))),
    engine: setupPicker('engine', contactSearchEngines.flatMap(([jp, en, names]) =>
      names.split('\n').map(entry => ({entry, group: ja ? jp : en}))
    ))
  }

  form.addEventListener('submit', event => {
    event.preventDefault()
    const body = message.value.trim().replace(/\n/g, '\r\n')
    if (!body) {
      message.value = ''
      message.reportValidity()
      return
    }
    const details = []
    const picker = pickers[topic.selectedOptions[0].dataset.picker]
    if (picker) details.push(picker())
    const mayReply = form.elements.reply.value === 'yes'
    details.push(ja ? (mayReply ? '返信可' : '返信不可') : (mayReply ? 'You may reply' : 'Please do not reply'))
    const draft = [...details, '', body].join('\r\n')
    const subject = '[Hayate] ' + topic.value
    window.location.href = email.href + '?subject=' + encodeURIComponent(subject) + '&body=' + encodeURIComponent(draft)
  })
  form.hidden = false
})()

document.querySelectorAll('[data-copy]').forEach(button => {
  const target = document.getElementById(button.dataset.copy)
  const status = button.nextElementSibling
  const ja = document.documentElement.lang === 'ja'
  const copyIcon = '<svg aria-hidden="true" viewBox="0 0 24 24"><rect x="8" y="8" width="13" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v9a1 1 0 0 0 1 1h1"/></svg>'
  button.innerHTML = copyIcon
  let timer
  button.addEventListener('click', async () => {
    clearTimeout(timer)
    button.classList.remove('copied')
    button.innerHTML = copyIcon
    status.textContent = ''
    try {
      await navigator.clipboard.writeText(target.id === 'social-url' ? target.href : target.textContent)
      button.classList.add('copied')
      button.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="m4 12 5 5L20 6"/></svg>'
      status.textContent = ja ? 'コピーしました' : 'Copied'
    } catch {
      status.textContent = ja ? '長押しまたは選択してコピーしてください' : 'Select or press and hold the text to copy it.'
    }
    timer = setTimeout(() => {
      status.textContent = ''
      button.classList.remove('copied')
      button.innerHTML = copyIcon
    }, 3000)
  })
  button.hidden = false
})
