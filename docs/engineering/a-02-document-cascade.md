# HTML trees and the CSS cascade

**Learning objectives:** distinguish source text from the live tree; calculate which declaration wins; test a selector without relying on pixels.

## The document is not its input string

The tokenizer recognizes units of markup. The tree builder makes a document from them. A node ID refers to a node in that document, not a character offset in the HTML. A text node can change after parsing; moving an element changes ancestry without editing the original bytes. Begin a style investigation by finding the target in the parsed document and checking its actual attributes and ancestors. Reading the server response cannot tell you what a script changed afterwards.


~~~text
HTML → tokens → Document / NodeId
CSS  → rules → candidates → matching selectors
                          → winning value per property → computed style
~~~


## A comma is not a specificity bonus

~~~html
<!doctype html><style>
.line, #out { color: red }
.line       { color: blue }
</style><p id="out" class="line">Type sample</p>
~~~

Both members of the first list match. Its strongest matching member is the ID; the later class does not beat it. Now change **only the selector** from #out to #else. The element still matches the first rule through its class. This time the rules tie on specificity, so blue wins by source order. An index that stored the strongest selector written in each list would get the second case wrong.

## Candidate, match, precedence, value

A candidate index narrows work but does not prove a match: an ID hit does not satisfy an additional class in a compound selector. Matching produces eligible declarations. Precedence is compared for each property separately: a rule winning color need not win background. Computation then interprets a chosen value in context. Looking at a shade on screen combines all four decisions. Instead use Cascade::from_document and inspect declarations for the target node as the index tests do.

## Two counterexamples

With named layers declared first, second, the fixture puts an important declaration in each. The **earlier** layer wins: “last rule wins” omits importance and layer ordering. In another fixture uppercase ID and class selectors do not match lowercase values in standards mode, while an uppercase HTML element selector matches the lowercase tag. Removing the doctype changes the ID/class result in that fixture. When reducing a case, preserve doctype, selector list and layer definitions until you know which matters.

**Exercise.** Use #out.required, p as the first selector list without changing the markup. Predict blue: the compound selector fails and the class outranks the type. Add the required class; now predict red. Checking both tests accidental matches as well as missed candidates.

## Read the implementation

- [src/html/tokenizer.rs](../../src/html/tokenizer.rs)
- [src/html/tree.rs](../../src/html/tree.rs)
- [src/css/selectors.rs](../../src/css/selectors.rs)
- [src/css/cascade.rs](../../src/css/cascade.rs)
- [src/css/layers.rs](../../src/css/layers.rs)
- [tests/cascade_index.rs](../../tests/cascade_index.rs)

~~~sh
cargo test --test cascade_index
~~~

[日本語](../../docs-ja/engineering/a-02-document-cascade.md)
