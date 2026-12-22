#!/usr/bin/env bash
# Runs the app against the real switchyard-core (target/debug) with a fake agent, in a throwaway
# HOME, data dir, socket and tmux server. Scenario: create a scratch agent, approve a gated
# command, open the diff, quit, reopen, and check the app returns to the same agent.
# Writes scenario.txt and PNGs into the output directory (default: a new temp dir).
set -euo pipefail

usage() { echo "usage: scripts/run-real-core.sh [output-dir]   (needs build/Switchyard.app and target/debug/{switchyard-core,yard})"; }
case "${1:-}" in -h|--help) usage; exit 0 ;; esac

here="$(cd "$(dirname "$0")/.." && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
app="$here/build/Switchyard.app/Contents/MacOS/Switchyard"
core_bin="$repo_root/target/debug/switchyard-core"
yard_bin="$repo_root/target/debug/yard"
for f in "$app" "$core_bin" "$yard_bin"; do [[ -x "$f" ]] || { echo "missing $f" >&2; usage >&2; exit 1; }; done
command -v tmux >/dev/null || { echo "tmux is required" >&2; exit 1; }

work="$(mktemp -d /tmp/sy-real.XXXXXX)"
chmod 700 "$work"
out="${1:-$work/out}"
suite="com.rcsslabs.switchyard.realrun.$$"
tmux_server="sy-real-$$"
mkdir -p "$work/home" "$work/run" "$work/data" "$out"
chmod 700 "$work/run"

for var in $(env | sed -n 's/^\(AWS_[A-Za-z_]*\)=.*/\1/p'); do unset "$var"; done
unset GITHUB_TOKEN GH_TOKEN JIRA_API_TOKEN SLACK_TOKEN
export HOME="$work/home"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_TMUX_SERVER="$tmux_server"
export SWITCHYARD_CLAUDE="$repo_root/scripts/fake-agent.sh"
export SWITCHYARD_YARD="$yard_bin"
export SWITCHYARD_NO_AUTH=1 SWITCHYARD_NO_NOTIFICATIONS=1
export GIT_CONFIG_GLOBAL="$work/gitconfig"
git config --global user.email run@example.com
git config --global user.name run
git config --global init.defaultBranch main

core_pid=""
cleanup() {
  [[ -n "$core_pid" ]] && kill "$core_pid" 2>/dev/null || true
  tmux -L "$tmux_server" kill-server 2>/dev/null || true
  [[ -n "$core_pid" ]] && wait "$core_pid" 2>/dev/null || true
  defaults delete "$suite" >/dev/null 2>&1 || true
  echo "output kept in $out"
}
trap cleanup EXIT INT TERM

"$core_bin" >"$work/core.log" 2>&1 &
core_pid=$!
for _ in $(seq 1 100); do [[ -S "$SWITCHYARD_SOCKET" ]] && break; sleep 0.1; done
[[ -S "$SWITCHYARD_SOCKET" ]] || { cat "$work/core.log" >&2; echo "core did not start" >&2; exit 1; }

echo "== first launch"
SWITCHYARD_DEFAULTS_SUITE="$suite" SWITCHYARD_SNAPSHOT_DIR="$out" SWITCHYARD_SCENARIO=first "$app" >/dev/null 2>&1 || true
echo "== second launch (agents keep running in tmux between launches)"
SWITCHYARD_DEFAULTS_SUITE="$suite" SWITCHYARD_SNAPSHOT_DIR="$out" SWITCHYARD_SCENARIO=second "$app" >/dev/null 2>&1 || true
cat "$out/scenario.txt"
! grep -q "^FAIL" "$out/scenario.txt"
