#!/usr/bin/env python3
"""Exercise a single Linux window in a private Xvfb display and temporary profile."""
import argparse
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

import psutil


def exercise(binary, env, home):
    profile = home / "kaze" / "page-data"
    profile.mkdir(parents=True)
    catalog = Path(__file__).resolve().parents[1] / "src/browser/settings/modules.rs"
    fields = re.findall(r'^    (\w+): "', catalog.read_text(), re.M)
    if not {"tabs", "find", "extensions", "menu", "downloads"} <= set(fields):
        raise RuntimeError("Could not read module catalog")

    def apply(on):
        settings = dict(setup_complete=True, prewarm_tabs=False, video_acceleration=False,
                        bookmarks_bar="always" if on else "never", ai_sidebar=on,
                        local_assist=on, modules={key: on and key not in
                        ("updates", "preload", "tabs") for key in fields})
        draft = profile / "new.json"
        draft.write_text(json.dumps(settings))
        draft.replace(profile / "settings.json")

    def xdo(*args):
        return subprocess.check_output(["xdotool", *args], env=env, timeout=5).decode().strip()

    apply(False)
    app = subprocess.Popen([binary, "--browse", "hayate:home"], env=env,
                           stdout=subprocess.DEVNULL, start_new_session=True)
    try:
        time.sleep(2)
        window = xdo("search", "--onlyvisible", "--name", "Hayate").splitlines()[0]
        xdo("windowfocus", window)
        proc = psutil.Process(app.pid)
        print("cycle,threads,child_processes,parent_pss_bytes")
        for i in range(20):
            apply(True)
            time.sleep(.65)
            for key in ("ctrl+f", "Escape", "alt+f", "Escape", "ctrl+j", "Escape"):
                xdo("key", key)
                time.sleep(.25)
                if app.poll() is not None:
                    raise RuntimeError(f"Browser exited during cycle {i+1} at {key}")
            time.sleep(.15)
            apply(False)
            time.sleep(.65)
            print(i+1, proc.num_threads(), len(proc.children(recursive=True)),
                  proc.memory_full_info().pss, sep=",", flush=True)
        xdo("key", "ctrl+comma")
        time.sleep(1)
        if app.poll() is not None:
            raise RuntimeError("Browser exited after opening settings")
    finally:
        if app.poll() is None:
            os.killpg(app.pid, signal.SIGTERM)
            app.wait(timeout=8)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="hayate-module-cycles-") as tmp:
        env = dict(os.environ, HOME=tmp, XDG_DATA_HOME=tmp, XDG_CONFIG_HOME=tmp,
                   XDG_CACHE_HOME=tmp, TMPDIR=tmp, GDK_BACKEND="x11", G_DEBUG="fatal-criticals")
        for key in ("WAYLAND_DISPLAY", "DISPLAY", "KAZE_PROFILE", "KAZE_PRIVATE",
                    "KAZE_LOG", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(key, None)
        display = subprocess.Popen(["Xvfb", "-displayfd", "1", "-screen", "0",
                                    "1280x840x24", "-nolisten", "tcp"],
                                   stdout=subprocess.PIPE, env=env)
        try:
            number = display.stdout.readline().decode().strip()
            if not number.isdigit():
                raise RuntimeError("Xvfb did not start")
            env["DISPLAY"] = ":" + number
            exercise(args.binary.resolve(), env, Path(tmp))
        finally:
            display.terminate()
            display.wait(timeout=5)


if __name__ == "__main__":
    main()
