(() => {
  const form = document.getElementById('contact-form')
  const topic = document.getElementById('contact-topic')
  const message = document.getElementById('contact-body')
  const email = document.getElementById('contact-email')

  form.addEventListener('submit', event => {
    event.preventDefault()
    const body = message.value.trim().replace(/\n/g, '\r\n')
    if (!body) {
      message.value = ''
      message.reportValidity()
      return
    }
    const subject = '[Hayate] ' + topic.value
    window.location.href = email.href + '?subject=' + encodeURIComponent(subject) + '&body=' + encodeURIComponent(body)
  })
  form.hidden = false
})()

document.querySelectorAll('[data-copy]').forEach(button => {
  const target = document.getElementById(button.dataset.copy)
  const status = button.nextElementSibling
  const ja = document.documentElement.lang === 'ja'
  let timer
  button.addEventListener('click', async () => {
    clearTimeout(timer)
    try {
      await navigator.clipboard.writeText(target.id === 'social-url' ? target.href : target.textContent)
      status.textContent = ja ? 'コピーしました' : 'Copied'
    } catch {
      status.textContent = ja ? '長押しまたは選択してコピーしてください' : 'Select or press and hold the text to copy it.'
    }
    timer = setTimeout(() => { status.textContent = '' }, 3000)
  })
  button.hidden = false
})
