# CI and release checks

The workflows distinguish local engine regressions, sampled upstream conformance,
dependency advisories and packaged applications. A green sampled run does not
mean that all Web Platform Tests or Test262 cases pass.

## Pull requests and main

`engine-tests.yml` runs the Rust library, binary and local integration tests on
Ubuntu 24.04, including sandbox tests. It excludes public-site probes, whose
content and credentials change independently of the engine; the local challenge
classification fixture still runs. It also checks `cargo fmt --all -- --check`
and the Python regression-gate/connection-fixture tests. The formatting-only
change that enables the format gate should remain a separate commit for review.

`open-source-licenses.yml` retains the existing locked dependency/license report
check. Actions use full commit pins and checkout does not preserve credentials.
The default token permission is `contents: read`; no workflow uses
`pull_request_target`.

## Nightly upstream checks

`nightly-conformance.yml` runs daily at 01:23 Japan time and can be dispatched
manually. `tools/ci/corpora.json` records the full upstream commits:

| Corpus | Pinned commit |
| --- | --- |
| [WPT](https://github.com/web-platform-tests/wpt/commit/57bdb7f88a04f09d441ecb4eeebf23664884aa06) | `57bdb7f88a04f09d441ecb4eeebf23664884aa06` |
| [Test262](https://github.com/tc39/test262/commit/d13898713a32f2078d86b3248e03c3dd5bd8fbcd) | `d13898713a32f2078d86b3248e03c3dd5bd8fbcd` |

The independent `test262-full` job checks out the entire pinned Test262 tree
and runs `tools/check_js.py` on `test` with `--run-async` and the release adapter.
The job summary shows every outcome category. The `test262-full` artifact
keeps variant records and provenance for 14 days. Engine failures, resource
limits and unsupported cases are reported as coverage gaps. Harness errors,
runner errors, crashes, timeouts, missing reports and zero passes fail the job.

The three exact manifests are `tools/ci/html_cases.txt`, `js_cases.txt` and
`layout_cases.txt`. They cover a bounded HTML tree sample, Object/Map groupBy,
selected Promise/addition cases, and ten CSS/rendering cases. The larger manual
layout manifest remains available. `check_html.py`, `check_js.py` and
`check_layout.py` retain their failure/skip exit status and now accept
`--json-output` for all individual outcomes. HTML and JavaScript runners also
accept an exact `--manifest`.

The nightly coordinator verifies the checkout commits, runs the three existing
checkers and stores their JSON and text logs. It compares individual case results
with the latest successful default-branch run, rather than comparing only totals.
A lost pass, an omitted case or a previously executed failure becoming a skip
fails the gate. Duplicate identifiers, false totals, empty suites, crashes and
suites with no passing case fail too. Existing failures and skip reasons remain
visible in the result artifact and summary; they are never relabeled as passes.

The first successful sample establishes a baseline. After that, missing/expired
baseline artifacts cause a failure instead of silently accepting a new baseline.
Changes to corpus pins or manifests require a reviewed manual dispatch with
`reset_baseline: true` on the default branch. This also provides recovery when all
previous artifacts have expired. Artifacts are retained for 90 days.

Local use after checking out the pinned corpora:

```sh
cargo build --locked --bins --example test262
python3 tools/nightly_conformance.py --wpt /path/to/wpt --test262 /path/to/test262 \
  --binary target/debug/hayate --output /tmp/hayate-conformance
python3 tools/nightly_conformance.py --wpt /path/to/wpt --test262 /path/to/test262 \
  --binary target/debug/hayate --output /tmp/hayate-next-conformance \
  --previous /tmp/hayate-conformance/results.json
python3 -m unittest discover -s tools -p 'test_*.py'
```

The corpus runners require PyYAML and Pillow. The workflow installs distribution
packages and records every failed/skipped case. It is not a full browser WPT
runner: unsupported Test262 execution modes and layout harness restrictions are
reported by the existing scripts.

## Weekly dependency audit

`security-audit.yml` runs `cargo-audit` 0.22.2, installed with its locked
dependencies, against the current RustSec advisory database every Monday at
02:41 Japan time. Advisories and warnings fail the run. The JSON result is kept
for 90 days. This check does not replace dependency/license review when changing
`Cargo.lock`.

## Version-tag draft releases

`release-draft.yml` runs only for pushed `v*` tags. It first checks that the tag
matches the package version. It prepares a signed-package MSYS2 GTK runtime,
records the exact installed package versions and transfers that snapshot with
checksums. The action versions are pinned; the runtime packages are obtained
from signed distribution repositories, so their version manifest must be
reviewed for each release. They are not a permanently frozen binary runtime.

Before tagging, follow the [benchmark reporting instructions](full-conformance.md)
to generate and review `docs/releases/v<version>.benchmarks.md` alongside the
existing change list. The release script appends that version's table to the
draft. Missing reports are explicitly marked as unpublished. Review the selected
WPT scope, Speedometer callback budget and headless measurement conditions before
publishing.

After starting a release, `packaging/wait-release.sh <version> [seconds]`
polls GitHub until the draft is published and re-verifies `SHA256SUMS`, then
prints the URL. Use it instead of `pgrep -f release.sh` loops: a pattern that
appears in the watcher's own command line matches itself and never exits.

`packaging/publish-release.sh [--check] [changes.md]` verifies the draft's
checksums against the artifacts from a successful smoke run for the same tag
and commit. It publishes those existing assets after checking the native source
notices. With `--check`, it verifies the draft without publishing. The optional
Markdown file adds a change list to the release notes.

On Linux, the existing `packaging/release.sh` builds the AppImage, deb and Windows
EXE plus Rust/native license files and `SHA256SUMS`. It is invoked in build mode.
Downloaded packaging tools, cargo-about and gitleaks have pinned SHA-256 hashes.
Gitleaks scans the tracked source and generated release directory with redacted
findings. The build retains native notice checks through `KAZE_PUBLIC_RELEASE=1`.

The workflow then runs `tools/smoke_packaged_browser.py` against the AppImage and
installed deb under Xvfb. A Windows runner installs the produced EXE silently,
checks its page sandbox, and renders the local Unicode fixture. Smoke tests
decode the PNG and look for the fixture's green swatch. Desktop startup checks
that the mapped GTK canvas painted the built-in licenses page using a tile from
the page engine. Logs, PNG output and a JSON report are preserved as artifacts.

Only after these jobs pass does a separate `contents: write` job create a
**draft** GitHub release. It verifies the asset checksums again. There is no
automatic public publish and no signing key in this workflow. Before publishing,
review native source package correspondence/links and perform live-site,
Wayland, accessibility and interactive platform checks for that release.
The workflow has to run on GitHub to validate the actual Windows runner and
packaging environment; authoring or parsing the workflow is not such evidence.

Official action pins can be verified in their source repositories:
[checkout](https://github.com/actions/checkout/commit/d23441a48e516b6c34aea4fa41551a30e30af803),
[upload-artifact](https://github.com/actions/upload-artifact/commit/b7c566a772e6b6bfb58ed0dc250532a479d7789f),
[download-artifact](https://github.com/actions/download-artifact/commit/018cc2cf5baa6db3ef3c5f8a56943fffe632ef53),
and [setup-msys2](https://github.com/msys2/setup-msys2/commit/3c51bf698df1e37b2261f53cb67797b97761185c).


Linux の .deb はカメラとマイクの入力に FFmpeg、位置情報に GeoClue とその
クライアントライブラリを推奨します。AppImage ではホスト側にこれらを導入します。
GeoClue のシステム側の許可設定はパッケージで変更しません。カメラとマイクは
ブラウザーの権限確認を経て、利用中はツールバーに停止ボタンを表示します。CI は
ラボ用の映像・音声入力を使ってパイプラインを検査します。
