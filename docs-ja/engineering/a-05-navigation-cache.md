# ナビゲーション、再検証、Cookie ジャー

**到達目標：** ページへの移動とネットワーク上の一往復を区別する。新鮮な応答、再検証が必要な応答、保存しない応答のリクエスト数を導き、応答再利用、Cookie の状態、スクリプトの読み取り権限を切り分ける。

## 一つの URL に三つの問いがある

ナビゲーションは文書を取得して表示する要求であり、新しい応答本文の転送なしに完了することもある。HTTP キャッシュは「今そのまま使えるか、サーバーに確認するか」を、Cookie ジャーは「このリクエストにどの状態を添えるか」を決める。Fetch にはさらに「呼び出し側がこの応答を読んでよいか」という判断がある。URL が同じでも三つの答えが同じとは限らない。結合試験がサーバーで見た通信と、文書の内容とを別に検査する理由はそこにある。


~~~text
navigation → lookup → fresh ─────────────────────────────→ retained body
                   └→ validator → conditional request → 304 → retained body
                   └→ no usable response → fetch body → document
cookie jar → request headers                    response → cookie processing
~~~


## ローカル試験サーバーの通信回数を導く

試験は二つのパスにそれぞれ三回移動し、毎回タイトルと本文の保持を確認する。/fresh は後続の移動まで十分新鮮なので、ページ読み込み三回に対しサーバーへの要求は **一回**。/etag の一回目には no-cache と ETag が付く。no-cache は「保存するな」ではない。二回目は If-None-Match を送り、サーバーは 304 と新しい有効期間を返す。本文は保存済みのものを使い、三回目はまだ新鮮だ。結果は読み込み三回、要求 **二回**。304 の本文が空であっても、空のページを表示せよという指示ではない。

| この移動で見るもの | 新鮮なキャッシュ | 再検証に成功 |
|---|---|---|
| 通信上の要求 | なし | 条件付き要求あり |
| 新しい本文の転送 | 不要 | 不要 |
| 表示する本文 | 保存済み | 保存済み |
| 確認する証拠 | 要求数 | 検証子・状態コード・保持された文字列 |

## 同じ「二回通信」でも理由が違う

no-store の試験先を二回訪問すると、どちらもサーバーに到達する。Cookie を設定する別の試験先も、有効期間を指定しているのに二回とも到達する。前者は保存禁止の指示、後者は Cookie を設定する応答を Hayate が保守的に扱う経路だ。ただし後者の二回目のリクエストには **session=private が付く**。本文を再利用しないことは、受け取った Cookie を保存しなかったことにはならない。「通信が二回」だけで説明を終えず、リクエストヘッダーも確認する。

## 文書の状態と Fetch の判断を分ける

ユーザーに別の文書を表示することと、ページ内 JavaScript に別オリジンの本文を渡すことは同じではない。結合試験では先行する Fetch の結果があっても、現在の資格情報付き CORS 判断を省かないことを調べる。また、状態を変える POST の後でリダイレクトする例では、先に保存した新鮮な表現によって変更結果が隠れないことを確認する。この二例からキャッシュ無効化の全仕様を推定してはいけない。実装上のメソッド、対象 URL、検索経路を個別に追おう。

**実習：** 「再読み込みが速い」を調べるなら、時間だけでなく移動回数、要求数、条件付き要求数、転送した本文バイト数を取る。付属のループバックサーバーを使い、比較する実験間では Network を作り直す。回数に加えて同じ本文が残ったかも見る。速い空ページでは合格させない。Cookie の不一致なら、想定スコープと、観測が通信ヘッダーかスクリプトの getter かを明記する。回帰試験は架空の Cookie で足り、実プロファイルの中身は不要だ。

## 実装を追う

- [src/browser/mod.rs](../../src/browser/mod.rs)
- [src/browser/fetch.rs](../../src/browser/fetch.rs)
- [src/browser/cache.rs](../../src/browser/cache.rs)
- [src/browser/fetch/cors.rs](../../src/browser/fetch/cors.rs)
- [src/browser/cookies.rs](../../src/browser/cookies.rs)
- [src/browser/cookies/persistence.rs](../../src/browser/cookies/persistence.rs)
- [tests/http_cache.rs](../../tests/http_cache.rs)

~~~sh
cargo test --test http_cache fresh_navigation_avoids_transport_and_revalidation_reuses_the_document
cargo test --test http_cache no_store_and_cookie_responses_are_never_reused
~~~

[English](../../docs/engineering/a-05-navigation-cache.md)
