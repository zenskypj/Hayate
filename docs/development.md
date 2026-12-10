# Developer workflow

## Reproducible source build

Use the repository's pinned Rust toolchain. On Linux use a C linker and GTK 3/Cairo/Pango/fontconfig runtime; follow the project README for distribution-specific dependencies. On Windows, use the supported GNU-target packaging path rather than assuming native cargo alone creates a redistributable installer. Do not edit a generated license page by hand.

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo build --locked --offline --bins
cargo test --locked --offline --lib
```

### Choose the test by failure mode

| Question | Starting point |
| --- | --- |
| Does the parser, runtime or a worker boundary work? | `cargo test --locked --offline --test rust_engine`, `--test javascript`, or `--test engine_process` |
| Are HTML structure and rendered layout right? | Use `--parse-html` and `--render-html` on local fixtures; see [HTML runner](../tools/check_html.py) and [WPT layout runner](../tools/check_layout.py). |
| Does a page operation fire after fetch or click? | `--probe-url` with a trusted local fixture; record before/after assertions, not just an API name. |
| Are changes compatible with the pinned JS corpus? | [Test262 adapter](../examples/test262.rs), [runner](../tools/check_js.py), and [CI notes](ci-and-release.md). Separate pass, fail and unsupported; a subset pass is not specification conformance. |
| Do the package and isolation work after installation? | [Package smoke test](../tools/smoke_packaged_browser.py); the installed and tested binary matters, not just a successful cross-build. |
| Does the prototype work? | `/usr/bin/python3 -m unittest discover -s tests -v` for Python; `./gradlew assembleDebug` from [android](../android/README.md) for the WebView shell. |

### Small local fixture

```sh
printf '<p id="msg">before</p><script>document.querySelector("#msg").textContent="after";</script>' \
  | target/debug/hayate --run-html -
printf '<!doctype html><p>Hayate</p>' \
  | target/debug/hayate --render-html - /tmp/hayate-fixture.png 800 600
```

Add tests for both accepted and rejected requests when editing permissions, storage or networking. Use an ephemeral profile and a local server for synthetic tests. Some sandbox tests require a supported kernel/OS; report an unsupported environment rather than disabling isolation. GPU evidence must specify whether the adapter is native or software. Keep live-site results distinct from local regressions, especially HTTP challenges and missing API credentials.

## Release and documentation maintenance

Package the intended commit with [the release script](../packaging/release.sh). Verify the version tag matches Cargo, compare package SHA-256, keep the exact built files and corresponding native-library notices, and preserve test evidence for Linux and Windows. Do not retag an old release to point to new bytes. A Linux cross-build verifies compilation, not installed Windows behavior or camera use.

When an API or menu changes, update both the [English index](README.md) and [Japanese guide](../docs-ja/README.md) as applicable. Describe verified scope, defaults, OS differences and limitations. Link to the implementation and fixture instead of duplicating an unmaintained list of every selector or API alias. Mark older reviews with their scope rather than treating them as the current reference.

The [official site](https://zenskypj.github.io/Hayate/) uses GitHub Pages from `main:/docs`. The landing pages are `docs/index.html` and `docs/en/index.html`, with shared assets in `docs/assets/`. They link to the canonical Markdown guides on GitHub. When changing the featured version, update the version label, three download URLs, checksum URL and release notes URL on both homepages together. Keep preview notices if the featured release is experimental. See [GitHub’s Pages source guide](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site).

---

[日本語](../docs-ja/development.md) · [Documentation index](README.md)
