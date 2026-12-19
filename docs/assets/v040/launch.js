// Keep the download gate independent of the interactive browser demo.
(() => {
  const opens = Date.parse(document.querySelector('.countdown time').dateTime)
  const displays = document.querySelectorAll('.digits')
  const downloads = document.querySelectorAll('[data-download]')
  const segments = ['M2 2H14', 'M15 3V15', 'M15 17V29', 'M2 30H14',
    'M1 17V29', 'M1 3V15', 'M2 16H14']
  const masks = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111]
  let timeout

  function digit() {
    return segments.map(path =>
      `<path d="${path}"/>`).join('')
  }

  function tick() {
    clearTimeout(timeout)
    const left = opens - Date.now()
    if (left <= 0) {
      for (const link of downloads) {
        link.href = link.dataset.download
        link.removeAttribute('aria-disabled')
        link.removeAttribute('role')
      }
      document.querySelectorAll('.before-open').forEach(el => el.hidden = true)
      document.getElementById('choose-package').hidden = false
      return
    }
    const seconds = Math.ceil(left / 1000)
    const h = Math.floor(seconds / 3600)
    const m = Math.floor(seconds / 60) % 60
    const s = seconds % 60
    const value = [h, m, s].map(n => String(n).padStart(2, '0')).join(':')
    for (const display of displays) {
      display.setAttribute('aria-label', `残り${h}時間${m}分${s}秒`)
      if (display.dataset.value?.length !== value.length) {
        let x = 2
        const shapes = [...value].map(char => {
          const colon = char === ':'
          const shape = colon ? '<path d="M2 9v3M2 21v3"/>' : digit()
          const group = `<g transform="translate(${x} 0)">${shape}</g>`
          x += colon ? 10 : 22
          return group
        }).join('')
        display.innerHTML = `<svg aria-hidden="true" viewBox="0 0 ${x - 2} 32">${shapes}</svg>`
      }
      // Update only the segments of digits that changed.
      const groups = display.firstElementChild.children
      for (let i = 0; i < value.length; i++) {
        if (value[i] === ':' || display.dataset.value?.[i] === value[i]) continue
        const bars = groups[i].children
        for (let bit = 0; bit < bars.length; bit++) {
          bars[bit].setAttribute('opacity', masks[value[i]] & (1 << bit) ? 1 : .09)
        }
      }
      display.dataset.value = value
    }
    timeout = setTimeout(tick, left % 1000 || 1000)
  }

  tick()
  window.addEventListener('pageshow', tick)
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) clearTimeout(timeout)
    else tick()
  })
})()
