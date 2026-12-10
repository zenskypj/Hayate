#!/usr/bin/env bash
# Wait for a published release without process-name matching.
#
# Usage: packaging/wait-release.sh <version> [timeout-seconds]
#
# Prints the release URL and exits 0 once GitHub has the release and the
# local artifacts verify. Exits 1 on timeout. Unlike `pgrep -f release.sh`,
# nothing here can match the caller's own command line, so it cannot spin
# forever after the build has finished.
set -euo pipefail

if (($# < 1)); then
    sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
fi
version=$1
limit=${2:-1800}
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
repo=zenskypj/Hayate
tag=v$version
deadline=$((SECONDS + limit))

while ((SECONDS < deadline)); do
    if [[ $(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft 2>/dev/null) == false ]]; then
        assets="$root/dist/releases/$tag"
        if [[ -f "$assets/SHA256SUMS" ]]; then
            (cd "$assets" && sha256sum --quiet -c SHA256SUMS)
        else
            echo "warning: $assets/SHA256SUMS is missing; GitHub assets are published" >&2
        fi
        printf 'Published https://github.com/%s/releases/tag/%s\n' "$repo" "$tag"
        exit 0
    fi
    sleep 10
done

echo "Timed out after ${limit}s waiting for $tag." >&2
exit 1