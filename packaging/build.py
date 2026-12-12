"""Stage the Hayate AppDir on a Debian-family build host."""
import argparse
from hashlib import sha256
import json
from importlib.util import find_spec
from pathlib import Path
import os
import re
import shutil
import subprocess
import sys
import sysconfig

ROOT = Path(__file__).resolve().parent.parent
DESKTOP = "org.kazebrowser.Kaze"
TYPELIBS = (
    "Atk-1.0", "GLib-2.0", "GModule-2.0", "GObject-2.0", "Gdk-3.0", "GdkPixbuf-2.0",
    "Gio-2.0", "Gtk-3.0", "HarfBuzz-0.0", "Pango-1.0", "PangoCairo-1.0", "cairo-1.0",
    "freetype2-2.0", "xlib-2.0",
)
HOST_LIBRARIES = re.compile(
    r"^(?:ld-linux.*|lib(?:c|m|dl|rt|pthread|resolv|util|anl|nss_\w+|thread_db)\.so(?:\..*)?)$"
)


def collect_libraries(binaries, directory):
    libraries = {}
    for binary in binaries:
        result = subprocess.run(["ldd", str(binary)], text=True, capture_output=True, check=True)
        for line in result.stdout.splitlines():
            if "not found" in line:
                raise RuntimeError(f"{binary}: {line.strip()}")
            name, sep, resolved = line.strip().partition(" => ")
            if not sep or HOST_LIBRARIES.fullmatch(name):
                continue
            path = Path(resolved.split()[0]).resolve()
            if name in libraries and libraries[name] != path:
                raise RuntimeError(f"Conflicting library resolutions for {name}")
            libraries[name] = path
    for name, path in libraries.items():
        shutil.copy2(path, directory / name)
    return libraries


def stage(appdir):
    triplet = sysconfig.get_config_var("MULTIARCH")
    native = Path("/usr/lib") / triplet
    runtime = appdir / "usr"
    lib = runtime / "lib"
    python_lib = lib / f"python{sys.version_info.major}.{sys.version_info.minor}"
    bin_dir = runtime / "bin"
    share = runtime / "share"
    source = share / "hayate"
    typelibs = lib / "girepository-1.0"
    plugins = lib / "pixbuf-loaders"
    schemas = share / "glib-2.0" / "schemas"
    ignore = shutil.ignore_patterns("__pycache__", "*.pyc", "test", "tests", "dist-packages", "site-packages")
    appdir.mkdir(parents=True, exist_ok=False)
    for folder in (bin_dir, source, typelibs, plugins, schemas):
        folder.mkdir(parents=True)
    interpreter = bin_dir / "python3"
    shutil.copy2(Path(sys.executable).resolve(), interpreter)
    shutil.copytree(sysconfig.get_path("stdlib"), python_lib, ignore=ignore)
    site = python_lib / "site-packages"
    site.mkdir()
    for name in ("gi", "cairo"):
        spec = find_spec(name)
        shutil.copytree(spec.submodule_search_locations[0], site / name, ignore=ignore)
    shutil.copytree(ROOT / "hayate", source / "hayate", ignore=ignore)
    (source / "launch.py").write_text(
        "import sys\nfrom pathlib import Path\n"
        "version = f'python{sys.version_info.major}.{sys.version_info.minor}'\n"
        "sys.path.insert(0, str(Path(sys.prefix) / 'lib' / version / 'site-packages'))\n"
        "sys.path.insert(0, str(Path(__file__).resolve().parent))\n"
        "from hayate.__main__ import main\nraise SystemExit(main())\n", encoding="utf-8",
    )
    for name in TYPELIBS:
        filename = name + ".typelib"
        shutil.copy2(native / "girepository-1.0" / filename, typelibs / filename)
    query = bin_dir / "gdk-pixbuf-query-loaders"
    shutil.copy2(native / "gdk-pixbuf-2.0" / query.name, query)
    for kind in ("gif", "webp"):
        for module in (native / "gdk-pixbuf-2.0" / "2.10.0" / "loaders").glob(f"libpixbufloader-{kind}.so"):
            shutil.copy2(module, plugins / module.name)
    collect_libraries([
        interpreter, query, native / "libgtk-3.so.0", native / "libpangocairo-1.0.so.0",
        *plugins.glob("*.so"), *python_lib.rglob("*.so"),
    ], lib)
    stage_schemas(schemas)
    stage_desktop(appdir, "AppRun")


def stage_schemas(schemas):
    sources = sorted(Path("/usr/share/glib-2.0/schemas").glob("org.gtk.*.xml"))
    for schema in sources:
        shutil.copy2(schema, schemas / schema.name)
    subprocess.run(["glib-compile-schemas", str(schemas)], check=True)
    return sources


def stage_desktop(appdir, launcher):
    share = appdir / "usr" / "share"
    shutil.copy2(ROOT / "packaging" / launcher, appdir / "AppRun")
    desktop = ROOT / "packaging" / (DESKTOP + ".desktop")
    shutil.copy2(desktop, appdir / desktop.name)
    icon = appdir / (DESKTOP + ".png")
    shutil.copy2(ROOT / "packaging" / "hayate-icon.png", icon)
    (appdir / ".DirIcon").symlink_to(icon.name)
    applications = share / "applications"
    applications.mkdir()
    shutil.copy2(desktop, applications / desktop.name)
    icons = share / "icons" / "hicolor" / "256x256" / "apps"
    icons.mkdir(parents=True)
    shutil.copy2(icon, icons / icon.name)
    (appdir / "usr" / "bin" / "HayateBrowser").symlink_to("../../AppRun")


def stage_licenses(destination, libraries, schemas):
    shutil.copytree(ROOT / "LICENSES", destination)
    shutil.copy2(ROOT / "LICENSE", destination / "Hayate-MPL-2.0.txt")
    shutil.copy2(
        Path(os.environ.get("HAYATE_LICENSES_HTML") or os.environ.get("KAZE_LICENSES_HTML")
             or ROOT / "OPEN_SOURCE_LICENSES.html"),
        destination / "OPEN_SOURCE_LICENSES.html",
    )
    native_files = {f"usr/lib/{name}": path for name, path in libraries.items()}
    native_files.update({f"usr/share/glib-2.0/schemas/{path.name}": path for path in schemas})
    paths = set(native_files.values())
    aliases = [str(path).removeprefix("/usr") for path in paths if str(path).startswith("/usr/lib/")]
    result = subprocess.run(
        ["dpkg-query", "--search", *map(str, sorted(paths)), *sorted(aliases)],
        capture_output=True, text=True, check=False,
    )
    owners = {}
    for line in result.stdout.splitlines():
        names, separator, path = line.partition(": ")
        if separator and not line.startswith("diversion "):
            owners.setdefault(Path(path).resolve(), set()).update(names.split(", "))
    public_release = os.environ.get("KAZE_PUBLIC_RELEASE") == "1"
    missing = {path.name for path in paths if path.resolve() not in owners}
    if public_release and missing:
        raise ValueError(f"Unidentified Linux runtime files: {', '.join(sorted(missing))}")
    packages = set().union(*owners.values())
    sources = []
    for package in sorted(packages):
        copyright_file = Path("/usr/share/doc") / package.split(":", 1)[0] / "copyright"
        if copyright_file.is_file():
            shutil.copyfile(copyright_file, destination / f"debian-{package.split(':', 1)[0]}.txt")
        elif public_release:
            raise ValueError(f"Missing distro copyright notice for {package}")
        source = subprocess.check_output(
            ["dpkg-query", "--show", "--showformat=${source:Package}\t${source:Version}", package],
            text=True,
        )
        sources.append(f"{package}\t{source}")
    (destination / "native-sources.tsv").write_text(
        "binary_package\tsource_package\tsource_version\n" + "\n".join(sources) + "\n",
        encoding="utf-8",
    )
    (destination / "native-files.sha256").write_text(
        "".join(f"{sha256(path.read_bytes()).hexdigest()}  {name}\n"
                for name, path in sorted(native_files.items())),
        encoding="utf-8",
    )
    output = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=ROOT, text=True,
    )
    for package in json.loads(output)["packages"]:
        if not package.get("source"):
            continue
        crate = Path(package["manifest_path"]).parent
        for file in crate.iterdir():
            if file.is_file() and file.name.lower().startswith(("license", "copying", "notice")):
                shutil.copyfile(file, destination / f"cargo-{package['name']}-{package['version']}-{file.name}")


def stage_rust(appdir, binary):
    runtime = appdir / "usr"
    lib = runtime / "lib"
    bin_dir = runtime / "bin"
    schemas = runtime / "share" / "glib-2.0" / "schemas"
    appdir.mkdir(parents=True, exist_ok=False)
    for folder in (bin_dir, lib, schemas):
        folder.mkdir(parents=True)
    destination = bin_dir / "hayate"
    shutil.copy2(binary, destination)
    if not os.access(destination, os.X_OK):
        raise RuntimeError(f"{binary} is not executable")
    libraries = collect_libraries([destination], lib)
    schema_sources = stage_schemas(schemas)
    fonts = runtime / "share" / "hayate" / "fonts"
    fonts.mkdir(parents=True)
    (fonts.parent / "distribution").write_text("appimage\n", encoding="ascii")
    for file in (ROOT / "packaging" / "fonts").iterdir():
        shutil.copy2(file, fonts / file.name)
    stage_desktop(appdir, "AppRun-rust")
    stage_licenses(runtime / "share" / "doc" / "hayate" / "licenses", libraries, schema_sources)


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("appdir", type=Path)
    cli.add_argument("--rust-binary", type=Path, help="stage the Rust browser executable")
    cli.add_argument("--appimage", type=Path, help="also invoke a locally installed appimagetool")
    cli.add_argument("--appimagetool", default="appimagetool")
    options = cli.parse_args()
    tool = shutil.which(options.appimagetool) if options.appimage else None
    if options.appimage and not tool:
        cli.error("--appimage requires appimagetool on PATH")
    if options.rust_binary:
        stage_rust(options.appdir.resolve(), options.rust_binary.resolve())
    else:
        stage(options.appdir.resolve())
    if options.appimage:
        env = dict(os.environ, ARCH=os.uname().machine)
        subprocess.run([tool, str(options.appdir.resolve()), str(options.appimage.resolve())], check=True, env=env)


if __name__ == "__main__":
    main()
