# Chrome と Hayate のクリック比較

同じ CSS 座標でページ内の操作を比較する。ページ遷移、送信、購入などの副作用がある位置は避け、両方の画面で対象を確認してから実行する。外部サイトのレイアウトは言語や配信内容で変わる。

```sh
cargo build --bin hayate
node tools/compare_browser_layout.mjs https://www.wikipedia.org/ target/compare/wiki-layout 1000 800
node tools/compare_browser_layout.mjs https://www.wikipedia.org/ target/compare/wiki-menu --click 500,565
```

- 通常モードは要素の位置と寸法を比較する。クリックモードは Hayate の `--probe-url` に合わせて 1000 × 800 固定。Chrome は CDP のマウス入力、Hayate はレイアウトのヒットテストからイベントを発生させる。
- `summary.json` の `bothClicked` は両方で click を観測できたかを示す。`differences` は差のある項目名を列挙する。両方でイベントが欠けている場合もあるため、必ず両方の値を確認する。
- `chrome.json` と `hayate.json` はクリック対象、座標、ボタン状態、連続クリック数、isTrusted、フォーカス、展開・開閉・チェック状態を記録する。ラベルから入力欄へ転送されたクリックも含む。`hayate-errors.json` にページのスクリプトエラーを保存する。
- `chrome.png` はビューポート、`hayate.png` はページ全体。先頭 1000 × 800 を比較する。状態の一致だけでは画像や遷移先の一致を判定できない。Chrome と Hayate で読み込み、アニメーション、撮影のタイミングにも差がある。

## 2026-12-21 に確認した操作

| サイト | 座標 | 確認項目 |
| --- | --- | --- |
| [Wikipedia](https://www.wikipedia.org/) | 500,565 / 350,490 | 言語メニューの展開と検索欄のフォーカス |
| [MDN](https://developer.mozilla.org/en-US/) | 962,114 | ナビゲーションの展開 |
| [デジタル庁](https://www.digital.go.jp/) | 893,36 | メニュー内の文字を押したときの対象と展開 |
| [Rust Book](https://doc.rust-lang.org/book/) | 120,25 / 72,25 / 26,25 | 検索欄への移動、テーマ選択、目次ラベルのクリック転送 |
| [Qiita](https://qiita.com/) | 520,28 | 検索欄のフォーカス |
| [Zenn](https://zenn.dev/) | 650,30 | 検索欄のフォーカス |
| [GitHub](https://github.com/) | 972,26 | ナビゲーションの展開 |

Rust Book の検索と目次では、操作後の状態が同じでも SVG 内のクリック対象が異なった。GitHub はスクリプト実行上限に達した際にメニューが開かず、Zenn も実行上限に達した回で検索欄の位置が変わった。動的ページでは複数回の結果とエラーを併せて確認する。
