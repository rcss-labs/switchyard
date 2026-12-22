#!/usr/bin/env bash
# Runs the app against the real switchyard-core with direct terminals (SWITCHYARD_DIRECT_TERMINAL=1) and a
# fake agent, in a throwaway HOME, data dir and socket: start, type, switch, update question, quit and
# reopen, kill the app and reopen, kill Core. Writes scenario.txt and PNGs into the output directory.
set -euo pipefail

usage() { echo "usage: scripts/run-direct.sh [output-dir]   (needs .build/debug/Switchyard and target/debug/{switchyard-core,yard})"; }
case "${1:-}" in -h|--help) usage; exit 0 ;; esac

here="$(cd "$(dirname "$0")/.." && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
app="${SWITCHYARD_APP_BINARY:-$here/.build/debug/Switchyard}"
core_bin="$repo_root/target/debug/switchyard-core"
yard_bin="$repo_root/target/debug/yard"
for f in "$app" "$core_bin" "$yard_bin"; do [[ -x "$f" ]] || { echo "missing $f" >&2; usage >&2; exit 1; }; done

work="$(mktemp -d /tmp/sy-direct.XXXXXX)"
chmod 700 "$work"
out="${1:-$work/out}"
suite="com.rcsslabs.switchyard.directrun.$$"
mkdir -p "$work/home" "$work/run" "$work/data" "$out"
chmod 700 "$work/run"

for var in $(env | sed -n 's/^\(AWS_[A-Za-z_]*\)=.*/\1/p'); do unset "$var"; done
unset GITHUB_TOKEN GH_TOKEN JIRA_API_TOKEN SLACK_TOKEN
export HOME="$work/home"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_DIRECT_TERMINAL=1
# The fake agent asks its trust question first, like Claude does; here the folder is already trusted.
cat >"$work/claude" <<SH
#!/usr/bin/env bash
mkdir -p .switchyard && touch .switchyard/trusted
exec "$repo_root/scripts/fake-agent.sh" "\$@"
SH
chmod +x "$work/claude"
export SWITCHYARD_CLAUDE="$work/claude"
export SWITCHYARD_YARD="$yard_bin"
export SWITCHYARD_NO_AUTH=1 SWITCHYARD_NO_NOTIFICATIONS=1 SWITCHYARD_NO_SOUND=1
export GIT_CONFIG_GLOBAL="$work/gitconfig"
git config --global user.email run@example.com
git config --global user.name run
git config --global init.defaultBranch main

core_pid=""
app_pid=""
start_core() {
  "$core_bin" >>"$work/core.log" 2>&1 &
  core_pid=$!
  for _ in $(seq 1 100); do [[ -S "$SWITCHYARD_SOCKET" ]] && break; sleep 0.1; done
  [[ -S "$SWITCHYARD_SOCKET" ]] || { cat "$work/core.log" >&2; echo "core did not start" >&2; exit 1; }
}
cleanup() {
  [[ -n "$app_pid" ]] && kill "$app_pid" 2>/dev/null || true
  [[ -n "$core_pid" ]] && kill "$core_pid" 2>/dev/null || true
  [[ -n "$core_pid" ]] && wait "$core_pid" 2>/dev/null || true
  defaults delete "$suite" >/dev/null 2>&1 || true
  echo "output kept in $out"
}
trap cleanup EXIT INT TERM

scenario() { SWITCHYARD_DEFAULTS_SUITE="$suite" SWITCHYARD_SNAPSHOT_DIR="$out" SWITCHYARD_SCENARIO="$1" timeout 150 "$app" >/dev/null 2>&1 || true; }
wait_for() { for _ in $(seq 1 300); do [[ -e "$1" ]] && return 0; sleep 0.2; done; echo "timed out waiting for $1" >&2; return 1; }
leftovers() { ps -axo pid,command | grep -v grep | grep -E "fake-agent.sh" | grep -c "$work" || true; }

start_core
echo "== a: start, type, switch, update question, quit"
scenario direct-a
echo "== b: reopen after the quit"
scenario direct-b
echo "== c: kill -9 the app"
rm -f "$out/ready.txt"
SWITCHYARD_DEFAULTS_SUITE="$suite" SWITCHYARD_SNAPSHOT_DIR="$out" SWITCHYARD_SCENARIO=direct-c "$app" >/dev/null 2>&1 &
app_pid=$!
wait_for "$out/ready.txt"
kill -9 "$app_pid"; wait "$app_pid" 2>/dev/null || true; app_pid=""
sleep 4
echo "agent programs left after kill -9: $(ps -axo command | grep -v grep | grep -c "$work/home\|fake-agent.sh" || true)" | tee -a "$out/scenario.txt"
echo "== b2: reopen after the crash"
scenario direct-b2
echo "== d: kill Core while the app is open"
rm -f "$out/ready.txt"
SWITCHYARD_DEFAULTS_SUITE="$suite" SWITCHYARD_SNAPSHOT_DIR="$out" SWITCHYARD_SCENARIO=direct-d "$app" >/dev/null 2>&1 &
app_pid=$!
wait_for "$out/ready.txt"
sleep 5
kill "$core_pid"; wait "$core_pid" 2>/dev/null || true
sleep 6
start_core
wait "$app_pid" 2>/dev/null || true; app_pid=""
cat "$out/scenario.txt"
! grep -q "^FAIL" "$out/scenario.txt"
