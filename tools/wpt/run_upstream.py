"""Invoke the upstream wptrunner CLI with Hayate's loopback-only resolver.

This entry point is useful on Linux systems where /etc/hosts cannot be
edited. Use a venv containing WPT's dependencies and the product package.
"""
from pathlib import Path
import sys


def main():
    if len(sys.argv) < 2:
        sys.exit("usage: run_upstream.py WPT_CHECKOUT [wptrunner arguments]")
    root = Path(sys.argv.pop(1)).resolve()
    if not (root / "tools/wptrunner/wptrunner/wptrunner.py").is_file():
        sys.exit("expected a WPT checkout")
    sys.path.insert(0, str(root))
    from tools import localpaths  # noqa: F401 - upstream Python paths
    from wptrunner.wptrunner import main as run

    sys.argv[1:1] = ["--product", "hayate", "--tests", str(root)]
    return run()


if __name__ == "__main__":
    raise SystemExit(main())
