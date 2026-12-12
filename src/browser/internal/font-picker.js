function (local, google) {
  const source = document.getElementById("ui_font");
  const input = document.getElementById("ui_font_family");
  const results = document.getElementById("font-options");
  const preview = document.getElementById("font-preview");
  const windowPreview = document.getElementById("setup-preview-window");
  const presets = {noto: "Noto Sans JP", biz: "BIZ UDPGothic", line: "LINE Seed JP"};
  function update() {
    const remote = source.value === "google";
    const custom = remote || source.value === "local";
    document.getElementById("font-picker").style.display = custom ? "block" : "none";
    document.getElementById("font-note").textContent = remote
      ? "初回の保存時に Google Fonts の公式リポジトリ（GitHub）から取得します。取得後はオフラインでも使えます。"
      : "端末にあるフォントの名前で検索できます。";
    results.textContent = "";
    const query = input.value.trim().toLowerCase();
    const list = remote ? google : local;
    const exact = list.find(name => name.toLowerCase() === query);
    if (custom && !exact) {
      const matches = list.filter(name => name.toLowerCase().includes(query)).slice(0, 6);
      if (!matches.length) results.textContent = "一致する書体がありません。";
      matches.forEach(name => {
        const button = document.createElement("button");
        button.setAttribute("type", "button");
        button.textContent = name;
        button.addEventListener("click", () => { input.value = name; edit(); });
        results.appendChild(button);
      });
    }
    const name = custom ? exact : presets[source.value];
    const waitingForFont = remote && exact && exact !== initial;
    const family = name && !waitingForFont ? '"' + name + '", "Noto Sans JP", sans-serif' : "system-ui";
    preview.style.fontFamily = family;
    if (windowPreview) windowPreview.style.fontFamily = family;
    preview.textContent = waitingForFont
      ? exact + "（完了時に取得）"
      : "表示サンプル　あいうえお 漢字 Aa 123";
  }
  const initial = source.value === "google" ? input.value : "";
  function edit() {
    const feedback = document.querySelector(".feedback");
    if (feedback) feedback.style.display = "none";
    update();
  }
  source.addEventListener("change", () => { input.value = ""; edit(); });
  input.addEventListener("input", edit);
  update();
}
