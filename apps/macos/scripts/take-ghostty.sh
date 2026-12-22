#!/usr/bin/env bash
#
# Takes the terminal library that the owner's Mac built (scripts/mac-runner.sh library) from the
# folder that the virtual machine of a job shares read-only. It builds nothing: what a job runs
# must not decide the content of the library, which ends up in the released app.

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: take-ghostty.sh [--from DIR] [output-directory]

Copies the library made from this checkout's apps/macos/scripts/build-ghostty.sh and patches out of
DIR (default: "/Volumes/My Shared Files/library") to the output directory (default:
apps/macos/.ghostty).

Exit codes: 0 success, 2 usage error, 3 the library of this version is missing
USAGE
}

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
from="/Volumes/My Shared Files/library"
output_dir=""
while (($# > 0)); do
    case "$1" in
        --help | -h) usage; exit 0 ;;
        --from) from="${2:?--from needs a directory}"; shift 2 ;;
        -*) usage >&2; exit 2 ;;
        *) if [[ -n $output_dir ]]; then usage >&2; exit 2; fi; output_dir="$1"; shift ;;
    esac
done
output_dir="${output_dir:-$script_dir/../.ghostty}"

# The same hash that build-ghostty.sh writes into "built-from".
made_from="$(cat "$script_dir/build-ghostty.sh" "$script_dir"/ghostty/*.patch | shasum -a 256 | cut -d ' ' -f 1)"
kept="$from/$made_from"
if [[ ! -f $kept/built-from || $(cat "$kept/built-from") != "$made_from" || ! -d $kept/GhosttyKit.xcframework ]]; then
    {
        echo "take-ghostty.sh: the Mac that runs this job has no terminal library for this version of"
        echo "apps/macos/scripts/build-ghostty.sh and its patches ($made_from)."
        echo "The owner builds it once, on that Mac, after the change is on main:"
        echo "  scripts/mac-runner.sh library"
        echo "Then run this job again. A GitHub Mac is not used on purpose."
    } >&2
    exit 3
fi
mkdir -p "$output_dir"
rm -rf "$output_dir/GhosttyKit.xcframework"
ditto "$kept/GhosttyKit.xcframework" "$output_dir/GhosttyKit.xcframework"
cp "$kept/ghostty-LICENSE" "$output_dir/ghostty-LICENSE"
cp "$kept/built-from" "$output_dir/built-from"
