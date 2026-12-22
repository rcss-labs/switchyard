#!/usr/bin/env bash
# Runs inside the build container (SY_E2E_INNER=e2e-direct-inner.sh scripts/e2e-core.sh): real Core with the direct terminal,
# real yard run, real git and the fake agent, then tst_e2e_direct. The test starts, kills and restarts Core itself.
set -euo pipefail

root=/src
work="$(mktemp -d /tmp/sy-e2e.XXXXXX)"
chmod 700 "$work"
mkdir -p "$work/home" "$work/run" "$work/data" "$work/bin"
chmod 700 "$work/run"
# Core finds `yard` beside itself and the hook command points at it: copy both to a writable, executable place.
cp /core-bin/switchyard-core /core-bin/yard "$work/bin/"

export HOME="$work/home"
export XDG_CONFIG_HOME="$work/home/.config"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SY_CORE_BIN="$work/bin/switchyard-core"
export SY_CORE_LOG="$work/core.log"
export SWITCHYARD_CLAUDE="$root/scripts/fake-agent.sh"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
export QT_QPA_PLATFORM=offscreen
# From the work dir: /src is a git worktree whose .git file points at a path that does not exist in the container.
(cd "$work" && git config --global user.email e2e@example.com && git config --global user.name e2e && git config --global init.defaultBranch main)

core_pid=""
export SY_YARD="$work/bin/yard"
cleanup() {
  local status=$?
  [[ -n "$core_pid" ]] && kill "$core_pid" 2>/dev/null || true
  [[ -n "$core_pid" ]] && wait "$core_pid" 2>/dev/null || true
  [[ $status -ne 0 && -f "$work/core.log" ]] && { echo "--- core.log (tail)"; tail -20 "$work/core.log"; } >&2
  rm -rf "$work"
  exit $status
}
trap cleanup EXIT INT TERM

cmake -S . -B /build/main -G Ninja >/dev/null
ninja -C /build/main tst_e2e_direct | grep -E "error|FAILED" || true; [[ -x /build/main/bin/tst_e2e_direct ]]

gdb -batch -ex run -ex bt -ex "thread apply all bt 8" --args /build/main/bin/tst_e2e_direct
