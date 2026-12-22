#!/usr/bin/env bash
# Takes Xvfb screenshots of every screen, in light and dark, against the fake Core.
# Runs inside the toolchain image after `cargo build`:
#   cargo build --workspace --features switchyard-app-core/testing   (the fake Core is behind a feature)
#   scripts/dev-run.sh ./scripts/screenshots.sh OUTDIR
# SIZE=WIDTHxHEIGHT sets the screen and window (default 1440x900), SCALE=2 doubles the pixels (HiDPI),
# ONLY=regex limits the run to some screens, SCHEMES="dark" to one scheme.
set -euo pipefail

usage() { echo "usage: $0 OUTDIR   (inside the build image; binaries from \$CARGO_TARGET_DIR/debug)"; }
case "${1:-}" in -h | --help | "") usage; exit 2 ;; esac

out=$(realpath -m "$1")
mkdir -p "$out"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$here/target}/debug"
work="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT

# Icon lookup for the app id, as an installed package would provide it.
mkdir -p "$work/share/icons/hicolor/scalable/apps"
cp "$here/../../branding/switchyard-icon.svg" "$work/share/icons/hicolor/scalable/apps/com.rcsslabs.switchyard.svg"
export XDG_DATA_DIRS="$work/share:/usr/share"
export XDG_RUNTIME_DIR="$work/run"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export GDK_SCALE="${SCALE:-1}"
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
export HOME="$work/home"
mkdir -p "$HOME"

size="${SIZE:-1440x900}"
Xvfb :77 -screen 0 "${size}x24" -nolisten tcp &
export DISPLAY=:77
sleep 1

shot() { # name scheme screen [core flags...]
    local name=$1 scheme=$2 screen=$3
    # ONLY=regex limits a run to some screens while iterating.
    if [[ -n ${ONLY:-} && ! $name =~ $ONLY ]]; then return 0; fi
    shift 3
    # Every shot starts from the same remembered state, with the window as large as the screen.
    # With SCALE=2 the window is half the size in layout pixels, which is what fills the screen.
    mkdir -p "$HOME/.local/state/switchyard"
    printf '{"window_width":%d,"window_height":%d}' "$(( ${size%x*} / ${SCALE:-1} ))" "$(( ${size#*x} / ${SCALE:-1} ))" \
        >"$HOME/.local/state/switchyard/gnome-view.json"
    export SWITCHYARD_SOCKET="$work/core-$name-$scheme.sock"
    local core_pid=""
    if [[ ${NO_CORE:-} != 1 ]]; then
        "$target/switchyard-fake-core" "$SWITCHYARD_SOCKET" "$@" 2>/dev/null &
        core_pid=$!
        sleep 0.5
    fi
    ADW_DEBUG_COLOR_SCHEME="prefer-$scheme" dbus-run-session -- "$target/switchyard" --screen "$screen" >"$work/app.log" 2>&1 &
    local app_pid=$!
    sleep "${WAIT:-5}"
    import -window root "$out/$name-$scheme.png"
    kill "$app_pid" 2>/dev/null || true
    if [[ -n $core_pid ]]; then kill "$core_pid" 2>/dev/null || true; fi
    wait "$app_pid" 2>/dev/null || true
    if [[ -n $core_pid ]]; then wait "$core_pid" 2>/dev/null || true; fi
}

for scheme in ${SCHEMES:-light dark}; do
    shot agent-terminal "$scheme" "agent:ag-docdb:terminal"
    shot agent-plan "$scheme" "agent:ag-flaky:plan"
    shot agent-brief "$scheme" "agent:ag-docdb:brief"
    shot agent-diff "$scheme" "agent:ag-docdb:diff"
    shot agent-approvals "$scheme" "agent:ag-docdb:approvals"
    shot agent-approval-warning "$scheme" "agent:ag-certs:approvals"
    shot agent-rules "$scheme" "agent:ag-docdb:rules"
    shot agent-info "$scheme" "agent:ag-docdb:info" --unpriced gpt-9-codex
    shot agent-info-bottom "$scheme" "agent:ag-docdb:info:bottom"
    shot agent-failed "$scheme" "agent:ag-failed:terminal"
    shot agent-failed-program "$scheme" "agent:ag-failed:terminal" --no-claude --program-failure
    shot agent-consent "$scheme" "agent:ag-consent:terminal"
    shot consent-dialog "$scheme" "consent:ag-consent"
    shot consent-dialog-unreviewable "$scheme" "consent:ag-unreviewable"
    shot agent-plan-gate "$scheme" "agent:ag-certs:plan"
    shot agent-scratch "$scheme" "agent:ag-scratch:terminal"
    # An older Core cannot run agents: the page says to update it.
    shot old-core "$scheme" "agent:ag-scratch:terminal" --old-core
    # The direct terminal: an agent waiting for its terminal, one open in another window, one cut off, the quit question.
    shot direct-waiting "$scheme" "agent:ag-scratch:terminal" --direct
    WAIT=14 shot direct-waiting-long "$scheme" "agent:ag-scratch:terminal" --direct
    shot direct-elsewhere "$scheme" "agent:ag-docdb:terminal" --direct
    shot direct-interrupted "$scheme" "agent:ag-flaky:terminal" --direct
    shot direct-quit "$scheme" quit --direct
    shot extensions "$scheme" "extensions:plugin:github-tools"
    shot extensions-skill "$scheme" "extensions:skill:code-review:review"
    shot extensions-install "$scheme" install
    shot extensions-old-core "$scheme" extensions --no-extensions
    shot inbox "$scheme" inbox
    shot usage "$scheme" usage
    shot usage-deleted-agents "$scheme" usage --deleted-agents
    shot usage-empty "$scheme" usage --empty
    shot usage-old-core "$scheme" usage --no-insight
    shot machine "$scheme" machine
    shot machine-container "$scheme" "machine:container:a81d55e0c9f2"
    shot machine-docker-not-running "$scheme" machine --docker not-running
    shot machine-docker-no-access "$scheme" machine --docker no-access
    shot machine-docker-empty "$scheme" machine --docker empty
    shot machine-docker-absent "$scheme" machine --docker none
    # The newest poll fails after the first answer: the old figures stay under a banner (waits for the next poll).
    WAIT=65 shot usage-stale "$scheme" usage --fail-after-first usage.history
    WAIT=14 shot machine-stale "$scheme" machine --fail-after-first machine.status
    shot machine-empty "$scheme" machine --empty
    shot machine-old-core "$scheme" machine --no-insight
    shot files "$scheme" files
    shot files-old-core "$scheme" files --no-insight
    shot extensions-warnings "$scheme" extensions --warnings
    shot inbox-empty "$scheme" inbox --empty
    shot extensions-empty "$scheme" extensions --empty
    for page in general sources agents policies credentials hosts finish obsidian; do
        shot "settings-$page-empty" "$scheme" "settings:$page" --empty
    done
    shot inbox-error "$scheme" inbox --fail inbox.list
    shot send-to-agent "$scheme" "send:item-do-4710"
    shot new-agent "$scheme" new-agent
    shot new-agent-old-core "$scheme" new-agent --no-remote-control
    # The suggested repository, and approvals that can open a folder.
    shot suggest-found "$scheme" "send:item-do-4710" --suggest found
    shot suggest-looking "$scheme" "send:item-do-4710" --suggest looking
    shot suggest-unsure "$scheme" "send:item-do-4710" --suggest unsure
    shot suggest-problem "$scheme" "send:item-do-4710" --suggest problem
    shot agent-folder-approval "$scheme" "agent:ag-flaky:terminal" --folder-approval
    shot agent-folder-approval-dirty-long "$scheme" "agent:ag-flaky:terminal" --folder-approval long dirty
    shot agent-folder-approvals-tab "$scheme" "agent:ag-flaky:approvals" --folder-approval dirty
    shot agent-info-folders "$scheme" "agent:ag-docdb:info" --folder-approval
    # The home folder (a special folder), a folder other agents have open, and one that only opens whole.
    for kind in home agents whole; do
        shot "agent-folder-approval-$kind" "$scheme" "agent:ag-flaky:terminal" --folder-approval "$kind"
        shot "agent-folder-approval-$kind-tab" "$scheme" "agent:ag-flaky:approvals" --folder-approval "$kind"
    done
    for page in general sources agents policies credentials hosts finish obsidian; do
        shot "settings-$page" "$scheme" "settings:$page"
    done
    shot settings-agents-claude-missing "$scheme" "settings:agents" --no-claude
    shot settings-agents-old-core "$scheme" "settings:agents" --no-programs
    shot settings-sources-old-core "$scheme" "settings:sources" --no-connectors
    shot update-available "$scheme" inbox --update
    shot update-downloading "$scheme" inbox --update-downloading
    shot update-failed "$scheme" inbox --update-failed
    shot update-blocked "$scheme" inbox --update-blocked
    shot update-notes "$scheme" update-notes --update
    shot settings-general-update "$scheme" "settings:general" --update
    NO_CORE=1 WAIT=3 shot disconnected "$scheme" inbox
done
echo "screenshots in $out"
