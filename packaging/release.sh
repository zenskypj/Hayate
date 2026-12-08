#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: packaging/release.sh [--publish]

Build x86-64 AppImage, deb and Windows EXE, SHA256SUMS, and license files.
Set KAZE_MSYS_PREFIX to the reviewed MSYS2 mingw64 GTK runtime.
Set KAZE_MSYS_PACKAGE_MANIFEST to the package name/version list for that prefix.
Set KAZE_APPIMAGETOOL if appimagetool is outside PATH.
With --publish, use a clean checkout of GitHub main or an existing release tag. Set
KAZE_NATIVE_SOURCE_URL to the corresponding source location for its bundled
native libraries, or set KAZE_NATIVE_SOURCES_FILE to a reviewed Markdown index
of the exact source packages. The release is published as an experimental prerelease.
EOF
}

publish=false
case "${1:-}" in
    "") ;;
    --publish) publish=true ;;
    -h|--help) usage; exit ;;
    *) usage >&2; exit 2 ;;
esac
(( $# <= 1 )) || { usage >&2; exit 2; }

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
repo=zenskypj/Kaze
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
appimagetool=${KAZE_APPIMAGETOOL:-appimagetool}
if ! command -v "$appimagetool" >/dev/null && [[ -x .build-tools/bin/appimagetool ]]; then
    appimagetool=$root/.build-tools/bin/appimagetool
fi
command -v "$appimagetool" >/dev/null || { echo "Missing appimagetool." >&2; exit 1; }
appimagetool=$(realpath "$(command -v "$appimagetool")")
cargo about --version >/dev/null
msys_prefix=$(realpath "${KAZE_MSYS_PREFIX:?Set KAZE_MSYS_PREFIX to the MSYS2 mingw64 runtime.}")
[[ -f "$msys_prefix/bin/libgtk-3-0.dll" && -d "$msys_prefix/share/licenses" ]] || {
    echo "MSYS2 GTK DLLs or notices are missing." >&2; exit 1;
}
msys_manifest=
if [[ -n ${KAZE_MSYS_PACKAGE_MANIFEST:-} ]]; then
    msys_manifest=$(realpath "$KAZE_MSYS_PACKAGE_MANIFEST")
    [[ -s "$msys_manifest" ]] || { echo "MSYS2 package manifest is empty." >&2; exit 1; }
fi
changes=
if [[ -n ${KAZE_RELEASE_CHANGES:-} ]]; then
    changes=$(realpath "$KAZE_RELEASE_CHANGES")
    [[ -r "$changes" ]] || { echo "Release changes file is unreadable." >&2; exit 1; }
fi
native_sources=
if [[ -n ${KAZE_NATIVE_SOURCES_FILE:-} ]]; then
    native_sources=$(realpath "$KAZE_NATIVE_SOURCES_FILE")
    [[ -s "$native_sources" ]] || { echo "The native source index is empty." >&2; exit 1; }
fi

out=$root/dist/releases/$tag
[[ ! -e "$out" ]] || { echo "Release output already exists: $out" >&2; exit 1; }
mkdir -p -- "$(dirname -- "$out")"
scratch=$(mktemp -d "$(dirname -- "$out")/.build-$tag.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir "$scratch/assets"

if $publish; then
    [[ -n "$msys_manifest" ]] || { echo "Publishing requires the MSYS2 package manifest." >&2; exit 1; }
    if [[ -z "$native_sources" ]]; then
        [[ ${KAZE_NATIVE_SOURCE_URL:-} =~ ^https://[^[:space:]]+$ ]] || {
            echo "Set KAZE_NATIVE_SOURCE_URL or KAZE_NATIVE_SOURCES_FILE for the bundled native libraries." >&2
            exit 1
        }
        python3 - "$KAZE_NATIVE_SOURCE_URL" <<'PY'
from ipaddress import ip_address
from sys import argv
from urllib.parse import urlsplit

url = urlsplit(argv[1])
host = url.hostname or ""
try:
    public = ip_address(host).is_global
except ValueError:
    public = "." in host and not host.endswith((".local", ".localhost", ".test", ".invalid", ".example"))
if not public or url.username is not None or url.password is not None or url.query:
    raise SystemExit("Use a public native-source URL without credentials or query parameters.")
PY
        curl --fail --silent --show-error --location --head --max-time 20 "$KAZE_NATIVE_SOURCE_URL" >/dev/null
    fi
    [[ -z "$(git status --porcelain --untracked-files=all)" ]] || {
        echo "Publish from a clean Git checkout." >&2; exit 1;
    }
    commit=$(git rev-parse HEAD)
    remote_refs=$(git ls-remote "https://github.com/$repo.git" refs/heads/main "refs/tags/$tag" "refs/tags/$tag^{}")
    tagged_commit=$(awk '$2 ~ /^refs\/tags\// { commit=$1 } END { print commit }' <<< "$remote_refs")
    if [[ -n "$tagged_commit" ]]; then
        [[ "$commit" == "$tagged_commit" ]] || { echo "GitHub tag $tag does not match HEAD." >&2; exit 1; }
        tag_options=(--verify-tag)
    else
        main_commit=$(awk '$2 == "refs/heads/main" { print $1 }' <<< "$remote_refs")
        [[ "$commit" == "$main_commit" ]] || { echo "Push the reviewed source to GitHub main before publishing." >&2; exit 1; }
        tag_options=(--target "$commit")
    fi
    mkdir "$scratch/source"
    git archive HEAD | tar -xf - -C "$scratch/source"
    gitleaks dir --no-banner --redact=100 "$scratch/source"
    export KAZE_PUBLIC_RELEASE=1
    cd "$scratch/source"
fi

export CARGO_TARGET_DIR=$(realpath -m "${CARGO_TARGET_DIR:-$root/target/release-packaging}")
cargo_dir=${CARGO_HOME:-$HOME/.cargo}
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(pwd)=/kaze"$'\x1f'"--remap-path-prefix=$CARGO_TARGET_DIR=/cargo-build"$'\x1f'"--remap-path-prefix=$cargo_dir=/cargo"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$(pwd)=/kaze -ffile-prefix-map=$CARGO_TARGET_DIR=/cargo-build -ffile-prefix-map=$cargo_dir=/cargo"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc

cargo fetch --locked
report=$scratch/assets/OPEN_SOURCE_LICENSES.html
python3 tools/generate_licenses.py --offline --output "$report"
digest=$(sha256sum < "$report")
export KAZE_LICENSES_HTML=$CARGO_TARGET_DIR/release-notices/${digest%% *}.html
mkdir -p "$(dirname -- "$KAZE_LICENSES_HTML")"
if ! cmp -s "$report" "$KAZE_LICENSES_HTML"; then
    cp "$report" "$KAZE_LICENSES_HTML"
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
    Path(target) / "release/kaze",
    Path(target) / "x86_64-pc-windows-gnu/release/kaze.exe",
    Path(target) / "x86_64-pc-windows-gnu/release/kaze-css-worker.exe",
):
    data = binary.read_bytes()
    if any(p in data or os.fsdecode(p).encode("utf-16-le") in data for p in checks):
        raise SystemExit(f"Local build path found in {binary.name}.")
PY

appimage=KazeBrowser-$version-x86_64.AppImage
deb=kaze-browser_${version}_amd64.deb
deb_version=${version/-/\~}
exe=KazeBrowser-$version-Windows-x64.exe
APPIMAGE_EXTRACT_AND_RUN=1 VERSION="$version" PATH="$(dirname -- "$appimagetool"):$PATH" \
    python3 packaging/build.py "$scratch/Kaze.AppDir" \
    --rust-binary "$CARGO_TARGET_DIR/release/kaze" --appimage "$scratch/assets/$appimage" \
    --appimagetool "$appimagetool"
python3 packaging/build-deb.py --binary "$CARGO_TARGET_DIR/release/kaze" --version "$deb_version" \
    "$scratch/assets/$deb"
windows=()
if [[ -n "$msys_manifest" ]]; then windows+=(--package-manifest "$msys_manifest"); fi
if [[ -d "$root/.build-tools/nsis/usr" ]]; then
    export KAZE_NSIS_ROOT="$root/.build-tools/nsis/usr"
fi
python3 packaging/build-windows.py \
    --binary "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/kaze.exe" --msys-prefix "$msys_prefix" \
    --licenses-output "$scratch/notices/Windows" "${windows[@]}" "$scratch/assets/$exe"
cp -a "$scratch/Kaze.AppDir/usr/share/doc/kaze/licenses" "$scratch/notices/AppImage"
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
Kaze Browser $version は、動作確認を目的とした実験版です。無保証で提供します。
法律が許す範囲で、利用によって発生した損害について開発者は責任を負いません。

### ダウンロード

- Linux x86-64（AppImage）: **$appimage**
- Debian / Ubuntu amd64: **$deb**
- Windows x64: **$exe**

Windows 版は署名証明書の費用を確保できていないため、コード署名されていません。
SmartScreen やセキュリティ対策ソフトで警告・ブロックが発生することがあります。

各ファイルはこのページの **Assets** にあります。SHA-256 は **SHA256SUMS**、
ライセンスは **OPEN_SOURCE_LICENSES.html** と **NATIVE_LICENSE_NOTICES.tar.gz** をご覧ください。
Kaze のソースは [リリースタグ](https://github.com/$repo/tree/$tag) にあります。
EOF
if [[ -n "$changes" ]]; then
    printf '\n### 変更内容\n\n' >> "$scratch/assets/RELEASE_NOTES.md"
    cat -- "$changes" >> "$scratch/assets/RELEASE_NOTES.md"
fi
if $publish; then
    if [[ -n "$native_sources" ]]; then
        printf '\n同梱するネイティブライブラリの対応ソースは **NATIVE_SOURCES.md** をご覧ください。\n' \
            >> "$scratch/assets/RELEASE_NOTES.md"
    else
        printf '\n同梱するネイティブライブラリの対応ソースは %s にあります。\n' \
            "$KAZE_NATIVE_SOURCE_URL" >> "$scratch/assets/RELEASE_NOTES.md"
    fi
    gitleaks dir --no-banner --redact=100 "$scratch/Kaze.AppDir"
    gitleaks dir --no-banner --redact=100 --max-archive-depth 2 "$scratch/assets"
fi

mv -T -- "$scratch/assets" "$out"
printf 'Release files: %s\n' "$out"
if $publish; then
    for i in "${!assets[@]}"; do assets[$i]="$out/${assets[$i]}"; done
    gh release create "$tag" --repo "$repo" "${tag_options[@]}" --prerelease \
        --title "Kaze Browser $version (experimental)" --notes-file "$out/RELEASE_NOTES.md" \
        "${assets[@]}" "$out/SHA256SUMS"
fi
