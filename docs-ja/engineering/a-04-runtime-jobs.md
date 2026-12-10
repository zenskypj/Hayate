# JavaScript・生きた DOM・イベントループ

**到達目標：** 同期実行、マイクロタスクのチェックポイント、タイマーの実行機会を区別する。順序を検証する試験を書き、DOM の変化が描画完了を意味しない理由を説明する。

## 構文だけでなく処理の持ち主を見る

スクリプトを解析すると実行用の構造ができる。実行環境はレルムとホストオブジェクトを提供し、DOM メソッドは JavaScript から見えるオブジェクトと文書ツリーをつなぐ。Promise のリアクションは後で実行する仕事であって、一つずつ OS スレッドを起こす仕組みではない。タイマーはハンドラーと「この時刻以降なら候補」という時刻を記録する。これらをすべて即時の関数呼び出しとして読むと、試験で待つべき場所を間違える。


~~~text
script → host DOM method → document change
      ├→ promise reaction / observer delivery → microtask checkpoint
      └→ timer registration → later eligible callback → checkpoint
~~~


## 実行前に順番を予測する

~~~js
const trace = [];
setTimeout(() => trace.push("timer"), 0);
Promise.resolve().then(() => trace.push("promise"));
trace.push("sync");
~~~

同期スクリプトの末尾で入っているのは sync だけ。解決済み Promise はリアクションを予約するが、実行中の文に割り込まない。チェックポイントで待機中のマイクロタスクを処理すると promise が加わる。その後、実行可能なタイマーを動かすと timer が加わる。遅延 0 は候補になるという意味で、同期実行ではない。適当な秒数待って最後の配列だけを見るより、境界ごとの値を取ろう。結合試験のハーネスは期限を設けてタイマーを駆動する。待つこととページのスケジューラーを動かすことは異なる。

## script の境界とネイティブ入力の境界

ネイティブイベントの試験では、最初の script にある解決済み Promise が文字を設定し、二番目の script が接尾辞を加える。結果は **one:two**。一つ目の反応が二つ目のスクリプトより先に実行されている。さらにクリックを与えると最初のリスナーは :first を追記するマイクロタスクを予約し、二番目は同期的に :second を追記する。このネイティブ経路の期待値は **one:two:first:second**。スクリプトからイベント発火を入れ子にした場合まで一般化せず、変更した経路そのものを検査しよう。

## 変更と通知には別々の時計がある

クラスを書き換えるとツリーは変わる。一方、変更監視の通知は別の操作だ。試験は部分木・子リスト・旧値・属性フィルターを登録し、Promise を予約してからツリーを変更し、その後に別のマイクロタスクを積む。順序は promise before / observer / microtask after。コールバックは変更のまとまりを受け取るので、すべての setter から一回ずつ同期的に呼ばれるわけではない。取り外された子孫と別名前空間の属性も含むため、一度クラスを変えるだけより厳密な例だ。現在値だけを読んでも旧値の並びは復元できない。

**実習：** 表示文字が欠けたら、スクリプトエラー、未実行のコールバック、変化していないノード、古い描画を分離する。ランタイムのエラー、境界での記録、文書の文字列を順番に見る。文書が合って初めてレイアウトや描画を疑う。待機中のコールバックを GC が回収しないことも必要で、タイマーの GC 試験は順序と別の検査だ。インタープリターには実行上限があり、順序試験は速度比較や完全な標準準拠を示すものではない。

## 実装を追う

- [src/js/parser.rs](../../src/js/parser.rs)
- [src/js/runtime/dom.rs](../../src/js/runtime/dom.rs)
- [src/js/runtime/events.rs](../../src/js/runtime/events.rs)
- [src/js/runtime/promises.rs](../../src/js/runtime/promises.rs)
- [src/js/runtime/timers.rs](../../src/js/runtime/timers.rs)
- [src/html/tree/observers.rs](../../src/html/tree/observers.rs)
- [tests/javascript.rs](../../tests/javascript.rs)

~~~sh
cargo test --test javascript html_scripts_and_native_events_reach_microtask_checkpoints
cargo test --test javascript page_timers_run_after_microtasks_and_intervals_can_clear_themselves
cargo test --test javascript mutation_observers_batch_dom_changes_in_microtask_order
~~~

[English](../../docs/engineering/a-04-runtime-jobs.md)
