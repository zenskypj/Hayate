// Both language editions use the same absolute instant, regardless of local zone.
(() => {
  const deadline = Date.parse('2026-12-14T00:00:00+09:00');
  const root = document.documentElement;
  const digits = document.querySelector('#remaining');
  const hero = document.querySelector('#hero-time');
  const lock = document.querySelector('.seal');
  let timer;
  let counting = false;

  function celebrate() {
    if (!matchMedia('(prefers-reduced-motion: no-preference)').matches) return;
    const stage = document.createElement('div');
    stage.className = 'finale';
    stage.setAttribute('aria-hidden', 'true');
    function add(kind, tag = 'i') {
      const part = document.createElement(tag);
      part.className = kind;
      stage.append(part);
      return part;
    }
    add('burst');
    const colors = ['#ff427d', '#ffaf00', '#1349ff', '#00baa8'];
    for (let i = 0; i < 36; i++) {
      const smoke = i < 16;
      const angle = i * 2.4;
      const part = add(smoke ? 'puff' : 'spark');
      const radius = (smoke ? 22 : 32) + i % 5 * 4;
      part.style.setProperty('--x', Math.cos(angle) * radius + 'cqw');
      part.style.setProperty('--y', Math.sin(angle) * radius * 4 + 'px');
      part.style.setProperty('--delay', (smoke ? 210 : 100) + i % 5 * 48 + 'ms');
      if (!smoke) part.style.background = colors[i % colors.length];
    }
    const title = add('version', 'strong');
    title.textContent = 'v0.3.0';
    const alpha = document.createElement('small');
    alpha.textContent = 'ALPHA';
    title.append(alpha);
    lock.after(stage);
    setTimeout(() => stage.remove(), 2900);
  }

  function update() {
    clearTimeout(timer);
    const ms = deadline - Date.now();
    if (ms <= 0) {
      if (root.classList.contains('released')) return;
      document.querySelectorAll('[data-release]').forEach(link => {
        link.href = link.dataset.release;
        link.removeAttribute('aria-disabled');
      });
      if (counting) root.classList.add('unlocking');
      root.classList.add('released');
      digits.textContent = '00:00:00';
      document.querySelector('#announcement').textContent =
        root.lang === 'ja' ? 'Alpha 版のダウンロードを解禁しました！' : 'Alpha downloads unlocked!';
      if (counting) {
        setTimeout(() => {
          lock.hidden = true;
          root.classList.remove('unlocking');
        }, 850);
        celebrate();
      } else {
        lock.hidden = true;
      }
      document.removeEventListener('visibilitychange', update);
      window.removeEventListener('pageshow', update);
      return;
    }
    counting = true;
    const s = Math.ceil(ms / 1000);
    const time = [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60]
      .map(n => String(n).padStart(2, '0')).join(':');
    digits.textContent = time;
    hero.textContent = time;
    timer = setTimeout(update, ms % 1000 || 1000);
  }

  document.addEventListener('visibilitychange', update);
  window.addEventListener('pageshow', update);
  update();
})();
