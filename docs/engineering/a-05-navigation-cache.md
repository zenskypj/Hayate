# Navigation, revalidation and the cookie jar

**Learning objectives:** distinguish navigation from a network transaction; derive request counts for fresh, revalidated and non-storable responses; separate response reuse, cookie state and script access.

## One URL, three different questions

A navigation asks the browser to obtain and display a document. It can complete without transferring new response-body bytes. The HTTP cache asks whether a response may be reused now or must be checked with its origin. The cookie jar asks which stored state accompanies a request. Fetch also has a separate policy question: may this caller read the response? A URL alone is not proof that the answer to all three is yes. The tests deliberately measure server observations separately from document contents.


~~~text
navigation → lookup → fresh ─────────────────────────────→ retained body
                   └→ validator → conditional request → 304 → retained body
                   └→ no usable response → fetch body → document
cookie jar → request headers                    response → cookie processing
~~~


## Work the loopback fixture by hand

The test navigates three times to each of two paths and asserts the page title and retained body each time. For /fresh, the response is fresh long enough for the subsequent visits: three page loads, **one** server request. For /etag, the first response has no-cache and an ETag. No-cache does not mean “never store”. The second visit sends If-None-Match; the server returns 304 with a new freshness lifetime. The browser reuses the retained body, and the third visit is fresh. Result: three page loads, **two** server requests. A 304 with an empty body is not an instruction to display an empty page.

| Observation | Fresh hit | Successful revalidation |
|---|---|---|
| Request on the wire for this visit | No | Yes, conditional |
| New representation body needed | No | No |
| Body displayed | Retained | Retained |
| Evidence to inspect | Request count | Validator, status and retained text |

## Two ways to get two requests

Two visits to a no-store fixture must both contact the server. So do two visits to this implementation’s cookie-setting fixture, even though it sends a positive max-age. The reasons are different: one response specifies no-store; the other exercises Hayate’s conservative treatment of cookie-bearing responses. Crucially, the second cookie request **does** contain session=private. Not reusing the response body did not undo storage of the cookie. Check the request headers separately rather than interpreting “two requests” as a complete explanation.

## Distinguish document state from fetch policy

Navigation changing what the user sees is not the same as giving page JavaScript access to a cross-origin body. The cache integration suite checks that a previous fetch cannot substitute for the current credentialed CORS decision. It also exercises a modifying POST followed by a redirect: a previously fresh representation must not silently hide the change verified by the fixture. Do not infer a general invalidation policy from those two cases alone. Follow the request method, affected URL and lookup path in the implementation.

**Lab.** To investigate a “fast reload” claim, record navigations, requests, conditional requests and transferred body bytes, not elapsed time alone. Use the repository’s loopback server and a new Network instance for isolated runs. Compare identical retained text as well as counts, so a fast blank page cannot pass. For a cookie discrepancy, note the expected scope and whether the observation is from a request header or a script getter. Use synthetic cookies; do not collect real profile content for a regression.

## Read the implementation

- [src/browser/mod.rs](../../src/browser/mod.rs)
- [src/browser/fetch.rs](../../src/browser/fetch.rs)
- [src/browser/cache.rs](../../src/browser/cache.rs)
- [src/browser/fetch/cors.rs](../../src/browser/fetch/cors.rs)
- [src/browser/cookies.rs](../../src/browser/cookies.rs)
- [src/browser/cookies/persistence.rs](../../src/browser/cookies/persistence.rs)
- [tests/http_cache.rs](../../tests/http_cache.rs)

~~~sh
cargo test --test http_cache fresh_navigation_avoids_transport_and_revalidation_reuses_the_document
cargo test --test http_cache no_store_and_cookie_responses_are_never_reused
~~~

[日本語](../../docs-ja/engineering/a-05-navigation-cache.md)
