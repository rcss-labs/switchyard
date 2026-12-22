#!/usr/bin/env bash
#
# Fails unless every part of Switchyard carries the version that is being released. A part with
# an older version would offer the same update again after installing it.

set -euo pipefail

if [[ ${1:-} == --help || $# -ne 1 ]]; then
    echo "Usage: check-version.sh X.Y.Z"
    echo "Exit codes: 0 all match, 1 mismatch, 2 usage error"
    [[ ${1:-} == --help ]] && exit 0
    exit 2
fi
version=$1
if [[ ! $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
    echo "check-version.sh: version must look like 1.2.3" >&2
    exit 2
fi
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

failed=0
for file in Cargo.toml apps/gnome/Cargo.toml; do
    found="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo_root/$file")"
    if [[ $found != "$version" ]]; then
        echo "check-version.sh: $file has version ${found:-none}, not $version" >&2
        failed=1
    fi
done
exit "$failed"
