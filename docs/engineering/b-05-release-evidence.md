# B.5 From a source revision to a verified release candidate

[日本語](../../docs-ja/engineering/b-05-release-evidence.md) · [Documentation](../README.md)

A clean source tree is not an installed browser. Linking can succeed while a bundled runtime file is absent. A process may remain alive while its first page never paints. A test success is useful only when the claim names the artifact, the platform, the observation and the conditions under which it was made.

## Four checks answer four questions

| Check | Object tested | Evidence | Does not prove |
| --- | --- | --- | --- |
| Engine tests | Source-built units and local integration fixtures | Feature or invariant behaves in controlled conditions | Installability of release assets |
| Pinned nightly sample | Specific upstream fixtures and runner | Selected case outcomes relative to a baseline | Entire WPT/Test262 conformance |
| Package smoke | Built AppImage, installed deb or staged Windows installation | Startup and known local rendering markers | Real camera, accessibility or live-site behavior |
| Publication gate | Exact release candidate assets | Byte-level match to the tested assets and draft metadata | Cryptographic publisher signature or complete security |

See [engine checks](../../.github/workflows/engine-tests.yml), [nightly checks](../../.github/workflows/nightly-conformance.yml) and [release checks](../../.github/workflows/release-draft.yml). The dependency advisory and license workflows ask additional bounded questions and are not interchangeable with this table.

## Trace the same bytes across jobs

```text
version tag -> lockfile/build inputs -> package files -> SHA256SUMS
                           |                  |
                           |                  +-> execute package on target platform
                           |                        -> PNG + logs + JSON
                           +-> native package version manifest & notices
all required jobs passed -> draft -> compare checksums and notices -> public review/publish
```

The release workflow checks that the version tag matches the package version. On Windows, the MSYS2 GTK runtime is prepared from signed distribution packages, archived and accompanied by a version list and checksums. A pinned action commit specifies the action code, not the versions selected by a moving distribution repository. The version list therefore matters when comparing releases. The packaging work generates Linux AppImage and deb and the Windows x64 installer, native/Rust notices and a package checksum manifest. Native components still need corresponding source notices; a Rust dependency report alone does not account for a GTK runtime.

The draft job follows the smoke jobs and rechecks the asset manifest. [The publishing operation](../../packaging/publish-release.sh) verifies that the draft matches CI artifacts from a successful run for that tag and commit; `--check` verifies without publishing. A hash matches **bytes**, not human intent or the issuer's identity. If package A passed and rebuilt package B has a different hash, the evidence for A does not certify B, even if both came from one commit. Conversely, the installed binary hash inside a package is not the SHA-256 digest of the installer archive. Record both at the boundary where they apply.

## What the smoke test actually observes

[`smoke_packaged_browser.py`](../../tools/smoke_packaged_browser.py) verifies more than process liveness. It checks rendering with a controlled local [Unicode fixture](../../tools/ci/package-smoke.html), decodes output PNG pixels and requires at least 1,000 pixels of the green fixture color. For desktop startup it launches a fresh private window to a built-in licenses page, and the result must report a mapped GTK canvas and a painted tile from the worker. It can also require the page sandbox check; that path runs on the Windows smoke deployment. On Linux the workflow uses Xvfb and tests the AppImage plus the installed deb, not only a binary in the build tree. On Windows it runs the installer and exercises the installed binary.

Consider a successful launch and a 200 KiB PNG that contains only white pixels: the process and file exist, but the intended visual marker is absent, so rendering has not passed. A successful PNG marker also does not imply that the interactive canvas ever mapped. Keeping both observations makes the failure interpretable. A simple green rectangle is intentionally stable for the smoke criterion; Unicode text appearance, input methods and accessibility still warrant separate checks.

## Review before interpreting or publishing

Record the tag and commit, run ID, asset name/checksum, tested platform and runtime versions, sandbox check result where applicable, both rendering observations, and native source/notice status. Keep logs and machine-readable reports for failed as well as successful platform jobs. A locally parsed workflow is not an execution of the Windows runner. Disclose untested areas such as Wayland behavior, OS dialogs, screen readers, physical input devices and changing external sites. The workflow produces a draft, not an automatic public release or a signing assertion. [Operational release instructions](../ci-and-release.md#version-tag-draft-releases) contain the command details.

**Exercises.** (1) Why might a standalone binary pass even if the installed package fails? (2) Should a rebuilt installer with a different checksum inherit the old smoke result? (3) Does matching a SHA-256 value prove who signed an installer? Answers: bundled dependencies/layout/installation can differ; no; no, a hash match and publisher authentication are different claims.
