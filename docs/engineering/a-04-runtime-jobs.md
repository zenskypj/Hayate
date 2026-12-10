# JavaScript, live DOM mutation and the event loop

**Learning objectives:** distinguish synchronous execution, microtask checkpoints and timer turns; design an ordering assertion; explain why a changed DOM is not proof of a painted frame.

## Follow the object, not just the syntax

Parsing a script yields executable structure; the runtime supplies a realm and host objects. A DOM method bridges JavaScript-visible objects and the document tree. A promise reaction is work to run later, not an operating-system thread for each promise. A timer records a handler and an earliest eligible time. Reading these four operations as if they were ordinary immediate function calls leads to incorrect tests.


~~~text
script → host DOM method → document change
      ├→ promise reaction / observer delivery → microtask checkpoint
      └→ timer registration → later eligible callback → checkpoint
~~~


## Predict the order before running

~~~js
const trace = [];
setTimeout(() => trace.push("timer"), 0);
Promise.resolve().then(() => trace.push("promise"));
trace.push("sync");
~~~

At the end of the synchronous script, only sync has been appended. The resolved promise has scheduled a reaction; it does not interrupt the running statement. A checkpoint drains pending microtask work, adding promise. Running the eligible timer subsequently adds timer. A delay of zero makes the timer eligible, not synchronous. Capture the array at each boundary, not just at a convenient arbitrary delay. In the integration fixture the harness pumps ready timers with a deadline; waiting alone is not the same as running the page scheduler.

## Script and native event boundaries

The native-event regression sets text through a resolved promise in the first script. A second script appends a suffix. The document reads **one:two**, not two followed by one: there was a checkpoint between those scripts. A native click then reaches two listeners. The first queues a microtask appending :first; the second appends :second synchronously. The asserted result on this native path is **one:two:first:second**. Do not generalize this one result to every nesting of script-originated dispatch. Test the dispatch path you actually changed.

## A mutation has two clocks

Writing a class changes the tree; observer delivery is a separate operation. The observer regression registers subtree, child-list, old-value and filtered attribute observations. It enqueues a promise, changes the observed tree, then queues another microtask. The log is promise before / observer / microtask after. The callback receives a batch, not one synchronous call from every setter. A removed descendant and an attribute in another namespace make this a stronger case than toggling a class once. Querying current state alone cannot recover a sequence of old values.

**Lab.** If text is missing, distinguish a script error, a callback not yet pumped, an unchanged node, and stale paint. Record the runtime errors, a trace at checkpoints, then document text. Only after the document agrees should a layout or paint test be the next diagnostic. Pending callbacks must remain reachable while waiting: the timer GC test is a separate axis from correct scheduling. The interpreter imposes limits; an ordering fixture is not a benchmark or a claim of full browser conformance.

## Read the implementation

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

[日本語](../../docs-ja/engineering/a-04-runtime-jobs.md)
