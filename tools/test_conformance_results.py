"""Tests of the regression gate: omissions, skips and malformed reports must fail."""

from collections import Counter
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from conformance_results import manifest_paths
from nightly_conformance import compare, load_cases


def report():
    cases = [{"id": "a", "status": "passed", "reason": ""},
             {"id": "b", "status": "failed", "reason": "unsupported"}]
    return {"schema": 1, "identity": {"corpora": {"wpt": "pinned"}}, "suites": {
        name: {"schema": 1, "suite": name, "counts": {"passed": 1, "failed": 1},
               "cases": deepcopy(cases)} for name in ("html", "js", "layout")
    }}


def change(result, suite, identifier, status):
    value = result["suites"][suite]
    value["cases"] = [dict(case, status=status) if case["id"] == identifier else case
                      for case in value["cases"]]
    value["counts"] = dict(Counter(case["status"] for case in value["cases"]))


class RegressionGate(unittest.TestCase):
    def test_unchanged_and_improved_results_pass(self):
        previous = report()
        current = deepcopy(previous)
        self.assertEqual(compare(current, previous), [])
        change(current, "js", "b", "passed")
        self.assertEqual(compare(current, previous), [])

    def test_lost_pass_is_a_regression_even_when_other_case_improves(self):
        previous = report()
        current = deepcopy(previous)
        change(current, "html", "a", "failed")
        change(current, "html", "b", "passed")
        self.assertTrue(any("html/a: passed -> failed" in value for value in compare(current, previous)))

    def test_skipping_a_previously_executed_case_does_not_hide_it(self):
        for before in ("a", "b"):
            previous = report()
            current = deepcopy(previous)
            change(current, "js", before, "skipped")
            self.assertTrue(compare(current, previous))

    def test_missing_case_and_changed_pin_require_review(self):
        previous = report()
        current = deepcopy(previous)
        current["suites"]["layout"]["cases"].pop()
        current["suites"]["layout"]["counts"] = {"passed": 1}
        self.assertTrue(compare(current, previous))
        current = deepcopy(previous)
        current["identity"]["corpora"]["wpt"] = "changed"
        self.assertTrue(compare(current, previous))

    def test_repeated_ids_or_false_counts_are_invalid(self):
        value = report()["suites"]["html"]
        value["cases"].append(deepcopy(value["cases"][0]))
        with self.assertRaises(ValueError):
            load_cases(value, "html")
        value = report()["suites"]["html"]
        value["counts"]["passed"] = 100
        with self.assertRaises(ValueError):
            load_cases(value, "html")

    def test_manifest_cannot_silently_drop_or_escape_cases(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "test.html").write_text("hello", encoding="utf-8")
            manifest = root / "manifest.txt"
            manifest.write_text("# comment\ntest.html\n", encoding="utf-8")
            self.assertEqual(manifest_paths(root, manifest), [root / "test.html"])
            for invalid in ("missing.html", "../outside.html", "test.html\ntest.html", "# empty"):
                manifest.write_text(invalid, encoding="utf-8")
                with self.assertRaises(ValueError):
                    manifest_paths(root, manifest)


if __name__ == "__main__":
    unittest.main()
