// Both language editions use the same absolute instant, regardless of local zone.
(() => {
  const deadline = Date.parse('2026-12-14T00:00:00+09:00');
  const root = document.documentElement;
  const digits = document.querySelector('#remaining');
  const hero = document.querySelector('#hero-time');
  const lock = document.querySelector('.seal');
  let timer;
  let counting = false;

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
