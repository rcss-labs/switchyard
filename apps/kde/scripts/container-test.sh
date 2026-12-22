#!/usr/bin/env bash
# Configure, build and run all tests inside the build container (QT_QPA_PLATFORM=offscreen).
set -euo pipefail
cd "$(dirname "$0")/.."
build_dir="${BUILD_DIR:-/tmp/sy-build}"
cmake -S . -B "$build_dir" -G Ninja -DCMAKE_BUILD_TYPE=Debug
cmake --build "$build_dir"
export QT_QPA_PLATFORM=offscreen
ctest --test-dir "$build_dir" --output-on-failure --parallel "$(nproc)" --exclude-regex '^tst_qml$'

# tst_qml mostly waits for the user interface, so its functions run in several processes at once.
qml="$(find "$build_dir" -name tst_qml -type f -perm -u+x)"
shards=6 pids=() failed=0
logs="$(mktemp -d)"
mapfile -t functions < <("$qml" -functions 2>/dev/null | sed -n 's/^\([A-Za-z0-9_]*\)()$/\1/p')
if [[ ${#functions[@]} -lt 10 ]]; then
    echo "container-test.sh: found only ${#functions[@]} functions in tst_qml" >&2
    exit 1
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
echo "tst_qml: ${#functions[@]} functions in $shards processes"
exit "$failed"
