#!/usr/bin/env bash
# Pictures of the calendar card under Settings, Sources (noClient, client, twoAccounts, signInWaiting, signInFailed) and
# of the row above the Inbox (meetingHeld, manualHold, problem, meeting, free), usual and smallest window, light and dark,
# against the fake Core. Each scene gets its own fake Core and its own run of the app.
# usage: scripts/shoot-calendar.sh OUTPUT_FOLDER   (SWITCHYARD_CALENDAR_USUAL_ONLY=1 leaves the smallest window out)
# Needs `swift build` first. No window takes the keyboard, and nothing of an installed Switchyard is touched.
set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" || $# -ne 1 ]]; then
    sed -n '2,4p' "$0" | sed 's/^# //'
    [[ $# -eq 1 ]] && exit 0
    exit 2
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"
[[ -x "$root/.build/debug/Switchyard" && -x "$root/.build/debug/FakeCore" ]] || { echo "build first: swift build" >&2; exit 1; }

scenes=(noClient client twoAccounts signInWaiting signInFailed meetingHeld manualHold problem meeting free)
socket="/tmp/switchyard-calendar-$$.sock"
core_pid=
trap '[[ -n $core_pid ]] && kill "$core_pid" 2>/dev/null; rm -f "$socket"' EXIT

for scene in "${scenes[@]}"; do
    for look in light dark; do
        "$root/.build/debug/FakeCore" --socket "$socket" --update none --calendar "$scene" &
        core_pid=$!
        sleep 1
        mkdir -p "$out/$look"
        SWITCHYARD_SOCKET="$socket" SWITCHYARD_YARD="$root/fake/yard" SWITCHYARD_BACKGROUND=1 \
            SWITCHYARD_NO_NOTIFICATIONS=1 SWITCHYARD_DEFAULTS_SUITE=com.rcsslabs.switchyard.shoot \
            SWITCHYARD_SCENARIO=calendar SWITCHYARD_CALENDAR_SCENE="$scene" SWITCHYARD_SNAPSHOT_DIR="$out/$look" \
            SWITCHYARD_SNAPSHOT_DARK="$([[ $look == dark ]] && echo 1 || echo 0)" \
            "$root/.build/debug/Switchyard" >"$out/$look-$scene.log" 2>&1
        kill "$core_pid" 2>/dev/null || true
        wait "$core_pid" 2>/dev/null || true
        core_pid=
    done
done
