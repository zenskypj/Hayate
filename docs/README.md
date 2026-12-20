# Hayate Browser documentation

This guide describes the Rust desktop browser at the v0.1.93 source baseline. Linux and Windows release packages, the Python prototype, and the [Android app](getting-started.md) are different products for compatibility purposes. A feature marked partial or experimental is not a promise that all websites using the API work.

An index for each audience:

- **[User guide](guide/README.md):** what to choose and click, what to expect, and how to recover. No knowledge of browser internals required.
- **[Engineering textbook](engineering/README.md):** foundations, implementation traces, worked examples and hands-on tests. Start here to change the engine or evaluate evidence.

| I want to… | Read |
| --- | --- |
| Install or try a build, check its checksum, choose the right edition | [Getting started](getting-started.md) |
| Browse, search, manage tabs, save files, or export pages | [Everyday browsing](browsing.md) |
| Understand private mode, cookie deletion or saved passwords | [Privacy, permissions and data](privacy.md) |
| Use capture or try experimental calls | [Media and WebRTC](webrtc.md) |
| Install an extension, register a site app or set up the AI sidebar | [Integrations](integrations.md) |
| See feature-by-feature compatibility and evidence | [Web platform support](platform.md) |
| Trace a navigation, a pixel or a permission request through the code | [Architecture](architecture.md) |
| Build, write fixtures, run tests or prepare releases | [Developer workflow](development.md) |
| Investigate a blank page, failed call or worker startup | [Troubleshooting](troubleshooting.md) |

### Reference and historical material

- [CI and release policy](ci-and-release.md), [network measurements](network-measurement.md), [local diagnostics](unsupported-diagnostics.md), and [release notes](releases/v0.1.93.md).
- [Issue implementation log](issue-implementation.md), [feature review](review-browser-features.md), [web-platform expansion](web-platform-expansion.md), [JavaScript engine review](javascript-engine-review-ja.md), and [historical validation](validation-2026-12-09.md) describe the revisions named in those documents. For current behavior, start with the guides above.
- [Project README](../README.md), [source license](../LICENSE), and [third-party notices](../OPEN_SOURCE_LICENSES.html).

---

[日本語](../docs-ja/README.md) · [Documentation index](README.md)
