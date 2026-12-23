#!/usr/bin/env bash
# Builds and tests the Mac app, with Xcode or only the command line tools.
set -euo pipefail

# What every pull request has to pass (--critical): talking to Core and keeping what is on screen right. The app itself is built and linked, but its window and terminal tests are not run.
critical='(ModelsTests|ClientTests|StoreTests|ContractAdditionsTests|RealCoreDifferencesTests|SessionSafety[A-Za-z]*Tests|ConfirmationTests|WorkspaceModelTests|DirectPaneStateTests|DirectTerminalModelsTests|WorkersLayoutTests|WorkersModelTests|QuestionModelTests|QuestionStoreTests|ScrollbackSearchTests|DialogTextTests|DialogCommandTests|DialogWaitTests|ConnectorRulesTests|ConnectorStoreTests)'
only=()
faster=()
case "${1:-}" in
    "") ;;
    --critical)
        only=(--filter "^SwitchyardKitTests\\.$critical/")
        export SWITCHYARD_KIT_TESTS_ONLY=1
        faster=(--disable-index-store -Xswiftc -gnone)
        ;;
    -h | --help)
        echo "Usage: apps/macos/scripts/test.sh [--critical]"
        echo "Builds the Mac app and runs its tests, or only the critical ones."
        exit 0
        ;;
    *) echo "test.sh: unknown argument $1 (see --help)" >&2; exit 2 ;;
esac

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
swift build --build-tests ${faster[@]+"${faster[@]}"} ${options[@]+"${options[@]}"}
# No test may be heard on the Mac it runs on.
export SWITCHYARD_NO_SOUND=1
# One test at a time: nearly all of them need the main thread, and started together they wait for each
# other until their time limits pass on a slow Mac, such as GitHub's Intel ones.
# Freed memory is overwritten, so that using it afterwards fails here and not on somebody's Mac.
MallocScribble=1 swift test --skip-build --no-parallel ${faster[@]+"${faster[@]}"} ${only[@]+"${only[@]}"} ${options[@]+"${options[@]}"}
