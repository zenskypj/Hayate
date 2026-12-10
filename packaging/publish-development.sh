#!/bin/sh
set -eu

HAYATE_SIGNING_KEY=${HAYATE_SIGNING_KEY:-${KAZE_SIGNING_KEY:-}}
: "${HAYATE_SIGNING_KEY:?Set HAYATE_SIGNING_KEY to the path of the release signing key}"

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
appdir="$root/dist/Hayate-development.AppDir"
pending=$(mktemp -d "$root/dist/.publish-development.XXXXXX")
name=HayateBrowser-development.AppImage
staged="$pending/$name"
trap 'rm -f -- "$staged" "$staged.sha256" "$staged.sha256.sig"; rmdir "$pending"' EXIT
published="$root/dist/HayateBrowser-development.AppImage"

rm -rf "$appdir" "$staged"
cargo build --release --locked --offline --manifest-path "$root/Cargo.toml"
PATH="$root/.build-tools/bin:$PATH" /usr/bin/python3 "$root/packaging/build.py" \
  "$appdir" --rust-binary "$root/target/release/hayate" --appimage "$staged"
(cd "$pending" && sha256sum "$name" > "$name.sha256")
openssl dgst -sha256 -sign "$HAYATE_SIGNING_KEY" -out "$staged.sha256.sig" "$staged.sha256"
mv -f -- "$staged" "$published"
mv -f -- "$staged.sha256" "$published.sha256"
mv -f -- "$staged.sha256.sig" "$published.sha256.sig"
rm -rf "$appdir"
printf 'Published %s\n' "$published"
