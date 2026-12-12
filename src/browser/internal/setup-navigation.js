(() => {
  const form = document.getElementById("settings-edit");
  const cards = Array.from(form.querySelectorAll("[data-setup-step]"));
  const back = document.getElementById("setup-back");
  const next = document.getElementById("setup-next");
  const save = document.getElementById("setup-save");
  const progress = document.getElementById("setup-progress");
  const names = ["外観", "タブとアドレスバー", "検索エンジン"];
  const search = document.getElementById("search_engine");
  const method = document.getElementById("hesearch_method");
  const custom = document.getElementById("custom_search_url");
  let step = form.hasAttribute("data-unsaved") ? names.length - 1 : 0;
  function render(focus) {
    cards.forEach(card => {
      card.style.display = Number(card.getAttribute("data-setup-step")) === step ? "" : "none";
    });
    method.parentElement.style.display = search.value === "hesearch" ? "" : "none";
    custom.parentElement.style.display = search.value === "custom" ? "" : "none";
    back.style.display = step > 0 ? "" : "none";
    next.style.display = step < names.length - 1 ? "" : "none";
    save.style.display = step === names.length - 1 ? "" : "none";
    progress.textContent = (step + 1) + " / " + names.length + "　" + names[step];
    if (focus) {
      progress.setAttribute("tabindex", "-1");
      progress.focus();
    }
  }
  function advance() {
    if (step < names.length - 1) { step += 1; render(true); }
  }
  form.addEventListener("submit", event => {
    if (step < names.length - 1) { event.preventDefault(); advance(); }
  });
  search.addEventListener("change", () => render(false));
  back.addEventListener("click", () => { step -= 1; render(true); });
  next.addEventListener("click", advance);
  render(false);
})();
