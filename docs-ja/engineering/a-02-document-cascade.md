# HTML ツリーと CSS カスケード

**到達目標：** HTML ソースと生きたツリーを区別する。宣言の勝者を計算し、画面に頼らずにセレクターを試験できるようにする。

## ツリーは入力文字列ではない

トークナイザーはマークアップを単位に分け、ツリー構築器はそれを文書にする。ノード ID はその文書中のノードを指すのであって、ファイル内の文字位置ではない。解析後にテキストが変わることも、入力バイトを変えずに要素が移動して祖先が変わることもある。スタイルを調べるときは解析後の文書で対象を引き、現在の属性と祖先を確認する。サーバーの応答を読み直しても、その後にスクリプトが変えた状態までは分からない。


~~~text
HTML → tokens → Document / NodeId
CSS  → rules → candidates → matching selectors
                          → winning value per property → computed style
~~~


## コンマでつないだだけでは詳細度は上がらない

~~~html
<!doctype html><style>
.line, #out { color: red }
.line       { color: blue }
</style><p id="out" class="line">Type sample</p>
~~~

対象は最初のリストの両方に一致する。その中で最も強いのは ID なので後ろのクラスには負けない。対象を変えず、**セレクターだけ**を #out から #else に変える。最初の規則にはクラスで一致するが、二番目と同じ詳細度になり、後の青が勝つ。リスト内に書かれた最強のセレクターを無条件で記録する索引なら、二回目で誤答する。

## 候補・一致・優先順位・値を分ける

候補索引は作業量を減らすが、一致の証明ではない。ID が合っても複合セレクターに必要なクラスがなければ不一致だ。一致した宣言の中で、プロパティごとに勝者を選ぶ。文字色で勝った規則が背景色でも勝つとは限らない。その後、選ばれた値を文脈の中で計算する。画面上の色だけ見ると四段階が一つに潰れる。索引試験と同じく Cascade::from_document を使い、対象ノードの宣言の値トークンを調べれば前半だけを検査できる。

## 手元に残したい反例

名前付きレイヤーを first, second の順に宣言し、両方に重要宣言を置く試験では、**先の**レイヤーが勝つ。「後勝ち」と覚えるとレイヤーと重要度の比較が抜ける。別の試験では標準モードで大文字の ID・クラスセレクターは小文字の値と一致しないが、大文字の HTML 要素セレクターは小文字のタグに一致する。その例から doctype を抜くと ID・クラスの結果が変わる。問題を縮めるときは役割が分かるまで doctype、リスト、レイヤー宣言を残そう。

**演習：** 最初のリストを #out.required, p に置き換え、要素は変えない。ID 付きの側は一致せず、型より後ろのクラスの方が強いので青になる。要素に required クラスを加えれば赤になる。両方試せば一致の取りこぼしだけでなく、誤った一致も検出できる。

## 実装を追う

- [src/html/tokenizer.rs](../../src/html/tokenizer.rs)
- [src/html/tree.rs](../../src/html/tree.rs)
- [src/css/selectors.rs](../../src/css/selectors.rs)
- [src/css/cascade.rs](../../src/css/cascade.rs)
- [src/css/layers.rs](../../src/css/layers.rs)
- [tests/cascade_index.rs](../../tests/cascade_index.rs)

~~~sh
cargo test --test cascade_index
~~~

[English](../../docs/engineering/a-02-document-cascade.md)
