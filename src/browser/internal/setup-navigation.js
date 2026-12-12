function (searchUrls) {
  const form = document.getElementById("settings-edit");
  const cards = Array.from(form.querySelectorAll("[data-setup-step]"));
  const back = document.getElementById("setup-back");
  const next = document.getElementById("setup-next");
  const save = document.getElementById("setup-save");
  const progress = document.getElementById("setup-progress");
  const theme = document.getElementById("theme");
  const appearance = document.getElementById("appearance_style");
  const names = ["ようこそ", "外観", "フォント", "ズーム", "タブ", "アドレスバー", "ブックマーク", "検索", "Hayate AI"];
  const questions = ["", "どんな雰囲気が好き？", "どの文字が読みやすい？", "どの大きさがいい？", "タブはどこに置く？", "アドレスはどこまで見せよう？", "ブックマークはどう並べる？", "どこで検索する？", "AI も使ってみる？"];
  const byId = id => document.getElementById(id);
  const avatar = byId("assistant_avatar");
  const nickname = byId("assistant_name");
  const faces = Array.from(form.querySelectorAll(".companion"));
  const guide = byId("setup_character");
  const character = byId("assistant_character");
  const mode = byId("ai_sidebar");
  function setGuide(enabled) {
    guide.value = enabled ? "1" : "0";
    character.value = guide.value;
    character.dispatchEvent(new Event("change", {bubbles:true}));
    render(false);
  }
  byId("guided").addEventListener("click", () => setGuide(true));
  byId("plain").addEventListener("click", () => setGuide(false));
  function pick(index) {
    const previous = ["ソラ", "コハク", "ミオ"];
    if (!nickname.value.trim() || nickname.value === previous[Number(avatar.value)]) nickname.value = previous[index];
    avatar.value = String(index);
    faces.forEach((button, n) => button.setAttribute("aria-pressed", String(index === n)));
  }
  faces.forEach((button, n) => button.addEventListener("click", () => pick(n)));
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
  let step = form.hasAttribute("data-unsaved") ? 7 : 0;
  let home = false;

  function width(control) {
    return Math.min(Number(control.getAttribute("max")),
      Math.max(Number(control.getAttribute("min")), Number(control.value)));
  }

  function previewBrowser() {
    byId("journey").setAttribute("data-skin",theme.value);
    document.documentElement.setAttribute("data-setup-appearance", theme.value + "-" + appearance.value);
    preview.setAttribute("data-position", tabPosition.value);
    preview.style.setProperty("--preview-horizontal-width", (width(horizontalWidth) * 0.38) + "px");
    preview.style.setProperty("--preview-vertical-width", (width(verticalWidth) * 0.30) + "px");
    previewAddress.textContent = home ? "URL または検索語を入力"
      : fullUrl.value === "1" ? "https://example.org/guide/start" : "example.org";
    previewTab.textContent = previewTitle.textContent = home ? "新しいタブ" : "サンプルページ";
    previewText.textContent = home ? "今日は何を探す？" : "星空を見に、少し遠くへ。";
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
    previewSearchMethod.textContent = post ? "POST · 本文"
      : "GET · URL";
    const url = search.value === "custom" ? customSearchExample() : searchUrls[search.value];
    previewSearchUrl.textContent = post ? "https://makingsquare.com/"
      : url || "検索語の位置に %s を1つ";
  }

  // Keep the native controls as the single source of truth for preview and submission.
  function choices(select) {
    const host = document.createElement("div");
    host.className = "reply-options";
    const field = select.parentElement;
    field.className = "field reply";
    select.style.display = "none";
    field.appendChild(host);
    const buttons = Array.from(select.querySelectorAll("option")).map(option => {
      const button = document.createElement("button");
      button.setAttribute("type", "button");
      button.textContent = option.textContent;
      button.addEventListener("click", event => {
        event.preventDefault();
        select.value = option.value;
        select.dispatchEvent(new Event("change", {bubbles:true}));
      });
      host.appendChild(button);
      return [button, option];
    });
    function sync() {
      buttons.forEach(pair => pair[0].setAttribute("aria-pressed",String(pair[1].value===select.value)));
    }
    select.addEventListener("change",sync);
    sync();
  }
  Array.from(form.querySelectorAll(".field select")).forEach(choices);
  function reply() {
    function choice(control) {
      const option = Array.from(control.querySelectorAll("option")).find(item => item.value === control.value);
      return option ? option.textContent : "";
    }
    let sentence = "";
    if (step === 1) sentence = "私は「" + choice(theme) + "」と「" + choice(appearance) + "」にする！";
    if (step === 2) sentence = "私は「" + choice(byId("ui_font")) + "」にする！";
    if (step === 3) sentence = "私は " + choice(zoom) + " にする！";
    if (step === 4) sentence = "私は「" + choice(tabPosition) + "」にする！";
    if (step === 5) sentence = "私は「" + choice(fullUrl) + "」にする！";
    if (step === 6) sentence = "私は「" + choice(bookmarkVisibility) + "」にする！";
    if (step === 7) sentence = "私は「" + choice(search) + "」にする！";
    if (step === 8) {
      const local = mode.value === "2";
      sentence = local ? "端末内で手伝って！" : mode.value === "1" ? "私は AI も使ってみる！" : "今は使わないよ。";
      byId("assist-title").textContent = local ? "端末内でブラウザ操作" : "アシスタント";
      byId("assist-example").textContent = local ? "右のタブを２つ閉じて　　↑" : "このページの要点を教えて　　↑";
      byId("assist-example").style.display = mode.value === "0" ? "none" : "block";
      byId("assist-note").textContent = local ? "指示の解析は端末内のみ。Web 検索は確認後に送信。" : mode.value === "1" ? "要約・翻訳・タブ整理。接続先はサイドバーで選択。" : "";
      character.parentElement.style.display = mode.value === "0" ? "none" : "";
    }
    byId("my-turn").textContent = sentence;
  }
  form.addEventListener("change", reply);
  function render(focus) {
    cards.forEach(card => {
      card.style.display = Number(card.getAttribute("data-setup-step")) === step ? "" : "none";
    });
    byId("journey").setAttribute("data-stage",String(step));
    const guided = guide.value === "1";
    byId("journey").setAttribute("data-guide",guide.value);
    byId("guide-options").style.display=guided ? "block" : "none";
    byId("guided").setAttribute("aria-pressed",String(guided));
    byId("plain").setAttribute("aria-pressed",String(!guided));
    byId("my-turn").style.display=step && guided ? "block":"none";
    byId("guide-speech").style.display=step && guided ? "flex" : "none";
    byId("guide-name").textContent=nickname.value.trim() || "ソラ";
    byId("question").textContent=questions[step];
    byId("journey").setAttribute("data-skin",theme.value);
    const face=byId("guide-face");
    face.textContent="";
    if(step && guided) face.appendChild(faces[Number(avatar.value)].querySelector("img").cloneNode(true));
    reply();
    next.textContent=step || !guided ? "次へ　→" : "一緒に始める　→";
    method.parentElement.style.display = search.value === "hesearch" ? "" : "none";
    custom.parentElement.style.display = search.value === "custom" ? "" : "none";
    const searchHint = custom.parentElement.parentElement.querySelector(".note");
    if (searchHint) {
      searchHint.style.display = search.value === "custom" ? "" : "none";
      searchHint.textContent = "検索語の位置に %s を1つ。空欄なら DuckDuckGo。";
    }
    back.style.display = step > 0 ? "" : "none";
    next.style.display = step < names.length - 1 ? "" : "none";
    save.style.display = step === names.length - 1 ? "" : "none";
    progress.textContent = (step + 1) + " / " + names.length + "　" + names[step];
    previewSearch.style.display = step === 7 ? "block" : "none";
    previewBrowser();
    previewSearchRequest();
    if (focus) {
      progress.setAttribute("tabindex", "-1");
      progress.focus();
      window.scrollTo(0,0);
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
