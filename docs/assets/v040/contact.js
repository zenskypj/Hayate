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
  const fields = document.getElementById('browser-fields')
  const search = document.getElementById('browser-search')
  const list = document.getElementById('browser-list')
  const count = document.getElementById('browser-count')
  const other = document.getElementById('browser-other')
  const custom = document.getElementById('browser-name')
  const prompt = list.options[0].text

  function normalize(text) {
    return text.normalize('NFKD').toLowerCase()
      .replace(/[\u0300-\u036f\s._!+-]/g, '')
      .replace(/[ぁ-ゖ]/g, char => String.fromCharCode(char.charCodeAt(0) + 96))
  }

  const browsers = contactBrowserNames.map(entry => ({
    name: entry.split('|')[0],
    key: normalize(entry)
  }))

  function filterBrowsers() {
    const query = normalize(search.value)
    const matches = browsers.filter(browser => browser.key.includes(query))
    const previous = list.value
    const options = document.createDocumentFragment()
    for (const {name} of matches) options.append(new Option(name, name))
    list.length = 1
    list.append(options)
    list.options[0].text = matches.length ? prompt : (ja ? '該当なし' : 'No matches')
    count.textContent = ja ? matches.length + '件' : String(matches.length)
    const exact = matches.find(browser => normalize(browser.name) === query)
    if (exact) list.value = exact.name
    else if (matches.length === 1) list.selectedIndex = 1
    else if (matches.some(browser => browser.name === previous)) list.value = previous
    else list.selectedIndex = 0
  }

  function updateFields() {
    fields.hidden = fields.disabled = topic.selectedIndex !== 1
    if (fields.disabled) return
    document.getElementById('browser-picker').hidden = search.disabled = list.disabled = other.checked
    document.getElementById('custom-browser').hidden = custom.disabled = !other.checked
    if (other.checked && !custom.value) custom.value = search.value.slice(0, custom.maxLength)
    if (!other.checked) filterBrowsers()
  }

  topic.addEventListener('change', updateFields)
  other.addEventListener('change', updateFields)
  search.addEventListener('input', filterBrowsers)
  search.addEventListener('keydown', event => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault()
      list.focus()
    }
  })
  window.addEventListener('pageshow', updateFields)
  updateFields()

  form.addEventListener('submit', event => {
    event.preventDefault()
    const body = message.value.trim().replace(/\n/g, '\r\n')
    if (!body) {
      message.value = ''
      message.reportValidity()
      return
    }
    const details = []
    if (!fields.disabled) {
      const browser = other.checked ? custom.value.trim() : list.value
      if (!browser) {
        custom.value = ''
        custom.reportValidity()
        return
      }
      details.push((ja ? 'ブラウザー名：' : 'Browser: ') + browser)
    }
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
