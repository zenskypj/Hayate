(() => {
  const form = document.querySelector(".setting-form");
  const search = document.querySelector("form.search");
  const dialog = document.getElementById("settings-discard");
  const leave = document.getElementById("settings-leave");
  const cancel = document.getElementById("settings-stay");
  const controls = Array.from(form.querySelectorAll(".field input, .field select"));
  const initialValues = controls.map(control => control.value);

  const status = document.getElementById("save-status");
  let pending = [];
  function queue(target) {
    const key = target.id;
    const pair = key === "ui_font" || key === "ui_font_family"
      ? ["ui_font", "ui_font_family"]
      : key === "search_engine" || key === "custom_search_url"
      ? ["search_engine", "custom_search_url"] : [key];
    const fields = key === "sets" ? Array.from(form.querySelectorAll(".catalog select"))
      : controls.filter(control => pair.includes(control.id));
    if (!fields.length) return;
    pending = fields;
    form.setAttribute("data-save", fields.map(field =>
      encodeURIComponent(field.id) + "=" + encodeURIComponent(field.value)).join("&"));
  }
  form.addEventListener("input", () => form.setAttribute("data-dirty", "1"));
  form.addEventListener("change", event => queue(event.target));
  form.addEventListener("submit", event => event.preventDefault());
  window.settingsSaved = (error, previous) => {
    form.removeAttribute("data-save");
    if (!error) {
      controls.forEach((control, i) => {
        if (pending.includes(control) || control.id === "sets") initialValues[i] = control.value;
      });
      form.removeAttribute("data-unsaved");
      if (window.storeSaved) window.storeSaved(previous, pending);
    }
    pending = [];
    const dirty = error || hasChanges();
    if (dirty) form.setAttribute("data-dirty", "1");
    else form.removeAttribute("data-dirty");
    status.hidden = !error;
    status.textContent = error || "";
  };
  form.setAttribute("data-auto", "1");

  function hasChanges() {
    return form.hasAttribute("data-unsaved") || controls.some((control, index) => control.value !== initialValues[index]);
  }

  function confirmLeaving(event, destination) {
    event.preventDefault();
    leave.setAttribute("href", destination);
    dialog.showModal();
    cancel.focus();
  }

  document.addEventListener("click", event => {
    const link = (event.target.nodeType === 1 ? event.target : event.target.parentElement)?.closest("a[href]");
    if (link && link !== leave && !event.ctrlKey && !event.metaKey && hasChanges()) {
      confirmLeaving(event, link.getAttribute("href"));
    }
  });

  if (search) search.addEventListener("submit", event => {
    if (hasChanges()) {
      const query = document.getElementById("settings-query").value;
      confirmLeaving(event, "hayate:settings?q=" + encodeURIComponent(query));
    }
  });

  cancel.addEventListener("click", () => dialog.close());
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && dialog.open) {
      event.preventDefault();
      dialog.close();
    }
  });
})();
