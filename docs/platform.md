# Web platform support in Hayate 0.3.0 Alpha

## What changes for a page

| Try this | Expected behavior | Scope |
| --- | --- | --- |
| Serve two external classic scripts with `defer` and delay the first response | Downloads overlap and the scripts run in document order | [Loading tests](../src/browser/mod.rs) also cover a pending `async` script during DOM readiness. Module evaluation has separate constraints. |
| Place a wide table beside a floated figure | A table that cannot fit beside the figure moves below it | [Layout cases](../tests/layout.rs) cover the available width and wrapping captions. Complex table layout remains partial. |
| Animate a pseudo-element while the rest of the page stays still | The desktop worker compares rendered pixels and sends a changed rectangle when it is small | [Paint tests](../src/desktop/engine/damage.rs) check offsets and alpha. Large changes or a missing base frame require a complete image. |
| Scroll or zoom while a script runs | GTK can move or scale the last completed image before a new layout arrives | [Busy page test](../tools/smoke_busy_page.py). Script callbacks on the page can still wait for the current task. |

## Feature map

Each row describes a tested path and its limits. For test coverage and measurement conditions, see the [0.3.0 verification notes](releases/v0.3.0.benchmarks.md).

| Area | Working subset in the Rust desktop | Boundaries and entry point |
| --- | --- | --- |
| HTML, text, SVG/images and frames | HTML document/fragment parsing and recovery, XHTML rendering, encoding detection, forms, same-origin legacy frames, iframe viewport and basic scrolling; PNG/JPEG/GIF/WebP and SVG paths | No XHTML script execution or external entities; script disabled for sandboxed/srcdoc frames in the described path. See [HTML](../src/html), [frames](../src/browser/frames.rs), [resources](../src/resources.rs). |
| CSS and fonts | Selectors including `:has()` and structural selectors; cascade layers, custom properties, supports/media queries, colors/math, Web fonts, partial Grid/Flexbox/tables, sticky, selected animation/transition properties | CSSOM and layout are subsets; some standards combinations are unimplemented. Web fonts are scoped and bounded, cross-origin fonts need CORS. See [CSS](../src/css), [layout](../src/layout), [fonts](../src/browser/web_fonts.rs), [details](web-platform-expansion.md#css). |
| ECMAScript | AST evaluation; closures, classes, BigInt, symbols, collections, Promise/microtasks, async functions/generators, modern array and numeric routines, standard-library subsets including Intl and Temporal | Not full strict-mode, early-error, regex or Intl conformance. ES modules include dynamic import and a basic import map, not top-level await or full scopes. See [runtime](../src/js/runtime) and [engine measurements](javascript-engine-review-ja.md). |
| Temporal | ISO date and time constructors, `PlainYearMonth`, `PlainMonthDay` and `ZonedDateTime`. Calendar-day and elapsed-hour arithmetic account for daylight saving changes. | ISO calendar only. Zoned operations use Jiff’s date range and support IANA names and fixed offsets. Formatting options and locale support are partial. See [Temporal tests](../tests/javascript_temporal.rs). |
| DOM, events and scripting | Node/Element mutations, selectors, input events, History API, basic Selection/Range, forms, workers and messages, structured clone for supported types | Slot assignment and Shadow DOM layout are not complete. Structured clone support differs by channel; do not assume every host object or transferable works. See [DOM tests](../tests/javascript_dom_interfaces.rs) and [structured clone](../src/js/runtime/structured_clone.rs). |
| Fetch, XHR and WebSocket | Fetch status/headers, text/JSON and bounded binary bodies; CORS and preflight caching; aborts; XHR subset; WebSocket text/binary and close handshake | Do not expect network response streaming or Fetch `no-cors`. WebSocket is independent of WebRTC. See [Fetch runtime](../src/js/runtime/fetch.rs), [network](../src/browser/fetch), [WebSocket](../src/js/runtime/websocket.rs). |
| Storage and timing | Origin-scoped Web Storage, cookies managed by the parent; user timing marks/measures and some navigation fields | Do not assume cross-worker storage events, complete Resource Timing or PerformanceObserver. See [storage](../src/browser/storage.rs), [timers](../src/js/runtime/timers.rs), [privacy](privacy.md). |
| Graphics and PDF | Canvas drawing; WebGL/2 clear, scissor and readback, a limited WebGL2 shader/draw path; WebGPU compute, transfers and simple drawing; existing PDF rasterization | GPU-backed paths need a Vulkan adapter; texture and vertex paths are not comprehensive. PDF viewer has no text selection or password UI. See [WebGL](../src/js/runtime/webgl.rs), [WebGPU](../src/js/runtime/webgpu.rs), [PDF](../src/pdf.rs). |
| Binary, streams, crypto and WASM | Typed buffers, encoding, document readable/writable/transform streams, a Web Crypto subset, Wasmi numeric exports | DOM streams do not imply streaming Fetch. WASM boundaries do not cover general host imports or full JS memory/table/global interop. See [streams](../tests/streams_platform_expansion.rs), [crypto](../tests/javascript_crypto_policy.rs), [WASM](../src/js/runtime/wasm.rs). |
| Media, device permissions and RTC | Browser permission UI; platform capture, preview and WAV recording; limited WebRTC and separate socket paths | RTC off by default, supported codecs and relay only per guide; no assurance for Zoom/Meet/other services. Site-app registration does not include working Service Workers. See [media](webrtc.md), [site apps](integrations.md). |

The HTTP resource body cap is 64 MiB; Fetch has a 32 MiB per-body cap and delivery accounting at tab level. The in-memory HTTP cache has separate limits and excludes sensitive response/request cases. These limits are not a proof that total renderer memory never exceeds a single budget. For how regression tests are counted, see [Developer workflow](development.md).

---

[日本語](../docs-ja/platform.md) · [Documentation index](README.md)
