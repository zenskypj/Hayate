# Hayate Alpha の画面更新と読み込み時間

PV では Linux 版の v0.2.0 と v0.3.0 を比較しました。各項目とも各版 1 回の観測です。

| 測定対象 | v0.2.0 | v0.3.0 |
| --- | ---: | ---: |
| 4 秒間に画面上で点の位置が変わった回数 | 111 回 | 234 回 |
| デスクトップでテストページの結果が見えるまで | 1,129.05 ms | 581.23 ms |
| 同じページをコマンドラインで PNG に出力 | 1,065.88 ms | 1,065.71 ms |

## 読み込み時間をどう測ったか

ローカルサーバーで HTML のリクエストを受けてから、ブラウザーの画面上で緑色の領域を確認するまでを測りました。ページには外部スクリプトが 4 本あり、サーバーはそれぞれの応答を 250 ms 遅らせます。4 本が文書順に実行されると赤い領域が緑に変わります。左上を原点に (195, 260) と (370, 270) の両方が緑になった最初の画面取得時刻を使います。

v0.2.0 では 4 本のリクエストが約 30、286、539、792 ms 後に届きました。v0.3.0 では最初の 3 本が約 22 ms 後に揃い、残る 1 本も約 280 ms 後に届きました。この条件では待ち時間が重なり、表示までの時間が約 49% 短縮されました。PV の約 1.9 倍は 1,129.05 ÷ 581.23 です。バーは比較しやすいように時間を引き延ばしています。

コマンドラインでの計測は起動から PNG 出力後の終了までを含み、差はほぼありませんでした。画面更新の約 2.1 倍は同じ時間内に観測した位置変化の回数の比です。画面を取得する間に起きた変化は数えられない場合があります。これらの結果から実サイト全般の速度やモニターのフレームレートは推定できません。

## 再現方法

旧版は配布 deb 内の実行ファイル、新版は v0.3.0 の配布用 Linux 実行ファイルを使いました。Linux、Python 3、Pillow、Xvfb と xauth を用意し、リポジトリ直下で両版の実行ファイルのパスを OLD と NEW に設定します。新規プロファイルで各版を順に起動します。

```sh
xvfb-run -a -s '-screen 0 1250x850x24 -dpi 96' python3 tools/bench_alpha_display.py "$OLD" "$NEW" target/alpha-display
```

[画面更新と PNG 出力の測定手順](../releases/v0.3.0.benchmarks.md)

## Desktop benchmark in English

We ran each test once per Linux version. In four seconds the moving dot changed position 111 times in v0.2.0 and 234 times in v0.3.0. Screen sampling can miss updates.

We timed a local HTML request from receipt on the server until two screen pixels turned green after four deferred scripts ran in document order. Each script response waited 250 ms. Overlapping requests helped reduce desktop time from 1,129.05 to 581.23 ms. The separate command-line PNG test took 1,065.88 and 1,065.71 ms including startup and exit. Results depend on the workload and do not predict general browsing speed.
