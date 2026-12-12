# Test262 と WPT の全件検証

Linux 上で公式コーパスの全件を列挙し、テストの variant ごとに結果を記録できます。実行のたびに新しいディレクトリへ公式リポジトリを取得し、リビジョンを保存してください。必要な Python パッケージは Test262 が PyYAML、WPT が Pillow です。WPT のローカル配信とフォント検証には C コンパイラーと Fontconfig も使います。

```sh
run_dir=$(mktemp -d)
git clone --depth=1 https://github.com/tc39/test262.git "$run_dir/test262"
git clone --depth=1 https://github.com/web-platform-tests/wpt.git "$run_dir/wpt"
git -C "$run_dir/wpt" rev-parse HEAD > "$run_dir/wpt.revision"
cargo build --locked --example test262 --example wpt_probe
python3 tools/check_js.py "$run_dir/test262" test --run-async --jobs 4 \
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
python3 tools/check_wpt.py "$run_dir/wpt-manifest.json" target/debug/examples/wpt_probe \
  "$run_dir/wpt/tools/certs/cacert.pem" "$run_dir/fonts.conf" "$run_dir/loopback.so" \
  "$run_dir/wpt.jsonl" "$run_dir/wpt.revision" --jobs 8
```

WPT は結果を JSON Lines で逐次書き込み、開始時に実行条件のハッシュを記録します。同じ条件での再開には、新しい出力先と `--resume-from` で前回の JSON Lines を指定します。全項目の処理後に `wpt.summary.json` を生成します。公式の testharness、WPT に含まれる Test262 ラッパー、描画比較、クラッシュテストの各 URL を処理します。手動評価、アクセシビリティの OS 検査、WebDriver、印刷比較、未対応の通信やテストドライバーを必要とする項目には未対応と理由を記録します。描画比較は 800 × 600 ピクセルのビューポートを使います。`--match` は部分一致、`--match-regex` は正規表現で variant を選べます。`--kind` を組み合わせると種別でも絞り込めます。

WPT 同梱の Test262 では、公式の判定結果を子フレームから親フレームに渡す部分にメッセージ中継を使います。子フレームで例外が記録されている状態でラッパーが成功を返した場合は、ハーネスエラーとして記録します。
