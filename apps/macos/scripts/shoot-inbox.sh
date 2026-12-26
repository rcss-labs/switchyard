#!/usr/bin/env bash
# Pictures of the whole Inbox window (AWS items and the expired login too), light and dark, against the fake Core.
# usage: scripts/shoot-inbox.sh OUTPUT_FOLDER [SAMPLES_FOLDER]; SCENARIO=tickets for 0.1.10's screens, next for 0.1.12's, watch for 0.1.13's, copies for 0.1.14's, insight for 0.1.15's, settings for the pages of Settings, servers for the servers of an agent
# Needs `swift build` first. No window takes the keyboard, and nothing of an installed Switchyard is touched.
set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" || $# -lt 1 || $# -gt 2 ]]; then
    sed -n '2,4p' "$0" | sed 's/^# //'
    [[ "${1:-}" == -* ]] && exit 0
    exit 2
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"
samples=()
[[ $# -eq 2 ]] && samples=(--samples "$2")
[[ -x "$root/.build/debug/Switchyard" && -x "$root/.build/debug/FakeCore" ]] || { echo "build first: swift build" >&2; exit 1; }

socket="/tmp/switchyard-inbox-$$.sock"
core_pid=
trap '[[ -n $core_pid ]] && kill "$core_pid" 2>/dev/null; rm -f "$socket"' EXIT

for look in light dark; do
    # A fresh fake Core for each look: opening an item marks it seen.
    "$root/.build/debug/FakeCore" --socket "$socket" --update none $([[ ${SCENARIO:-} == next ]] && echo --next --direct) $([[ ${SCENARIO:-} == watch ]] && echo --next --watch --direct) $([[ ${SCENARIO:-} == copies ]] && echo --next --copies --direct) $([[ ${SCENARIO:-} == insight ]] && echo --next --instruments --direct) $([[ ${SCENARIO:-} == settings ]] && echo --copies) $([[ ${SCENARIO:-} == servers ]] && echo --servers --direct) ${samples[@]+"${samples[@]}"} &
    core_pid=$!
    sleep 1
    mkdir -p "$out/$look"
    SWITCHYARD_SOCKET="$socket" SWITCHYARD_YARD="$root/fake/yard" SWITCHYARD_BACKGROUND=1 \
        SWITCHYARD_NO_NOTIFICATIONS=1 SWITCHYARD_DEFAULTS_SUITE=com.rcsslabs.switchyard.shoot \
        SWITCHYARD_SCENARIO="${SCENARIO:-inbox}" SWITCHYARD_SNAPSHOT_DIR="$out/$look" \
        SWITCHYARD_SNAPSHOT_DARK="$([[ $look == dark ]] && echo 1 || echo 0)" \
        "$root/.build/debug/Switchyard" >"$out/$look.log" 2>&1
    kill "$core_pid" 2>/dev/null || true
    wait "$core_pid" 2>/dev/null || true
    core_pid=
done
