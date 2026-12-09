#!/usr/bin/env bash
# One-shot release: find the local toolchain, build, publish, then exit.
#
# Usage: packaging/publish-release.sh [--check] [changes.md]
#
# --check verifies the toolchain and inputs without building anything.
# The optional markdown file is appended to the release notes as the change
# list; without it the notes keep only the generic download section.
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
tools=${KAZE_TOOLS_DIR:-/tmp/kaze-publication-tools}
PATH="$tools:$PATH"
check=false
changes=
for argument in "$@"; do
    case "$argument" in
        --check) check=true ;;
        -h|--help)
            sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        -*)
            echo "Unknown option: $argument" >&2
            exit 2
            ;;
        *) changes=$argument ;;
    esac
done
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
tag=v$version
missing=()

# The host usually has no cross compiler, so fall back to the prefix under
# /tmp that was extracted from the rust:1.92-bookworm container.
if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
    if [[ -x /tmp/mingw-bin/x86_64-w64-mingw32-gcc ]]; then
        PATH="/tmp/mingw-bin:/tmp/mingw/usr/bin:$PATH"
    else
        missing+=("x86_64-w64-mingw32-gcc (or /tmp/mingw-bin)")
    fi
fi
if ! command -v cargo-about >/dev/null; then
    for directory in "$tools"/cargo-about-*; do
        if [[ -x "$directory/cargo-about" ]]; then
            PATH="$directory:$PATH"
            break
        fi
    done
    command -v cargo-about >/dev/null || missing+=("cargo-about")
fi
if [[ -z ${KAZE_APPIMAGETOOL:-} ]]; then
    found=$(command -v appimagetool || true)
    for candidate in "$root/.build-tools/bin/appimagetool" /tmp/appimage_extracted_*/usr/bin/appimagetool; do
        [[ -n $found ]] && break
        [[ -x $candidate ]] && found=$candidate
    done
    if [[ -n $found ]]; then
        export KAZE_APPIMAGETOOL=$found
    else
        missing+=("appimagetool")
    fi
fi
export KAZE_MSYS_PREFIX=${KAZE_MSYS_PREFIX:-$tools/verified-msys}
[[ -d $KAZE_MSYS_PREFIX/bin ]] || missing+=("KAZE_MSYS_PREFIX ($KAZE_MSYS_PREFIX)")
export KAZE_MSYS_PACKAGE_MANIFEST=${KAZE_MSYS_PACKAGE_MANIFEST:-$tools/msys-official-manifest.tsv}
[[ -s $KAZE_MSYS_PACKAGE_MANIFEST ]] || missing+=("KAZE_MSYS_PACKAGE_MANIFEST ($KAZE_MSYS_PACKAGE_MANIFEST)")
if [[ -z ${KAZE_NATIVE_SOURCES_FILE:-} ]]; then
    previous=$(find dist/releases -mindepth 2 -maxdepth 2 -name NATIVE_SOURCES.md 2>/dev/null | sort -V | tail -1 || true)
    if [[ -n $previous ]]; then
        staged=$(mktemp)
        sed "s/[0-9]\+\.[0-9]\+\.[0-9]\+/$version/g" "$previous" > "$staged"
        export KAZE_NATIVE_SOURCES_FILE=$staged
        trap 'rm -f -- "$staged"' EXIT
    else
        missing+=("KAZE_NATIVE_SOURCES_FILE")
    fi
fi
if [[ -n $changes ]]; then
    [[ -r $changes ]] || missing+=("changes file ($changes)")
    export KAZE_RELEASE_CHANGES=$changes
fi
for tool in cargo python3 gh glib-compile-schemas dpkg-deb dpkg-shlibdeps sha256sum gitleaks; do
    command -v "$tool" >/dev/null || missing+=("$tool")
done

if ((${#missing[@]})); then
    printf 'Missing release requirements:\n' >&2
    printf '  - %s\n' "${missing[@]}" >&2
    exit 1
fi
printf 'Release %s: mingw=%s cargo-about=%s appimagetool=%s\n' \
    "$version" \
    "$(command -v x86_64-w64-mingw32-gcc)" \
    "$(command -v cargo-about)" \
    "$KAZE_APPIMAGETOOL"

if $check; then
    printf 'Toolchain ready for %s; run without --check to build and publish.\n' "$tag"
    exit 0
fi

if [[ -n $(git status --porcelain --untracked-files=all) ]]; then
    echo "Commit every change first: publishing needs a clean checkout." >&2
    exit 1
fi

bash packaging/release.sh --publish
printf 'Published https://github.com/zenskypj/Kaze/releases/tag/%s\n' "$tag"