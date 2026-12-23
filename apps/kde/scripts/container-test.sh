#!/usr/bin/env bash
# Configure, build and run all tests inside the build container (QT_QPA_PLATFORM=offscreen).
# --critical: only what every pull request has to pass (no real `yard`, and few functions of tst_qml).
set -euo pipefail
critical=false
case "${1:-}" in
    "") ;;
    --critical) critical=true ;;
    *) echo "usage: $0 [--critical]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
build_dir="${BUILD_DIR:-/tmp/sy-build}"
options=() targets=()
if $critical; then
    # Nobody debugs this build. The fake Core is not needed, nor are the tests that are not run.
    options=(-DCMAKE_CXX_FLAGS_DEBUG=)
    targets=(--target switchyard tst_wire tst_client tst_models tst_markdown tst_links tst_insight tst_suggest tst_controller tst_qml)
fi
cmake -S . -B "$build_dir" -G Ninja -DCMAKE_BUILD_TYPE=Debug "${options[@]}"
cmake --build "$build_dir" "${targets[@]}"
export QT_QPA_PLATFORM=offscreen
skipped='^tst_qml$'
if $critical; then skipped='^(tst_qml|tst_direct|tst_restore|tst_terminal)$'; fi
other_tests() { ctest --test-dir "$build_dir" --output-on-failure --parallel "$(nproc)" --exclude-regex "$skipped"; }
others=""
# Both wait more than they compute; the whole set is large enough to disturb itself.
if $critical; then other_tests & others=$!; else other_tests; fi

# tst_qml mostly waits for the user interface, so its functions run in several processes at once.
qml="$(find "$build_dir" -name tst_qml -type f -perm -u+x)"
shards=6 pids=() failed=0
logs="$(mktemp -d)"
mapfile -t functions < <("$qml" -functions 2>/dev/null | sed -n 's/^\([A-Za-z0-9_]*\)()$/\1/p')
if [[ ${#functions[@]} -lt 10 ]]; then
    echo "container-test.sh: found only ${#functions[@]} functions in tst_qml" >&2
    exit 1
fi
if $critical; then
    # A name that is gone makes tst_qml fail, so none is dropped silently.
    functions=(
        everyQmlFileCompiles
        theApprovalBannerAndCardShowEveryPartOfTheCommand
        onlyThisFileSendsOnceAndAPlainApprovalKeepsItsButtons
        projectConsentShowsEveryHookAndOffersThreeChoicesWithoutADefault
        planApprovalStaysReachableWhilePlanFirstIsNotApproved
        allowingAllFoldersIsOffAtFirstAndSendsTheRootFolder
        quittingWithWorkingAgentsAsksNamesThemAndOnlyQuitStopsThem
    )
fi
for ((shard = 0; shard < shards; shard++)); do
    mine=()
    for ((i = shard; i < ${#functions[@]}; i += shards)); do mine+=("${functions[i]}"); done
    QT_QUICK_BACKEND=software timeout 300 "$qml" "${mine[@]}" >"$logs/$shard" 2>&1 &
    pids+=("$!")
done
for shard in "${!pids[@]}"; do
    if ! wait "${pids[shard]}"; then
        cat "$logs/$shard"
        failed=1
    fi
done
grep -h '^Totals' "$logs"/*
if [[ -n $others ]] && ! wait "$others"; then failed=1; fi
echo "tst_qml: ${#functions[@]} functions in $shards processes"
exit "$failed"
