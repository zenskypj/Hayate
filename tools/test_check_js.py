"""Contracts for Test262 interpretation, pinning, regression gates and the adapter."""
from copy import deepcopy
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import yaml

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_js as runner
import fetch_test262 as fetcher
from test262_expectations import evaluate_gate, load_expectations


COMPLETE = {"protocol": 1, "phase": "complete", "output": []}
PIN = "1" * 40


def error(phase, kind, message="failure"):
    return {"protocol": 1, "phase": phase, "error_type": kind,
            "message": message, "output": []}


def source(options=None, body="void 0;"):
    return "/*---\n" + yaml.safe_dump(options or {}) + "---*/\n" + body


class Files(unittest.TestCase):
    def setUp(self):
        self.temporary = TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.checkout = self.root / "checkout"
        self.harness = self.checkout / "harness"
        self.harness.mkdir(parents=True)
        for name in ("assert.js", "sta.js", "doneprintHandle.js", "one.js", "two.js"):
            (self.harness / name).write_text("// " + name)

    def write_case(self, text, name="test/case.js"):
        path = self.checkout / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text.encode("utf-8"))
        return path

    def run_file(self, text, response=COMPLETE, **options):
        path = self.write_case(text)
        with patch.object(runner, "adapter_call", return_value=response) as call:
            results = runner.test_file(Path("/unused"), self.checkout, path, **options)
        return results, call

    def fake_adapter(self, response=COMPLETE):
        adapter = self.root / "target/debug/examples/test262"
        adapter.parent.mkdir(parents=True, exist_ok=True)
        program = (
            f"#!{sys.executable}\nimport json, sys\n"
            "if sys.argv[1:] == ['--capabilities']:\n"
            "    print(json.dumps({'protocol':1,'name':'hayate-test262'}))\n"
            "else:\n"
            "    json.load(sys.stdin)\n"
            f"    print({json.dumps(response)!r})\n"
        )
        adapter.write_text(program)
        adapter.chmod(0o755)
        return adapter


class Interpretation(Files):
    def test_default_and_flag_variants(self):
        self.assertEqual(runner.variants({}), ["sloppy", "strict"])
        for flag, variant in (("onlyStrict", "strict"), ("noStrict", "sloppy"),
                              ("raw", "raw"), ("module", "module")):
            with self.subTest(flag=flag):
                self.assertEqual(runner.variants({"flags": [flag]}), [variant])

    def test_strict_directive_is_in_body_and_harness_stays_separate(self):
        text = source({"flags": ["onlyStrict"]}, "var body = 1;")
        results, call = self.run_file(text)
        request = call.call_args.args[1]
        self.assertEqual(results[0]["status"], "passed")
        self.assertEqual(request["source"], '"use strict";\n' + text)
        self.assertEqual([s["name"] for s in request["harness"]], ["assert.js", "sta.js"])
        self.assertNotIn("// assert.js", request["source"])
        self.assertFalse(request["harness"][0]["source"].startswith('"use strict"'))

    def test_raw_preserves_crlf_and_ignores_harness(self):
        text = "/*---\r\nflags: [raw]\r\nincludes: [missing.js]\r\n---*/\r\n'use strict'\r\n;"
        results, call = self.run_file(text, pinned_files={})
        self.assertEqual([r["variant"] for r in results], ["raw"])
        self.assertEqual(call.call_args.args[1]["source"], text)
        self.assertEqual(call.call_args.args[1]["harness"], [])

    def test_async_harness_precedes_includes_in_declared_order(self):
        text = source({"flags": ["async", "noStrict"], "includes": ["two.js", "one.js"]})
        response = dict(COMPLETE, output=["Test262:AsyncTestComplete"])
        results, call = self.run_file(text, response, run_async=True)
        self.assertEqual(results[0]["status"], "passed")
        self.assertEqual([s["name"] for s in call.call_args.args[1]["harness"]],
                         ["assert.js", "sta.js", "doneprintHandle.js", "two.js", "one.js"])

    def test_parse_negative_never_loads_harness(self):
        text = source({"negative": {"phase": "parse", "type": "SyntaxError"},
                       "includes": ["missing.js"]}, "$DONOTEVALUATE(); let =")
        results, call = self.run_file(text, error("parse", "SyntaxError"), pinned_files={})
        self.assertTrue(all(r["status"] == "passed" for r in results))
        self.assertTrue(all(c.args[1]["parse_only"] for c in call.call_args_list))
        self.assertTrue(all(c.args[1]["harness"] == [] for c in call.call_args_list))

    def test_unsupported_conditions_never_invoke_adapter(self):
        options = [
            {"flags": ["module"]}, {"flags": ["CanBlockIsTrue"]},
            {"flags": ["CanBlockIsFalse"]}, {"flags": ["non-deterministic"]},
            {"flags": ["unknown"]}, {"flags": ["async"]},
            {"negative": {"phase": "resolution", "type": "SyntaxError"}},
            {"features": ["dynamic-import"]},
        ]
        for option in options:
            with self.subTest(options=option):
                results, call = self.run_file(source(option))
                self.assertTrue(all(r["status"] == "unsupported" for r in results))
                call.assert_not_called()

    def test_async_negative_is_explicitly_unsupported(self):
        results, call = self.run_file(source({
            "flags": ["async"], "negative": {"phase": "runtime", "type": "TypeError"}
        }), run_async=True)
        self.assertTrue(all(r["status"] == "unsupported" for r in results))
        call.assert_not_called()

    def test_host_alias_and_reflect_get_cannot_false_pass_reference_negative(self):
        options = {"negative": {"phase": "runtime", "type": "ReferenceError"}}
        for body in ("var host = $262; host.createRealm();", "Reflect.get($262, 'gc')();"):
            with self.subTest(body=body):
                results, call = self.run_file(source(options, body), error("runtime", "ReferenceError"))
                self.assertTrue(all(r["status"] == "unsupported" for r in results))
                call.assert_not_called()

    def test_detach_host_capability_does_not_enable_other_host_bindings(self):
        (self.harness / "detachArrayBuffer.js").write_text(
            'function detach(b){if (!$262 || typeof $262.detachArrayBuffer !== "function") throw 1; $262.detachArrayBuffer(b);}')
        case = {"includes": ["detachArrayBuffer.js"]}
        options = {"host_bindings": ["$262.detachArrayBuffer"]}
        for body in ["$262.createRealm();", "let h = $262; h.gc();", "$262.detachArrayBufferExtra();"]:
            results, call = self.run_file(source(case, body), **options)
            self.assertTrue(all(r["status"] == "unsupported" for r in results))
            call.assert_not_called()
        results, call = self.run_file(source(case, "detach(new ArrayBuffer(1));"))
        call.assert_not_called()
        results, call = self.run_file(source(case, "detach(new ArrayBuffer(1));"), **options)
        self.assertEqual(call.call_count, 2)
        self.assertTrue(all(r["status"] == "passed" for r in results))

    def test_host_requirements_in_includes_are_detected(self):
        (self.harness / "one.js").write_text("var realm = $262.createRealm();")
        results, call = self.run_file(source({"includes": ["one.js"]}))
        self.assertTrue(all(r["status"] == "unsupported" for r in results))
        call.assert_not_called()

    def test_missing_harness_is_not_an_engine_negative_pass(self):
        results, call = self.run_file(source({
            "includes": ["absent.js"], "negative": {"phase": "runtime", "type": "TypeError"}
        }))
        self.assertTrue(all(r["status"] == "harness_error" for r in results))
        call.assert_not_called()

    def test_pinned_default_harness_must_be_listed(self):
        results, call = self.run_file(source(), pinned_files={})
        self.assertTrue(all(r["status"] == "harness_error" for r in results))
        self.assertIn("harness file is not pinned: harness/assert.js", results[0]["reason"])
        call.assert_not_called()

    def test_pinned_includes_must_be_listed_but_legacy_is_unchanged(self):
        text = source({"includes": ["one.js"]})
        pinned = {"harness/assert.js": "digest", "harness/sta.js": "digest"}
        results, call = self.run_file(text, pinned_files=pinned)
        self.assertTrue(all(r["status"] == "harness_error" for r in results))
        self.assertIn("harness file is not pinned: harness/one.js", results[0]["reason"])
        call.assert_not_called()
        for allowed in (dict(pinned, **{"harness/one.js": "digest"}), None):
            results, call = self.run_file(text, pinned_files=allowed)
            self.assertTrue(all(r["status"] == "passed" for r in results))
            self.assertEqual(call.call_count, 2)

    def test_metadata_errors_are_explicit(self):
        invalid = ["no metadata", "/*---\n[]\n---*/", source({"flags": "raw"}),
                   source({"flags": ["onlyStrict", "raw"]}),
                   source({"negative": {"phase": [], "type": "TypeError"}}),
                   source({"negative": {"phase": "runtime", "type": 7}})]
        for text in invalid:
            with self.subTest(text=text):
                results, call = self.run_file(text)
                self.assertEqual(results[0]["status"], "runner_error")
                call.assert_not_called()

    def test_fixture_anywhere_in_name_and_duplicate_groups(self):
        case = self.write_case(source())
        self.write_case("fixture", "test/middle_FIXTURE_suffix.js")
        files, fixtures, duplicates = runner.select_files(self.checkout, ["test", "test/case.js"])
        self.assertEqual(files, [case])
        self.assertEqual((fixtures, duplicates), (1, 1))
        with self.assertRaises(ValueError):
            runner.select_files(self.checkout, ["../escape.js"])

    def test_harness_paths_cannot_escape_checkout(self):
        results, _ = self.run_file(source({"includes": ["../outside.js"]}))
        self.assertTrue(all(r["status"] == "harness_error" for r in results))


class Classification(unittest.TestCase):
    def test_negative_phase_and_exception_type_both_match(self):
        option = {"negative": {"phase": "runtime", "type": "ReferenceError"}}
        self.assertEqual(runner.classify(error("runtime", "ReferenceError"), option)[0], "passed")
        self.assertEqual(runner.classify(error("parse", "ReferenceError"), option)[0], "failed")
        self.assertEqual(runner.classify(error("runtime", "TypeError"), option)[0], "failed")

    def test_harness_failure_never_satisfies_negative(self):
        for phase in ("host", "harness"):
            self.assertEqual(runner.classify(error(phase, "TypeError"),
                             {"negative": {"phase": "runtime", "type": "TypeError"}})[0],
                             "harness_error")

    def test_thrown_display_does_not_claim_exception_constructor(self):
        option = {"negative": {"phase": "runtime", "type": "TypeError"}}
        self.assertEqual(runner.classify(error("runtime", None, "Uncaught: TypeError"), option)[0],
                         "unsupported")

    def test_async_requires_exactly_one_success_and_no_failure(self):
        option = {"flags": ["async"]}
        for output in ([], ["Test262:AsyncTestComplete"] * 2,
                       ["Test262:AsyncTestComplete", "Test262:AsyncTestFailure: late"]):
            with self.subTest(output=output):
                self.assertEqual(runner.classify(dict(COMPLETE, output=output), option)[0], "failed")
        self.assertEqual(runner.classify(dict(COMPLETE, output=["log", "Test262:AsyncTestComplete"]),
                                        option)[0], "passed")
        late = dict(error("runtime", "ReferenceError"), output=["Test262:AsyncTestComplete"])
        self.assertEqual(runner.classify(late, option)[0], "failed")

    def test_execution_limit_is_never_a_negative_success(self):
        self.assertEqual(runner.classify(error("runtime", "ExecutionLimit"),
                         {"negative": {"phase": "runtime", "type": "ExecutionLimit"}})[0], "limit")

    def test_adapter_crash_and_invalid_protocol_are_distinct(self):
        for code, status in ((101, "crash"), (-9, "crash"), (2, "runner_error")):
            with self.subTest(code=code), patch.object(subprocess, "run", return_value=
                    subprocess.CompletedProcess([], code, b"", b"error")):
                self.assertEqual(runner.adapter_call(Path("/unused"), {}, 1)["status"], status)
        for output in (b"not-json", b"{}", json.dumps(dict(COMPLETE, phase=[])).encode()):
            with self.subTest(output=output), patch.object(subprocess, "run", return_value=
                    subprocess.CompletedProcess([], 0, output, b"")):
                self.assertEqual(runner.adapter_call(Path("/unused"), {}, 1)["status"], "runner_error")


class ProcessAndCompatibility(Files):
    def test_timeout_is_reported_for_each_variant(self):
        path = self.write_case(source())
        with patch.object(runner, "adapter_call", side_effect=subprocess.TimeoutExpired("adapter", 1)):
            results = runner.test_file(Path("/unused"), self.checkout, path, timeout=1)
        self.assertEqual([r["status"] for r in results], ["timeout", "timeout"])

    def test_shared_report_retains_file_id_and_requires_all_variants(self):
        records = [
            {"path": "a.js", "variant": "sloppy", "status": "passed", "reason": ""},
            {"path": "a.js", "variant": "strict", "status": "failed", "reason": "strict bug"},
            {"path": "b.js", "variant": "module", "status": "unsupported", "reason": "host"},
        ]
        cases = runner.shared_cases(records)
        self.assertEqual([(r["id"], r["status"]) for r in cases],
                         [("a.js", "failed"), ("b.js", "skipped")])
        self.assertEqual(len(cases[0]["variants"]), 2)

    def test_legacy_manifest_binary_and_json_output_work_together(self):
        self.write_case(source())
        adapter = self.fake_adapter()
        manifest = self.root / "cases.txt"
        manifest.write_text("# selected before run\ntest/case.js\n")
        report = self.root / "results.json"
        detailed = self.root / "detailed.json"
        command = [sys.executable, str(Path(runner.__file__)), str(self.checkout),
                   "--binary", str(adapter.parent.parent / "hayate"), "--manifest", str(manifest),
                   "--json-output", str(report), "--json", str(detailed)]
        result = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        shared = json.loads(report.read_text())
        self.assertEqual(shared["counts"], {"passed": 1})
        self.assertEqual(shared["cases"][0]["id"], "test/case.js")
        self.assertEqual(json.loads(detailed.read_text())["counts"]["passed"], 2)

    def test_nightly_infrastructure_failure_cannot_establish_baseline(self):
        self.write_case(source())
        adapter = self.fake_adapter(error("harness", "TypeError"))
        report = self.root / "results.json"
        result = subprocess.run([
            sys.executable, str(Path(runner.__file__)), str(self.checkout), "test",
            "--adapter", str(adapter), "--json-output", str(report)
        ], capture_output=True, text=True)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(json.loads(report.read_text())["counts"], {"failed": 1})

    def test_expectations_require_pinned_json_manifest(self):
        self.write_case(source())
        adapter = self.fake_adapter()
        manifest = self.root / "cases.txt"
        manifest.write_text("test/case.js\n")
        result = subprocess.run([
            sys.executable, str(Path(runner.__file__)), str(self.checkout),
            "--adapter", str(adapter), "--manifest", str(manifest),
            "--expectations", str(self.root / "expected.json")
        ], capture_output=True, text=True)
        self.assertEqual(result.returncode, 2)
        self.assertIn("requires a pinned JSON", result.stderr)


class Pinning(Files):
    def manifest(self):
        contents = {"LICENSE": b"license", "test/case.js": source().encode()}
        for name, data in contents.items():
            path = self.checkout / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        data = {"schema_version": 1, "repository": fetcher.REPOSITORY, "revision": PIN,
                "tests": ["test/case.js"],
                "files": {name: hashlib.sha256(value).hexdigest() for name, value in contents.items()}}
        path = self.root / "manifest.json"
        path.write_text(json.dumps(data))
        return path, data

    def test_digest_tampering_is_rejected(self):
        path, data = self.manifest()
        self.assertEqual(runner.pinned_manifest(path, self.checkout), data)
        (self.checkout / "test/case.js").write_text("tampered")
        with self.assertRaisesRegex(ValueError, "pinned file differs"):
            runner.pinned_manifest(path, self.checkout)

    def test_manifest_requires_revision_license_and_bounded_paths(self):
        path, data = self.manifest()
        invalid = [dict(data, revision="main"),
                   dict(data, files={"test/case.js": "0" * 64}),
                   dict(data, files={"LICENSE": "0" * 64, "../escape.js": "0" * 64})]
        for item in invalid:
            path.write_text(json.dumps(item))
            with self.assertRaises(ValueError):
                fetcher.load_manifest(path)

    def test_offline_verifies_cache_and_never_fetches(self):
        path, data = self.manifest()
        digest = data["files"]["LICENSE"]
        with patch.object(fetcher, "urlopen") as network:
            self.assertEqual(fetcher.fetch_file(self.checkout, PIN, "LICENSE", digest, True), 7)
            (self.checkout / "LICENSE").write_text("corrupt")
            with self.assertRaises(ValueError):
                fetcher.fetch_file(self.checkout, PIN, "LICENSE", digest, True)
            network.assert_not_called()

    def test_invalid_download_never_overwrites_existing_file(self):
        path, data = self.manifest()
        target = self.checkout / "LICENSE"
        target.write_text("retain this")
        with patch.object(fetcher, "urlopen", return_value=io.BytesIO(b"wrong bytes")):
            with self.assertRaises(ValueError):
                fetcher.fetch_file(self.checkout, PIN, "LICENSE", data["files"]["LICENSE"])
        self.assertEqual(target.read_text(), "retain this")


class Expectations(Files):
    def setUp(self):
        super().setUp()
        self.manifest = {"revision": PIN, "tests": ["test/a.js", "test/b.js"]}
        self.manifest_path = self.root / "manifest.json"
        self.manifest_path.write_text(json.dumps(self.manifest))
        self.planned = {("test/a.js", "sloppy"), ("test/b.js", "strict")}
        self.data = {"schema_version": 1, "test262_revision": PIN,
                     "manifest_sha256": hashlib.sha256(self.manifest_path.read_bytes()).hexdigest(),
                     "file_count": 2, "variant_count": 2,
                     "non_pass": [{"path": "test/b.js", "variant": "strict",
                                   "status": "failed", "reason": "known"}]}
        self.results = [{"path": "test/a.js", "variant": "sloppy", "status": "passed", "reason": ""},
                        dict(self.data["non_pass"][0])]

    def load(self):
        path = self.root / "expectations.json"
        path.write_text(json.dumps(self.data))
        return load_expectations(path, self.manifest_path, self.manifest, self.planned)

    def test_matching_gate_does_not_mutate_raw_results(self):
        before = deepcopy(self.results)
        self.assertTrue(evaluate_gate(self.load(), self.results)["matched"])
        self.assertEqual(self.results, before)

    def test_improvement_requires_review(self):
        expected = self.load()
        self.results[1].update(status="passed", reason="")
        self.assertFalse(evaluate_gate(expected, self.results)["matched"])

    def test_new_failure_or_unsupported_requires_review(self):
        for status in ("failed", "unsupported"):
            with self.subTest(status=status):
                values = deepcopy(self.results)
                values[0].update(status=status, reason="new")
                self.assertFalse(evaluate_gate(self.load(), values)["matched"])

    def test_missing_or_duplicate_pass_cannot_hide_behind_same_known_gaps(self):
        for values in (self.results[1:], self.results + [self.results[0]]):
            self.assertFalse(evaluate_gate(self.load(), values)["matched"])

    def test_status_or_reason_changes_fail(self):
        for update in ({"status": "unsupported"}, {"reason": "different"}):
            values = deepcopy(self.results)
            values[1].update(update)
            self.assertFalse(evaluate_gate(self.load(), values)["matched"])

    def test_infrastructure_statuses_can_never_be_expected(self):
        for status in ("harness_error", "runner_error", "timeout", "limit", "crash"):
            with self.subTest(status=status):
                self.data["non_pass"][0]["status"] = status
                with self.assertRaises(ValueError):
                    self.load()

    def test_pin_revision_and_selection_count_are_verified(self):
        original = deepcopy(self.data)
        for field, value in (("test262_revision", "2" * 40), ("manifest_sha256", "0" * 64),
                             ("file_count", 3), ("variant_count", 3)):
            self.data = dict(original, **{field: value})
            with self.assertRaises(ValueError):
                self.load()

    def test_unknown_and_duplicate_expected_variants_are_invalid(self):
        original = deepcopy(self.data)
        self.data["non_pass"].append(dict(self.data["non_pass"][0]))
        with self.assertRaises(ValueError):
            self.load()
        self.data = original
        self.data["non_pass"][0]["path"] = "test/absent.js"
        with self.assertRaises(ValueError):
            self.load()


@unittest.skipUnless(os.environ.get("KAZE_TEST262_ADAPTER"), "set KAZE_TEST262_ADAPTER for real adapter contracts")
class RealAdapter(unittest.TestCase):
    def call(self, body, harness=(), parse_only=False):
        return runner.adapter_call(Path(os.environ["KAZE_TEST262_ADAPTER"]),
                                   {"source": body, "harness": list(harness), "parse_only": parse_only}, 5)

    def test_negative_throws_match_constructor_identity(self):
        harness = [{"name": "sta.js", "source": "function Test262Error() {}"}]
        for expr, name in [("new Test262Error()", "Test262Error"),
                           ("new TypeError()", "TypeError"),
                           ("'TypeError'", None), ("{name: 'TypeError'}", None),
                           ("new (function TypeError(){})()", None)]:
            with self.subTest(expr=expr):
                response = self.call(f"throw {expr};", harness)
                self.assertEqual(response["phase"], "runtime")
                self.assertEqual(response["error_type"], name)
                self.assertIs(response["thrown_value"], True)

    def test_dda_object_is_callable_but_does_not_count_as_nullish(self):
        result = self.call("const x = $262.IsHTMLDDA; print(!x && typeof x === 'undefined' && "
                           "x == null && x == undefined && x !== undefined && (x ?? 5) === x && "
                           "x('') === null && x() === null && !!new Proxy(x, {}));")
        self.assertEqual(result["output"], ["true"])

    def test_script_import_uses_entry_url_and_restricts_files_to_checkout(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp) / "checkout"
            root.mkdir()
            entry = root / "main.js"
            entry.write_text("")
            (root / "dependency.js").write_text("export const answer = 42;")
            (root.parent / "outside.js").write_text("print('outside');")
            request = {
                "source": "print(this === globalThis);"
                          "import('./dependency.js').then(x => print(x.answer));"
                          "import('../outside.js').catch(e => print('rejected'));",
                "module_path": {"checkout": str(root), "entry": str(entry)}
            }
            result = runner.adapter_call(Path(os.environ["KAZE_TEST262_ADAPTER"]), request, 5)
            self.assertEqual(result["phase"], "complete")
            self.assertEqual(result["output"], ["true", "42", "rejected"])

    def module(self, source, files):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            entry = root / "main.js"
            entry.write_text(source, encoding="utf-8")
            for name, data in files.items():
                (root / name).write_bytes(data if isinstance(data, bytes) else data.encode("utf-8"))
            request = {"source": source, "module_syntax": True, "run_async": True,
                       "module_path": {"checkout": str(root), "entry": str(entry)}}
            return runner.adapter_call(Path(os.environ["KAZE_TEST262_ADAPTER"]), request, 5)

    def test_deferred_namespace_runs_once_and_exposes_live_exports(self):
        result = self.module("""
            import defer * as ns from "./dependency.js";
            print(Object.prototype.toString.call(ns));
            print("before");
            print(ns.n);
            ns.increment();
            const d = Object.getOwnPropertyDescriptor(ns, "n");
            print([d.value, d.enumerable, d.writable, d.configurable].join());
            print((await import("./dependency.js")).n);
        """, {"dependency.js": 'print("running"); export let n = 1; export function increment(){ ++n; }'})
        self.assertEqual(result["phase"], "complete", result)
        self.assertEqual(result["output"], ["[object Deferred Module]", "before", "running",
                                            "1", "2,true,true,false", "2"])

    def test_module_await_does_not_block_siblings_or_repeat_defaults(self):
        result = self.module("""
            import {value} from "./async.js";
            import "./sibling.js";
            const {[await "key"]: [item = await value]} = {
                get key() { print("once"); return []; }
            };
            print(item);
            try { throw {}; } catch ({name = await "caught"}) { print(name); }
        """, {"async.js": 'print("start"); export const value = await 42; print("end");',
              "sibling.js": 'print("sibling");'})
        self.assertEqual(result["phase"], "complete", result)
        self.assertEqual(result["output"], ["start", "sibling", "end", "once", "42", "caught"])

    def test_module_data_types_are_distinct_and_bytes_immutable(self):
        result = self.module("""
            import data from "./data.json" with {type:"json"};
            import text from "./data.json" with {type:"text"};
            import raw from "./binary" with {type:"bytes"};
            import source mod from "./empty.wasm";
            print(data.answer);
            print(text);
            print([raw[0], raw[1], raw.buffer.immutable].join());
            print(mod === await import.source("./empty.wasm"));
            print((await import("./data.json", {with:{type:"json"}})).default === data);
        """, {"data.json": '{"answer":42}', "binary": bytes([0, 255]),
              "empty.wasm": bytes([0, 97, 115, 109, 1, 0, 0, 0])})
        self.assertEqual(result["phase"], "complete", result)
        self.assertEqual(result["output"], ["42", '{"answer":42}', "0,255,true", "true", "true"])

    def test_import_call_cannot_directly_follow_new(self):
        for call in ("import", "import.source", "import.defer"):
            with self.subTest(call=call):
                result = self.call(f"new {call}('./x').constructor;", parse_only=True)
                self.assertEqual(result["phase"], "parse")
                result = self.call(f"new ({call}('./x')).constructor;", parse_only=True)
                self.assertEqual(result["phase"], "complete")

    def test_async_dependency_rejection_skips_parent_body(self):
        result = self.module('import "./dep.js"; print("wrong");',
                             {"dep.js": 'await Promise.reject(new RangeError("async"));'})
        self.assertEqual((result["phase"], result["error_type"]), ("runtime", "RangeError"))
        self.assertEqual(result["output"], [])

    def test_parse_only_does_not_execute_body_or_harness(self):
        result = self.call("throw 1;", [{"name": "bad.js", "source": "throw 2;"}], True)
        self.assertEqual(result["phase"], "complete")
        self.assertEqual(result["output"], [])

    def test_parse_phase_precedes_harness_initialization(self):
        result = self.call("var = ;", [{"name": "bad.js", "source": "throw 2;"}])
        self.assertEqual((result["phase"], result["error_type"]), ("parse", "SyntaxError"))

    def test_harness_failure_is_reported_as_harness(self):
        result = self.call("void 0;", [{"name": "bad.js", "source": "missingHarnessName;"}])
        self.assertEqual((result["phase"], result["error_type"]), ("harness", "ReferenceError"))
        self.assertEqual(result["harness"], "bad.js")

    def test_harness_and_body_are_separate_global_scripts(self):
        result = self.call('"use strict"; print(before);',
                           [{"name": "first.js", "source": "var before = 7;"}])
        self.assertEqual(result["phase"], "complete")
        self.assertEqual(result["output"], ["7"])

    def test_runtime_native_error_preserves_type(self):
        result = self.call("missingBodyName;")
        self.assertEqual((result["phase"], result["error_type"]), ("runtime", "ReferenceError"))

    def test_primitive_throw_does_not_fake_typeerror_constructor(self):
        result = self.call("throw 'TypeError';")
        self.assertEqual(result["phase"], "runtime")
        self.assertIsNone(result["error_type"])

    def test_jobs_continue_after_sync_done_marker(self):
        result = self.call("print('Test262:AsyncTestComplete'); Promise.resolve().then(function(){ print('later'); });")
        self.assertEqual(result["phase"], "complete")
        self.assertEqual(result["output"], ["Test262:AsyncTestComplete", "later"])

    def test_host_detachment_uses_captured_intrinsic(self):
        result = self.call("var buffer = new ArrayBuffer(4), view = new Uint8Array(buffer); "
                           "ArrayBuffer.prototype.transferToFixedLength = null; "
                           "$262.detachArrayBuffer(buffer); print(buffer.detached && view.length === 0);")
        self.assertEqual(result["phase"], "complete")
        self.assertEqual(result["output"], ["true"])

    def test_host_print_has_test262_property_attributes(self):
        result = self.call("var d = Object.getOwnPropertyDescriptor(globalThis, 'print'); "
                           "print(d.writable && d.configurable && !d.enumerable);")
        self.assertEqual(result["phase"], "complete")
        self.assertEqual(result["output"], ["true"])


if __name__ == "__main__":
    unittest.main()
