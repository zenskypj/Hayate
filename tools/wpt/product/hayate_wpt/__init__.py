"""Launch Hayate's headless page loader from upstream wptrunner.

The probe produces subtests and viewport pixels. The upstream runner owns
test selection, expected outcomes, reftest comparison and report generation.
"""

import base64
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import unquote

from wptrunner.browsers.base import (
    ExecutorBrowser, NullBrowser, get_timeout_multiplier, require_arg,
)
from wptrunner.executors.base import (
    CrashtestExecutor, RefTestExecutor, RefTestImplementation, TestharnessExecutor,
    executor_kwargs,
)
from wptrunner.executors.protocol import ConnectionlessProtocol
from wptrunner.products import Product


def check_args(**kwargs):
    require_arg(kwargs, "binary")
    if not Path(kwargs["binary"]).is_file():
        raise ValueError("--binary must point to the Hayate wpt_probe executable")
    for key in ("HAYATE_WPT_LOOPBACK", "HAYATE_WPT_FONTCONFIG"):
        if not os.environ.get(key) or not Path(os.environ[key]).is_file():
            raise ValueError(f"Set {key} to the corresponding WPT test file")


def browser_kwargs(logger, test_type, run_info_data, config, subsuite, **kwargs):
    ca = config.ssl_config.get("ca_cert_path")
    if not ca:
        raise ValueError("Hayate requires the test server CA, e.g. --ssl-type=pregenerated")
    return {
        "binary": str(Path(kwargs["binary"]).resolve()),
        "ca_file": str(Path(ca).resolve()),
        "loopback": str(Path(os.environ["HAYATE_WPT_LOOPBACK"]).resolve()),
        "fontconfig": str(Path(os.environ["HAYATE_WPT_FONTCONFIG"]).resolve()),
    }


def get_executor_kwargs(logger, test_type, test_environment, run_info_data, subsuite, **kwargs):
    return executor_kwargs(test_type, test_environment, run_info_data, subsuite, **kwargs)


def run_info_extras(logger, tests_root=None, **kwargs):
    # wptrunner defaults to the revision of its working directory. Callers
    # often launch this from a browser checkout, with WPT in a separate tree.
    root = Path(tests_root or ".").resolve()
    info = {"headless": True, "revision": None}
    try:
        if (root / ".git").exists():
            info["revision"] = subprocess.check_output(
                ["git", "-C", str(root), "rev-parse", "HEAD"], text=True,
            ).strip()
    except (OSError, subprocess.CalledProcessError):
        logger.warning("Could not determine the WPT revision")
    return info


class HayateBrowser(NullBrowser):
    """Each test gets a new process and private storage."""

    def __init__(self, logger, *, binary, ca_file, loopback, fontconfig, **kwargs):
        super().__init__(logger, **kwargs)
        self.options = dict(binary=binary, ca_file=ca_file, loopback=loopback, fontconfig=fontconfig)

    def executor_browser(self):
        return ExecutorBrowser, self.options


def failure(data):
    status = {"timeout": "TIMEOUT", "crash": "CRASH"}.get(data.get("status"), "ERROR")
    messages = [data.get("reason") or data.get("status") or "missing result"]
    messages.extend(data.get("errors", []))
    return status, "\n".join(messages)


class Probe:
    protocol_cls = ConnectionlessProtocol

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.protocol = self.protocol_cls(self, self.browser)

    def run_probe(self, test, kind, viewport=None):
        timeout = math.ceil(test.timeout * self.timeout_multiplier)
        if not 1 <= timeout <= 120:
            return {"status": "error", "reason": f"unsupported timeout of {timeout}s"}
        env = {k: v for k, v in os.environ.items()
               if k.lower() not in ("http_proxy", "https_proxy", "all_proxy")}
        env.update(KAZE_PRIVATE="1", LD_PRELOAD=self.browser.loopback,
                   FONTCONFIG_FILE=self.browser.fontconfig)
        with tempfile.TemporaryDirectory(prefix="hayate-wpt-") as work:
            env.update(XDG_DATA_HOME=work, XDG_CACHE_HOME=work, XDG_CONFIG_HOME=work, TMPDIR=work)
            output = Path(work) / "viewport.png"
            argv = [self.browser.binary, kind, self.test_url(test), str(timeout),
                    str(output), self.browser.ca_file]
            if viewport is not None and tuple(viewport) != (800, 600):
                argv.extend(str(n) for n in viewport)
            try:
                proc = subprocess.run(argv, env=env, capture_output=True,
                                      timeout=timeout + self.extra_timeout)
            except subprocess.TimeoutExpired:
                return {"status": "timeout", "reason": "Hayate probe exceeded its watchdog"}
            if proc.returncode:
                return {
                    "status": "crash" if proc.returncode < 0 or proc.returncode == 101 else "error",
                    "reason": proc.stderr[-1600:].decode("utf-8", "replace") or f"exit {proc.returncode}",
                }
            try:
                data = json.loads(proc.stdout)
            except (ValueError, UnicodeError):
                return {"status": "error", "reason": "Invalid Hayate probe output"}
            if kind == "reftest" and data.get("status") == "complete":
                if not output.is_file():
                    return {"status": "error", "reason": "No viewport screenshot"}
                data["screenshot"] = base64.b64encode(output.read_bytes()).decode("ascii")
            return data


class Harness(Probe, TestharnessExecutor):
    # The probe currently implements top-level pointer clicks.
    supports_testdriver = True

    def do_test(self, test):
        data = self.run_probe(test, "testharness")
        if data.get("status") != "report":
            return test.make_result(*failure(data)), []
        report = data["report"]
        if unquote(report["url"]) != unquote(test.url):
            return test.make_result("ERROR", f"Unexpected report URL {report['url']}"), []
        subtests = [(t["name"], t["status"], t.get("message"), t.get("stack"))
                    for t in report["subtests"]]
        return self.convert_result(test, [test.url, report["status"], report.get("message"),
                                          report.get("stack"), subtests])


class Crash(Probe, CrashtestExecutor):
    def do_test(self, test):
        data = self.run_probe(test, "crashtest")
        if data.get("status") != "complete":
            return test.make_result(*failure(data)), []
        return test.make_result("PASS", None), []


class Reference(Probe, RefTestExecutor):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.implementation = RefTestImplementation(self)

    def reset(self):
        self.implementation.reset()

    def screenshot(self, test, viewport_size, dpi, page_ranges):
        if dpi is not None and float(dpi) != 96:
            return False, ("ERROR", f"Unsupported reftest resolution {dpi} dpi")
        data = self.run_probe(test, "reftest", viewport_size)
        if data.get("status") != "complete":
            return False, failure(data)
        return True, [data["screenshot"]]

    def do_test(self, test):
        if test.dpi is not None:
            test.dpi = int(test.dpi)
        return self.convert_result(test, self.implementation.run_test(test))


def env_extras(**kwargs):
    return []


def get_product():
    return Product(
        name="hayate",
        browser_classes={None: HayateBrowser},
        check_args=check_args,
        get_browser_kwargs=browser_kwargs,
        get_executor_kwargs=get_executor_kwargs,
        run_info_extras=run_info_extras,
        env_options={
            "server_host": "127.0.0.1",
            "bind_address": True,
            "testharnessreport": str(Path(__file__).resolve().with_name("report.js")),
        },
        get_env_extras=env_extras,
        get_timeout_multiplier=get_timeout_multiplier,
        executor_classes={
            "testharness": Harness,
            "reftest": Reference,
            "crashtest": Crash,
        },
    )
