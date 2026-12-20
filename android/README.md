# Hayate for Android

Android 8.0 以降の arm64-v8a / x86_64 用ブラウザです。ページの取得、HTML / CSS 解析、JavaScript 実行、レイアウト、ヒットテストはリポジトリ本体の Rust コードで行います。Android の Paint で文字幅を計測し、Canvas にページを描きます。WebView は使用しません。

## スマホでの操作

| 操作 | 動作 |
| --- | --- |
| 左端から右へ、右端から左へスワイプ | 履歴を戻る・進む。Android のシステムジェスチャーが優先される端末では、端から少し内側で始められます |
| ページ先頭で下へ引いて離す | 再読み込み |
| 下部バーを左右にスワイプ | 隣のタブに切り替え |
| 下部のタブ数をタップ | タブの一覧、切り替え、閉じる、直近に閉じたページを開き直す（最大10件、起動中のみ） |
| リンクを長押し | 新しいタブで開く、URLをコピー、共有 |
| リンク以外を長押し | ページ操作メニュー |
| ピンチ・ダブルタップ | 1〜5倍の範囲で拡大・縮小 |

アドレス欄は初期状態で下部にあり、「設定」で上部に移せます。「設定」の「スワイプ操作」でページ移動、引き下げ更新、下部バーのスワイプをまとめて切り替えられます。拡大中と複数の指での操作中はページ移動・更新を抑止します。

端末幅に合わせてページを表示し、横にはみ出した部分は左右にスクロールできます。横にスクロールできるページでは左右端からの履歴移動を止めます。viewport 指定がなく大きな固定幅の要素があるページは、広い幅で再配置して縮小します。

## 使い方

- 「メニュー → 設定 → 標準ブラウザに設定」から Hayate を選択します。Android 8・9 では端末の「標準アプリ」からブラウザを選びます。設定後は同じ項目から端末の設定を開けます。

- アドレス欄は URL と検索語の両方に対応します。ホームの「Hayate ホームをエンジンで開く」で内部ページを開けます。
- 入力中のアドレス欄には端末上のブックマークと履歴から候補を表示します。履歴・ブックマークはタイトルと URL で検索でき、個別に削除できます。
- 「ページ内検索」で描画した文字列を検索して、前後の一致に移動できます。最大2,000件で、強調表示は描画単位です。画像内や複数の描画単位に分かれた文字列は見つからない場合があります。
- タップでリンクや入力欄を操作します。拡大はピンチまたはダブルタップです。入力内容は「入力」で反映し、「入力して送信」でフォームを送信します。
- メニューからテキスト表示、共有、ブックマーク、履歴、デスクトップ版表示を選べます。「設定」でタブの URL の復元とテキスト表示の文字サイズを変更できます。復元は初期状態でオフです。
- 選択欄は複数選択に対応します。ファイルの添付は Android のファイル選択画面から1件、最大8 MiBです。標準ポートの HTTPS ページでは端末の自動入力サービスに対応する入力欄を通知します。
- 動画・音声要素をタップすると、対応する HTTP(S) ファイルを Hayate が取得し、端末のプレーヤーで再生します。取得完了まで待つ必要があります。上限は256 MiBで、再生できる形式は端末によって異なります。
- ダウンロードは Android の保存先選択画面を使います。一時的にアプリのキャッシュにもファイルと同じ容量が必要です。
- 通信保護は `src/android/filters.txt` の内蔵リストを使います。件数はプロセスの起動後に内蔵ルールがブロックした通信の合計です。履歴とサイトデータの削除時にもリセットします。
- 「拡張機能」に対応ストアの掲載ページの URL を入力します。本体のパッケージ検証を経て、権限を確認してから追加します。拡張機能の変更後は対象ページを再読み込みしてください。

## ビルド

JDK 21、Android SDK 36、NDK 27.3.13750724、リポジトリで指定した Rust と cargo-ndk が必要です。SDK の場所は `ANDROID_HOME` または `android/local.properties` の `sdk.dir` で指定します。

```sh
cd android
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --locked
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" "ndk;27.3.13750724"
./gradlew :app:testDebugUnitTest :app:lintDebug :app:assembleDebug :app:assembleDebugAndroidTest
./gradlew :app:assembleRelease
```

Gradle の preBuild が `build-engine.sh` を実行します。Cargo はリポジトリの target 以下の mobile プロファイルを再利用します。

| 成果物 | 用途 |
| --- | --- |
| `app/build/outputs/apk/debug/app-debug.apk` | 開発用署名付き APK |
| `app/build/outputs/apk/release/app-release-unsigned.apk` | 配布用の署名が必要な APK |
| `app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk` | エンジンの端末テスト |

## 端末テスト

テスト用の Android 端末で実行します。端末内のループバックサーバーと一時プロファイルを使い、ページ取得、JavaScript、CSS の描画結果、リンクの長押し先とタップ、フォーム送信、拡張機能一覧の取得、URL 制限とデータ削除を確認します。

```sh
adb install -r -t app/build/outputs/apk/debug/app-debug.apk
adb install -r -t app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w jp.kaze.browser.test/jp.kaze.browser.ui.EngineSmoke
```

## 実装範囲

- `src/android/mod.rs` が JNI とタブごとの Page を管理します。DOM 操作は単一のワーカースレッドで直列化します。長い通信が他のタブの読み込みを遅らせる場合があります。
- `src/android/raster.rs` の描画命令を `NativeEngine.kt` が Picture に記録し、`NativePage.kt` がスクロールとズームに合わせて再生します。描画データはおおむね 32 MiB、ボックスの深さは 256 を上限とし、大きなページでは画像や末尾が欠ける場合があります。
- システムフォントとページごとの Web フォント（TTF / OTF / WOFF / WOFF2）を使用します。Web Audio の PCM 出力には AAudio を使用します。
- CSS の一部の描画効果、ページ内の動画再生、MSE・DRM・HLS・WebRTC、拡張機能の専用 UI、独自のパスワード保管は未対応です。サイトや拡張機能によっては正しく動きません。
- ページはアプリと同じプロセスで実行されます。デスクトップ版のワーカープロセス分離は移植していません。公開配布前に端末別の検証とセキュリティレビューが必要です。
