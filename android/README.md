# Hayate for Android

Hayate のモバイル版（APK）。現時点では **UI シェル + Android WebView のレンダリング** で、
タブ・アドレスバー・ホーム・設定（デスクトップ版サイト切り替え）まで動く状態です。
最終形は Rust エンジン（`../src`）を JNI 経由で載せ替え、uBlock Origin などの
MV2 拡張をそのまま使えるフル機能版にします。

## ビルド

```sh
cd android
./gradlew assembleDebug        # app/build/outputs/apk/debug/app-debug.apk
```

必要なもの:

- JDK 21（`JAVA_HOME` を 21 に向ける。JDK 25 では Kotlin 2.1 / AGP 8.13 が起動しない）
- Android SDK（`local.properties` の `sdk.dir`、compileSdk 36）
- Gradle 8.13（wrapper 同梱）

依存は Gradle キャッシュから解決します。オフラインで足りない場合は初回だけオンラインで
`./gradlew assembleDebug` を実行してください。

## 構成

| ファイル | 役割 |
| --- | --- |
| `app/src/main/java/jp/kaze/browser/MainActivity.kt` | エントリポイント。`enableEdgeToEdge()` と Compose のセットアップ |
| `ui/BrowserApp.kt` | アドレスバー、タブストリップ、ホーム、下部ツールバー、メニューシート |
| `ui/BrowserState.kt` | タブモデルと WebView プール。URL 正規化（入力が URL か検索語か）もここ |
| `ui/Theme.kt` | Hayate のダーク/ライト配色とタイポグラフィ |
| `ui/PageSurface.kt`（未作成） | 将来のエンジン描画サーフェス。現在は `BrowserApp.kt` 内の `PageSurface` が WebView をホスト |

`PageSurface` は「タブごとのビューを親コンテナへ付け替える」だけの薄い層にしてあるので、
Rust エンジンの `SurfaceView`（RGBA フレーム + 入力イベント）に差し替えるときも UI 側は
触らずに済みます。

## エンジン統合の計画

1. **JNI ブリッジ** (`android/app/src/main/cpp/kaze_jni.c`)
   - `hayate_engine_create(width, height) -> handle`
   - `hayate_engine_load(handle, url)`
   - `hayate_engine_render(handle, buffer)`（RGBA8888、`Surface` の `lockCanvas` か `ImageReader` へ）
   - `hayate_engine_pointer(handle, x, y, action)` / `hayate_engine_scroll` / `hayate_engine_key`
   - `hayate_engine_tab_new/close/select`
2. **Rust ターゲット** (`aarch64-linux-android`, `x86_64-linux-android`)
   - NDK の clang を linker に指定し、`rusqlite`（bundled）と `ring` をクロスビルド
   - 現在の描画は Cairo/Pango を FFI で叩くため、Android では
     (a) Cairo/Pango/fontconfig を NDK でビルドして同梱する、または
     (b) `tiny-skia` + `rustybuzz` ベースのポータブル描画バックエンドを追加する
     のどちらかが必要。エンジン側は (b) の方が配布が単純。
3. **拡張機能**
   - 既存の `src/extensions.rs`（MV2 の background / content script / webRequest）を
     そのまま使う。uBO は `webRequest` のブロックと cosmetic filter が中心なので、
     モバイルでも API 追加なしで動く見込み。
   - ストレージは Android の `filesDir` を `Profile` のルートに渡す。
4. **UI**
   - タブは Compose、ページはエンジンの `SurfaceView`。スクロール・ピンチ・長押しは
     エンジンのヒットテストに座標を渡す（`--probe-url --click` で検証済みの経路）。
5. **配布**
   - `assembleRelease` + 署名。ABI は `arm64-v8a` を主、エミュレータ用に `x86_64`。

## 既知の制限（このスキャフォールド）

- レンダリングは WebView。uBlock Origin などの拡張は **まだ動かない**（エンジン統合後）。
- 履歴・ブックマーク・ダウンロード・パスワード保管は未実装（メニューに枠だけ）。
- エミュレータ/実機での表示確認は未実施（このホストに emulator バイナリとシステムイメージがない）。
- APK は debug 署名のみ。