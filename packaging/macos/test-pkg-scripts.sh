#!/usr/bin/env bash
#
# Tests the installer's preinstall and postinstall scripts against a stand-in launchctl that behaves
# like launchd did on macOS 26: `bootout` returns at once, the job stays registered (and `bootstrap`
# answers "Bootstrap failed: 5: Input/output error") until the old Core has really ended.
# Runs only in a throwaway virtual machine (the scripts delete a developer's launch agent file).

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: test-pkg-scripts.sh   (only in the virtual machine of scripts/mac-runner.sh)
Exit codes: 0 all passed, 1 a case failed, 2 usage error, 3 not a throwaway machine
USAGE
}
case "${1:-}" in
    "") ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac
if [[ ! -e /etc/switchyard-throwaway-vm || $(sysctl -n kern.hv_vmm_present 2>/dev/null) != 1 ]]; then
    echo "test-pkg-scripts.sh: only in a throwaway virtual machine" >&2
    exit 3
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap '/bin/rm -rf "$work"' EXIT
mkdir "$work/bin"
# The stand-in. STATE holds: gone_at (epoch second at which the job is really removed), loaded.
cat >"$work/bin/launchctl" <<'FAKE'
#!/bin/bash
now=$(date +%s)
gone_at=$(cat "$STATE/gone_at" 2>/dev/null || echo 0)
case "$1" in
    print)
        [[ -e $STATE/loaded ]] || exit 113
        if ((now >= gone_at)) && [[ -e $STATE/removing ]]; then rm -f "$STATE/loaded" "$STATE/removing"; exit 113; fi
        if [[ -e $STATE/removing ]]; then echo "	state = SIGTERMed"; else echo "	state = running"; fi ;;
    bootout)
        echo "bootout" >>"$STATE/calls"
        [[ -e $STATE/loaded ]] || { echo "Boot-out failed: 3: No such process" >&2; exit 3; }
        touch "$STATE/removing"; exit 0 ;;
    bootstrap)
        echo "bootstrap" >>"$STATE/calls"
        if [[ -e $STATE/loaded ]]; then
            if ((now >= gone_at)) && [[ -e $STATE/removing ]]; then rm -f "$STATE/loaded" "$STATE/removing"; else echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; fi
        fi
        touch "$STATE/loaded"; touch "$STATE/new"; exit 0 ;;
    kickstart) echo "kickstart" >>"$STATE/calls"; touch "$STATE/new"; exit 0 ;;
    enable) exit 0 ;;
esac
FAKE
chmod +x "$work/bin/launchctl"

fail=0
# run_case NAME LOADED(0|1) SECONDS_UNTIL_REMOVED WAIT_LIMIT EXPECTED_POSTINSTALL_STATUS [TEXT]: with TEXT
# Core is not started and postinstall says TEXT; without it Core is started
run_case() {
    local name=$1 loaded=$2 removal=$3 limit=$4 expected=$5 text=${6:-} status=0
    export STATE="$work/state-$name"
    mkdir -p "$STATE"
    echo $(($(date +%s) + removal)) >"$STATE/gone_at"
    if [[ $loaded == 1 ]]; then touch "$STATE/loaded"; fi
    export PATH="$work/bin:$PATH" SWITCHYARD_LAUNCHD_WAIT=$limit
    "$here/pkg/scripts/preinstall" >"$STATE/pre.out" 2>&1 || true
    "$here/pkg/scripts/postinstall" >"$STATE/post.out" 2>&1 || status=$?
    local fresh=no
    if [[ -e $STATE/new ]]; then fresh=yes; fi
    local want=yes
    if [[ -n $text ]]; then want=no; fi
    if [[ $status == "$expected" && $fresh == "$want" ]] && { [[ -z $text ]] || grep -q "$text" "$STATE/post.out"; }; then
        echo "PASS $name"
    else
        echo "FAIL $name: postinstall exited $status (wanted $expected), new Core started: $fresh"
        sed 's/^/    /' "$STATE/pre.out" "$STATE/post.out"
        fail=1
    fi
}
run_case "old Core takes 3 s to end" 1 3 20 0
run_case "no Core was loaded" 0 0 20 0
run_case "old Core ends at once" 1 0 20 0
run_case "old Core takes 25 s (launchd kills it at 20 s)" 1 25 40 0
run_case "old Core never ends: the install still succeeds and says that Core is not running" 1 1000 4 0 "could not be started"
exit $fail
