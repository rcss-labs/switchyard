#!/usr/bin/env bash
# Takes Xvfb screenshots of every screen, in light and dark, against the fake Core.
# Runs inside the toolchain image after `cargo build`:
#   cargo build --workspace --features switchyard-app-core/testing   (the fake Core is behind a feature)
#   scripts/dev-run.sh ./scripts/screenshots.sh OUTDIR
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
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
export HOME="$work/home"
mkdir -p "$HOME"

Xvfb :77 -screen 0 1440x900x24 -nolisten tcp &
export DISPLAY=:77
sleep 1

shot() { # name scheme screen [core flags...]
    local name=$1 scheme=$2 screen=$3
    # ONLY=regex limits a run to some screens while iterating.
    if [[ -n ${ONLY:-} && ! $name =~ $ONLY ]]; then return 0; fi
    shift 3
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
    shot extensions "$scheme" "extensions:plugin:github-tools"
    shot extensions-skill "$scheme" "extensions:skill:code-review:review"
    shot extensions-install "$scheme" install
    shot extensions-old-core "$scheme" extensions --no-extensions
    shot inbox "$scheme" inbox
    shot inbox-empty "$scheme" inbox --empty
    shot extensions-empty "$scheme" extensions --empty
    for page in general sources agents policies credentials hosts finish obsidian; do
        shot "settings-$page-empty" "$scheme" "settings:$page" --empty
    done
    shot inbox-error "$scheme" inbox --fail inbox.list
    shot send-to-agent "$scheme" "send:item-do-4710"
    shot new-agent "$scheme" new-agent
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
