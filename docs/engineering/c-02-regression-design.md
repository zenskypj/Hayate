# Lab C2: Write a test that would fail for the right reason

The aim of a regression test is to protect a contract, not to reproduce a particular source line. Choose the smallest test level that still exercises the boundary whose behavior you are changing. Then add a second, independent observation if that first level could pass while the feature remains broken for a user.

## 1. State the contract with a failing counterexample

Make four items explicit:

1. **Initial state:** document or profile, target origin, build, optional flags.
2. **Stimulus:** the actual input or action; distinguish user click from script call, navigation from Fetch, and an installed executable from a compiler output.
3. **Oracle:** the value, event sequence, request count or pixel the test asserts.
4. **Counterexample:** another path that must not cause the same observation.

For a DOM mutation, “`querySelector` exists” is not an oracle. A useful oracle is “the first child is the inserted node, its owner document is correct, and the old collection did or did not change according to that collection's liveness.” For a cache, “the page text still looks right” is not an oracle for reduced HTTP traffic. For a permission, “a Boolean was returned” does not show that a real grant existed or that an operation stopped after revocation.

## 2. Worked example: two valid reasons for the same page text

Consider a fresh cache entry containing a 200 response and an expired entry with an ETag. Both can yield the same document body without transmitting a new body from the server. Their traces differ:

| Request stage | Fresh cached entry | Expired ETag entry with unchanged representation |
| --- | --- | --- |
| First load | GET → 200 and body | GET → 200, ETag and body |
| Second load | No necessary transport for a reusable entry | Conditional GET with `If-None-Match` → 304 |
| New application body bytes on second load | 0 | 0 |
| Text shown | Stored document | Stored document reused after revalidation |
| What the server can attest | Received one GET | Received two GETs, one conditional |

A test that observes only the rendered title or counts only new body bytes cannot distinguish these paths. [The Hayate cache fixture](../../tests/http_cache.rs) records requests, headers and body bytes, and uses an explicit no-cache response to force the ETag revalidation; look for `repeated_navigation_reduces_body_transfer_against_no_store` and `fresh_navigation_avoids_transport_and_revalidation_reuses_the_document`. An additional negative control with `Cache-Control: no-store` should not exhibit the same reuse behavior.

```sh
cargo test --locked --offline --test http_cache -- \
  fresh_navigation_avoids_transport_and_revalidation_reuses_the_document --exact
```

This is a localhost test and does not measure public network speed. Do not substitute “server responded quickly” for a request count: TCP reuse, compression, OS caches and the network all contribute different costs.

## 3. Write the assertion at the boundary, then move outward

| Change | First test | Next observation worth keeping |
| --- | --- | --- |
| Parser or tree construction | Compare tree shape for a strict fixture | Check a semantic result that depends on that shape, not formatted tree text alone |
| DOM/runtime method | Call it through a small `ScriptPage` fixture and assert behavior | Exercise a handler or a mutation followed by an actual interaction or render if that is the reported failure |
| Browser UI and profile | Use a clean, temporary profile and the relevant desktop path | Close/restart/reopen; verify persisted versus session-only data without using personal accounts |
| Permissions or isolated processing | Check allow, deny, revoke and the observable side effect using synthetic input | Verify that an unavailable helper gives an explicit failure, not a quiet route that skips the required boundary |
| Packaging | Install the exact package in a disposable environment and verify it starts and draws | Preserve package hash and logs; cross-building or running an unrelated debug binary is not evidence for the installer |

A common test smell is a fake adapter used at the boundary being tested. A deterministic fake is good below the boundary (e.g. stable input samples to validate a transform). It is not sufficient when the claim is that the production codec registers, the real binary launches, or a worker failure blocks use. Likewise, a synthetic microphone sample is good evidence of transport and processing, not that a particular physical microphone works.

## 4. Separate observation, inference and decision

Write investigation notes in three paragraphs: **observed** (what the command actually returned); **inferred** (the best explanation and alternative); **next check** (the action that discriminates). “When I press Tab, focus is invisible” is an observation if it is reproducible; “CSS focus is not implemented” is an inference that requires comparison with both focus state and painting. If you do not have access to the relevant OS, preserve that uncertainty as `not run`. Never record it as `passed` or turn a failure into a skip solely to improve the totals.

Before asking a reporter to share device output, consider the least-sensitive evidence: an ASCII synthetic fixture, an origin-redacted log, and a version identifier. Do not publish a profile, raw Cookie data, a bearer token, or an unredacted account screenshot.

### Exercises with answers

- **Same pixels, fewer requests:** what could disappear without a functional regression? A repeated fetch may be served from cache. Verify which resource path, request headers and credentials were used before calling it a cache improvement.
- **New Android result, old desktop result:** should they be combined? No. The Android shell uses a WebView path; it is not another platform run of the Rust desktop fixture.
- **Failures 12 → 9, skips 4 → 8:** did coverage improve? The totals cannot answer. Compare test IDs, base revision, the manifest, and which three old failures no longer fail. Any old pass skipped in the new run is lost evidence.
- **Version proof:** tag, binary and image all say the same version. Is that enough? No; commit, artifact digest and the run that tested those bytes must also line up.

Sources: [DOM behavior examples](../../tests/javascript_dom_interfaces.rs), [cache tests](../../tests/http_cache.rs), [case-schema writer](../../tools/conformance_results.py), [nightly comparator](../../tools/nightly_conformance.py), [packaged smoke test](../../tools/smoke_packaged_browser.py), [engine CI](../../.github/workflows/engine-tests.yml).

---

[日本語](../../docs-ja/engineering/c-02-regression-design.md) · [Engineering contents](README.md)
