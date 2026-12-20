# Architecture and source map

## From a URL to pixels

```text
GTK desktop: tabs, address bar, permission UI, downloads, persistent parent data
       | typed messages over process pipes
       v
Page worker: HTTP/resources → HTML tree → CSS cascade → layout → paint
                    ↕ JavaScript realm, DOM, events, timers and storage
       | paint results and interaction state
       v
GTK desktop composites the viewport and routes input back to the worker
```

1. The desktop selects a tab and sends navigation or input to its page worker. Navigation may be an internal browser page, a fetched HTML document, a supported media type, or a download.
2. The worker resolves resources relative to the document and applies the relevant fetch, embedding and script policies. HTML, CSS and the JavaScript runtime cooperate during parsing. A script can update the DOM; not every mutation requires refetching.
3. CSS selector matching is shared by rendering and DOM selector methods. Layout creates fragment coordinates used for both painted output and interaction. Pango shapes text and Cairo paints; isolated PDF, image and Windows CSS tasks have dedicated paths. Some canvas operations use Vulkan-backed wgpu, separate from the normal page rasterizer.
4. The desktop receives output over the worker protocol. It owns file choosers and the selected download destination; file payloads are streamed to the parent for saving.

## Process, storage and capability boundaries

- GTK starts a worker per active tab and can keep at most one spare for a profile; idle spares expire. Worker startup is kept off the GTK thread. Navigation inside one tab does not imply a new process per origin. Cross-site iframes are not given a dedicated process here.
- On Linux x86-64 the page worker uses Landlock filesystem restrictions with other process limits. On Windows the package uses AppContainer and a bounded Job Object. The general page worker's capabilities differ from those of a specialized decode worker. Required isolation failures are treated as errors, not as permission to parse in the GUI process.
- The normal profile on Linux is `$XDG_DATA_HOME/kaze` (default `~/.local/share/kaze`); on Windows it is `%LOCALAPPDATA%\kaze`. Page-owned settings and databases live under `page-data`. The parent brokers Cookie operations and owns the history/bookmarks, session snapshots, and credential store. Private windows use separate memory-backed state. See [data behavior](privacy.md).
- Site grants bind to a live document. Capture helpers and remote media are managed by the desktop; the worker cannot open a device just because a JavaScript object exists. See [WebRTC](webrtc.md) for the difference between loopback peers and configured TURN.
- Clipboard, downloads and AI connection settings are browser-owned UI actions. The renderer and the browser's chrome (the toolbar and built-in panels) have different responsibilities. A toolbar accessibility label is not evidence of a complete OS accessibility tree for document content.

## Where to read the code

| Path | Responsibility |
| --- | --- |
| [src/main.rs](../src/main.rs), [src/desktop](../src/desktop) | CLI dispatch; GTK state, tabs, settings and OS interactions |
| [src/desktop/engine.rs](../src/desktop/engine.rs), [src/desktop/profile.rs](../src/desktop/profile.rs) | Process startup and message transport; page-owned storage preparation |
| [src/browser](../src/browser) | Loaders, HTTP cache, cookie clients, requests, permissions, media control and internal pages |
| [src/html](../src/html), [src/css](../src/css), [src/layout](../src/layout), [src/raster.rs](../src/raster.rs) | Tree construction, parsing/cascade, layout, hit-testing support and rasterization |
| [src/js](../src/js), [src/extensions](../src/extensions) | JS AST/runtime, DOM/Web API bindings, extension packages and load policies |
| [src/sandbox](../src/sandbox), [src/pdf.rs](../src/pdf.rs) | Process policies, isolated work and PDF raster path |
| [hayate](../hayate), [android](../android) | Python prototype and Android app. Android uses the Rust engine through JNI with its own UI and rendering backend. |

To trace a regression, choose the first place where expected and observed behavior differ: fetch result, tree, computed style, layout box, pixel, input event, or persistence. A worker failure, an API rejection and a valid but different rendering are three separate results.

---

[日本語](../docs-ja/architecture.md) · [Documentation index](README.md)
