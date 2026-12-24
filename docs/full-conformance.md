# Test262 と WPT の全件検証

Linux 上で公式コーパスの全件を列挙し、テストの variant ごとに結果を記録できます。実行のたびに新しいディレクトリへ公式リポジトリを取得し、リビジョンを保存してください。必要な Python パッケージは Test262 が PyYAML、WPT が Pillow です。WPT のローカル配信とフォント検証には C コンパイラーと Fontconfig も使います。

```sh
mkdir -p target
run_dir=$(mktemp -d "$PWD/target/conformance.XXXXXX")
git clone --depth=1 https://github.com/tc39/test262.git "$run_dir/test262"
git clone --depth=1 https://github.com/web-platform-tests/wpt.git "$run_dir/wpt"
git -C "$run_dir/wpt" rev-parse HEAD > "$run_dir/wpt.revision"
CARGO_PROFILE_RELEASE_LTO=false cargo build --release --locked --example test262 --example wpt_probe
python3 tools/check_js.py "$run_dir/test262" test --run-async --jobs 4 --timeout 30 \
  --adapter target/release/examples/test262 \
  --json-lines "$run_dir/test262.jsonl" --json "$run_dir/test262.json"
```

Test262 は一つの variant を一つのプロセスで実行します。公式 harness に指定された補助ファイルを読み込み、`_FIXTURE` のファイルを実行対象から除きます。モジュールの依存ファイルは公式コーパスのディレクトリから読み込み、構文、依存解決、実行の結果を分けて記録します。失敗、ホスト機能の未対応、実行制限を各 variant の結果に記録します。非合格を含む実行は終了コード 1 を返します。 アーカイブから取得したコーパスの SHA は `--revision-file` または隣の `test262.revision` ファイルで指定できます。中断後は、新しい JSON Lines 出力先と `--resume-from` で前回の出力を指定します。

WPT のマニフェストを生成し、公式サーバーを別の端末で起動します。その端末の `run_dir` に取得先を設定してください。

```sh
python3 "$run_dir/wpt/wpt" manifest --no-download --path "$run_dir/wpt-manifest.json"
python3 tools/wpt/serve.py "$run_dir/wpt"
```

WPT サーバーは HTTP と HTTPS をループバックにバインドします。Hayate の子プロセスにだけ WPT ホスト名の解決設定とローカル CA を適用します。次のコマンドは実行環境の gnu libc と Fontconfig を使用します。

```sh
cc -shared -fPIC -Wall -Wextra -Werror -o "$run_dir/loopback.so" tools/wpt/loopback.c -ldl
cat > "$run_dir/fonts.conf" <<XML
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <include>/etc/fonts/fonts.conf</include>
  <dir>$run_dir/wpt/fonts</dir>
  <cachedir>$run_dir/font-cache</cachedir>
</fontconfig>
XML
python3 tools/check_wpt.py "$run_dir/wpt-manifest.json" target/release/examples/wpt_probe \
  "$run_dir/wpt/tools/certs/cacert.pem" "$run_dir/fonts.conf" "$run_dir/loopback.so" \
  "$run_dir/wpt.jsonl" "$run_dir/wpt.revision" --jobs 8
```

WPT は結果を JSON Lines で逐次書き込み、開始時に実行条件のハッシュを記録します。同じ条件での再開には、新しい出力先と `--resume-from` で前回の JSON Lines を指定します。全項目の処理後に `wpt.summary.json` を生成します。公式の testharness、WPT に含まれる Test262 ラッパー、描画比較、クラッシュテストの各 URL を処理します。手動評価、アクセシビリティの OS 検査、WebDriver、印刷比較、未対応の通信やテストドライバーを必要とする項目には未対応と理由を記録します。描画比較は 800 × 600 ピクセルのビューポートを使います。`--match` は部分一致、`--match-regex` は正規表現で variant を選べます。`--kind` を組み合わせると種別でも絞り込めます。

WPT 同梱の Test262 では、公式の判定結果を子フレームから親フレームに渡す部分にメッセージ中継を使います。子フレームで例外が記録されている状態でラッパーが成功を返した場合は、ハーネスエラーとして記録します。

## 継続的な検証

夜間 CI の `test262-full` は `tools/ci/corpora.json` に固定した Test262 を全件取得し、非同期テストも実行します。結果の JSON と実行条件は同名の成果物に14日間保存します。既存の限定版によるケース単位の回帰検査は独立して実行します。ローカル実行と比較するときはコーパスのリビジョン、選択範囲、タイムアウトを照合してください。

全件の不合格と実行制限は次のコマンドで分類できます。例外の発生段階、期待した例外の有無、値や記述子の不一致など、観測できた症状を記録します。各行の元の理由は保持されます。前回との比較ではリビジョンと全テストのパス・実行条件が一致する必要があります。

```sh
python3 tools/classify_test262.py "$run_dir/test262.json" "$run_dir/failures.json" --previous "$previous/test262.json"
```

`tools/release_benchmarks.py` に `--previous-test262 "$previous/test262.json"` を渡すと、合格率と合格数の差、新規合格、合格から外れた件数を掲載します。

## Speedometer 3.1 の公式サイトでの測定

[公式の実行手順](https://browserbench.org/Speedometer3.1/instructions.html)に従い、安定版を使い、他のアプリケーションとブラウザーを終了し、電源と温度を確認します。デスクトップで次のコマンドを実行すると、一時プロファイルで公式サイトを開きます。表示領域の警告があれば調整し、標準設定のまま開始します。測定中はウィンドウを前面に保ち、操作せずに待ちます。表示されたスコア、誤差、環境、バージョンを記録してからブラウザーを閉じます。

```sh
python3 tools/run_speedometer_desktop.py /path/to/hayate
```

開発ビルドやヘッドレス測定の結果は参考値として区別します。

## Speedometer 3.1 の互換性確認

以下は未変更の公式チェックアウトをループバックで配信し、各スイートを独立したプロセスで1回ずつ実行します。標準の20件に加えて既定で無効な12件を含める場合は `--all` を指定します。結果は `results.json` とスイートごとのログに保存されます。途中で失敗したスイートがあっても残りを実行し、最後に終了コード1を返します。ヘッドレス実行で画面への提示は行わないため、ブラウザー間のスコア比較には使えません。

```sh
git clone --depth 1 --branch release/3.1 https://github.com/WebKit/Speedometer.git "$run_dir/speedometer"
CARGO_PROFILE_RELEASE_LTO=false cargo build --locked --release --example speedometer
python3 tools/check_speedometer.py "$run_dir/speedometer" "$run_dir/speed-results" --all
```

### Speedometer の速度測定

`--measure 1` を加えると、最初に標準20スイートを同一ページで1周させ、ページが算出した値を `measurement.json` に記録します。周回数は変更できます。タイムアウトは一括実行が既定で600秒、個別実行が30秒です。所要時間にはプロセスの起動と終了も含みます。個別の値を合成してスコアを推定する処理はありません。一括実行が失敗した場合も個別実行を続けます。

診断ツールの既定値は2秒です。通常のブラウザーと同じトップレベルのコールバック上限を使う場合は `--callback-timeout 6` を指定します。指定範囲は1〜10秒です。上限は対象ページの読み込み後に適用し、各結果とともに保存します。通常のブラウザー設定は変わりません。Test262 の専用ホストでは全 Unicode 文字列を構築できるよう、通常のソース上限を使用している場合の生成文字列上限を UTF-16 で 4 Mi コード単位にしています。

```sh
python3 tools/check_speedometer.py "$run_dir/speedometer" "$run_dir/speed-measured" \
  --all --measure 1 --callback-timeout 6
```

個別の未完走と前回比、標準一括の進捗ログで時間がかかった区間を抽出できます。区間には描画や次のスイートの準備も含まれます。所要時間から点数を推定しません。

```sh
python3 tools/analyze_speedometer.py "$run_dir/speed-measured" --previous "$previous_dir/speed-measured"
```

## リリースノートへの反映

前回比は `--previous-test262`、`--previous-wpt`、`--previous-speedometer` で指定できます。WPT は各 `.summary.json` と同名の `.jsonl` から URL ごとの一致を確認し、追加分を別集計します。Speedometer は同じ上限・周回設定・ビューポートで両回とも完走したスイートの所要時間を比較します。`--normal-speedometer` には同一の実行ファイルとスイート・周回設定で診断用の2秒上限を使った測定ディレクトリを指定します。

測定が完了したら、対象バージョンの変更内容を従来どおり `docs/releases/v<バージョン>.md` に記載し、同じディレクトリに測定結果を生成します。測定日と環境は実行時のものを入力します。WPT の絞り込み条件は生成した表と併せて確認してください。

```sh
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
python3 tools/release_benchmarks.py --test262 "$run_dir/test262.json" \
  --wpt "$run_dir/wpt.summary.json" --speedometer "$run_dir/speed-measured" \
  --date "$(date +%F)" --environment "Linux x86-64・$(LC_ALL=C lscpu | sed -n 's/^Model name: *//p')" \
  --output "docs/releases/v$version.benchmarks.md"
```

検証した Markdown をタグのコミットに含めると、`packaging/release.sh` が変更内容の後に表を追加します。別のファイルを明示する場合は `HAYATE_RELEASE_BENCHMARKS` にパスを設定します。該当するファイルがない場合は未掲載と表示し、別の版の数値は流用しません。Test262 は `test --run-async` で全件実行した新形式のレポートのみ全件と表示します。WPT は URL の選択条件がある場合に選択範囲と表示します。
