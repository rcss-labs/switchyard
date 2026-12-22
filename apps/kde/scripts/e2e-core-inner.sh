#!/usr/bin/env bash
# Runs inside the build container (see e2e-core.sh): real Core + real tmux + real git + the fake agent, then tst_e2e.
set -euo pipefail

root=/src
work="$(mktemp -d /tmp/sy-e2e.XXXXXX)"
chmod 700 "$work"
mkdir -p "$work/home" "$work/run" "$work/data" "$work/bin"
chmod 700 "$work/run"
# Core finds `yard` beside itself and the hook command points at it: copy both to a writable, executable place.
cp /core-bin/switchyard-core /core-bin/yard "$work/bin/"

tmux_server="sy-e2e-$$"
export HOME="$work/home"
export XDG_CONFIG_HOME="$work/home/.config"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_TMUX_SERVER="$tmux_server"
export SWITCHYARD_CLAUDE="$root/scripts/fake-agent.sh"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
export QT_QPA_PLATFORM=offscreen
# From the work dir: /src is a git worktree whose .git file points at a path that does not exist in the container.
(cd "$work" && git config --global user.email e2e@example.com && git config --global user.name e2e && git config --global init.defaultBranch main)

core_pid=""
cleanup() {
  local status=$?
  [[ -n "$core_pid" ]] && kill "$core_pid" 2>/dev/null || true
  tmux -S "$work/data/tmux/server.sock" kill-server 2>/dev/null || true
  [[ -n "$core_pid" ]] && wait "$core_pid" 2>/dev/null || true
  [[ $status -ne 0 && -f "$work/core.log" ]] && { echo "--- core.log (tail)"; tail -20 "$work/core.log"; } >&2
  rm -rf "$work"
  exit $status
}
trap cleanup EXIT INT TERM

cmake -S . -B /build/main -G Ninja >/dev/null
ninja -C /build/main tst_e2e | grep -E "error|FAILED" || true; [[ -x /build/main/bin/tst_e2e ]]

"$work/bin/switchyard-core" >"$work/core.log" 2>&1 &
core_pid=$!
for _ in $(seq 1 100); do
  [[ -S "$SWITCHYARD_SOCKET" ]] && break
  kill -0 "$core_pid" 2>/dev/null || { echo "core exited" >&2; exit 1; }
  sleep 0.1
done
[[ -S "$SWITCHYARD_SOCKET" ]] || { echo "core did not start" >&2; exit 1; }

/build/main/bin/tst_e2e
