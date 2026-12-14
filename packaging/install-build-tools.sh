#!/bin/sh
set -eu

if [ "$(uname -m)" != x86_64 ]; then
    echo "This installer pins the x86_64 AppImage build tools." >&2
    exit 1
fi

project=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
destination="$project/.build-tools"
mkdir -p "$destination/bin"
work=$(mktemp -d "$destination/install.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

install_asset() {
    repository=$1
    id=$2
    filename=$3
    expected=$4
    asset="$destination/$filename"
    if test -f "$asset" && printf '%s  %s\n' "$expected" "$asset" | sha256sum -c --status -; then
        return
    fi
    temporary="$work/$filename"
    if ! curl -sSfL --max-time 90 -H 'Accept: application/octet-stream' \
        "https://api.github.com/repos/AppImage/$repository/releases/assets/$id" -o "$temporary"; then
        # Shared CI runners may hit the unauthenticated API limit. The same
        # pinned checksum below applies even if the continuous tag moves.
        curl -sSfL --max-time 90 --retry 2 \
            "https://github.com/AppImage/$repository/releases/download/continuous/$filename" -o "$temporary"
    fi
    printf '%s  %s\n' "$expected" "$temporary" | sha256sum -c -
    chmod 755 "$temporary"
    mv -f -- "$temporary" "$asset"
}

install_asset appimagetool 715388534 appimagetool-x86_64.AppImage \
    e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03
install_asset type2-runtime 657374641 runtime-x86_64 \
    617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46

install_nsis() {
    nsis="$destination/nsis"
    if test -x "$nsis/usr/bin/makensis" && test -f "$nsis/usr/share/nsis/Stubs/zlib-amd64-unicode"; then
        return
    fi
    if ! command -v dpkg-deb >/dev/null 2>&1; then
        echo "NSIS provisioning needs dpkg-deb from the Debian/Ubuntu package manager." >&2
        exit 1
    fi
    version=3.09-4ubuntu1
    install_deb() {
        package=$1
        architecture=$2
        expected=$3
        temporary="$work/$package.deb"
        curl -sSfL --max-time 120 \
            "https://archive.ubuntu.com/ubuntu/pool/universe/n/nsis/${package}_${version}_${architecture}.deb" \
            -o "$temporary"
        printf '%s  %s\n' "$expected" "$temporary" | sha256sum -c -
        dpkg-deb -x "$temporary" "$work/nsis-root"
    }
    install_deb nsis amd64 9e061bef1a8b611aeb2ea76d9a3bd7722b960ca1a9dff8e38d2ab51e5a8f5e5b
    install_deb nsis-common all 49471b9debdee4751ebb4caf6b705cc4c678eebfaecefbe56362258893f85859
    rm -rf -- "$nsis"
    mkdir -p "$nsis"
    mv "$work/nsis-root/usr" "$nsis/usr"
    NSISDIR="$nsis/usr/share/nsis" "$nsis/usr/bin/makensis" -VERSION
}

install_nsis

cat > "$work/appimagetool" <<'WRAPPER'
#!/bin/sh
set -eu
directory=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
exec "$directory/appimagetool-x86_64.AppImage" --appimage-extract-and-run \
    --runtime-file "$directory/runtime-x86_64" "$@"
WRAPPER
chmod 755 "$work/appimagetool"
mv -f -- "$work/appimagetool" "$destination/bin/appimagetool"
"$destination/bin/appimagetool" --version
