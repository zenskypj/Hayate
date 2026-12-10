# 実習 C1：クリックしたのに色が変わらないとき、壊れた最初の境界を探す

出発点は「ボタンを押しても色が変わらない」という短い不具合報告です。HTML のツリー、操作前の画像、座標を通したクリック、操作後の JavaScript の値と画像を順に測ります。ここで通るのは、この入力と実行ファイルの組み合わせです。ブラウザー全体の仕様準拠ではありません。

**到達目標：** パーサー出力と実行中の DOM を区別する。文字列と画素が別の判定になる理由を説明する。失敗を見分ける対照実験を作る。外部サイトのソースやアカウントなしで再現報告を書く。

## 1. 先に、合格の条件を決める

クリック前は `ready` と紺色の表示欄。ビューポート座標 `(30, 24)` はボタンの内側です。押すとハンドラーが class を付けて `updated` を書き、欄の色が青緑になります。外部通信は不要で、試験用のローカル HTML だけを読みます。

```text
HTML のバイト列 → ツリー ──→ DOM とリスナー登録
                       └──→ セレクター照合 → 配置 → 描画
                                              │
                              クリック座標でボタンを判定
                                              ↓
                       ハンドラー → class と文字の変更 → 再描画
```

矢印は一つずつ検証できます。HTML を取得できても、ハンドラーが動いたとは限りません。DOM が変わっても、CSS の選択や描画結果が変わったとは限りません。

## 2. 再現用 HTML を作る

リポジトリのルートからテストする実行ファイルを指定します。プライベートなファイルが入っていない一時フォルダーを使います。

```sh
KAZE_BIN="$PWD/target/debug/hayate"
lab="$(mktemp -d)"
cat > "$lab/index.html" <<'HTML'
<!doctype html>
<title>Hayate rendering lab</title>
<style>
body { margin: 16px; }
#toggle { display: block; width: 160px; height: 60px; }
#flag { width: 80px; height: 36px; background: #19386b; color: white; }
#flag.active { background: #087a72; }
</style>
<button id="toggle" type="button">Change color</button>
<div id="flag">ready</div>
<script>
const flag = document.querySelector("#flag");
document.querySelector("#toggle").addEventListener("click", () => {
  flag.classList.add("active");
  flag.textContent = "updated";
});
</script>
HTML
printf 'document.querySelector("#flag").textContent\n' > "$lab/state.js"
"$KAZE_BIN" --parse-html "$lab/index.html" > "$lab/tree.txt"
"$KAZE_BIN" --render-html "$lab/index.html" "$lab/before.png" 1000 800
```

`--parse-html` で見るのは構造です。ボタンと表示欄が期待した位置にあるかを確認します。スクリーンショットやクリック後の値を出力するコマンドではありません。`--render-html` はサーバーなしで初期画像を出します。この例ではリスナーは登録されますが、まだクリックは送っていません。

## 3. 座標で実際に押す

次のハーネスはループバックにだけ待ち受け、OS が空いているポートを決めます。プローブは一時的なデータ領域で実行し、終了時にサーバーを止めます。実行ファイルのパスは環境に合わせて変更します。

```sh
python3 - "$lab" "$KAZE_BIN" <<'PY'
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
import os, subprocess, sys, threading

root = Path(sys.argv[1])
with ThreadingHTTPServer(("127.0.0.1", 0),
                         partial(SimpleHTTPRequestHandler, directory=root)) as server:
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with TemporaryDirectory() as profile:
            env = {**os.environ, "XDG_DATA_HOME": profile, "LOCALAPPDATA": profile}
            url = f"http://127.0.0.1:{server.server_port}/index.html"
            args = [sys.argv[2], "--probe-url", url, "--seconds", "1",
                    "--eval-before", str(root / "state.js"), "--click", "30,24",
                    "--eval", str(root / "state.js"), "--shot", str(root / "after.png")]
            run = subprocess.run(args, env=env, check=True, capture_output=True,
                                 text=True, timeout=20)
            print(run.stdout, end="")
            assert 'Pre-evaluated to String("ready")' in run.stdout
            assert 'Evaluated to String("updated")' in run.stdout
    finally:
        server.shutdown()
        worker.join()
PY
```

終了コードが0だっただけでは、判定は済んでいません。標準出力の評価結果も比べます。プローブは文書を読み込み、時間予算の範囲でタスクを処理し、前評価、座標経由のクリック、後評価、画像出力の順で動きます。この経路ではインストールした GTK の画面や、配布物のページワーカー起動は検査していません。

**Linux x86-64 の Kaze v0.1.92 デバッグビルドでの観測：** 前評価は `ready`、後評価は `updated`。画素 `(88,95)` は RGB `(25,56,107)` から `(8,122,114)` に変化しました。画像ビューアーで比較できます。Pillow があれば `Image.open(path).convert("RGB").getpixel((88,95))` でも確認できます。別環境で配置・寸法が変わったら、パネルの内側を先に確認します。文字のアンチエイリアスや境界線の画素は避けます。

## 4. 最初にずれたところから調べる

| 最初に外れた観測 | 次の比較 | 調べる候補。まだ原因の確定ではない |
| --- | --- | --- |
| 応答がない、URL を開けない | ポートとパスを確認し、同じローカルファイルのツリーも読む | 試験準備、通信、URL 解決 |
| ツリーに期待する要素がない | マークアップを小さくしてツリーを再確認 | トークン化、ツリー構築 |
| 見た目は合うが前評価が違う | エラー出力やスクリプトの評価時期、ノード参照を確認 | 読み込み、実行系、DOM の接続 |
| 前評価は合うが後評価が変わらない | 座標を確認し、別試験でスクリプトからのクリックと比較 | 位置判定、イベント配送、ハンドラー |
| 後評価は変わったが色や位置が変わらない | class、計算済みスタイル、配置、画素を取った位置を確認 | カスケード、再計算、配置、描画、測定条件 |
| ヘッドレスだけ通る | 同じファイルを配布版と一時プロファイルで再試験 | ワーカーの起動と終了、入力座標、表示環境、配布 |

スクリプトからイベントを起こす経路と座標入力は別です。テストを通す目的だけで後者を前者に変えると、位置判定を検査できなくなります。切り分けに使う場合は別々のテストとして残します。

### 対照実験と練習

1. ハーネスのコピーで、ボタン外へ座標を変えます。後評価は `ready` のまま、表示欄も紺色のままであるはずです。失敗を無視するのではなく、コピー側の期待値をその形にします。
2. `#flag.active` の規則だけを消します。文字は変わりますが青緑にはなりません。DOM のテストだけでは、描画の不具合を拾えない例です。
3. 規則を戻し、`--render-html` の幅だけを変更します。`--probe-url` の固定 1000×800 ビューポートで選んだ画素を、別の画像でも同じ判定に使えるか説明します。
4. 最初にずれた層、版・OS、使ったコマンド、共有できる試験 HTML と画像を報告します。サーバーの確認応答や試験準備の失敗を、実装の回帰に数えないでください。

ソースを追う場所：[CLI とタスク処理](../../src/main.rs)、[文書のロードと入力](../../src/browser/mod.rs)、[DOM](../../src/js/runtime/dom.rs)、[レイアウト](../../src/layout)、[PNG 出力](../../src/raster.rs)、[エンジン統合試験](../../tests/rust_engine.rs)。

---

[English](../../docs/engineering/c-01-capstone.md) · [技術編の目次](README.md)
