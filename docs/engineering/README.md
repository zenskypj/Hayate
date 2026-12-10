# Hayate engineering textbook

This book uses the **Hayate Rust desktop browser** to teach browser internals through code and tests. Work chapter by chapter for foundations, or jump to the concept involved in a problem you are investigating.

The starting point is basic HTML, CSS and JavaScript plus the ability to read Rust. The chapters introduce the networking, graphics and process concepts they need. For operating the browser, start with the [user guide](../guide/README.md).

**How to read a chapter:** from general idea to small example, then to the Hayate implementation and its evidence. General Web semantics and this implementation’s coverage are distinct. Record the build, environment and settings with lab results.

## Part I: From a loaded document to an interactive page

- [The page worker: from a new tab to the first tile](a-01-worker.md)
- [HTML trees and the CSS cascade](a-02-document-cascade.md)
- [From a box to a pixel and back to a node](a-03-layout-paint.md)
- [JavaScript, live DOM mutation and the event loop](a-04-runtime-jobs.md)
- [Navigation, revalidation and the cookie jar](a-05-navigation-cache.md)

## Part II: Browser capabilities and evidence

- [B.1 Pixels, microphone samples and WebRTC](b-01-media-and-graphics.md)
- [B.2 Browser extensions: identity, consent and execution worlds](b-02-extension-capabilities.md)
- [B.3 Profiles, permissions and durable state](b-03-profile-and-permissions.md)
- [B.4 Conformance as a repeatable experiment](b-04-conformance-measurement.md)
- [B.5 From a source revision to a verified release candidate](b-05-release-evidence.md)

## Part III: Labs and reference

- [Lab C1: Find the first broken link in the rendering pipeline](c-01-capstone.md). Measure state and pixels independently using a coordinate click.
- [Lab C2: Write a test that would fail for the right reason](c-02-regression-design.md). Design the right oracle and controls, using cache behavior as the worked example.
- [Reference C3: Browser-engine vocabulary, with the distinctions that matter](c-03-glossary.md). Distinguish URL from origin, document from tab, and capability from API.

## Where to go next

Use the [support map](../platform.md) and the [source map](../architecture.md) as references. Before changing code, also read the [developer workflow](../development.md).

---

[日本語](../../docs-ja/engineering/README.md) · [All documentation](../README.md)
