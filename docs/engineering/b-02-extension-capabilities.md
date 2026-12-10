# B.2 Browser extensions: identity, consent and execution worlds

[日本語](../../docs-ja/engineering/b-02-extension-capabilities.md) · [Documentation](../README.md)

An extension's archive, its store identity, the set of capabilities the user approved and a JavaScript world that can exercise those capabilities are separate objects. Saving an archive is not installing it. A verified signature identifies a package; it does not show that the code is trustworthy, currently enabled or compatible across browsers.

```text
store listing -> downloaded archive -> signed identity and manifest checks
                                     -> permission disclosure -> registry commit
registry + current URL -> matched scripts / rules -> specific runtime or request path
```

## Consent is a state transition

The Chrome and Firefox paths check different package formats: [CRX](../../src/extensions/crx.rs) and [XPI](../../src/extensions/xpi.rs). The [registry](../../src/extensions/registry.rs) verifies the expected store identity before replacing package bytes, and keeps consent tied to the entry version/state that was reviewed. Reading a dialog and committing its decision may be separated by a concurrent update. The registry tests include approval from another window becoming stale and reject a rollback.

The [permission model](../../src/extensions/permissions.rs) combines required API permissions, required host permissions and content-script match patterns into a set (R), while optional declarations go into a separate set (O). Required declarations win when duplicated. An increase is the predicate “new required set is **not** a subset of the old set.” This is a conservative literal comparison, not a proof of pattern containment.

| Old required set | New required set | Result |
| --- | --- | --- |
| `storage`, `https://notes.test/*` | `storage` | No new required declaration |
| `storage`, `https://notes.test/*` | same plus `https://example.test/*` | Increase |
| `https://notes.test/*` | `https://notes.test/open/*` | New spelling; increase even though narrower |

Optional capabilities are not granted by this installer. The registry test `permission_consent_precedes_save_and_increased_updates_are_disabled` distinguishes a new consent boundary from an ordinary update. Decisions made against a reviewed version are not blanket approval for a later package.

## Worlds do not imply separate DOMs

A top-level matching content script has its own JavaScript world. A world separates JavaScript global variables and wrappers; the page and the extension still observe one document tree. An extension can insert an element that page code observes without giving that page access to an extension variable. To test this, use a locally authored fixture: the extension sets a world-local marker and creates one benign DOM node, then the page separately reports whether it can see the variable and the node. Node visibility alone is not proof of shared globals.

Background execution in this implementation is tied to a document; don't design an extension around a service surviving tab and document lifetimes. Likewise, a namespace or method existing in [`extensions_api.rs`](../../src/js/runtime/extensions_api.rs) is weaker evidence than an end-to-end event test. Scope, lifetime, return value, persistence and behavior on disable/uninstall are separate properties. Subframe injection, persistent backgrounds, all tabs/alarms/privacy/DNS/port behavior, popup UI and complete Chrome/Firefox extension parity should not be inferred.

## Request policy and storage are independent

[`network_rules.rs`](../../src/extensions/network_rules.rs) selects eligible rules from enabled packages and matches on request details including resource type, method and domains. The static ruleset index has limits of 30,000 rules per extension, 120,000 across a profile and bounded ruleset input. A rule shipped in an archive becomes actionable only if the actual request reaches the hook and matches. MV2 blocking webRequest reaches selected resource paths; page fetch/XHR and CSS background resources are not covered uniformly. An API namespace test doesn't cover the hook. The test `mv2_background_webrequest_blocks_a_subresource_before_it_is_sent` observes a controlled subresource, not every HTTP path.

[`storage.rs`](../../src/extensions/storage.rs) has an extension-local persistent backend and a 10 MiB quota. The included test verifies persistence across realms and removal on uninstall. This is distinct from site localStorage, and does not establish sync storage or equivalent behavior for separately named storage areas.

## Evidence and exercises

Use locally written packages and test pages with no external side effects. Record archive hash, exact Hayate commit, platform, enabled/disabled state, manifest version, test URL, request kind, whether the request left the browser, and whether disable/uninstall changed the result. [Content-script matching](../../src/extensions/content_scripts.rs), [execution-world code](../../src/js/runtime/dom/extension_worlds.rs), and [the integration guide](../integrations.md) cover distinct layers.

1. A content script modifies a paragraph but the extension icon's popup never opens. What is demonstrated? Only the matching content-script path and DOM mutation, not popup handling.
2. A new version moves a host from optional to required; the string already existed in the manifest. Is consent needed? It is new in (R), so it is a required-set increase.
3. An image rule works for an image element. Can you report that a JSON request is blocked? No; test the exact request kind and hook independently.
