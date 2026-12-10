#!/usr/bin/env bash
# Verify and publish the draft produced by the version tag's package smoke tests.
#
# Usage: packaging/publish-release.sh [--check] [changes.md]
# --check verifies the draft and all its assets without publishing.
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
repo=zenskypj/Hayate
check=false
changes=${HAYATE_RELEASE_CHANGES:-${KAZE_RELEASE_CHANGES:-}}
for argument in "$@"; do
    case "$argument" in
        --check) check=true ;;
        -h|--help)
            sed -n '2,5p' "$0" | sed 's/^# \{0,1\}//'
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
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]] || exit 2
tag=v$version
commit=$(git rev-parse HEAD)
tagged_commit=$(git ls-remote "https://github.com/$repo.git" "refs/tags/$tag" "refs/tags/$tag^{}" |
    awk '$2 ~ /\^\{\}$/ { peeled=$1 } $2 !~ /\^\{\}$/ { ref=$1 } END { print peeled ? peeled : ref }')
[[ "$commit" == "$tagged_commit" ]] || {
    echo "The pushed tag $tag must point at this checkout." >&2
    exit 1
}
run=$(gh run list --repo "$repo" --workflow release-draft.yml --event push \
    --commit "$commit" --status success --limit 20 --json databaseId,headBranch \
    --jq "map(select(.headBranch == \"$tag\")) | first | .databaseId // empty")
[[ -n "$run" ]] || {
    echo "Package smoke tests have not passed for $tag." >&2
    exit 1
}
[[ $(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft) == true ]] || {
    echo "$tag has no unpublished draft." >&2
    exit 1
}

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
gh run download "$run" --repo "$repo" --name release-assets --dir "$scratch/tested"
gh release download "$tag" --repo "$repo" --dir "$scratch/draft" \
    --pattern '*.AppImage' --pattern '*.deb' --pattern '*.exe' --pattern SHA256SUMS \
    --pattern OPEN_SOURCE_LICENSES.html --pattern NATIVE_LICENSE_NOTICES.tar.gz
cmp "$scratch/tested/SHA256SUMS" "$scratch/draft/SHA256SUMS"
(cd "$scratch/draft" && sha256sum --check --strict SHA256SUMS)
if $check; then
    printf 'Verified draft %s against package smoke run %s.\n' "$tag" "$run"
    exit 0
fi

[[ -z $(git status --porcelain --untracked-files=all) ]] || {
    echo "Publish from a clean Git checkout." >&2
    exit 1
}
mkdir "$scratch/reviewed"
gh release view "$tag" --repo "$repo" --json body --jq .body > "$scratch/reviewed/notes.md"
native_sources=${HAYATE_NATIVE_SOURCES_FILE:-${KAZE_NATIVE_SOURCES_FILE:-}}
if [[ -n "$native_sources" ]]; then
    cp -- "$native_sources" "$scratch/reviewed/NATIVE_SOURCES.md"
    [[ -s "$scratch/reviewed/NATIVE_SOURCES.md" ]]
    printf '\n同梱するネイティブライブラリの対応ソースは **NATIVE_SOURCES.md** をご覧ください。\n' >> "$scratch/reviewed/notes.md"
else
    source_url=${HAYATE_NATIVE_SOURCE_URL:-${KAZE_NATIVE_SOURCE_URL:-}}
    python3 - "$source_url" <<'PY'
from ipaddress import ip_address
from sys import argv
from urllib.parse import urlsplit

url = urlsplit(argv[1])
host = url.hostname or ""
try:
    public = ip_address(host).is_global
except ValueError:
    public = "." in host and not host.endswith((".local", ".localhost", ".test", ".invalid", ".example"))
if (url.scheme != "https" or not public or url.username is not None or url.password is not None
        or url.query or any(character.isspace() for character in argv[1])):
    raise SystemExit("Set HAYATE_NATIVE_SOURCES_FILE or a public HAYATE_NATIVE_SOURCE_URL without credentials.")
PY
    curl --fail --silent --show-error --location --head --max-time 20 "$source_url" >/dev/null
    printf '\n同梱するネイティブライブラリの対応ソースは %s にあります。\n' "$source_url" >> "$scratch/reviewed/notes.md"
fi
if [[ -n "$changes" ]]; then
    printf '\n### 変更内容\n\n' >> "$scratch/reviewed/notes.md"
    cat -- "$changes" >> "$scratch/reviewed/notes.md"
fi
gitleaks dir --no-banner --redact=100 --max-archive-depth 2 "$scratch/draft"
gitleaks dir --no-banner --redact=100 "$scratch/reviewed"
if [[ -f "$scratch/reviewed/NATIVE_SOURCES.md" ]]; then
    gh release upload "$tag" --repo "$repo" --clobber "$scratch/reviewed/NATIVE_SOURCES.md"
fi
gh release edit "$tag" --repo "$repo" --title "Hayate Browser $version (experimental)" --notes-file "$scratch/reviewed/notes.md" --prerelease --draft=false
gh release view "$tag" --repo "$repo" --json url --jq .url
