# メディア収録と実験的な WebRTC

ローカル収録と通話は別です。信頼する HTTPS ページでは、WebRTC を有効にしなくてもマイク・カメラの利用を要求できます。カメラは `video.srcObject` のプレビュー、マイクは WAV 録音の経路があります。自分の映像が見えるだけでは通話は成立していません。アドレスバーのサイト情報で許可先を確認し、収録中のインジケーターを押すと停止できます。

| モード | 試せる範囲 | 必要なもの |
| --- | --- | --- |
| ローカル収録 | 管理下のページでプレビューや短い録音 | 対応する Linux／Windows の収録環境、OS とサイトの許可 |
| 同一端末の WebRTC | 指定オリジンで SCTP データチャネルやローカルのメディア経路を試験 | 数値ループバックの正確なオリジン、同じブラウザープロファイル |
| 管理対象 WebRTC | PCMU モノラル音声と H.264 Baseline 映像 | 許可した HTTPS オリジン、双方が使う指定 TURN リレー |

## デバイスを使わずループバック試験

テストサーバーの正確なオリジンが `http://127.0.0.1:8787` なら、Hayate を起動する環境に `KAZE_RTC_LOOPBACK_ORIGIN=http://127.0.0.1:8787` を設定します。実際のポートを指定してください。この例の数値オリジンは `localhost` とは別です。設定を外して再起動すると既定の状態に戻ります。実験的な Peer API は既定では公開しません。Linux でビルド後、既存の合成テストを実行できます。

```sh
python3 tools/test_rtc_desktop_loopback.py target/debug/hayate --cross-tab
python3 tools/test_rtc_desktop_loopback.py target/debug/hayate --disabled
```

先に別々の2タブでデータ交換を確認し、後に機能を有効化しない場合は API がないことを確認します。どちらも実機のマイク・カメラは開きません。

## 管理対象の TURN を設定

ブラウザーを動かす各端末で、`KAZE_RTC_MANAGED_CONFIG` にローカル JSON の絶対パスを指定します。ページ用プロファイル、リポジトリ、共有フォルダー、ログには置かず、Linux は 0600、Windows は私的な ACL でアクセスを絞ります。

| キー | 内容 |
| --- | --- |
| `site` | HTTPS オリジンそのもの。末尾スラッシュやパスは付けない |
| `listener` | TURN 受け口の公開 IPv4 数値アドレス1個と UDP ポート |
| `first_port`、`last_port` | 同じリレー IP で使う割り当てポートの両端。両方 1024 以上 |
| `username`、`credential` | その環境の TURN 認証情報。ページ、SDP、メディアログに渡さない |

管理できるリレーを使い、双方がそのリレーで割り当てを取得します。ICE 候補が集まり終わった **完全な** offer／answer をサイト経由で交換します。任意の trickle ICE、ページが指定した STUN／TURN、直接接続や別のアドレスは想定しません。管理対象モードはループバックより優先され、音声・映像のみで SCTP は無効です。設定の変更・削除後は再起動します。受信音声を再生するには受信タブ内をクリックします。パケットの到着だけでは再生デバイスを開きません。

## デバイス・実装・検証範囲

Windows x64 では同梱 Media Foundation の収録・コーデックと WinMM の再生を使い、システム FFmpeg は不要です。先頭に列挙されたデバイスを使い、選択画面はありません。Windows N などは [Windows の収録資料](../docs/windows-media-capture.md)を参照。Linux x86-64 ではシステムの FFmpeg と Bubblewrap を使って映像を隔離処理し、音声再生はローカルの PulseAudio 互換サーバーと `paplay` を使います。必要な分離を確立できないとき、コーデックは動作しません。

[文書別 RTC ホスト](../src/browser/rtc_document.rs)と[通信処理](../src/browser/rtc.rs)は親にあります。収録許可は現在の文書に紐づき、処理するメッセージやフレームには上限があります。[リレー設定](../src/browser/rtc_managed.rs)はページから分離され、[リレー通信](../src/browser/rtc_relay_runtime.rs)は設定した受け口だけに限定されます。Simulcast、任意のコーデック、会議サービス全般との相互運用は対応範囲外です。

v0.1.92 では、合成音声・映像を隔離 TURN で通し、ローカル映像の描画・別タブ通信・両 OS の配布物の起動と描画を確認しました。実機のマイク・カメラ、公開環境のリレー、市販の会議サービスでの通話を確認したわけではありません。

---

[English](../docs/webrtc.md) · [目次](README.md)
