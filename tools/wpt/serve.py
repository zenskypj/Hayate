"""Serve a WPT checkout with the Hayate testharness reporter."""
import argparse
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("--config", type=Path, default=HERE / "config.json")
    args = parser.parse_args()
    checkout = args.checkout.resolve()
    if not (checkout / "wpt").is_file():
        parser.error("expected a web-platform-tests checkout")
    sys.path.insert(0, str(checkout))
    from tools import localpaths  # Set up WPT's vendored dependencies.
    from tools.serve import serve

    bundled_reporter = checkout / "resources/test262/test262-reporter.js"
    bundled_result = bundled_reporter.read_text(encoding="utf-8")
    callback = "parentWindow.test262HarnessDone(status, message);"
    if bundled_result.count(callback) != 1:
        parser.error("the WPT Test262 completion transport has changed")
    bundled_result = bundled_result.replace(
        callback,
        'parentWindow.postMessage({kazeWptTest262: true, status: status, message: message}, location.origin);',
    )

    with TemporaryDirectory(prefix="kaze-wpt-") as work:
        reporter = Path(work) / "test262-reporter.js"
        reporter.write_text(bundled_result, encoding="utf-8")

        def routes(logger, aliases, config):
            builder = serve.get_route_builder(logger, aliases, config)
            builder.add_static(str(HERE / "report.js"), {}, "text/javascript",
                               "/resources/testharnessreport.js")
            builder.add_static(str(reporter), {}, "text/javascript",
                               "/resources/test262/test262-reporter.js")
            return builder

        return serve.run(
            config_path=str(args.config.resolve()), route_builder=routes, h2=False,
            websocket_h3=False, webtransport_h3=False,
        )


if __name__ == "__main__":
    raise SystemExit(main())
