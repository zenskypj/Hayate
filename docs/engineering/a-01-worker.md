# The page worker: from a new tab to the first tile

**Learning objectives:** trace a tab across two processes; distinguish process startup, navigation completion and visible pixels; choose an observation that narrows down a blank window.

## Start with ownership

The desktop owns the tab strip, the destination of a download and persistent profile operations. The page worker holds the active page and produces viewport tiles. Closing a particular document need not close the window. A GTK button can request a new viewport without receiving the DOM. Conversely, a document must not become the owner of a browser-wide setting. A worker per active tab does not imply a worker per origin or per embedded frame.


~~~text
Desktop                         Page worker
   | <------------------------- Ready { protocol, pid }
   | Open { tab, zoom } ------> |
   | Action(Navigate) --------> | load / parse / layout
   | <------------------------- View { tab, view, ... }
   | Paint { tab, request } --> | rasterize requested viewport
   | <------------------------- Paint { tab, sequence, tile }
~~~


## Why three identifiers?

A tab ID routes a view to its owner. A paint sequence associates pixels with the request that asked for them. An operation ID pairs a storage or cookie request with its answer. Those are different questions: which page, which view of that page, and which outstanding operation? After scrolling, the tab may be unchanged while the requested top offset has moved. Recording only the tab ID loses that distinction.

## Worked trace: why a live process is insufficient

In the process integration test the child announces its PID; this must match the spawned process, not the test runner. Tab 1 opens at 100% zoom and navigates to the internal home page. The completed view has positive page height and **no inline frame bitmap**. The next request asks for 600 × 420 pixels at top 0. Its reply carries sequence 1. Decoded pixels occupy 600 × 420 × 4 = 1,008,000 bytes, and not every pixel is the same. Height could be correct even with broken rasterization; byte count alone would accept a solid blank tile.

## Framing and shutdown

A pipe carries bytes, not Rust objects. The reader takes a four-byte little-endian length and then one JSON payload of that length. End-of-stream before the first header byte is different from losing the rest of a frame. Startup verifies protocol version and expected PID. Closing input in the integration test lets the worker exit. A timeout is not a normal end of stream.

**Diagnostic exercise.** The handshake passes but the window is blank. Look for a completed view, then the matching paint reply, then nonuniform pixels, finally desktop composition. Stop at the first missing observation. An internal page removes external network variability; this test does not establish that the installed GTK window is visible. Use a supported host with normal worker isolation intact.

## Read the implementation

- [src/desktop/engine.rs](../../src/desktop/engine.rs)
- [src/desktop/profile.rs](../../src/desktop/profile.rs)
- [src/desktop/mod.rs](../../src/desktop/mod.rs)
- [tests/engine_process.rs](../../tests/engine_process.rs)

~~~sh
cargo test --test engine_process independent_engine_owns_navigation_and_rasterization
~~~

[日本語](../../docs-ja/engineering/a-01-worker.md)
