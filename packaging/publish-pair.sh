#!/bin/sh
# Publish an already built and verified Linux/Windows development pair.
set -eu

if [ "$#" -ne 1 ] || [ ! -d "$1" ]; then
    printf 'Usage: %s <directory containing the AppImage and Windows installer>\n' "$0" >&2
    exit 2
fi
HAYATE_SIGNING_KEY=${HAYATE_SIGNING_KEY:-${KAZE_SIGNING_KEY:-}}
: "${HAYATE_SIGNING_KEY:?Set HAYATE_SIGNING_KEY to the path of the release signing key}"

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
source=$(CDPATH='' cd -- "$1" && pwd)
destination="$root/dist"
linux=HayateBrowser-development.AppImage
windows=HayateBrowser-Windows-x64.exe
test -s "$source/$linux"
test -x "$source/$linux"
test -s "$source/$windows"

pending=$(mktemp -d "$destination/.publish-pair.XXXXXX")
trap 'rm -f -- "$pending/$linux" "$pending/$linux.sha256" "$pending/$linux.sha256.sig" "$pending/$windows" "$pending/$windows.sha256" "$pending/$windows.sha256.sig"; rmdir "$pending"' EXIT
for name in "$linux" "$windows"; do
    cp -p -- "$source/$name" "$pending/$name"
    (cd "$pending" && sha256sum "$name" > "$name.sha256")
    openssl dgst -sha256 -sign "$HAYATE_SIGNING_KEY" \
        -out "$pending/$name.sha256.sig" "$pending/$name.sha256"
done
(cd "$pending" && sha256sum -c "$linux.sha256" "$windows.sha256")
for name in "$linux" "$windows"; do
    mv -f -- "$pending/$name" "$destination/$name"
    mv -f -- "$pending/$name.sha256" "$destination/$name.sha256"
    mv -f -- "$pending/$name.sha256.sig" "$destination/$name.sha256.sig"
done
