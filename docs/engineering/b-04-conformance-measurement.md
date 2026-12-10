# B.4 Conformance as a repeatable experiment

[日本語](../../docs-ja/engineering/b-04-conformance-measurement.md) · [Documentation](../README.md)

A pass count describes a particular experiment, not a percentage of the Web. The experiment consists of a browser revision, an exact fixture population, a runner, its execution modes and a policy for interpreting outcomes. Change any of those inputs and the old and new totals may cease to describe the same thing. Hayate deliberately distinguishes upstream samples from local regression tests.

## What is being measured?

| Experiment | Unit | A pass supports this claim |
| --- | --- | --- |
| WPT HTML tree fixture | A selected case from a tree-construction data file | The parsed tree matches the expected tree for the case and mode |
| WPT layout sample | A manifest-selected fixture | Required pixel relation in a reftest, or selected script assertions when using the harness path |
| Test262 detailed selection | A JavaScript source path × execution variant | The adapter observed the expected completion, or the expected exception kind **and phase** |
| Test262 nightly summary | An aggregation for one source path | All variants for that path passed; a single passing variant is not enough |

The [layout runner](../../tools/check_layout.py) renders using a local HTTP fixture server and compares decoded images. A match reference requires equality; a mismatch reference requires inequality. Fuzzy comparisons and harness features the runner does not support are not evidence against CSS, and are not passes. Because both images are produced by Hayate, a property applied incorrectly in both files could be invisible to that comparison. Tests should be constructed so that the reference does not depend on the feature under test in the same way.

## Why one Test262 file can be two observations

The [runner](../../tools/check_js.py) reads the metadata without normalizing bytes to line-oriented text first, and derives execution modes. An ordinary test runs once as a non-strict script and once as strict. `onlyStrict`, `noStrict`, `raw` and `module` select other single-variant rows. A module row can be classified as unsupported because this adapter has no module resolver; that is not the same as an observed engine failure. A parse-negative test that merely throws at runtime fails: the phase is part of the assertion. Harness failures, timeouts, resource limits and process crashes are retained as outcomes rather than being printed as passes or silently dropped.

Suppose a sample contains ordinary A, strict-only B and module C: four variants total. If A passes once and fails once, B passes, and C is unsupported, report 2 passed, 1 failed, 1 unsupported out of 4 variants. The executed-only ratio is 2/3; the selected-variant ratio is 2/4. The nightly grouping reports 1 passed, 1 failed and 1 skipped out of 3 files. All three numbers describe the same run from different perspectives; none is a browser-market compatibility score.

The committed [historical Test262 comparison](../benchmarks/javascript-test262-comparison.json) gives a real worked example: 88 selected files, 167 variants, 66 passes in its baseline and 156 in its candidate. The candidate also shows 9 failures and 2 unsupported variants. Its source commits and corpus revision are recorded in that report. These figures are not for this document's source revision, the full corpus, or the nightly selection.

## Reproduction and comparison

```text
browser SHA + corpus SHA + manifest + runner/adapter + flags and environment
       -> stable case IDs and outcome reasons -> compare those IDs -> report delta
```

1. Record the Hayate commit and build mode, corpus revision from [the nightly pins](../../tools/ci/corpora.json) or the intended detailed subset, exact manifest/hash, runner and adapter identity, enabled modes, operating system and font stack. Do not compare a render after the font stack changes as though only one line of engine code changed.
2. Use [the pinned nightly command](../ci-and-release.md#nightly-upstream-sample) for its HTML/JS/layout manifests. Preserve per-case JSON and text logs along with the browser binary if provenance is uncertain. For detailed Test262 use the [subset manifest](../../tools/test262-subset.json) and capture `--json`; `--json-output` also emits the per-file format.
3. Compare stable IDs and show status transitions. [Nightly comparison](../../tools/nightly_conformance.py) rejects missing case IDs, lost passes and previously failing cases becoming skips. Thus a total of 99 passing before and after can still hide a regression if one pass is lost and one previous failure now passes.
4. When changing the corpus or manifest, explain the population change and re-establish a reviewed baseline. Keep separate notes for harness limitations and current engine failures. Never turn known gaps into “passes” to obtain a green gate.

[Runner tests](../../tools/test_check_js.py) and [conformance gate tests](../../tools/test_conformance_results.py) exercise the machinery. They are not themselves the selected upstream browser tests.

**Exercises.** (1) A reference and a test both show the same misplaced border. Does the image-equality result establish border correctness? (2) If a fixture disappears from the manifest while a different fixture begins passing, what should the baseline gate do? (3) What evidence distinguishes an unconfigured module resolver from a module implementation bug? Answers: no; reject the lost ID unless the baseline change was reviewed; first find a runner that actually exercises the required host and resolution phase, then examine that result.
