(() => {
  const form = document.querySelector(".setting-form");
  const search = document.querySelector("form.search");
  const dialog = document.getElementById("settings-discard");
  const leave = document.getElementById("settings-leave");
  const cancel = document.getElementById("settings-stay");
  const controls = Array.from(form.querySelectorAll(".field input, .field select"));
  const initialValues = controls.map(control => control.value);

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
    const link = event.target.closest("a[href]");
    if (link && link !== leave && !event.ctrlKey && !event.metaKey && hasChanges()) {
      confirmLeaving(event, link.getAttribute("href"));
    }
  });

  search.addEventListener("submit", event => {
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
