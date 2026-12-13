"""Open Speedometer 3.1 in a clean, foreground Hayate desktop session."""
import argparse
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

URL = "https://browserbench.org/Speedometer3.1/"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("browser", type=Path, help="stable Hayate executable")
    args = parser.parse_args()
    browser = args.browser.resolve(strict=True)
    if os.name != "nt" and not any(os.getenv(k) for k in ("DISPLAY", "WAYLAND_DISPLAY")):
        parser.error("a graphical session is required for a displayed benchmark")
    with TemporaryDirectory(prefix="hayate-speedometer-") as profile:
        env = os.environ.copy()
        for key in ("KAZE_PRIVATE", "KAZE_PROFILE", "KAZE_PROFILE_ALLOCATIONS", "KAZE_TRACE"):
            env.pop(key, None)
        env["LOCALAPPDATA" if os.name == "nt" else "XDG_DATA_HOME"] = profile
        print("Close other tabs and programs. Start the benchmark and keep the window focused.")
        return subprocess.call([str(browser), "--browse", URL], env=env)


if __name__ == "__main__":
    raise SystemExit(main())
