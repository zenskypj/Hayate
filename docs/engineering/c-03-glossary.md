# Reference C3: Browser-engine vocabulary, with the distinctions that matter

Use this chapter when a word in a bug report could denote two different things. It is not a list of features promised to work on every site.

## 1. Addressing, content and lifetimes

| Term | What it means in a browser | Do not confuse it with |
| --- | --- | --- |
| URL | Identifies a resource and can include a path, query and fragment. | An origin. The fragment and path can differ while origins remain identical. |
| Origin | For an ordinary HTTP(S) document, scheme, host and effective port; a boundary used by permissions and storage. | A human-recognizable website or a subdomain tree. Cookies have separate eligibility and domain/path rules. |
| Navigation | Replaces or changes the document shown in a browsing context. Some history operations keep the document. | Fetch, which gives script a response without itself selecting a document to show. |
| Document | A particular live page and its associated DOM, script state and style context. | A tab, which may survive several documents. |
| Profile | A configured set of state stores and settings used by a browser. | An individual running page process or the web origin. |
| Session | Scope depends on the feature: a session cookie, a set of open tabs, and sessionStorage have different ownership and lifetimes. | Persistent records or a complete saved JavaScript heap. |
| Capability / grant | A narrowly scoped authorization to act at an owned boundary; it can expire with its document. | A method name on a JavaScript object. An API can exist while an action is denied. |

### Example: reason using the origin tuple, not the address bar label

Start from `https://example.test/one`. `https://example.test/two?x=1#top` has the same origin. `http://example.test/one` changes the scheme. `https://example.test:8443/one` changes the port. `https://sub.example.test/one` changes the host. Matching or not matching the origin is only the first question; the next one is which policy applies to the operation. A permission, HTTP cache variant, CORS check or cookie rule each has its own inputs.

## 2. The drawing and input vocabulary

| Term | Definition | Diagnostic question |
| --- | --- | --- |
| Token | A parser input unit after character-level scanning. | Did the source become the intended sequence of tokens? |
| DOM node | A live element, text, document or other tree object. | Does the intended node exist with the right parent and attributes? |
| Selector | A condition on which elements a rule or query matches. | Did it select the correct node in the current state? |
| Cascade | Rules for choosing the winning declaration among competing ones. | Did a different rule, importance or layer win? |
| Computed style | The property values after the style computation stage; actual painted geometry still follows layout. | Was style correct before geometry was computed? |
| Viewport | The area available for the document display/coordinate system; can differ from the full document and OS window. | Were the test coordinate and the viewport the same? |
| Layout | Calculation of sizes, positions and fragments using DOM, style and layout rules. | Was the element placed where you expected? |
| Rasterization | Converting drawing instructions into pixels. | Is the difference in antialiasing, color, clipping, or actual geometry? |
| Hit testing | Determining what a pointer position intersects and should target. | Does the painted button actually get the click at that coordinate? |
| Invalidation | Indicating that an earlier style, layout or paint result should no longer be reused. | Did a mutation trigger the correct amount of recomputation? |

**Worked distinction:** a selector may match at the right time, yet lose the cascade because a different declaration has precedence. If the computed color is correct but the sampled pixel is not, a competing selector is no longer the first hypothesis: check geometry, clipping, output color, paint ordering and sample position.

## 3. Execution and I/O vocabulary

- **Realm:** a JavaScript execution environment with its own globals and built-ins. A realm is not an OS process. A different global object does not prove process isolation.
- **Task / microtask:** host work such as an event or timer versus work such as a promise reaction that is run at a checkpoint. A pending timer's existence does not imply it already ran.
- **Structured clone / transfer:** copying a supported graph, preserving selected relationships, versus moving ownership of a supported resource. Verify the exact types and surfaces involved. A structured clone is not the same as converting an object to JSON.
- **IPC:** inter-process communication. The sender's intention does not replace receiver-side validation of message type, limits and lifetime.
- **Freshness / validation:** a reusable fresh cached response may avoid the server; an expired response may use a conditional request and reuse its cached body after a 304. Lower transferred application bytes do not always mean fewer requests.
- **Signal / media / playout:** agreeing on how to communicate, transmitting encoded packets, and producing sound or video for the end user. Success at one layer does not show the others worked.
- **Smoke test / conformance test:** the first answers a narrow “can this build start and perform X?” question; the second evaluates specified behavior for identified cases. Neither label substitutes for the actual assertion or version.

## 4. Questions to ask in a real review

1. Is the claim about the Web standard, this version of Hayate, this device, or this particular test? Write down which.
2. Is it a state difference (in memory or persistent), an event difference (ordering/target), or an artifact difference (bytes changed)?
3. Which boundary needs a distinct proof? For example a filesystem restriction and cross-origin DOM isolation do not verify one another.
4. Have you recorded the scope, build, feature flags and one negative case? If not, a different person may be unable to interpret “works.”

Continue with [the hands-on rendering lab](c-01-capstone.md), then [regression design](c-02-regression-design.md). Map these concepts onto [Hayate's source tree](../architecture.md), [diagnostics](../unsupported-diagnostics.md) and [Web platform support](../platform.md).

---

[日本語](../../docs-ja/engineering/c-03-glossary.md) · [Engineering contents](README.md)
