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
