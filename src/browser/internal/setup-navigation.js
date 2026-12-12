function (searchUrls) {
  const form = document.getElementById("settings-edit");
  const cards = Array.from(form.querySelectorAll("[data-setup-step]"));
  const back = document.getElementById("setup-back");
  const next = document.getElementById("setup-next");
  const save = document.getElementById("setup-save");
  const progress = document.getElementById("setup-progress");
  const theme = document.getElementById("theme");
  const appearance = document.getElementById("appearance_style");
  const names = ["外観", "タブとアドレスバー", "検索エンジン"];
  const search = document.getElementById("search_engine");
  const method = document.getElementById("hesearch_method");
  const custom = document.getElementById("custom_search_url");
  const zoom = document.getElementById("zoom");
  const tabPosition = document.getElementById("tab_bar_position");
  const horizontalWidth = document.getElementById("horizontal_tab_width");
  const verticalWidth = document.getElementById("vertical_tab_width");
  const fullUrl = document.getElementById("show_full_url");
  const bookmarkVisibility = document.getElementById("bookmarks_bar");
  const bookmarkDensity = document.getElementById("bookmark_bar_compact");
  const bookmarkWidth = document.getElementById("bookmark_label_width");
  const preview = document.getElementById("setup-preview-window");
  const previewSite = document.getElementById("preview-site");
  const previewHome = document.getElementById("preview-home");
  const previewAddress = document.getElementById("preview-address");
  const previewBookmarks = document.getElementById("preview-bookmarks");
  const previewPage = document.getElementById("preview-page");
  const previewTab = document.getElementById("preview-active-tab");
  const previewTitle = document.getElementById("preview-page-title");
  const previewText = document.getElementById("preview-page-text");
  const previewZoom = document.getElementById("preview-zoom");
  const previewSearch = document.getElementById("preview-search");
  const previewSearchMethod = document.getElementById("preview-search-method");
  const previewSearchUrl = document.getElementById("preview-search-url");
  let step = form.hasAttribute("data-unsaved") ? names.length - 1 : 0;
  let home = false;

  function width(control) {
    return Math.min(Number(control.getAttribute("max")),
      Math.max(Number(control.getAttribute("min")), Number(control.value)));
  }

  function previewBrowser() {
    document.documentElement.setAttribute("data-setup-appearance", theme.value + "-" + appearance.value);
    preview.setAttribute("data-position", tabPosition.value);
    preview.style.setProperty("--preview-horizontal-width", (width(horizontalWidth) * 0.38) + "px");
    preview.style.setProperty("--preview-vertical-width", (width(verticalWidth) * 0.30) + "px");
    previewAddress.textContent = home ? "URL または検索語を入力"
      : fullUrl.value === "1" ? "https://example.org/guide/start" : "example.org";
    previewTab.textContent = previewTitle.textContent = home ? "新しいタブ" : "サンプルページ";
    previewText.textContent = home ? "ここから検索を始められます。" : "文字の大きさとタブの配置を確認できます。";
    previewSite.setAttribute("aria-pressed", String(!home));
    previewHome.setAttribute("aria-pressed", String(home));
    const showBookmarks = bookmarkVisibility.value === "always"
      || (home && bookmarkVisibility.value === "home");
    previewBookmarks.style.display = showBookmarks ? "flex" : "none";
    previewBookmarks.setAttribute("data-compact", bookmarkDensity.value);
    previewBookmarks.style.setProperty("--preview-bookmark-width", (Number(bookmarkWidth.value) * 3) + "px");
    previewPage.style.fontSize = (16 * Number(zoom.value) / 100) + "px";
    previewZoom.textContent = "ページ倍率 " + zoom.value + "%";
  }

  function customSearchExample() {
    const template = custom.value.trim();
    if (!template) return searchUrls.duckduckgo;
    const placeholder = template.indexOf("%s");
    const query = template.split("#")[0].split("?").slice(1).join("?");
    if (placeholder === -1 || placeholder !== template.lastIndexOf("%s")
        || /[\s\\]/.test(template)
        || !query.split("&").some(pair => pair.indexOf("=") !== -1 && pair.slice(pair.indexOf("=") + 1).includes("%s"))) {
      return "";
    }
    try {
      const url = new URL(template.replace("%s", encodeURIComponent("Hayate ブラウザー")));
      return (url.protocol === "https:" || url.protocol === "http:") && !url.username && !url.password
        ? url.href : "";
    } catch (_) {
      return "";
    }
  }

  function previewSearchRequest() {
    const post = search.value === "hesearch" && method.value === "post";
    previewSearchMethod.textContent = post ? "POST · 検索語を本文に入れる"
      : "GET · アドレスに検索語を入れる";
    const url = search.value === "custom" ? customSearchExample() : searchUrls[search.value];
    previewSearchUrl.textContent = post ? "https://makingsquare.com/"
      : url || "検索パラメーターの値に %s を1つ入れてください。";
  }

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
    previewSearch.style.display = step === names.length - 1 ? "block" : "none";
    previewBrowser();
    previewSearchRequest();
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
  [theme, appearance, zoom, tabPosition, fullUrl,
    bookmarkVisibility, bookmarkDensity, bookmarkWidth].forEach(control => {
    control.addEventListener("change", previewBrowser);
  });
  horizontalWidth.addEventListener("input", previewBrowser);
  verticalWidth.addEventListener("input", previewBrowser);
  method.addEventListener("change", previewSearchRequest);
  custom.addEventListener("input", previewSearchRequest);
  previewSite.addEventListener("click", () => { home = false; previewBrowser(); });
  previewHome.addEventListener("click", () => { home = true; previewBrowser(); });
  back.addEventListener("click", () => { step -= 1; render(true); });
  next.addEventListener("click", advance);
  render(false);
}
