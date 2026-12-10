#!/usr/bin/env python3
"""Build an amd64 Debian package using the distribution's shared libraries."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from build import ROOT


def dependencies(binary, work):
    control = work / "debian"
    control.mkdir()
    (control / "control").write_text(
        "Source: kaze-browser\nSection: web\nPriority: optional\n"
        "Maintainer: Kaze Browser <noreply@users.noreply.github.com>\n\n"
        "Package: kaze-browser\nArchitecture: any\nDescription: Kaze Browser\n",
        encoding="utf-8",
    )
    result = subprocess.check_output(
        ["dpkg-shlibdeps", "-O", "-e", str(binary)], cwd=work, text=True
    )
    return next(line.removeprefix("shlibs:Depends=") for line in result.splitlines()
                if line.startswith("shlibs:Depends="))


def package(binary, version, output):
    with TemporaryDirectory(prefix="kaze-deb-") as temporary:
        work = Path(temporary)
        depends = dependencies(binary, work)
        root = work / "package"
        bin_dir = root / "usr/bin"
        bin_dir.mkdir(parents=True)
        shutil.copy2(binary, bin_dir / "KazeBrowser")
        share = root / "usr/share"
        shutil.copytree(ROOT / "packaging/fonts", share / "kaze/fonts")
        apps = share / "applications"
        apps.mkdir()
        shutil.copy2(ROOT / "packaging/org.kazebrowser.Kaze.desktop", apps)
        icons = share / "icons/hicolor/256x256/apps"
        icons.mkdir(parents=True)
        shutil.copy2(ROOT / "packaging/kaze-icon.png", icons / "org.kazebrowser.Kaze.png")
        docs = share / "doc/kaze-browser"
        licenses = docs / "licenses"
        shutil.copytree(ROOT / "LICENSES", licenses)
        shutil.copy2(ROOT / "LICENSE", docs / "copyright")
        shutil.copy2(ROOT / "LICENSE", licenses / "Kaze-MPL-2.0.txt")
        shutil.copy2(ROOT / "packaging/fonts/OFL.txt", licenses / "fonts-OFL.txt")
        shutil.copy2(
            Path(os.environ.get("KAZE_LICENSES_HTML", ROOT / "OPEN_SOURCE_LICENSES.html")),
            licenses / "OPEN_SOURCE_LICENSES.html",
        )
        control = root / "DEBIAN"
        control.mkdir()
        (control / "control").write_text(
            f"Package: kaze-browser\nVersion: {version}\nArchitecture: amd64\n"
            "Section: web\nPriority: optional\n"
            "Maintainer: Kaze Browser <noreply@users.noreply.github.com>\n"
            f"Depends: {depends}\n"
            "Recommends: libvulkan1, mesa-vulkan-drivers, ffmpeg, bubblewrap, pulseaudio-utils, geoclue-2.0, libgeoclue-2-0\n"
            "Homepage: https://github.com/zenskypj/Kaze\n"
            "Description: Experimental browser with the Kaze engine\n",
            encoding="utf-8",
        )
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", root, output], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    subprocess.run(["dpkg", "--validate-version", options.version], check=True)
    package(options.binary.resolve(), options.version, options.output.resolve())
