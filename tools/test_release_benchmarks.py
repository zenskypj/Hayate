"""Release benchmarks must preserve denominators and identify partial runs."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_speedometer
import release_benchmarks as reports


class Reports(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.names = [f"suite-{i}" for i in range(32)]
        self.write("provenance", dict(version="3.1", headless=True, viewport=[1280, 800],
                                     suites=self.names, default_suites=self.names[:20],
                                     revision="c" * 40, callback_seconds=6))
        self.results = [dict(suite=name, default=i < 20, seconds=i+1, iterations=1,
                             callback_seconds=6, status="passed" if i else "failed")
                        for i, name in enumerate(self.names)]
        self.write("results", self.results)
        self.js = dict(variants=2, selected_files=1, run_async=True,
                       counts=dict(passed=1, limit=1), test262_revision="a" * 40,
                       results=[dict(status="passed"), dict(status="limit")])
        self.wpt = dict(revision="b" * 40, cases=3, match=None, match_regex="dom/",
                        kinds=None, counts={"testharness/passed": 1, "testharness/timeout": 1,
                                            "reftest/unsupported": 1})

    def write(self, name, value):
        (self.root / f"{name}.json").write_text(json.dumps(value))

    def render(self):
        return reports.render(self.js, self.wpt, self.root, "Linux", "2026-12-13")

    def test_scope_includes_limits_and_timeouts(self):
        text = self.render()
        for part in ["Test262 選択範囲", "1 / 2（50.00%）", "WPT 選択範囲", "1 / 3（33.33%）",
                     "19 / 20", "31 / 32", "中央値 17.000 秒", "未測定"]:
            self.assertIn(part, text)
        self.js["full_corpus"] = True
        self.assertIn("Test262 全件", self.render())

    def test_no_estimated_score_or_incomplete_tables(self):
        run = dict(default_suites=20, headless=True, viewport=[1280, 800], callback_seconds=6,
                   status="timeout", iterations=1, seconds=60, reported_value=999.0)
        self.write("measurement", run)
        self.assertNotIn("999", self.render())
        run.update(status="passed", reported_value=0.123)
        self.write("measurement", run)
        self.assertIn("0.123 点", self.render())
        self.write("results", self.results[:-1])
        with self.assertRaises(ValueError):
            self.render()

    def test_comparison_counts_both_directions_and_rejects_different_variants(self):
        rows = [dict(path="test/example.js", variant=k, status=v)
                for k, v in [("strict", "passed"), ("sloppy", "limit")]]
        current = dict(self.js, results=rows)
        previous = dict(self.js, results=[dict(rows[0], status="limit"), dict(rows[1], status="passed")])
        self.assertIn("| +0 | 1 | 1 |", reports.comparisons(previous, current)[-1])
        rows[0]["variant"] = "module"
        with self.assertRaises(ValueError):
            reports.comparisons(previous, current)
        rows[0]["variant"] = "sloppy"
        with self.assertRaises(ValueError):
            reports.comparisons(previous, current)

    def test_wpt_overlap_and_expansion(self):
        base = dict(revision="a", manifest_sha256="b", server_config_sha256="c")
        row = dict(path="dom/a.html", variant="dom/a.html", kind="testharness", status="timeout")
        self.write("old.summary", dict(base, cases=1, counts={"testharness/timeout": 1}))
        self.write("new.summary", dict(base, cases=2, counts={"testharness/passed": 2}))
        (self.root / "old.jsonl").write_text(json.dumps(row))
        row["status"] = "passed"
        (self.root / "new.jsonl").write_text(json.dumps(row) + "\n" + json.dumps(dict(row, variant="other")))
        old, new = self.root / "old.summary.json", self.root / "new.summary.json"
        lines = reports.wpt_comparison(old, new)
        self.assertIn("新規合格 1 件", lines[1])
        self.assertIn("1 / 1", lines[2])
        with self.assertRaises(ValueError):
            reports.wpt_comparison(new, old)

    def test_speed_comparison_checks_conditions_and_intersection(self):
        meta = reports.read(self.root / "provenance.json")
        meta.update(iterations=0, suite_timeout=30, measure_timeout=600)
        self.write("provenance", meta)
        other = self.root / "other"
        other.mkdir()
        (other / "results.json").write_text(json.dumps([
            dict(row, seconds=row["seconds"] / 2) for row in self.results]))
        (other / "provenance.json").write_text(json.dumps(meta))
        self.assertIn("-50.00%", reports.speed_comparison(self.root, other)[1])
        (other / "provenance.json").write_text(json.dumps(dict(meta, viewport=[800, 600])))
        with self.assertRaises(ValueError):
            reports.speed_comparison(self.root, other)

    def test_normal_callback_run_requires_same_binary(self):
        meta = reports.read(self.root / "provenance.json")
        meta.update(iterations=1, adapter_sha256="a" * 64)
        self.write("provenance", meta)
        reference = self.root / "reference"
        reference.mkdir()
        (reference / "provenance.json").write_text(json.dumps(meta))
        self.write("provenance", dict(meta, callback_seconds=2))
        self.write("results", [dict(row, callback_seconds=2) for row in self.results])
        self.write("measurement", dict(default_suites=20, headless=True, viewport=[1280, 800],
                                       callback_seconds=2, iterations=1, seconds=42, status="failed"))
        lines = reports.normal_budget(self.root, reference)
        self.assertIn("suite-0", lines[-1])
        (reference / "provenance.json").write_text(json.dumps(dict(meta, adapter_sha256="b"*64)))
        with self.assertRaises(ValueError):
            reports.normal_budget(self.root, reference)

    def test_progress_spans_include_only_adjacent_steps(self):
        from analyze_speedometer import steps
        log = ("250ms First 0 / 4 (frames=2)\n1.25s Second 1 / 4 (frames=4)\n"
               "5s Last 3 / 4 (frames=6)\nCompleted in 7s, 8 layouts, reported value 1.0")
        self.assertEqual(list(steps(log)), [("First", 0, 1.0), ("Last", 3, 2.0)])
        self.assertEqual(list(steps("2s First 0 / 1 (frames=2)\nExecutionLimit")), [])

    def test_totals_must_reconcile(self):
        self.js["variants"] = 3
        with self.assertRaises(ValueError):
            self.render()
        self.js["variants"] = 2
        self.wpt["cases"] = 4
        with self.assertRaises(ValueError):
            self.render()

    @patch("check_speedometer.subprocess.run")
    def test_combined_run_reads_page_result_once(self, execute):
        from types import SimpleNamespace
        args = SimpleNamespace(adapter=self.root / "adapter", output=self.root, timeout=30,
                               callback_timeout=6, measure=2, measure_timeout=500)
        server = SimpleNamespace(server_port=8100)
        execute.return_value = subprocess.CompletedProcess([], 0, b"Completed in 2s, 50 layouts, reported value 1.27\n")
        result = check_speedometer.run_page(args, server)
        url = execute.call_args.args[0][1]
        self.assertNotIn("suite=", url)
        self.assertIn("iterationCount=2", url)
        self.assertEqual(result["reported_value"], 1.27)
        execute.return_value = subprocess.CompletedProcess([], 0, b"Completed in 2s, 50 layouts, reported value NaN\n")
        self.assertEqual(check_speedometer.run_page(args, server, "A")["status"], "failed")


if __name__ == "__main__":
    unittest.main()
