#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: packaging/release.sh [--publish]

Build x86-64 AppImage, deb and Windows EXE, SHA256SUMS, and license files.
Set HAYATE_MSYS_PREFIX to the reviewed MSYS2 mingw64 GTK runtime.
Set HAYATE_MSYS_PACKAGE_MANIFEST to the package name/version list for that prefix.
Set HAYATE_APPIMAGETOOL if appimagetool is outside PATH.
With --publish, publish the smoke-tested GitHub Actions draft for this tag.
Set HAYATE_NATIVE_SOURCE_URL or HAYATE_NATIVE_SOURCES_FILE for native source notices.
Benchmark notes default to docs/releases/v<version>.benchmarks.md.
Set HAYATE_RELEASE_BENCHMARKS to use an explicitly reviewed report instead.
EOF
}

case "${1:-}" in
    "") ;;
    --publish) (($# == 1)) || { usage >&2; exit 2; }; exec bash "$(dirname -- "$0")/publish-release.sh" ;;
    -h|--help) usage; exit ;;
    *) usage >&2; exit 2 ;;
esac
(( $# <= 1 )) || { usage >&2; exit 2; }

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
repo=zenskypj/Hayate
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]] || {
    echo "Unsupported release version in Cargo.toml." >&2; exit 1;
}
tag=v$version
[[ $(uname -m) == x86_64 ]] || { echo "The release build requires x86-64 Linux." >&2; exit 1; }
for tool in cargo python3 x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres \
    x86_64-w64-mingw32-objdump glib-compile-schemas dpkg-deb dpkg-shlibdeps sha256sum; do
    command -v "$tool" >/dev/null || { echo "Missing build tool: $tool" >&2; exit 1; }
done
appimagetool=${HAYATE_APPIMAGETOOL:-${KAZE_APPIMAGETOOL:-appimagetool}}
if ! command -v "$appimagetool" >/dev/null && [[ -x .build-tools/bin/appimagetool ]]; then
    appimagetool=$root/.build-tools/bin/appimagetool
fi
command -v "$appimagetool" >/dev/null || { echo "Missing appimagetool." >&2; exit 1; }
appimagetool=$(realpath "$(command -v "$appimagetool")")
cargo about --version >/dev/null
HAYATE_MSYS_PREFIX=${HAYATE_MSYS_PREFIX:-${KAZE_MSYS_PREFIX:-}}
HAYATE_MSYS_PACKAGE_MANIFEST=${HAYATE_MSYS_PACKAGE_MANIFEST:-${KAZE_MSYS_PACKAGE_MANIFEST:-}}
HAYATE_NATIVE_SOURCES_FILE=${HAYATE_NATIVE_SOURCES_FILE:-${KAZE_NATIVE_SOURCES_FILE:-}}
HAYATE_RELEASE_CHANGES=${HAYATE_RELEASE_CHANGES:-${KAZE_RELEASE_CHANGES:-}}
msys_prefix=$(realpath "${HAYATE_MSYS_PREFIX:?Set HAYATE_MSYS_PREFIX to the MSYS2 mingw64 runtime.}")
[[ -f "$msys_prefix/bin/libgtk-3-0.dll" && -d "$msys_prefix/share/licenses" ]] || {
    echo "MSYS2 GTK DLLs or notices are missing." >&2; exit 1;
}
msys_manifest=
if [[ -n ${HAYATE_MSYS_PACKAGE_MANIFEST:-} ]]; then
    msys_manifest=$(realpath "$HAYATE_MSYS_PACKAGE_MANIFEST")
    [[ -s "$msys_manifest" ]] || { echo "MSYS2 package manifest is empty." >&2; exit 1; }
fi
changes=
if [[ -r "docs/releases/$tag.md" ]]; then
    changes=$root/docs/releases/$tag.md
fi
if [[ -n ${HAYATE_RELEASE_CHANGES:-} ]]; then
    changes=$(realpath "$HAYATE_RELEASE_CHANGES")
    [[ -r "$changes" ]] || { echo "Release changes file is unreadable." >&2; exit 1; }
fi
benchmarks=${HAYATE_RELEASE_BENCHMARKS:-"$root/docs/releases/$tag.benchmarks.md"}
if [[ -n ${HAYATE_RELEASE_BENCHMARKS:-} || -e "$benchmarks" ]]; then
    [[ -f "$benchmarks" && -r "$benchmarks" && -s "$benchmarks" ]] || {
        echo "Release benchmark report is unreadable or empty." >&2
        exit 1
    }
    benchmarks=$(realpath "$benchmarks")
else
    benchmarks=
fi
native_sources=
if [[ -n ${HAYATE_NATIVE_SOURCES_FILE:-} ]]; then
    native_sources=$(realpath "$HAYATE_NATIVE_SOURCES_FILE")
    [[ -s "$native_sources" ]] || { echo "The native source index is empty." >&2; exit 1; }
fi

out=$root/dist/releases/$tag
[[ ! -e "$out" ]] || { echo "Release output already exists: $out" >&2; exit 1; }
mkdir -p -- "$(dirname -- "$out")"
scratch=$(mktemp -d "$(dirname -- "$out")/.build-$tag.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir "$scratch/assets"


export CARGO_TARGET_DIR=$(realpath -m "${CARGO_TARGET_DIR:-$root/target/release-packaging}")
cargo_dir=${CARGO_HOME:-$HOME/.cargo}
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(pwd)=/hayate"$'\x1f'"--remap-path-prefix=$CARGO_TARGET_DIR=/cargo-build"$'\x1f'"--remap-path-prefix=$cargo_dir=/cargo"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$(pwd)=/hayate -ffile-prefix-map=$CARGO_TARGET_DIR=/cargo-build -ffile-prefix-map=$cargo_dir=/cargo"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
# aws-lc-sys ships its x86-64 Windows assembly as objects, covered by the
# checksum in Cargo.lock. Use them so that no NASM is needed here.
export AWS_LC_SYS_PREBUILT_NASM=1

cargo fetch --locked
report=$scratch/assets/OPEN_SOURCE_LICENSES.html
python3 tools/generate_licenses.py --offline --output "$report"
digest=$(sha256sum < "$report")
export HAYATE_LICENSES_HTML=$CARGO_TARGET_DIR/release-notices/${digest%% *}.html
mkdir -p "$(dirname -- "$HAYATE_LICENSES_HTML")"
if ! cmp -s "$report" "$HAYATE_LICENSES_HTML"; then
    cp "$report" "$HAYATE_LICENSES_HTML"
fi
# Keep build-host paths out of Rust and C output, then inspect staged native
# binaries before they are wrapped in compressed installers.
cargo build --release --locked --offline --bins
cargo build --release --locked --offline --bins --target x86_64-pc-windows-gnu
python3 - "$root" "$msys_prefix" "$CARGO_TARGET_DIR" "$cargo_dir" <<'PY'
from pathlib import Path
import os
import sys

root, prefix, target, cargo_dir = sys.argv[1:]
home = Path.home()
private = [root, prefix, target, cargo_dir, str(home)]
checks = [p.encode() for p in private if len(p) > 5 and p not in {"/usr/local", "/usr/share"}]
for binary in (
    Path(target) / "release/hayate",
    Path(target) / "x86_64-pc-windows-gnu/release/hayate.exe",
    Path(target) / "x86_64-pc-windows-gnu/release/hayate-css-worker.exe",
):
    data = binary.read_bytes()
    if any(p in data or os.fsdecode(p).encode("utf-16-le") in data for p in checks):
        raise SystemExit(f"Local build path found in {binary.name}.")
PY

appimage=HayateBrowser-$version-x86_64.AppImage
deb=hayate-browser_${version}_amd64.deb
deb_version=${version/-/\~}
exe=HayateBrowser-$version-Windows-x64.exe
APPIMAGE_EXTRACT_AND_RUN=1 VERSION="$version" PATH="$(dirname -- "$appimagetool"):$PATH" \
    python3 packaging/build.py "$scratch/Hayate.AppDir" \
    --rust-binary "$CARGO_TARGET_DIR/release/hayate" --appimage "$scratch/assets/$appimage" \
    --appimagetool "$appimagetool"
python3 packaging/build-deb.py --binary "$CARGO_TARGET_DIR/release/hayate" --version "$deb_version" \
    "$scratch/assets/$deb"
windows=()
if [[ -n "$msys_manifest" ]]; then windows+=(--package-manifest "$msys_manifest"); fi
if [[ -d "$root/.build-tools/nsis/usr" ]]; then
    export HAYATE_NSIS_ROOT="$root/.build-tools/nsis/usr"
fi
python3 packaging/build-windows.py \
    --binary "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/hayate.exe" --msys-prefix "$msys_prefix" \
    --licenses-output "$scratch/notices/Windows" "${windows[@]}" "$scratch/assets/$exe"
cp -a "$scratch/Hayate.AppDir/usr/share/doc/hayate/licenses" "$scratch/notices/AppImage"
{
    "$scratch/assets/$appimage" --appimage-version
    "$scratch/assets/$appimage" --appimage-help | sed -n '/^License:$/,$p'
} > "$scratch/notices/AppImage/appimage-runtime.txt"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    -czf "$scratch/assets/NATIVE_LICENSE_NOTICES.tar.gz" -C "$scratch/notices" AppImage Windows

assets=("$appimage" "$deb" "$exe" OPEN_SOURCE_LICENSES.html NATIVE_LICENSE_NOTICES.tar.gz)
if [[ -n "$native_sources" ]]; then
    cp -- "$native_sources" "$scratch/assets/NATIVE_SOURCES.md"
    assets+=(NATIVE_SOURCES.md)
fi
(
    cd "$scratch/assets"
    sha256sum "${assets[@]}" > SHA256SUMS
)
cat > "$scratch/assets/RELEASE_NOTES.md" <<EOF
Hayate Browser $version は、動作確認を目的とした実験版です。無保証で提供します。
法律が許す範囲で、利用によって発生した損害について開発者は責任を負いません。

### ダウンロード

- Linux x86-64（AppImage）: **$appimage**
- Debian / Ubuntu amd64: **$deb**
- Windows x64: **$exe**

Windows 版は署名証明書の費用を確保できていないため、コード署名されていません。
SmartScreen やセキュリティ対策ソフトで警告・ブロックが発生することがあります。

各ファイルはこのページの **Assets** にあります。SHA-256 は **SHA256SUMS**、
ライセンスは **OPEN_SOURCE_LICENSES.html** と **NATIVE_LICENSE_NOTICES.tar.gz** をご覧ください。
Hayate のソースは [リリースタグ](https://github.com/$repo/tree/$tag) にあります。
EOF
if [[ -n "$changes" ]]; then
    printf '\n### 変更内容\n\n' >> "$scratch/assets/RELEASE_NOTES.md"
    cat -- "$changes" >> "$scratch/assets/RELEASE_NOTES.md"
fi

if [[ -n "$benchmarks" ]]; then
    printf '\n' >> "$scratch/assets/RELEASE_NOTES.md"
    cat -- "$benchmarks" >> "$scratch/assets/RELEASE_NOTES.md"
else
    printf '\n### ベンチマークと互換性\n\nこの版の Speedometer、Test262、WPT の測定結果は未掲載です。\n' >> "$scratch/assets/RELEASE_NOTES.md"
fi

mv -T -- "$scratch/assets" "$out"
printf 'Release files: %s\n' "$out"
