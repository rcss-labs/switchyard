#!/usr/bin/env bash
# Builds and tests the Mac app, with Xcode or only the command line tools.
set -euo pipefail

if [[ ${1:-} == --help || ${1:-} == -h ]]; then
    echo "Usage: apps/macos/scripts/test.sh    Builds the Mac app and runs its tests"
    exit 0
fi
if (($# > 0)); then
    echo "test.sh takes no arguments (see --help)" >&2
    exit 2
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."

if [[ ! -d .ghostty/GhosttyKit.xcframework ]]; then
    echo "test.sh: the terminal library is missing: run apps/macos/scripts/build-ghostty.sh first" >&2
    exit 3
fi

# Swift finds the Testing module of Xcode by itself, but not the one of the command line tools.
options=()
developer="$(xcode-select -p)"
if [[ $developer == */CommandLineTools ]]; then
    library="$developer/Library/Developer"
    options=(
        -Xswiftc -F -Xswiftc "$library/Frameworks"
        -Xlinker -F -Xlinker "$library/Frameworks"
        -Xlinker -rpath -Xlinker "$library/Frameworks"
        -Xlinker -rpath -Xlinker "$library/usr/lib"
    )
fi

# ${options[@]+...}: the bash of macOS takes an empty list for an unset variable.
swift build --build-tests ${options[@]+"${options[@]}"}
# No test may be heard on the Mac it runs on.
export SWITCHYARD_NO_SOUND=1
# One test at a time: nearly all of them need the main thread, and started together they wait for each
# other until their time limits pass on a slow Mac, such as GitHub's Intel ones.
# Freed memory is overwritten, so that using it afterwards fails here and not on somebody's Mac.
MallocScribble=1 swift test --skip-build --no-parallel ${options[@]+"${options[@]}"}
