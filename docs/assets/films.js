(() => {
  const choice = document.querySelector('.film-choice');
  const buttons = choice.querySelectorAll('button');
  function select(active) {
    for (const button of buttons) {
      const film = document.getElementById(button.getAttribute('aria-controls'));
      button.setAttribute('aria-pressed', String(button === active));
      film.hidden = button !== active;
      if (film.hidden) film.querySelector('video').pause();
    }
  }
  function fromURL() {
    const studio = new URLSearchParams(location.search).get('film') === 'studio';
    select(buttons[studio ? 1 : 0]);
  }
  for (const button of buttons) {
    button.addEventListener('click', () => {
      select(button);
      if (location.protocol === 'file:') return;
      const url = new URL(location.href);
      if (button === buttons[1]) url.searchParams.set('film', 'studio');
      else url.searchParams.delete('film');
      url.hash = 'movie';
      history.replaceState(history.state, '', url);
    });
  }
  for (const chapters of document.querySelectorAll('.film-chapters')) {
    const video = chapters.parentElement.querySelector('video');
    for (const button of chapters.querySelectorAll('button')) {
      button.addEventListener('click', () => {
        video.currentTime = Number(button.dataset.time);
        video.play().catch(() => video.focus());
        const bounds = video.getBoundingClientRect();
        if (bounds.top < 0 || bounds.bottom > innerHeight) {
          video.scrollIntoView({block: 'center'});
        }
      });
    }
    chapters.hidden = false;
  }
  window.addEventListener('popstate', fromURL);
  fromURL();
  choice.hidden = false;
})();
